use super::{Identity, LinearDelivery};
use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::jobs::{Capability, Intent, JobRecord};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use std::path::Path;

#[derive(Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub(super) struct Settings {
    pub enabled: bool,
    pub workspace_id: String,
    pub webhook_secret: String,
    pub identity: Option<Identity>,
}

fn read(conn: &Connection) -> AppResult<Settings> {
    let json: Option<String> = conn
        .query_row(
            "SELECT settings_json FROM linear_settings WHERE singleton = 1",
            [],
            |row| row.get(0),
        )
        .optional()?;
    json.map(|value| {
        serde_json::from_str(&value)
            .map_err(|_| AppError::External("Invalid stored Linear settings".into()))
    })
    .unwrap_or_else(|| Ok(Settings::default()))
}

pub(super) fn load(db: &Database) -> AppResult<Settings> {
    let conn = db.lock_conn()?;
    read(&conn)
}

pub(super) fn update(
    db: &Database,
    change: impl FnOnce(&Connection, &mut Settings) -> AppResult<()>,
) -> AppResult<Settings> {
    let mut conn = db.lock_conn()?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut settings = read(&tx)?;
    change(&tx, &mut settings)?;
    let json = serde_json::to_string(&settings)
        .map_err(|_| AppError::External("Could not serialize Linear settings".into()))?;
    tx.execute(
        "INSERT INTO linear_settings (singleton, settings_json) VALUES (1, ?1)
         ON CONFLICT(singleton) DO UPDATE SET settings_json = excluded.settings_json",
        [json],
    )?;
    tx.commit()?;
    Ok(settings)
}

pub(super) fn workspace_path(conn: &Connection, workspace_id: &str) -> AppResult<String> {
    conn.query_row(
        "SELECT path FROM workspaces WHERE id = ?1 AND is_git_repo = 1",
        [workspace_id],
        |row| row.get::<_, String>(0),
    )
    .optional()?
    .filter(|path| Path::new(path).is_dir())
    .ok_or_else(|| AppError::InvalidInput("Choose an available Git workspace".into()))
}

pub(super) fn plan_delivery(
    db: &Database,
    settings: &Settings,
    delivery: LinearDelivery,
) -> AppResult<()> {
    let mut conn = db.lock_conn()?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if read(&tx)? != *settings {
        return Err(AppError::InvalidInput(
            "Linear settings changed during delivery".into(),
        ));
    }
    let request = delivery.request;
    let inserted = tx.execute(
        "INSERT INTO linear_deliveries (id, event_key) VALUES (?1, ?2) ON CONFLICT DO NOTHING",
        params![request.delivery_id, delivery.event_key],
    )?;
    if inserted != 0 {
        let repo_path = workspace_path(&tx, &settings.workspace_id)?;
        let job = JobRecord::planned(
            Intent {
                source: "webhook:linear".into(),
                delivery_id: request.delivery_id,
                actor: delivery.actor,
                reply_to: request.reply_to,
                text: request.instruction,
                repo_path,
                capability: Capability::Worktree,
            },
            2,
        )?;
        job.persist(&tx)?;
    }
    tx.commit()?;
    Ok(())
}
