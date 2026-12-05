use super::{oauth, store, AuthMode, Identity};
use crate::db::Database;
use crate::error::{AppError, AppResult};
use tauri::{AppHandle, State};

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LinearSettings {
    enabled: bool,
    workspace_id: String,
    has_webhook_secret: bool,
    auth_mode: Option<AuthMode>,
    user_id: Option<String>,
}

impl From<store::Settings> for LinearSettings {
    fn from(settings: store::Settings) -> Self {
        Self {
            enabled: settings.enabled,
            workspace_id: settings.workspace_id,
            has_webhook_secret: !settings.webhook_secret.is_empty(),
            auth_mode: settings.identity.as_ref().map(|identity| identity.mode),
            user_id: settings.identity.map(|identity| identity.user_id),
        }
    }
}

#[tauri::command]
pub fn get_linear_settings(db: State<'_, Database>) -> AppResult<LinearSettings> {
    store::load(&db).map(Into::into)
}

#[tauri::command]
pub fn save_linear_settings(
    db: State<'_, Database>,
    enabled: bool,
    workspace_id: String,
    webhook_secret: Option<String>,
) -> AppResult<LinearSettings> {
    store::update(&db, |conn, settings| {
        if let Some(secret) = webhook_secret {
            let secret = secret.trim();
            if !(24..=1024).contains(&secret.len()) {
                return Err(AppError::InvalidInput(
                    "Use a Linear signing secret with 24–1024 bytes".into(),
                ));
            }
            settings.webhook_secret = secret.into();
        }
        if enabled {
            if settings.identity.is_none() || settings.webhook_secret.is_empty() {
                return Err(AppError::InvalidInput(
                    "Connect Linear and enter its webhook signing secret before enabling".into(),
                ));
            }
            store::workspace_path(conn, &workspace_id)?;
        }
        settings.workspace_id = workspace_id;
        settings.enabled = enabled;
        Ok(())
    })
    .map(Into::into)
}

fn connect(db: &Database, identity: Identity) -> AppResult<LinearSettings> {
    store::update(db, |_, settings| {
        if settings.identity.as_ref() != Some(&identity) {
            settings.enabled = false;
        }
        settings.identity = Some(identity);
        Ok(())
    })
    .map(Into::into)
}

#[tauri::command]
pub async fn connect_linear_oauth(
    app: AppHandle,
    db: State<'_, Database>,
    client_id: String,
) -> AppResult<LinearSettings> {
    let id = client_id.trim();
    if id.is_empty() || id.len() > 512 {
        return Err(AppError::InvalidInput(
            "Enter a Linear OAuth client ID".into(),
        ));
    }
    let identity = oauth::authorize(&app, id).await?;
    connect(&db, identity)
}

#[tauri::command]
pub async fn connect_linear_api_key(
    db: State<'_, Database>,
    api_key: String,
) -> AppResult<LinearSettings> {
    let key = api_key.trim();
    if key.is_empty() || key.len() > 512 {
        return Err(AppError::InvalidInput(
            "Enter a Linear personal API key".into(),
        ));
    }
    let identity = oauth::verify_api_key(key).await?;
    connect(&db, identity)
}

#[tauri::command]
pub fn disconnect_linear(db: State<'_, Database>) -> AppResult<LinearSettings> {
    store::update(&db, |_, settings| {
        settings.enabled = false;
        settings.identity = None;
        settings.webhook_secret.clear();
        Ok(())
    })
    .map(Into::into)
}
