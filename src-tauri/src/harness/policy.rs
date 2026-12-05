use crate::db::ApprovalPolicyRecord;
use crate::error::{AppError, AppResult};
use crate::pty::SpawnPtyRequest;
use std::path::Path;

pub(crate) const NATIVE_POLICY_VERSION: &str = r#"{"version":1}"#;

pub(crate) fn is_enabled(record: &ApprovalPolicyRecord) -> bool {
    record.enabled && record.rules_json == NATIVE_POLICY_VERSION && supports(&record.harness_id)
}

pub(crate) fn supports(harness_id: &str) -> bool {
    matches!(harness_id, "claude" | "codex")
}

pub(crate) fn apply(request: &mut SpawnPtyRequest) -> AppResult<Option<&'static str>> {
    let Some(id) = request.harness_id.as_deref() else {
        return Ok(None);
    };
    let program = request.program.as_deref().and_then(|p| Path::new(p).file_name())
        .and_then(|p| p.to_str());
    if request.skip_approval_policy
        || !program.is_some_and(|name| {
            name.eq_ignore_ascii_case(id)
                || (cfg!(windows) && (name.eq_ignore_ascii_case(&format!("{id}.exe"))
                    || name.eq_ignore_ascii_case(&format!("{id}.cmd"))))
        })
        || request.shell_profile.as_deref().is_some_and(|p| p.starts_with("wsl:"))
        || !Path::new(&request.cwd).is_dir()
    {
        return Ok(None);
    }

    let (options, conflicting, profile): (&[&str], &[&str], &str) = match id {
        "claude" => (
            &["--allowedTools", "Read(./README.md)", "--permission-mode", "default"],
            &["--allowedTools", "--allowed-tools", "--permission-mode", "--settings",
                "--dangerously-skip-permissions", "--allow-dangerously-skip-permissions"],
            "claude_readme",
        ),
        "codex" => (
            &["--sandbox", "read-only", "--ask-for-approval", "on-request"],
            &["--sandbox", "--ask-for-approval", "--full-auto", "--yolo",
                "--dangerously-bypass-approvals-and-sandbox", "--config", "--profile", "-s", "-a", "-c", "-p"],
            "codex_read_only",
        ),
        _ => return Ok(None),
    };
    if let Some(flag) = request.args.iter()
        .take_while(|arg| *arg != "--")
        .find_map(|arg| conflicting.iter().copied().find(|&flag| {
            arg == flag || arg.strip_prefix(flag).is_some_and(|tail| {
                tail.starts_with('=') || (flag.len() == 2 && !tail.is_empty())
            })
        }))
    {
        return Err(AppError::InvalidInput(format!(
            "Remove {flag} from the launch arguments or turn off the COGMINT native policy."
        )));
    }
    request.args.splice(0..0, options.iter().map(|arg| (*arg).to_owned()));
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
        })).unwrap()
    }

    #[test]
    fn native_options_precede_resume_and_do_not_come_from_terminal_text() {
        let cwd = tempfile::tempdir().unwrap();
        let mut codex = request("codex", cwd.path(), &["resume", "saved"]);
        assert_eq!(apply(&mut codex).unwrap(), Some("codex_read_only"));
        assert_eq!(codex.args, ["--sandbox", "read-only", "--ask-for-approval", "on-request", "resume", "saved"]);
        let mut claude = request("claude", cwd.path(), &["--resume", "saved"]);
        assert_eq!(apply(&mut claude).unwrap(), Some("claude_readme"));
        assert_eq!(claude.args, ["--allowedTools", "Read(./README.md)", "--permission-mode", "default", "--resume", "saved"]);
    }

    #[test]
    fn unmanaged_sessions_are_unchanged_and_conflicting_flags_are_rejected() {
        let cwd = tempfile::tempdir().unwrap();
        let mut other = request("opencode", cwd.path(), &[]);
        assert_eq!(apply(&mut other).unwrap(), None);
        let mut auth = request("claude", cwd.path(), &["auth", "login"]);
        auth.skip_approval_policy = true;
        assert_eq!(apply(&mut auth).unwrap(), None);
        let mut wsl = request("codex", cwd.path(), &[]);
        wsl.shell_profile = Some("wsl:Ubuntu".into());
        assert_eq!(apply(&mut wsl).unwrap(), None);
        let mut custom = request("codex", cwd.path(), &["--sandbox=workspace-write"]);
        assert!(apply(&mut custom).is_err());
        assert_eq!(custom.args, ["--sandbox=workspace-write"]);
    }

    #[test]
    fn legacy_enabled_policies_do_not_opt_in() {
        let mut record = ApprovalPolicyRecord {
            harness_id: "claude".into(),
            enabled: true,
            rules_json: "[]".into(),
            updated_at: 0,
        };
        assert!(!is_enabled(&record));
        record.rules_json = NATIVE_POLICY_VERSION.into();
        assert!(is_enabled(&record));
        record.harness_id = "opencode".into();
        assert!(!is_enabled(&record));
    }
}