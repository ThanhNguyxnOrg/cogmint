use crate::db::ApprovalPolicyRecord;
use crate::error::{AppError, AppResult};
use crate::pty::SpawnPtyRequest;
use serde::{Deserialize, Serialize};
use std::path::Path;

const APP_POLICY_VERSION: u8 = 2;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub(crate) enum NativePolicy {
    Claude {
        allow: Vec<String>,
        deny: Vec<String>,
    },
    Codex {
        enabled: bool,
        approval: CodexApproval,
        sandbox: CodexSandbox,
    },
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum CodexApproval {
    OnRequest,
    Never,
}

impl CodexApproval {
    fn as_arg(self) -> &'static str {
        match self {
            Self::OnRequest => "on-request",
            Self::Never => "never",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum CodexSandbox {
    ReadOnly,
    WorkspaceWrite,
}

impl CodexSandbox {
    fn as_arg(self) -> &'static str {
        match self {
            Self::ReadOnly => "read-only",
            Self::WorkspaceWrite => "workspace-write",
        }
    }
}

#[derive(Deserialize, Serialize)]
struct StoredPolicy {
    version: u8,
    policy: NativePolicy,
}

impl NativePolicy {
    pub(crate) fn harness_id(&self) -> &'static str {
        match self {
            Self::Claude { .. } => "claude",
            Self::Codex { .. } => "codex",
        }
    }

    pub(crate) fn from_record(record: &ApprovalPolicyRecord) -> Option<Self> {
        if let Ok(stored) = serde_json::from_str::<StoredPolicy>(&record.rules_json) {
            if stored.version == APP_POLICY_VERSION
                && stored.policy.harness_id() == record.harness_id
            {
                return stored.policy.validated().ok();
            }
        }
        match record.harness_id.as_str() {
            "claude" => Some(Self::Claude {
                allow: vec![],
                deny: vec![],
            }),
            "codex" => Some(Self::Codex {
                enabled: record.enabled && record.rules_json == r#"{"version":1}"#,
                approval: CodexApproval::OnRequest,
                sandbox: CodexSandbox::ReadOnly,
            }),
            _ => None,
        }
    }

    pub(crate) fn into_record(self, updated_at: i64) -> AppResult<ApprovalPolicyRecord> {
        let policy = self.validated()?;
        let harness_id = policy.harness_id().to_owned();
        let enabled = match &policy {
            Self::Claude { allow, deny } => !allow.is_empty() || !deny.is_empty(),
            Self::Codex { enabled, .. } => *enabled,
        };
        let rules_json = serde_json::to_string(&StoredPolicy {
            version: APP_POLICY_VERSION,
            policy,
        })
        .map_err(|err| AppError::InvalidInput(err.to_string()))?;
        Ok(ApprovalPolicyRecord {
            harness_id,
            enabled,
            rules_json,
            updated_at,
        })
    }

    fn validated(mut self) -> AppResult<Self> {
        if let Self::Claude { allow, deny } = &mut self {
            for (label, rules) in [("Allow", allow), ("Deny", deny)] {
                for (i, rule) in rules.iter_mut().enumerate() {
                    let trimmed = rule.trim();
                    if !valid_rule(trimmed) || rule.chars().any(char::is_control) {
                        return Err(AppError::InvalidInput(format!(
                            "{label} rule {} must be a tool name or Tool(pattern), without shell control characters.",
                            i + 1
                        )));
                    }
                    *rule = trimmed.to_owned();
                }
            }
        }
        Ok(self)
    }
}

fn valid_rule(rule: &str) -> bool {
    let (name, pattern) = match rule.split_once('(') {
        Some((name, rest)) => (name, rest.strip_suffix(')')),
        None => (rule, None),
    };
    !name.is_empty()
        && !name.starts_with('-')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '*'))
        && (!rule.contains('(')
            || pattern.is_some_and(|p| {
                !p.trim().is_empty()
                    && !p.contains([';', '&', '|', '<', '>', '`', '$', ',', '"', '%', '^'])
                    && balanced_parentheses(p)
            }))
}

fn balanced_parentheses(pattern: &str) -> bool {
    let mut depth = 0;
    for ch in pattern.chars() {
        match ch {
            '(' => depth += 1,
            ')' if depth == 0 => return false,
            ')' => depth -= 1,
            _ => {}
        }
    }
    depth == 0
}

pub(crate) fn supports(harness_id: &str) -> bool {
    matches!(harness_id, "claude" | "codex")
}

