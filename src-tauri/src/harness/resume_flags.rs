//! Verified per-harness resume flags, read from the shipped binaries (Dec 2026):
//! - claude:   `--resume <id>`      (also --continue, --fork-session)
//! - codex:    `resume <id>`        (subcommand)
//! - opencode: `--session <id>`     (the UI previously used an unverified `-s`)
//! - cline:    `--session-id <id>`  (also --resume)
//! - amp:      `--session <id>`     (also --last)
//! - gemini:   `--resume latest`    (no id — resumes the newest)
//!
//! Everything else: unsupported (we never guess a flag).

/// The verified resume flag for a harness, or None when unknown.
pub fn resume_flag(harness_id: &str) -> Option<&'static str> {
    match harness_id {
        "claude" | "gemini" => Some("--resume"),
        "codex" => Some("resume"),
        "opencode" | "amp" => Some("--session"),
        "cline" => Some("--session-id"),
        _ => None,
    }
}

/// True when the harness resumes the newest session instead of taking an id.
pub fn resumes_latest_only(harness_id: &str) -> bool {
    harness_id == "gemini"
}

/// Build the resume args for a launch. `None` means the harness has no
/// verified resume flag, so the caller must not invent one.
pub fn resume_args(harness_id: &str, session_id: Option<&str>) -> Option<Vec<String>> {
    let flag = resume_flag(harness_id)?;
    if resumes_latest_only(harness_id) {
        return Some(vec![flag.to_string(), "latest".to_string()]);
    }
    let id = session_id.filter(|s| !s.trim().is_empty())?;
    Some(vec![flag.to_string(), id.to_string()])
}

/// Competing resume flags that must not ride along when we set our own:
/// a user's `--continue`/`--last`/second `--resume` would silently resume the
/// wrong session (parallel-code's `RESUME_FAILURE_PATTERNS` lesson).
pub fn strip_competing_resume_flags(harness_id: &str, args: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut args = args.iter().peekable();
    while let Some(arg) = args.next() {
        if arg == "--" {
            out.push(arg.clone());
            out.extend(args.cloned());
            break;
        }
        let (name, value) = arg.split_once('=').map_or((arg.as_str(), None), |(key, value)| (key, Some(value)));
        let takes_value = match (harness_id, name) {
            ("claude", "--continue" | "-c") | ("codex" | "amp", "--last") => Some(false),
            ("claude", "--resume" | "-r" | "--session-id")
            | ("codex", "resume")
            | ("gemini" | "cline", "--resume")
            | ("cline", "--session-id")
            | ("opencode" | "amp", "--session")
            | ("opencode", "-s") => Some(true),
            _ => None,
        };
        if let Some(takes_value) = takes_value {
            if takes_value && value.is_none() && args.peek().is_some_and(|next| !next.starts_with('-')) {
                args.next();
            }
        } else {
            out.push(arg.clone());
            if value.is_none() && matches!((harness_id, name),
                (_, "--model" | "-m" | "--config")
                | ("codex", "-c" | "--ask-for-approval" | "-a" | "--sandbox" | "-s")
                | ("claude", "--permission-mode" | "--append-system-prompt" | "--system-prompt"))
            {
                out.extend(args.next().cloned());
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_resume_args_per_verified_harness() {
        assert_eq!(
            resume_args("claude", Some("sess-1")),
            Some(vec!["--resume".to_string(), "sess-1".to_string()])
        );
        assert_eq!(
            resume_args("codex", Some("sess-2")),
            Some(vec!["resume".to_string(), "sess-2".to_string()])
        );
        // the corrected opencode flag (was the unverified "-s")
        assert_eq!(
            resume_args("opencode", Some("sess-3")),
            Some(vec!["--session".to_string(), "sess-3".to_string()])
        );
        assert_eq!(
            resume_args("cline", Some("sess-4")),
            Some(vec!["--session-id".to_string(), "sess-4".to_string()])
        );
        assert_eq!(
            resume_args("amp", Some("sess-5")),
            Some(vec!["--session".to_string(), "sess-5".to_string()])
        );
        // gemini: latest-only, ignores the id
        assert_eq!(
            resume_args("gemini", Some("ignored")),
            Some(vec!["--resume".to_string(), "latest".to_string()])
        );
        assert_eq!(resume_args("gemini", None), Some(vec!["--resume".to_string(), "latest".to_string()]));
    }

    #[test]
    fn test_unknown_harness_returns_none_no_invention() {
        assert_eq!(resume_args("custom-cli", Some("x")), None);
        assert_eq!(resume_flag("custom-cli"), None);
    }

    #[test]
    fn test_empty_id_returns_none_for_id_harnesses() {
        assert_eq!(resume_args("claude", Some("  ")), None);
        assert_eq!(resume_args("claude", None), None);
    }

    #[test]
    fn test_strip_removes_competing_options_only_for_the_harness() {
        let args = vec![
            "--continue".to_string(),
            "--model".to_string(),
            "opus".to_string(),
            "--session".to_string(),
            "other".to_string(),
        ];
        let kept = strip_competing_resume_flags("amp", &args);
        assert_eq!(
            kept,
            ["--continue", "--model", "opus"]
        );
        let kept = strip_competing_resume_flags("claude", &args);
        assert_eq!(kept, ["--model", "opus", "--session", "other"]);
    }
}