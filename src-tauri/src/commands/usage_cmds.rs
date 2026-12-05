use crate::db::{Database, PricingOverrideRecord, SessionEventRecord};
use crate::error::AppResult;
use crate::usage::pricing::{refresh_pricing_file, ModelPrice, PricingCatalog};
use crate::usage::{
    aggregate_usage, attribute_usage_by_session, scan_local_logs_into_db, SessionAttribution,
    UsageSummary,
};
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Manager, State};

pub(super) fn pricing_cache_path(app: &AppHandle) -> PathBuf {
    app.path()
        .app_data_dir()
        .unwrap_or_else(|_| std::env::temp_dir())
        .join("pricing-cache.json")
}

#[tauri::command]
pub fn get_usage_summary(
    app: AppHandle,
    db: State<'_, Database>,
    days: Option<u32>,
) -> AppResult<UsageSummary> {
    if let Some(home) = dirs::home_dir() {
        let _ = scan_local_logs_into_db(&db, &home);
    }
    let overrides = db.list_pricing_overrides()?;
    let catalog = PricingCatalog::load_with_cache(&pricing_cache_path(&app), overrides);
    aggregate_usage(&db, &catalog, days.unwrap_or(30))
}

#[tauri::command]
pub fn list_pricing(app: AppHandle, db: State<'_, Database>) -> AppResult<Vec<ModelPrice>> {
    let overrides = db.list_pricing_overrides()?;
    let catalog = PricingCatalog::load_with_cache(&pricing_cache_path(&app), overrides);
    Ok(catalog.all_prices())
}

#[tauri::command]
pub async fn refresh_pricing(app: AppHandle, url: String) -> AppResult<String> {
    let parsed = refresh_pricing_file(&url, &pricing_cache_path(&app)).await?;
    Ok(parsed.updated_at)
}

#[tauri::command]
pub fn set_pricing_override(
    db: State<'_, Database>,
    record: PricingOverrideRecord,
) -> AppResult<()> {
    db.upsert_pricing_override(&record)
}

#[tauri::command]
pub fn list_session_events(
    db: State<'_, Database>,
    session_id: Option<String>,
    limit: Option<i64>,
    rescan: Option<bool>,
) -> AppResult<Vec<SessionEventRecord>> {
    let home = rescan.unwrap_or(false).then(dirs::home_dir).flatten();
    load_session_events(
        &db,
        home.as_deref(),
        session_id.as_deref(),
        limit.unwrap_or(100),
    )
}

fn load_session_events(
    db: &Database,
    scan_home: Option<&Path>,
    session_id: Option<&str>,
    limit: i64,
) -> AppResult<Vec<SessionEventRecord>> {
    if let Some(home) = scan_home {
        scan_local_logs_into_db(db, home)?;
    }
    db.query_session_events(session_id, None, limit)
}

/// Cost + tools per session (derived from usage records + the evidence ledger).
#[tauri::command]
pub fn list_session_attribution(
    app: AppHandle,
    db: State<'_, Database>,
    days: Option<u32>,
) -> AppResult<Vec<SessionAttribution>> {
    if let Some(home) = dirs::home_dir() {
        let _ = scan_local_logs_into_db(&db, &home);
    }
    let overrides = db.list_pricing_overrides()?;
    let catalog = PricingCatalog::load_with_cache(&pricing_cache_path(&app), overrides);
    attribute_usage_by_session(&db, &catalog, days.unwrap_or(30))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_refresh_rescans_before_returning_session_events() {
        let home = tempfile::tempdir().unwrap();
        let project = home.path().join(".claude/projects/repo");
        std::fs::create_dir_all(&project).unwrap();
        let db = Database::open_in_memory().unwrap();
        scan_local_logs_into_db(&db, home.path()).unwrap();
        std::fs::write(
            project.join("session.jsonl"),
            concat!(
                r#"{"message":{"content":[{"type":"tool_use","name":"Read","id":"call"}]}}"#,
                "\n"
            ),
        )
        .unwrap();

        assert!(load_session_events(&db, None, Some("session"), 10)
            .unwrap()
            .is_empty());
        let rows = load_session_events(&db, Some(home.path()), Some("session"), 10).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name, "Read");
    }
}
