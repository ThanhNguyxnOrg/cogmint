use crate::db::{Database, LooseEndRecord};
use crate::error::AppResult;
use crate::harness::loose_ends::extract_loose_ends;
use crate::harness::auth::build_harness_env;
use crate::harness::resume::{resolve_latest_session_id, session_history_dir, session_home_env};
use serde::Serialize;
use std::ffi::OsStr;
use std::path::Path;
use tauri::State;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LooseEndScanResult {
    pub session_id: Option<String>,
    pub added: usize,
    pub loose_ends: Vec<LooseEndRecord>,
}

#[tauri::command]
pub fn scan_loose_ends(
    db: State<'_, Database>,
    harness_id: String,
    cwd: String,
) -> AppResult<LooseEndScanResult> {
    let empty = LooseEndScanResult { session_id: None, added: 0, loose_ends: Vec::new() };
    let Some(home) = dirs::home_dir() else { return Ok(empty) };
    let cwd = Path::new(&cwd);
    let profile_home = session_home_env(&harness_id).and_then(|key| {
        let profile = db.get_harness_auth_profile(&harness_id).ok().flatten()?;
        build_harness_env(&harness_id, &profile).remove(key)
    });
    let pane_home = profile_home.as_deref().map(OsStr::new);
    let Some(session_id) = resolve_latest_session_id(&harness_id, cwd, &home, pane_home) else {
        return Ok(empty);
    };
    let Some(history) = session_history_dir(&harness_id, cwd, &home, pane_home) else {
        return Ok(empty);
    };
    scan_exact_session(&db, &harness_id, cwd, &history, &session_id)
}

pub(super) fn scan_exact_session(
    db: &Database,
    harness_id: &str,
    cwd: &Path,
    history: &Path,
    session_id: &str,
) -> AppResult<LooseEndScanResult> {
    let empty = || LooseEndScanResult {
        session_id: Some(session_id.to_owned()), added: 0, loose_ends: Vec::new(),
    };
    let session_file = match harness_id {
        "codex" => crate::harness::session_text::find_codex_rollout(
            history, session_id, cwd, 4,
        ),
        "claude" if !session_id.is_empty()
            && session_id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') => {
            let p = history.join(format!("{session_id}.jsonl"));
            p.is_file().then_some(p)
        }
        _ => None,
    };
    let Some(session_file) = session_file else {
        return Ok(empty());
    };
    let Some(final_text) =
        crate::harness::session_text::read_final_assistant_text(harness_id, &session_file)
    else {
        return Ok(empty());
    };

    let texts = extract_loose_ends(&final_text);
    if texts.is_empty() {
        return Ok(empty());
    }
    let now = chrono::Utc::now().timestamp_millis();
    let items: Vec<LooseEndRecord> = texts
        .into_iter()
        .map(|t| LooseEndRecord {
            id: 0,
            harness_id: harness_id.to_owned(),
            session_id: session_id.to_owned(),
            worktree_path: cwd.to_string_lossy().into_owned(),
            text: t,
            status: "open".into(),
            created_at: now,
            resolved_at: None,
        })
        .collect();
    let added = db.insert_loose_ends(&items)?;
    let loose_ends = db.list_loose_ends(Some("open"))?;
    Ok(LooseEndScanResult { session_id: Some(session_id.to_owned()), added, loose_ends })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_uses_the_requested_session_even_with_another_in_the_same_workspace() {
        let db = Database::open_in_memory().unwrap();
        let history = tempfile::tempdir().unwrap();
        for (id, text) in [("wanted", "add tests"), ("other", "update docs")] {
            let line = serde_json::json!({ "role": "assistant", "content": format!("- [ ] {text}") });
            std::fs::write(history.path().join(format!("{id}.jsonl")), line.to_string()).unwrap();
        }
        let result = scan_exact_session(&db, "claude", Path::new("workspace"), history.path(), "wanted").unwrap();
        assert_eq!(result.added, 1);
        assert_eq!(result.loose_ends[0].session_id, "wanted");
        assert!(result.loose_ends[0].text.contains("add tests"));
        let missing = scan_exact_session(&db, "claude", Path::new("workspace"), history.path(), "missing").unwrap();
        assert_eq!(missing.added, 0);
    }
}

#[tauri::command]
pub fn list_loose_ends(db: State<'_, Database>) -> AppResult<Vec<LooseEndRecord>> {
    db.list_loose_ends(Some("open"))
}

#[tauri::command]
pub fn resolve_loose_end(db: State<'_, Database>, id: i64, status: String) -> AppResult<()> {
    db.resolve_loose_end(id, &status)
}