pub(crate) fn apply(
    request: &mut SpawnPtyRequest,
    policy: NativePolicy,
) -> AppResult<Option<String>> {
    let Some(id) = request.harness_id.as_deref() else {
        return Ok(None);
    };
    let program = request
        .program
        .as_deref()
        .and_then(|p| Path::new(p).file_name())
        .and_then(|p| p.to_str());
    if request.skip_approval_policy
        || id != policy.harness_id()
        || !program.is_some_and(|name| {
            name.eq_ignore_ascii_case(id)
                || (cfg!(windows)
                    && (name.eq_ignore_ascii_case(&format!("{id}.exe"))
                        || name.eq_ignore_ascii_case(&format!("{id}.cmd"))
                        || (id == "claude" && name.eq_ignore_ascii_case("claude.bat"))))
        })
        || request
            .shell_profile
            .as_deref()
            .is_some_and(|p| p.starts_with("wsl:"))
        || !Path::new(&request.cwd).is_dir()
    {
        return Ok(None);
    }

    let end = request
        .args
        .iter()
        .position(|arg| arg == "--")
        .unwrap_or(request.args.len());
    let (options, conflicting, profile, index): (Vec<String>, &[&str], String, usize) =
        match policy.validated()? {
            NativePolicy::Claude { allow, deny } if !allow.is_empty() || !deny.is_empty() => {
                let profile = format!("claude: {} allow, {} deny", allow.len(), deny.len());
                let mut options = Vec::new();
                for (flag, rules) in [("--allowedTools", allow), ("--disallowedTools", deny)] {
                    if !rules.is_empty() {
                        options.push(flag.into());
                        options.extend(rules);
                    }
                }
                (
                    options,
                    &[
                        "--allowedTools",
                        "--allowed-tools",
                        "--disallowedTools",
                        "--disallowed-tools",
                        "--permission-mode",
                        "--settings",
                        "--dangerously-skip-permissions",
                        "--allow-dangerously-skip-permissions",
                    ],
                    profile,
                    end,
                )
            }
            NativePolicy::Codex {
                enabled: true,
                approval,
                sandbox,
            } => (
                [
                    "--sandbox",
                    sandbox.as_arg(),
                    "--ask-for-approval",
                    approval.as_arg(),
                ]
                .into_iter()
                .map(str::to_owned)
                .collect(),
                &[
                    "--sandbox",
                    "--ask-for-approval",
                    "--full-auto",
                    "--yolo",
                    "--dangerously-bypass-approvals-and-sandbox",
                    "--config",
                    "--profile",
                    "-s",
                    "-a",
                    "-c",
                    "-p",
                ],
                format!("codex: {}, {}", approval.as_arg(), sandbox.as_arg()),
                0,
            ),
            _ => return Ok(None),
        };
    if let Some(flag) = request.args[..end].iter().enumerate().find_map(|(i, arg)| {
        if id == "codex"
            && arg == "-c"
            && request
                .args
                .get(i + 1)
                .is_some_and(|arg| arg == super::CODEX_TUI_CONFIG)
        {
            return None;
        }
        conflicting.iter().copied().find(|&flag| {
            arg == flag
                || arg.strip_prefix(flag).is_some_and(|tail| {
                    tail.starts_with('=') || (flag.len() == 2 && !tail.is_empty())
                })
        })
    }) {
        return Err(AppError::InvalidInput(format!(
            "Remove {flag} from the launch arguments or turn off the COGMINT native policy."
        )));
    }
    request.args.splice(index..index, options);
    Ok(Some(profile))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(id: &str, cwd: &Path, args: &[&str]) -> SpawnPtyRequest {
        serde_json::from_value(serde_json::json!({
            "paneId": "pane",
            "cwd": cwd,
            "cols": 80,
            "rows": 24,
            "harnessId": id,
            "program": id,
            "args": args,
        }))
        .unwrap()
    }

    fn codex() -> NativePolicy {
        NativePolicy::Codex {
            enabled: true,
            approval: CodexApproval::Never,
            sandbox: CodexSandbox::WorkspaceWrite,
        }
    }

    #[test]
    fn native_options_preserve_resume_and_prompt_arguments() {
        let cwd = tempfile::tempdir().unwrap();
        let mut codex = request("codex", cwd.path(), &["resume", "saved"]);
        assert!(apply(&mut codex, self::codex()).unwrap().is_some());
        assert_eq!(
            codex.args,
            [
                "--sandbox",
                "workspace-write",
                "--ask-for-approval",
                "never",
                "resume",
                "saved"
            ]
        );
        let mut claude = request("claude", cwd.path(), &["--resume", "saved", "prompt"]);
        let rules = NativePolicy::Claude {
            allow: vec!["Bash(npm run test:*)".into(), "Read(./src/**)".into()],
            deny: vec!["Edit".into(), "Bash(rm *)".into()],
        };
        assert!(apply(&mut claude, rules).unwrap().is_some());
        assert_eq!(
            claude.args,
            [
                "--resume",
                "saved",
                "prompt",
                "--allowedTools",
                "Bash(npm run test:*)",
                "Read(./src/**)",
                "--disallowedTools",
                "Edit",
                "Bash(rm *)"
            ]
        );
    }

    #[test]
    fn codex_allows_builtin_tui_config_but_not_arbitrary_config_overrides() {
        let cwd = tempfile::tempdir().unwrap();
        let mut stock = request("codex", cwd.path(), &["-c", super::super::CODEX_TUI_CONFIG]);
        assert!(apply(&mut stock, codex()).unwrap().is_some());
        assert_eq!(
            stock.args,
            [
                "--sandbox",
                "workspace-write",
                "--ask-for-approval",
                "never",
                "-c",
                "tui.animations=false"
            ]
        );
        let mut custom = request(
            "codex",
            cwd.path(),
            &[
                "-c",
                "tui.animations=false",
                "-c",
                "approval_policy=on-request",
            ],
        );
        assert!(apply(&mut custom, codex()).is_err());
    }

    #[test]
    fn unmanaged_sessions_are_unchanged_and_conflicting_flags_are_rejected() {
        let cwd = tempfile::tempdir().unwrap();
        let mut other = request("opencode", cwd.path(), &[]);
        assert_eq!(apply(&mut other, codex()).unwrap(), None);
        let mut auth = request("claude", cwd.path(), &["auth", "login"]);
        auth.skip_approval_policy = true;
        assert_eq!(
            apply(
                &mut auth,
                NativePolicy::Claude {
                    allow: vec!["Read".into()],
                    deny: vec![]
                }
            )
            .unwrap(),
            None
        );
        let mut wsl = request("codex", cwd.path(), &[]);
        wsl.shell_profile = Some("wsl:Ubuntu".into());
        assert_eq!(apply(&mut wsl, codex()).unwrap(), None);
        let mut custom = request("codex", cwd.path(), &["--sandbox=workspace-write"]);
        assert!(apply(&mut custom, codex()).is_err());
        assert_eq!(custom.args, ["--sandbox=workspace-write"]);
    }

    #[test]
    fn migrates_native_defaults_without_carrying_over_the_claude_placeholder() {
        let mut record = ApprovalPolicyRecord {
            harness_id: "claude".into(),
            enabled: true,
            rules_json: "[]".into(),
            updated_at: 0,
        };
        assert_eq!(
            NativePolicy::from_record(&record),
            Some(NativePolicy::Claude {
                allow: vec![],
                deny: vec![]
            })
        );
        record.rules_json = r#"{"version":1}"#.into();
        let cwd = tempfile::tempdir().unwrap();
        let mut claude = request("claude", cwd.path(), &["--resume", "saved"]);
        assert_eq!(
            apply(&mut claude, NativePolicy::from_record(&record).unwrap()).unwrap(),
            None
        );
        assert_eq!(claude.args, ["--resume", "saved"]);
        record.harness_id = "codex".into();
        assert_eq!(
            NativePolicy::from_record(&record),
            Some(NativePolicy::Codex {
                enabled: true,
                approval: CodexApproval::OnRequest,
                sandbox: CodexSandbox::ReadOnly,
            })
        );
        record.rules_json = "[]".into();
        let mut codex = request("codex", cwd.path(), &["resume", "saved"]);
        assert_eq!(
            apply(&mut codex, NativePolicy::from_record(&record).unwrap()).unwrap(),
            None
        );
        assert_eq!(codex.args, ["resume", "saved"]);
        record.harness_id = "opencode".into();
        assert_eq!(NativePolicy::from_record(&record), None);
    }

    #[test]
    fn validates_and_round_trips_native_rules() {
        for rule in [
            "",
            "--settings",
            "Read()",
            "Bash(npm test; echo x)",
            "Bash($(pwd))",
            "Read\n",
        ] {
            let options = NativePolicy::Claude {
                allow: vec![],
                deny: vec![rule.into()],
            };
            assert!(options.into_record(0).is_err(), "{rule}");
        }
        let rules = NativePolicy::Claude {
            allow: vec!["Read(./src/**)".into()],
            deny: vec!["Edit".into()],
        };
        let record = rules.clone().into_record(123).unwrap();
        assert_eq!(NativePolicy::from_record(&record), Some(rules));
        assert_eq!(
            NativePolicy::from_record(&codex().into_record(0).unwrap()),
            Some(codex())
        );
    }

    #[test]
    fn parenthesized_path_is_saved_and_passed_as_one_rule() {
        let rule = "Edit(./Finance (2024)/**)";
        let policy = NativePolicy::Claude {
            allow: vec![],
            deny: vec![rule.into()],
        };
        let record = policy.into_record(0).unwrap();
        let cwd = tempfile::tempdir().unwrap();
        let mut claude = request("claude", cwd.path(), &[]);
        assert!(
            apply(&mut claude, NativePolicy::from_record(&record).unwrap())
                .unwrap()
                .is_some()
        );
        assert_eq!(claude.args, ["--disallowedTools", rule]);
        assert!(!valid_rule("Edit(./Finance (2024/**)"));
        assert!(!valid_rule("Edit(./Finance (2024); echo x)"));
    }

    #[cfg(windows)]
    #[test]
    fn explicit_claude_batch_launcher_reaches_the_direct_launch_requirement() {
        let cwd = tempfile::tempdir().unwrap();
        let mut claude = request("claude", cwd.path(), &[]);
        claude.program = Some(cwd.path().join("claude.bat").to_string_lossy().into());
        let policy = NativePolicy::Claude {
            allow: vec![],
            deny: vec!["Edit".into()],
        };
        assert!(apply(&mut claude, policy).unwrap().is_some());
    }
}
