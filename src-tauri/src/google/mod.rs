mod oauth;
mod poll;
mod store;

use crate::db::Database;
use crate::error::{AppError, AppResult};
use serde::{Deserialize, Serialize};
use std::time::Duration;
use tauri::{AppHandle, Manager, State};
use tokio::sync::Mutex;

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    Gmail,
    Calendar,
}

impl Provider {
    fn key(self) -> &'static str {
        match self {
            Self::Gmail => "gmail",
            Self::Calendar => "calendar",
        }
    }

    fn scope(self) -> &'static str {
        match self {
            Self::Gmail => "https://www.googleapis.com/auth/gmail.readonly",
            Self::Calendar => "https://www.googleapis.com/auth/calendar.events.readonly",
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    workspace_id: String,
    interval_secs: u32,
    query: String,
    label_id: String,
    calendar_id: String,
    lead_minutes: u32,
}

impl Settings {
    fn validate(&self, db: &Database, provider: Provider) -> AppResult<()> {
        self.workspace_path(db)?;
        if !(60..=3600).contains(&self.interval_secs) {
            return Err(AppError::InvalidInput("Poll every 60–3600 seconds".into()));
        }
        match provider {
            Provider::Gmail if self.query.len() > 2048 || self.label_id.len() > 256 => {
                Err(AppError::InvalidInput("Gmail filter is too long".into()))
            }
            Provider::Calendar
                if self.calendar_id.trim().is_empty()
                    || self.calendar_id.len() > 512
                    || !(1..=1440).contains(&self.lead_minutes)
                    || self.lead_minutes * 60 < self.interval_secs =>
            {
                Err(AppError::InvalidInput(
                    "Enter a calendar ID and a 1–1440 minute lead time at least as long as the poll interval".into(),
                ))
            }
            _ => Ok(()),
        }
    }

    fn workspace_path(&self, db: &Database) -> AppResult<String> {
        db.list_workspaces()?
            .into_iter()
            .find(|w| {
                w.id == self.workspace_id && w.is_git_repo && std::path::Path::new(&w.path).is_dir()
            })
            .map(|w| w.path)
            .ok_or_else(|| AppError::InvalidInput("Choose an available Git workspace".into()))
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectorView {
    provider: Provider,
    settings: Settings,
    enabled: bool,
    last_polled_at: Option<i64>,
    next_poll_at: i64,
    last_error: Option<String>,
}

pub struct GoogleConnectors {
    http: reqwest::Client,
    authorization: Mutex<()>,
}

impl GoogleConnectors {
    pub fn new() -> Result<Self, reqwest::Error> {
        Ok(Self {
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(20))
                .redirect(reqwest::redirect::Policy::none())
                .build()?,
            authorization: Mutex::new(()),
        })
    }
}

pub fn start(app: AppHandle) {
    for provider in [Provider::Gmail, Provider::Calendar] {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            let mut ticks = tokio::time::interval(Duration::from_secs(5));
            ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut token = None;
            loop {
                ticks.tick().await;
                let state = app.state::<GoogleConnectors>();
                let db = app.state::<Database>();
                if let Err(error) = poll::poll_due(&db, &state.http, provider, &mut token).await {
                    eprintln!("Cogmint Google connector state unavailable: {error}");
                }
            }
        });
    }
}

#[tauri::command]
pub fn list_google_connectors(db: State<'_, Database>) -> AppResult<Vec<ConnectorView>> {
    store::list(&db)
}

#[tauri::command]
pub async fn connect_google(
    db: State<'_, Database>,
    state: State<'_, GoogleConnectors>,
    provider: Provider,
    settings: Settings,
    client_id: String,
    client_secret: String,
) -> AppResult<()> {
    let _guard = state.authorization.try_lock().map_err(|_| {
        AppError::InvalidInput("Another Google authorization is already in progress".into())
    })?;
    settings.validate(&db, provider)?;
    let client_id = client_id.trim();
    let client_secret = client_secret.trim();
    if client_id.is_empty() || client_secret.is_empty() {
        return Err(AppError::InvalidInput(
            "Enter both desktop OAuth credentials".into(),
        ));
    }
    if store::exists(&db, provider)? {
        return Err(AppError::InvalidInput(
            "Disconnect this provider before connecting again".into(),
        ));
    }
    let token = oauth::authorize(&state.http, provider, client_id, client_secret).await?;
    store::connect(&db, provider, &settings, client_id, client_secret, &token)
}

#[tauri::command]
pub fn save_google_connector(
    db: State<'_, Database>,
    provider: Provider,
    settings: Settings,
    enabled: bool,
) -> AppResult<()> {
    if enabled {
        settings.validate(&db, provider)?;
    }
    store::save(&db, provider, &settings, enabled)
}

#[tauri::command]
pub fn disconnect_google(db: State<'_, Database>, provider: Provider) -> AppResult<()> {
    store::disconnect(&db, provider)
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}
