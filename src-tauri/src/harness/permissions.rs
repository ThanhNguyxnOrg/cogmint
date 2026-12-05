//! Per-harness permission modes: the *verified* CLI flags that mean
//! "auto-approve edits" or "skip everything", plus the guard that strips
//! smuggled bypass flags out of user-supplied args.
//!
//! Every value below was read out of the shipped binaries (Dec 2026):
//! - claude: `--permission-mode acceptEdits|bypassPermissions|plan|default`
//! - codex:  `--sandbox workspace-write --ask-for-approval on-request` or `--dangerously-bypass-approvals-and-sandbox`
//! - amp:    `--dangerously-allow-all`
//!
//! Harnesses whose values could not be verified report `supported: false` —
//! we never invent a flag.

/// How much autonomy to give the harness at launch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermissionMode {
    /// Ask me every time (the CLI default).
    Ask,
    /// Auto-approve edits, still ask for the dangerous stuff.
    Auto,
    /// Skip permission checks entirely.
    Yolo,
}

/// The flag table for one harness.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HarnessPermissions {
    pub harness_id: String,
    pub supported: bool,
    pub auto_flags: &'static [&'static str],
    pub yolo_flags: &'static [&'static str],
}

pub fn permissions_for(harness_id: &str) -> HarnessPermissions {
    match harness_id {
        "claude" => HarnessPermissions {
            harness_id: "claude".into(),
            supported: true,
            auto_flags: &["--permission-mode", "acceptEdits"],
            yolo_flags: &["--dangerously-skip-permissions"],
        },
        "codex" => HarnessPermissions {
            harness_id: "codex".into(),
            supported: true,
            auto_flags: &["--sandbox", "workspace-write", "--ask-for-approval", "on-request"],
            yolo_flags: &["--dangerously-bypass-approvals-and-sandbox"],
        },
        "amp" => HarnessPermissions {
            harness_id: "amp".into(),
            supported: true,
            auto_flags: &[],
            yolo_flags: &["--dangerously-allow-all"],
        },
        // Values verified only as flag names; injecting them would be a guess.
        _ => HarnessPermissions {
            harness_id: harness_id.to_string(),
            supported: false,
            auto_flags: &[],
            yolo_flags: &[],
        },
    }
}

/// Args to append for a chosen mode (empty when the harness has no
/// verified flags, or the mode is `Ask`).
pub fn mode_args(harness_id: &str, mode: PermissionMode) -> Vec<String> {
    let perms = permissions_for(harness_id);
    if !perms.supported {
        return Vec::new();
    }
    let flags = match mode {
        PermissionMode::Ask => return Vec::new(),
        PermissionMode::Auto => perms.auto_flags,
        PermissionMode::Yolo => perms.yolo_flags,
    };
    flags.iter().map(|s| s.to_string()).collect()
}

/// Removes bypass flags the human did not opt into from user-supplied args.
/// Returns the cleaned args plus what was removed, so the caller can warn.
pub fn strip_yolo_args(
    harness_id: &str,
    args: &[String],
    allowed: bool,
) -> (Vec<String>, Vec<String>) {
    strip_permission_args(harness_id, args, if allowed { PermissionMode::Yolo } else { PermissionMode::Ask }, false)
}

pub(crate) fn apply_mode_args(
    harness_id: &str,
    args: &[String],
    mode: PermissionMode,
) -> (Vec<String>, Vec<String>) {
    let (mut args, removed) = strip_permission_args(harness_id, args, mode, true);
    let index = if harness_id == "codex" { 0 } else {
        args.iter().position(|arg| arg == "--").unwrap_or(args.len())
    };
    args.splice(index..index, mode_args(harness_id, mode));
    (args, removed)
}

