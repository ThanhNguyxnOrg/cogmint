use crate::db::{Database, SessionPresetRecord};
use crate::error::AppResult;
use tauri::State;
use uuid::Uuid;

#[tauri::command]
pub fn list_session_presets(db: State<'_, Database>) -> AppResult<Vec<SessionPresetRecord>> {
    db.list_session_presets()
}

/// Create or update a preset. `id` empty means "create new".
#[tauri::command]
pub fn upsert_session_preset(
    db: State<'_, Database>,
    mut preset: SessionPresetRecord,
) -> AppResult<SessionPresetRecord> {
    let now_ms = chrono::Utc::now().timestamp_millis();
    if preset.id.is_empty() {
        preset.id = Uuid::new_v4().to_string();
        preset.created_at = now_ms;
    }
    preset.updated_at = now_ms;
    db.upsert_session_preset(&preset)?;
    Ok(preset)
}

#[tauri::command]
pub fn delete_session_preset(db: State<'_, Database>, id: String) -> AppResult<()> {
    db.delete_session_preset(&id)
}