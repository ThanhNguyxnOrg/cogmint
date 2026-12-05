use crate::db::Database;
use crate::error::AppResult;
use crate::ingest::store::WebhookSource;
use tauri::{AppHandle, Manager, State};

#[tauri::command]
pub fn list_webhook_sources(db: State<'_, Database>) -> AppResult<Vec<WebhookSource>> {
    db.list_webhook_sources()
}

/// Configure (or rotate the secret of) one inbound source.
#[tauri::command]
pub fn save_webhook_source(
    db: State<'_, Database>,
    source: WebhookSource,
    rotate: bool,
) -> AppResult<()> {
    let valid_name = !source.name.is_empty()
        && source.name.len() <= 64
        && source
            .name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'));
    if !valid_name {
        return Err(crate::error::AppError::InvalidInput(
            "source name must be 1–64 letters, digits, hyphens or underscores".into(),
        ));
    }
    if source.secret.len() > 1024
        || !matches!(crate::ingest::decode_secret(&source.secret), Some(key) if key.len() >= 24)
    {
        return Err(crate::error::AppError::InvalidInput(
            "use a signing secret with at least 24 bytes of key material".into(),
        ));
    }
    if !(1..=crate::ingest::DEFAULT_TOLERANCE_SECS).contains(&source.tolerance_secs) {
        return Err(crate::error::AppError::InvalidInput(
            "tolerance must be 1–300 seconds".into(),
        ));
    }
    if rotate {
        db.rotate_webhook_source(&source)
    } else {
        db.create_webhook_source(&source)
    }
}

#[tauri::command]
pub fn set_webhook_source_enabled(
    db: State<'_, Database>,
    name: String,
    enabled: bool,
) -> AppResult<()> {
    db.set_webhook_source_enabled(&name, enabled)
}

#[tauri::command]
pub fn webhook_port(app: AppHandle) -> Option<u16> {
    app.try_state::<crate::ingest::server::WebhookServer>()
        .map(|server| server.port)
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
    let mut deliveries = db.list_webhook_deliveries(limit.unwrap_or(50).clamp(1, 500))?;
    for delivery in &mut deliveries {
        delivery.body = crate::adapters::reply::display_delivery_body(delivery);
    }
    Ok(deliveries)
}