fn strip_permission_args(
    harness_id: &str,
    args: &[String],
    mode: PermissionMode,
    normalize_mode: bool,
) -> (Vec<String>, Vec<String>) {
    let replace_codex_flags = normalize_mode && harness_id == "codex" && mode != PermissionMode::Ask;
    if (mode == PermissionMode::Yolo && !replace_codex_flags) || !permissions_for(harness_id).supported {
        return (args.to_vec(), Vec::new());
    }
    let mut kept = Vec::new();
    let mut removed = Vec::new();
    let mut args = args.iter().peekable();
    while let Some(arg) = args.next() {
        if arg == "--" {
            kept.push(arg.clone());
            kept.extend(args.cloned());
            break;
        }
        let (name, inline) = arg.split_once('=').map_or((arg.as_str(), None), |(name, value)| (name, Some(value)));
        let (name, inline) = if harness_id == "codex" {
            match arg.get(..2) {
                Some(short @ ("-s" | "-a")) if name != short => (short, arg.get(2..)),
                _ => (name, inline),
            }
        } else {
            (name, inline)
        };
        let value = inline.or_else(|| args.peek().map(|next| next.as_str()));
        let bypass = match (harness_id, name) {
            ("claude", "--dangerously-skip-permissions") | ("amp", "--dangerously-allow-all")
            | ("codex", "--dangerously-bypass-approvals-and-sandbox" | "--yolo") => Some(false),
            ("codex", "--full-auto") if replace_codex_flags => Some(false),
            ("codex", "--sandbox" | "-s" | "--ask-for-approval" | "-a") if replace_codex_flags => Some(true),
            ("claude", "--permission-mode") if value == Some("bypassPermissions") => Some(true),
            ("codex", "--ask-for-approval" | "-a") if value == Some("never") => Some(true),
            _ => None,
        };
        if let Some(takes_value) = bypass {
            removed.push(name.to_owned());
            if takes_value && inline.is_none() && args.peek().is_some_and(|next| !next.starts_with('-')) {
                removed.extend(args.next().cloned());
            }
        } else {
            kept.push(arg.clone());
        }
    }
    (kept, removed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_claude_modes_map_to_verified_flags() {
        assert!(mode_args("claude", PermissionMode::Ask).is_empty());
        assert_eq!(
            mode_args("claude", PermissionMode::Auto),
            vec!["--permission-mode".to_string(), "acceptEdits".to_string()]
        );
        assert_eq!(
            mode_args("claude", PermissionMode::Yolo),
            vec!["--dangerously-skip-permissions".to_string()]
        );
    }

    #[test]
    fn test_codex_auto_allows_workspace_edits_and_yolo_bypasses_checks() {
        assert_eq!(
            mode_args("codex", PermissionMode::Auto),
            ["--sandbox", "workspace-write", "--ask-for-approval", "on-request"]
        );
        assert_eq!(
            mode_args("codex", PermissionMode::Yolo),
            ["--dangerously-bypass-approvals-and-sandbox"]
        );
    }

    #[test]
    fn test_unknown_harness_is_not_supported() {
        let p = permissions_for("some-custom-cli");
        assert!(!p.supported);
        assert!(mode_args("some-custom-cli", PermissionMode::Yolo).is_empty());
    }

    #[test]
    fn test_strip_removes_smuggled_yolo_but_keeps_it_when_allowed() {
        let args = vec![
            "--model".to_string(),
            "opus".to_string(),
            "--dangerously-skip-permissions".to_string(),
        ];
        let (kept, removed) = strip_yolo_args("claude", &args, false);
        assert_eq!(removed, vec!["--dangerously-skip-permissions".to_string()]);
        assert_eq!(kept, vec!["--model".to_string(), "opus".to_string()]);

        let (kept2, removed2) = strip_yolo_args("claude", &args, true);
        assert!(removed2.is_empty());
        assert_eq!(kept2.len(), 3);
    }

    #[test]
    fn codex_strips_only_bypass_options_before_the_delimiter() {
        let args = ["--model", "never", "-a", "on-request", "--ask-for-approval", "never",
            "--ask-for-approval=never", "-anever", "--", "--ask-for-approval=never"].map(String::from);
        let (kept, removed) = strip_yolo_args("codex", &args, false);
        assert_eq!(kept, ["--model", "never", "-a", "on-request", "--", "--ask-for-approval=never"]);
        assert_eq!(removed, ["--ask-for-approval", "never", "--ask-for-approval", "-a"]);
    }
}
#[cfg(test)]
mod integration_tests {
    use crate::harness::{builtin_harnesses, build_launch_argv_with_mode, LaunchPermissionMode};

    fn claude() -> crate::harness::HarnessSpec {
        builtin_harnesses()
            .into_iter()
            .find(|h| h.id == "claude")
            .expect("claude builtin")
    }

    #[test]
    fn test_launch_argv_appends_mode_flags_and_strips_smuggled_yolo() {
        let s = claude();
        // Ask: nothing appended
        let (_, args) = build_launch_argv_with_mode(&s, None, None, &[], LaunchPermissionMode::Ask);
        assert_eq!(args, Vec::<String>::new());

        // Auto: verified flags appended
        let (_, args) = build_launch_argv_with_mode(&s, None, None, &[], LaunchPermissionMode::Auto);
        assert_eq!(
            args,
            vec!["--permission-mode".to_string(), "acceptEdits".to_string()]
        );

        // User typed a yolo flag while launching in Ask: stripped
        let user = vec![
            "--dangerously-skip-permissions".to_string(),
            "--model".to_string(),
            "opus".to_string(),
        ];
        let (_, args) = build_launch_argv_with_mode(&s, None, None, &user, LaunchPermissionMode::Ask);
        assert!(!args.contains(&"--dangerously-skip-permissions".to_string()));

        // User typed a yolo flag while launching in Yolo: kept
        let (_, args) = build_launch_argv_with_mode(&s, None, None, &user, LaunchPermissionMode::Yolo);
        assert!(args.contains(&"--dangerously-skip-permissions".to_string()));
    }
}
