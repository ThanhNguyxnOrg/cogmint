use crate::db::Database;
use crate::error::AppResult;
use crate::ingest::store::WebhookSource;
use tauri::State;

#[tauri::command]
pub fn list_webhook_sources(db: State<'_, Database>) -> AppResult<Vec<WebhookSource>> {
    db.list_webhook_sources()
}

/// Configure (or rotate the secret of) one inbound source.
#[tauri::command]
pub fn save_webhook_source(db: State<'_, Database>, source: WebhookSource) -> AppResult<()> {
    if source.name.trim().is_empty() || source.name.contains('/') {
        return Err(crate::error::AppError::InvalidInput(
            "source name must be non-empty and contain no '/'".into(),
        ));
    }
    db.upsert_webhook_source(&source)
}

#[tauri::command]
pub fn delete_webhook_source(db: State<'_, Database>, name: String) -> AppResult<()> {
    db.delete_webhook_source(&name)
}

/// The verified, deduplicated intake log — what actually landed.
#[tauri::command]
pub fn list_webhook_deliveries(
    db: State<'_, Database>,
    limit: Option<i64>,
) -> AppResult<Vec<crate::ingest::store::WebhookDelivery>> {
    db.list_webhook_deliveries(limit.unwrap_or(50).clamp(1, 500))
}
