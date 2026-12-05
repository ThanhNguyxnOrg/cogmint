use crate::adapters::github_store::GitHubSettings;
use crate::db::Database;
use crate::error::{AppError, AppResult};
use serde::Serialize;
use tauri::State;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitHubSettingsView {
    #[serde(flatten)]
    settings: GitHubSettings,
    app_private_key_configured: bool,
}

impl From<GitHubSettings> for GitHubSettingsView {
    fn from(settings: GitHubSettings) -> Self {
        Self {
            app_private_key_configured: !settings.app_private_key.is_empty(),
            settings,
        }
    }
}

#[tauri::command]
pub fn get_github_settings(db: State<'_, Database>) -> AppResult<GitHubSettingsView> {
    db.get_github_settings().map(Into::into)
}

/// Save the GitHub channel configuration. Enabling requires a secret, the bot
/// login and at least one repo — an incomplete allowlist means nothing may act.
#[tauri::command]
pub fn save_github_settings(
    db: State<'_, Database>,
    settings: GitHubSettings,
) -> AppResult<GitHubSettingsView> {
    let mut settings = settings;
    settings.webhook_secret = settings.webhook_secret.trim().to_string();
    settings.token = settings.token.trim().to_string();
    let previous = db.get_github_settings()?;
    prepare_app_credentials(&mut settings, previous)?;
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
    Ok(settings.into())
}

fn prepare_app_credentials(
    settings: &mut GitHubSettings,
    previous: GitHubSettings,
) -> AppResult<()> {
    settings.app_id = settings.app_id.trim().to_string();
    settings.app_private_key = settings.app_private_key.trim().to_string();
    if settings.app_id.is_empty() {
        return if settings.app_private_key.is_empty() {
            Ok(())
        } else {
            Err(AppError::InvalidInput(
                "Enter the GitHub App ID for this key".into(),
            ))
        };
    }
    if !settings.app_id.bytes().all(|byte| byte.is_ascii_digit())
        || !matches!(settings.app_id.parse::<u64>(), Ok(id) if id > 0)
    {
        return Err(AppError::InvalidInput(
            "Enter a numeric GitHub App ID".into(),
        ));
    }
    if settings.app_private_key.is_empty()
        && settings.app_id == previous.app_id
        && !previous.app_private_key.is_empty()
    {
        settings.app_private_key = previous.app_private_key;
    } else {
        crate::adapters::github_app::signing_key(&settings.app_private_key)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_expose_key_presence_and_keep_the_saved_key_on_a_blank_edit() {
        let previous = GitHubSettings {
            app_id: "42".into(),
            app_private_key: "test key placeholder".into(),
            ..Default::default()
        };
        let fresh =
            serde_json::to_value(GitHubSettingsView::from(GitHubSettings::default())).unwrap();
        assert_eq!(fresh["appPrivateKeyConfigured"], false);
        let mut edit = GitHubSettings {
            app_id: "42".into(),
            ..Default::default()
        };
        prepare_app_credentials(&mut edit, previous.clone()).unwrap();
        assert_eq!(edit.app_private_key, previous.app_private_key);
        let view = serde_json::to_value(GitHubSettingsView::from(edit)).unwrap();
        assert_eq!(view["appPrivateKeyConfigured"], true);
        assert!(view.get("appPrivateKey").is_none());
    }
}
