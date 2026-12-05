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
    sessions: &Path,
    session_id: &str,
    cwd: &Path,
    max_depth: usize,
) -> Option<PathBuf> {
    let cwd = cwd.canonicalize().unwrap_or_else(|_| cwd.to_owned());
    find_rollout(sessions, session_id, &cwd, max_depth)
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
        } else if path.extension().and_then(|e| e.to_str()) == Some("jsonl")
            && crate::harness::resume::read_codex_session_id(&path, cwd)
                .ok().flatten().as_deref() == Some(session_id)
        {
            return Some(path);
        }
    }
    None
}

fn read_tail(path: &Path, max_bytes: u64) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(len.saturating_sub(max_bytes))).ok()?;
    let mut buf = Vec::new();
    file.read_to_end(&mut buf).ok()?;
    Some(String::from_utf8_lossy(&buf).into_owned())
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
        let sessions = tmp.path().join("sessions");
        let cwd = tmp.path().join("repo-a");
        let other_cwd = tmp.path().join("repo-b");
        let wanted = uuid::Uuid::new_v4().to_string();
        let other = uuid::Uuid::new_v4().to_string();
        let header = |id: &str, cwd: &Path| serde_json::json!({
            "type": "session_meta", "payload": { "id": id, "cwd": cwd },
        });
        write(
            &sessions.join("rollout-a.jsonl"),
            &format!("{}\n{}", header(&wanted, &cwd), "{}\n".repeat(5000)),
        );
        write(
            &sessions.join("rollout-b.jsonl"),
            &format!("{}\n", header(&other, &cwd)),
        );
        let found = find_codex_rollout(&sessions, &wanted, &cwd, 4).unwrap();
        assert!(found.ends_with("rollout-a.jsonl"));
        assert!(find_codex_rollout(&sessions, &wanted, &other_cwd, 4).is_none());
    }
}