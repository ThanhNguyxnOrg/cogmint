use crate::adapters::telegram_store::TelegramSettings;
use crate::db::Database;
use crate::error::AppResult;
use tauri::State;

#[tauri::command]
pub fn get_telegram_settings(db: State<'_, Database>) -> AppResult<TelegramSettings> {
    db.get_telegram_settings()
}

#[tauri::command]
pub fn save_telegram_settings(db: State<'_, Database>, settings: TelegramSettings) -> AppResult<TelegramSettings> {
    let mut settings = settings;
    settings.bot_token = settings.bot_token.trim().to_string();
    settings.secret_token = settings.secret_token.trim().to_string();
    if (settings.enabled || !settings.secret_token.is_empty()) && !settings.has_valid_secret_token() {
        return Err(crate::error::AppError::InvalidInput(
            "Telegram's secret token must be 32–256 characters using A–Z, a–z, 0–9, _ or -".into(),
        ));
    }
    if settings.enabled && !settings.is_complete() {
        return Err(crate::error::AppError::InvalidInput(
            "Telegram needs a bot token and at least one allowed chat before it can be enabled".into(),
        ));
    }
    db.save_telegram_settings(&settings)?;
    Ok(settings)
}
