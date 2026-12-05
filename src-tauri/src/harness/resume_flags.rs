//! Verified per-harness resume flags, read from the shipped binaries (Dec 2026):
//! - claude:   `--resume <id>`      (also --continue, --fork-session)
//! - codex:    `resume <id>`        (subcommand)
//! - opencode: `--session <id>`     (the UI previously used an unverified `-s`)
//! - cline:    `--session-id <id>`  (also --resume)
//! - amp:      `--session <id>`     (also --last)
//! - gemini:   `--resume latest`    (no id — resumes the newest)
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
    const COMPETING: &[&str] = &[
        "--continue",
        "-c",
        "--last",
        "--resume",
        "--session",
        "--session-id",
        "resume",
        "--resume-session-at",
    ];
    let own = resume_flag(harness_id).unwrap_or("");
    let mut out: Vec<String> = Vec::new();
    let mut skip_next = false;
    for (i, arg) in args.iter().enumerate() {
        if skip_next {
            skip_next = false;
            continue;
        }
        let is_competing = COMPETING.contains(&arg.as_str()) && arg.as_str() != own;
        if is_competing {
            // Drop the flag and its value (a value never starts with '-').
            if let Some(next) = args.get(i + 1) {
                if !next.starts_with('-') {
                    skip_next = true;
                }
            }
            continue;
        }
        out.push(arg.clone());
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
    fn test_strip_removes_competing_but_keeps_own() {
        let args = vec![
            "--continue".to_string(),
            "--model".to_string(),
            "opus".to_string(),
            "--session".to_string(),
            "other".to_string(),
        ];
        // amp's own flag is --session -> keep it and its value
        let kept = strip_competing_resume_flags("amp", &args);
        assert_eq!(
            kept,
            vec!["--model".to_string(), "opus".to_string(), "--session".to_string(), "other".to_string()]
        );
        // claude's own flag is --resume -> the --session pair must go
        let kept = strip_competing_resume_flags("claude", &args);
        assert_eq!(kept, vec!["--model".to_string(), "opus".to_string()]);
    }
}