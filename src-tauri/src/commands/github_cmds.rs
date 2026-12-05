use crate::adapters::github_store::GitHubSettings;
use crate::db::Database;
use crate::error::{AppError, AppResult};
use tauri::State;

#[tauri::command]
pub fn get_github_settings(db: State<'_, Database>) -> AppResult<GitHubSettings> {
    db.get_github_settings()
}

/// Save the GitHub channel configuration. Enabling requires a secret, the bot
/// login and at least one repo — an incomplete allowlist means nothing may act.
#[tauri::command]
pub fn save_github_settings(db: State<'_, Database>, settings: GitHubSettings) -> AppResult<GitHubSettings> {
    let mut settings = settings;
    settings.webhook_secret = settings.webhook_secret.trim().to_string();
    settings.token = settings.token.trim().to_string();
    let previous = db.get_github_settings()?;
    settings.app_id = settings.app_id.trim().to_string();
    settings.app_private_key = settings.app_private_key.trim().to_string();
    if settings.app_id.is_empty() {
        if !settings.app_private_key.is_empty() {
            return Err(AppError::InvalidInput("Enter the GitHub App ID for this key".into()));
        }
    } else {
        if !settings.app_id.bytes().all(|byte| byte.is_ascii_digit())
            || !matches!(settings.app_id.parse::<u64>(), Ok(id) if id > 0)
        {
            return Err(AppError::InvalidInput("Enter a numeric GitHub App ID".into()));
        }
        if settings.app_private_key.is_empty() && settings.app_id == previous.app_id {
            settings.app_private_key = previous.app_private_key;
        }
        crate::adapters::github_app::signing_key(&settings.app_private_key)?;
    }
    settings.bot_login = settings.bot_login.trim().to_string();
    settings.allowed_repos = settings
        .allowed_repos
        .iter()
        .map(|r| r.trim().to_string())
        .filter(|r| !r.is_empty())
        .collect();
    if settings.enabled && !settings.is_complete() {
        return Err(crate::error::AppError::InvalidInput(
            "GitHub needs a webhook secret, the bot login and at least one allowed repo before it can be enabled".into(),
        ));
    }
    db.save_github_settings(&settings)?;
    Ok(settings)
}
