//! Reading an agent's final assistant text from local session logs.
//!
//! Formats verified from the shipped CLIs (Dec 2026):
//! - Claude Code: `~/.claude/projects/<encoded>/<id>.jsonl` with
//!   `{"message":{"role":"assistant","content":[{"type":"text","text":…}]}}`
//! - Codex: `~/.codex/sessions/**/rollout-*.jsonl` whose first line is
//!   `session_meta` (payload.id + cwd) and later lines are
//!   `{"type":"response_item","payload":{"type":"message","role":"assistant",
//!    "content":[{"type":"output_text","text":…}]}}` — verified against
//!   codex-rs/rollout/src/compression_tests.rs in the openai/codex repo.

use std::path::{Path, PathBuf};

/// Last assistant text in a Claude Code JSONL session file.
pub fn read_final_assistant_text_claude(path: &Path) -> Option<String> {
    let raw = read_tail(path, 64 * 1024)?;
    for line in raw.lines().rev() {
        let Ok(val) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let role = val
            .get("role")
            .or_else(|| val.pointer("/message/role"))
            .and_then(|v| v.as_str());
        if role != Some("assistant") {
            continue;
        }
        let content = val.get("content").or_else(|| val.pointer("/message/content"))?;
        let text = if let Some(s) = content.as_str() {
            s.to_string()
        } else if let Some(arr) = content.as_array() {
            arr.iter().rev().find_map(|b| {
                if b.get("type").and_then(|t| t.as_str()) == Some("text") {
                    b.get("text").and_then(|t| t.as_str()).map(String::from)
                } else {
                    None
                }
            })?
        } else {
            continue;
        };
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    None
}

/// Last assistant text in a Codex rollout file (session_meta first line).
pub fn read_final_assistant_text_codex(path: &Path) -> Option<String> {
    let raw = read_tail(path, 256 * 1024)?;
    for line in raw.lines().rev() {
        let Ok(val) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        if val.get("type").and_then(|t| t.as_str()) != Some("response_item") {
            continue;
        }
        let payload = val.get("payload")?;
        if payload.get("type").and_then(|t| t.as_str()) != Some("message") {
            continue;
        }
        if payload.get("role").and_then(|r| r.as_str()) != Some("assistant") {
            continue;
        }
        let text = payload
            .get("content")?
            .as_array()?
            .iter()
            .rev()
            .find_map(|b| {
                if b.get("type").and_then(|t| t.as_str()) == Some("output_text") {
                    b.get("text").and_then(|t| t.as_str()).map(String::from)
                } else {
                    None
                }
            })?;
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    None
}

/// Dispatch on the harness; None when the harness has no readable format.
pub fn read_final_assistant_text(harness_id: &str, path: &Path) -> Option<String> {
    match harness_id {
        "claude" => read_final_assistant_text_claude(path),
        "codex" => read_final_assistant_text_codex(path),
        _ => None,
    }
}

/// Find a Codex rollout file by session id, scoped to one workspace cwd.
/// Mirrors the depth the existing scanner uses for `~/.codex/sessions`.
pub fn find_codex_rollout(
    home: &Path,
    session_id: &str,
    cwd: &Path,
    max_depth: usize,
) -> Option<PathBuf> {
    let root = home.join(".codex").join("sessions");
    let cwd = cwd.canonicalize().unwrap_or_else(|_| cwd.to_owned());
    find_rollout(&root, session_id, &cwd, max_depth)
}

fn find_rollout(dir: &Path, session_id: &str, cwd: &Path, depth: usize) -> Option<PathBuf> {
    if depth == 0 {
        return None;
    }
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(found) = find_rollout(&path, session_id, cwd, depth - 1) {
                return Some(found);
            }
        } else if path.extension().and_then(|e| e.to_str()) == Some("jsonl") {
            if rollout_matches(&path, session_id, cwd) {
                return Some(path);
            }
        }
    }
    None
}

