use crate::adapters::discord_store::DiscordSettings;
use crate::db::Database;
use crate::error::AppResult;
use tauri::State;

#[tauri::command]
pub fn get_discord_settings(db: State<'_, Database>) -> AppResult<DiscordSettings> {
    db.get_discord_settings()
}

/// Save the Discord channel configuration. The endpoint stays off until the
/// settings are complete — the app's public key and at least one channel —
/// because without the key nothing can be verified and an empty allowlist
/// means nothing may act.
#[tauri::command]
pub fn save_discord_settings(db: State<'_, Database>, settings: DiscordSettings) -> AppResult<DiscordSettings> {
    let mut settings = settings;
    settings.public_key = settings.public_key.trim().to_string();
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
            "Discord needs the app's public key and at least one allowed channel before it can be enabled".into(),
        ));
    }
    db.save_discord_settings(&settings)?;
    Ok(settings)
}