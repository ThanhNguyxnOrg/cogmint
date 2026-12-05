use crate::adapters::github_app::{installation_id, GitHubApp};
use crate::adapters::reply::{
    load_connector_tokens, reply_client, send_reply, target_from_delivery, ReplyTarget,
};
use crate::db::Database;
use crate::error::{AppError, AppResult};
use tauri::State;

/// The summary a test reply sends when the panel does not supply one.
pub const TEST_SUMMARY: &str = "cogmint reply check: if you can read this in the thread the request came from, replies work.";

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
    let delivery = db
        .list_webhook_deliveries(50)?
        .into_iter()
        .find(|d| d.source == source)
        .ok_or_else(|| {
            AppError::InvalidInput(format!(
                "no stored {source} delivery to reply to — send one to the endpoint first"
            ))
        })?;
    let target = target_from_delivery(&db, &delivery.source, &delivery.body)
        .map_err(|err| AppError::External(err.to_string()))?;
    let summary = summary
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(TEST_SUMMARY);
    if matches!(target, ReplyTarget::GitHub { .. }) {
        let settings = db.get_github_settings()?;
        let token = if settings.app_id.is_empty() {
            settings.token
        } else {
            let id = db.verified_github_body(&delivery.id)?
                .as_deref()
                .and_then(installation_id)
                .ok_or_else(|| {
                    AppError::InvalidInput("Send a verified GitHub App delivery before replying".into())
                })?;
            app.installation_token(&settings, id).await?
        };
        let client = reply_client().map_err(|err| AppError::External(err.to_string()))?;
        return send_reply(&client, &target, summary, &token)
            .await
            .map_err(|err| AppError::External(err.to_string()));
    }
    let settings = load_connector_tokens(&db)?;
    crate::adapters::reply::post_result(&settings, &target, summary)
        .await
        .map_err(|err| AppError::External(err.to_string()))?;
    Ok(())
}