fn rollout_matches(path: &Path, session_id: &str, cwd: &Path) -> bool {
    let Some(raw) = read_tail(path, 8 * 1024) else {
        return false;
    };
    let Some(first) = raw.lines().find(|l| !l.trim().is_empty()) else {
        return false;
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(first) else {
        return false;
    };
    if val.get("type").and_then(|t| t.as_str()) != Some("session_meta") {
        return false;
    }
    let payload = val.get("payload");
    let id_ok = payload
        .and_then(|p| p.get("id"))
        .and_then(|v| v.as_str())
        .map(|id| id == session_id)
        .unwrap_or(false);
    let cwd_ok = payload
        .and_then(|p| p.get("cwd"))
        .and_then(|v| v.as_str())
        .map(|c| {
            let recorded = Path::new(c);
            !recorded.is_absolute()
                || recorded == cwd
                || recorded.canonicalize().ok().as_deref() == Some(cwd)
        })
        .unwrap_or(false);
    id_ok && cwd_ok
}

fn read_tail(path: &Path, max_bytes: u64) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(len.saturating_sub(max_bytes))).ok()?;
    let mut buf = String::new();
    file.read_to_string(&mut buf).ok()?;
    Some(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, content: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    #[test]
    fn test_claude_final_text_prefers_latest_assistant() {
        let tmp = tempfile::tempdir().unwrap();
        let f = tmp.path().join("sess.jsonl");
        write(
            &f,
            "{\"role\":\"user\",\"content\":\"hi\"}\n{\"message\":{\"role\":\"assistant\",\"content\":[{\"type\":\"text\",\"text\":\"first\"}]}}\n{\"message\":{\"role\":\"assistant\",\"content\":[{\"type\":\"tool_use\",\"name\":\"Edit\"}]}}\n{\"message\":{\"role\":\"assistant\",\"content\":[{\"type\":\"text\",\"text\":\"final answer\"}]}}\n",
        );
        assert_eq!(
            read_final_assistant_text_claude(&f).as_deref(),
            Some("final answer")
        );
    }

    #[test]
    fn test_codex_final_text_reads_output_text() {
        let tmp = tempfile::tempdir().unwrap();
        let f = tmp.path().join("rollout.jsonl");
        write(
            &f,
            "{\"type\":\"session_meta\",\"payload\":{\"id\":\"sid\",\"cwd\":\"/repo\"}}\n{\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"earlier\"}]}}\n{\"type\":\"event_msg\",\"payload\":{\"type\":\"user_message\",\"message\":\"again\"}}\n{\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"done: - [ ] add tests\"}]}}\n",
        );
        assert_eq!(
            read_final_assistant_text_codex(&f).as_deref(),
            Some("done: - [ ] add tests")
        );
    }

    #[test]
    fn test_dispatch_unknown_harness_is_none() {
        let tmp = tempfile::tempdir().unwrap();
        let f = tmp.path().join("x.jsonl");
        write(&f, "{}\n");
        assert!(read_final_assistant_text("custom-cli", &f).is_none());
    }

    #[test]
    fn test_find_codex_rollout_matches_id_and_cwd() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let sessions = home.join(".codex").join("sessions").join("2026").join("12");
        write(
            &sessions.join("rollout-a.jsonl"),
            "{\"type\":\"session_meta\",\"payload\":{\"id\":\"sid-1\",\"cwd\":\"/repo/a\"}}\n",
        );
        write(
            &sessions.join("rollout-b.jsonl"),
            "{\"type\":\"session_meta\",\"payload\":{\"id\":\"sid-2\",\"cwd\":\"/repo/b\"}}\n",
        );
        let found = find_codex_rollout(&home, "sid-1", Path::new("/repo/a"), 4).unwrap();
        assert!(found.ends_with("rollout-a.jsonl"));
        assert!(find_codex_rollout(&home, "sid-1", Path::new("/repo/zzz"), 4).is_none());
    }
}