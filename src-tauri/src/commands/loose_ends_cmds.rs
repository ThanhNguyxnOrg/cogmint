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

    // Locate the session file in the harness' own layout.
    let session_file = match harness_id.as_str() {
        "codex" => crate::harness::session_text::find_codex_rollout(
            &home, &session_id, &cwd_path, 4,
        ),
        _ => {
            let p = home
                .join(".claude")
                .join("projects")
                .join(encode_claude_project_dir(&cwd_path))
                .join(format!("{session_id}.jsonl"));
            p.is_file().then_some(p)
        }
    };
    let Some(session_file) = session_file else {
        return Ok(LooseEndScanResult { session_id: Some(session_id), added: 0, loose_ends: Vec::new() });
    };
    let Some(final_text) =
        crate::harness::session_text::read_final_assistant_text(&harness_id, &session_file)
    else {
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


#[tauri::command]
pub fn list_loose_ends(db: State<'_, Database>) -> AppResult<Vec<LooseEndRecord>> {
    db.list_loose_ends(None)
}

#[tauri::command]
pub fn resolve_loose_end(db: State<'_, Database>, id: i64, status: String) -> AppResult<()> {
    db.resolve_loose_end(id, &status)
}
