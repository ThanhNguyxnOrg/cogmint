use crate::db::{Database, LooseEndRecord};
use crate::error::AppResult;
use crate::harness::loose_ends::extract_loose_ends;
use crate::harness::resume::{encode_claude_project_dir, resolve_latest_session_id};
use serde::{Deserialize, Serialize};
use tauri::State;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LooseEndScanResult {
    pub session_id: Option<String>,
    pub added: usize,
    pub loose_ends: Vec<LooseEndRecord>,
}

/// Reads the harness' latest session for this worktree, extracts the final
/// assistant message, and records any "remaining work" it declared.
/// Works for every PTY harness (no MCP needed) — claude/codex/opencode first.
#[tauri::command]
pub fn scan_loose_ends(
    db: State<'_, Database>,
    harness_id: String,
    cwd: String,
) -> AppResult<LooseEndScanResult> {
    let home = dirs::home_dir().unwrap_or_default();
    let cwd_path = std::path::PathBuf::from(&cwd);
    let Some(session_id) = resolve_latest_session_id(&harness_id, &cwd_path, &home) else {
        return Ok(LooseEndScanResult { session_id: None, added: 0, loose_ends: Vec::new() });
    };

    // Locate the session file (claude layout; other harnesses only contribute
    // the session id for now and return no parseable final text).
    let session_file = home
        .join(".claude")
        .join("projects")
        .join(encode_claude_project_dir(&cwd_path))
        .join(format!("{session_id}.jsonl"));
    let Some(final_text) = read_final_assistant_text(&session_file) else {
        return Ok(LooseEndScanResult { session_id: Some(session_id), added: 0, loose_ends: Vec::new() });
    };

    let texts = extract_loose_ends(&final_text);
    if texts.is_empty() {
        return Ok(LooseEndScanResult { session_id: Some(session_id), added: 0, loose_ends: Vec::new() });
    }
    let now = chrono::Utc::now().timestamp_millis();
    let items: Vec<LooseEndRecord> = texts
        .into_iter()
        .map(|t| LooseEndRecord {
            id: 0,
            harness_id: harness_id.clone(),
            session_id: session_id.clone(),
            worktree_path: cwd.clone(),
            text: t,
            status: "open".into(),
            created_at: now,
            resolved_at: None,
        })
        .collect();
    let added = db.insert_loose_ends(&items)?;
    let loose_ends = db.list_loose_ends(Some("open"))?;
    Ok(LooseEndScanResult { session_id: Some(session_id), added, loose_ends })
}

fn read_final_assistant_text(path: &std::path::Path) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(len.saturating_sub(64 * 1024))).ok()?;
    let mut buf = String::new();
    file.read_to_string(&mut buf).ok()?;
    for line in buf.lines().rev() {
        let Ok(val) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        let role = val.get("role").or_else(|| val.pointer("/message/role")).and_then(|v| v.as_str());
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
                } else { None }
            })?
        } else { continue };
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    None
}

#[tauri::command]
pub fn list_loose_ends(db: State<'_, Database>) -> AppResult<Vec<LooseEndRecord>> {
    db.list_loose_ends(None)
}

#[tauri::command]
pub fn resolve_loose_end(db: State<'_, Database>, id: i64, status: String) -> AppResult<()> {
    db.resolve_loose_end(id, &status)
}
