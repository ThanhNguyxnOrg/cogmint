use crate::adapters::slack_store::SlackSettings;
use crate::db::Database;
use crate::error::AppResult;
use tauri::State;

#[tauri::command]
pub fn get_slack_settings(db: State<'_, Database>) -> AppResult<SlackSettings> {
    db.get_slack_settings()
}

/// Save the Slack channel configuration. The endpoint stays off until the
/// settings are complete — a secret, the bot's user id, and at least one
/// channel — because an incomplete allowlist means nothing may act.
#[tauri::command]
pub fn save_slack_settings(db: State<'_, Database>, settings: SlackSettings) -> AppResult<SlackSettings> {
    let mut settings = settings;
    settings.signing_secret = settings.signing_secret.trim().to_string();
    settings.bot_token = settings.bot_token.trim().to_string();
    settings.bot_user_id = settings.bot_user_id.trim().to_string();
    settings.command = settings.command.trim().trim_start_matches('/').to_string();
    settings.allowed_channels = settings
        .allowed_channels
        .iter()
        .map(|c| c.trim().to_string())
        .filter(|c| !c.is_empty())
        .collect();
    if settings.command.is_empty() {
        settings.command = "cogmint".into();
    }
    if settings.enabled && !settings.is_complete() {
        return Err(crate::error::AppError::InvalidInput(
            "Slack needs a signing secret, the bot's user id and at least one allowed channel before it can be enabled".into(),
        ));
    }
    db.save_slack_settings(&settings)?;
    Ok(settings)
}
