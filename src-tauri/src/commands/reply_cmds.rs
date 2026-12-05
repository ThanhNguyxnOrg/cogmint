use crate::adapters::github_app::GitHubApp;
use crate::adapters::reply::{credentials_for_reply, post_result, target_for_verified_delivery};
use crate::db::Database;
use crate::error::{AppError, AppResult};
use tauri::State;

/// The summary a test reply sends when the panel does not supply one.
pub const TEST_SUMMARY: &str =
    "cogmint reply check: if you can read this in the thread the request came from, replies work.";

/// Post `summary` back into the thread the most recent stored delivery for
/// `source` came from — the round trip, on demand, before real work arrives.
///
/// The button in each connector's panel calls this: it posts using the same
/// target mapping the real reply path uses, against a delivery the user can see
/// in Settings → Webhooks.
#[tauri::command]
pub async fn send_test_reply(
    db: State<'_, Database>,
    app: State<'_, GitHubApp>,
    source: String,
    summary: Option<String>,
) -> AppResult<()> {
    let source = source.trim().to_ascii_lowercase();
    let delivery = db.latest_connector_delivery(&source)?.ok_or_else(|| {
        AppError::InvalidInput(format!(
            "no stored {source} delivery to reply to — send one to the endpoint first"
        ))
    })?;
    let now = chrono::Utc::now().timestamp().max(0) as u64;
    let target = target_for_verified_delivery(&db, &delivery, now)
        .map_err(|err| AppError::External(err.to_string()))?;
    let summary = summary
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(TEST_SUMMARY);
    let settings = credentials_for_reply(&db, &app, &delivery, &target).await?;
    post_result(&settings, &target, summary)
        .await
        .map_err(|err| AppError::External(err.to_string()))?;
    Ok(())
}
