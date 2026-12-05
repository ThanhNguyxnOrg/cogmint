use crate::adapters::github_store::GitHubSettings;
use crate::db::Database;
use crate::error::AppResult;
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
