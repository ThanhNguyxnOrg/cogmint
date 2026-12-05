use super::{ConnectorView, Provider, Settings};
use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::jobs::JobRecord;
use rusqlite::{params, OptionalExtension};
use uuid::Uuid;

pub struct PollConfig {
    pub revision: String,
    pub settings: Settings,
    pub client_id: String,
    pub client_secret: String,
    pub refresh_token: String,
    pub cursor: Option<String>,
    pub since: i64,
    pub failures: u32,
}

fn decode_settings(row: &rusqlite::Row<'_>, column: usize) -> rusqlite::Result<Settings> {
    let encoded: String = row.get(column)?;
    serde_json::from_str(&encoded).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(
            column,
            rusqlite::types::Type::Text,
            Box::new(error),
        )
    })
}

fn encode_settings(settings: &Settings) -> AppResult<String> {
    serde_json::to_string(settings)
        .map_err(|_| AppError::External("Could not serialize connector settings".into()))
}

pub fn list(db: &Database) -> AppResult<Vec<ConnectorView>> {
    let conn = db.lock_conn()?;
    let mut stmt = conn.prepare(
        "SELECT settings_json, enabled, last_polled_at, next_poll_at, last_error
         FROM google_connectors WHERE provider = ?1",
    )?;
    let mut views = Vec::new();
    for provider in [Provider::Gmail, Provider::Calendar] {
        let view = stmt
            .query_row([provider.key()], |row| {
                Ok(ConnectorView {
                    provider,
                    settings: decode_settings(row, 0)?,
                    enabled: row.get(1)?,
                    last_polled_at: row.get(2)?,
                    next_poll_at: row.get(3)?,
                    last_error: row.get(4)?,
                })
            })
            .optional()?;
        views.extend(view);
    }
    Ok(views)
}

pub fn exists(db: &Database, provider: Provider) -> AppResult<bool> {
    Ok(db.lock_conn()?.query_row(
        "SELECT EXISTS (SELECT 1 FROM google_connectors WHERE provider = ?1)",
        [provider.key()],
        |row| row.get(0),
    )?)
}

pub fn connect(
    db: &Database,
    provider: Provider,
    settings: &Settings,
    client_id: &str,
    client_secret: &str,
    refresh_token: &str,
) -> AppResult<()> {
    db.lock_conn()?.execute(
        "INSERT INTO google_connectors
          (provider, revision, settings_json, client_id, client_secret, refresh_token, connected_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            provider.key(),
            Uuid::new_v4().to_string(),
            encode_settings(settings)?,
            client_id,
            client_secret,
            refresh_token,
            super::now(),
        ],
    )?;
    Ok(())
}

pub fn save(
    db: &Database,
    provider: Provider,
    settings: &Settings,
    enabled: bool,
) -> AppResult<()> {
    let changed = db.lock_conn()?.execute(
        "UPDATE google_connectors
         SET revision = ?2, settings_json = ?3, enabled = ?4,
             cursor = CASE
                 WHEN provider = 'calendar' AND json_extract(settings_json, '$.calendarId') <> ?5
                 THEN NULL ELSE cursor END,
             next_poll_at = CASE
                 WHEN json_extract(settings_json, '$.intervalSecs') <> ?6
                 THEN 0 ELSE next_poll_at END
         WHERE provider = ?1",
        params![
            provider.key(),
            Uuid::new_v4().to_string(),
            encode_settings(settings)?,
            enabled,
            settings.calendar_id,
            settings.interval_secs,
        ],
    )?;
    if changed == 0 {
        return Err(AppError::NotFound("Google connector".into()));
    }
    Ok(())
}

pub fn disconnect(db: &Database, provider: Provider) -> AppResult<()> {
    db.lock_conn()?.execute(
        "DELETE FROM google_connectors WHERE provider = ?1",
        [provider.key()],
    )?;
    Ok(())
}

pub fn due(db: &Database, provider: Provider, now: i64) -> AppResult<Option<PollConfig>> {
    Ok(db
        .lock_conn()?
        .query_row(
            "SELECT revision, settings_json, client_id, client_secret, refresh_token,
                cursor, COALESCE(last_polled_at, connected_at), failures
         FROM google_connectors WHERE provider = ?1 AND enabled = 1 AND next_poll_at <= ?2",
            params![provider.key(), now],
            |row| {
                Ok(PollConfig {
                    revision: row.get(0)?,
                    settings: decode_settings(row, 1)?,
                    client_id: row.get(2)?,
                    client_secret: row.get(3)?,
                    refresh_token: row.get(4)?,
                    cursor: row.get(5)?,
                    since: row.get(6)?,
                    failures: row.get(7)?,
                })
            },
        )
        .optional()?)
}

pub fn rotate_token(
    db: &Database,
    provider: Provider,
    previous: &str,
    token: &str,
) -> AppResult<()> {
    db.lock_conn()?.execute(
        "UPDATE google_connectors SET refresh_token = ?3 WHERE provider = ?1 AND refresh_token = ?2",
        params![provider.key(), previous, token],
    )?;
    Ok(())
}

pub fn finish(
    db: &Database,
    provider: Provider,
    config: &PollConfig,
    started_at: i64,
    cursor: Option<&str>,
    jobs: &[JobRecord],
) -> AppResult<()> {
    let mut conn = db.lock_conn()?;
    let tx = conn.transaction()?;
    let changed = tx.execute(
        "UPDATE google_connectors
         SET cursor = ?3, last_polled_at = ?4, next_poll_at = ?5, failures = 0, last_error = NULL
         WHERE provider = ?1 AND revision = ?2",
        params![
            provider.key(),
            config.revision,
            cursor,
            started_at,
            super::now() + i64::from(config.settings.interval_secs),
        ],
    )?;
    if changed == 0 {
        return Ok(());
    }
    for job in jobs {
        let inserted = tx.execute(
            "INSERT INTO google_deliveries (provider, id) VALUES (?1, ?2)
             ON CONFLICT(provider, id) DO NOTHING",
            params![provider.key(), job.intent.delivery_id],
        )?;
        if inserted != 0 {
            crate::jobs::store::write_job(&tx, job)?;
        }
    }
    tx.commit()?;
    Ok(())
}

pub fn fail(
    db: &Database,
    provider: Provider,
    config: &PollConfig,
    next_poll: i64,
    message: &str,
) -> AppResult<()> {
    db.lock_conn()?.execute(
        "UPDATE google_connectors SET failures = ?3, next_poll_at = ?4, last_error = ?5
         WHERE provider = ?1 AND revision = ?2",
        params![
            provider.key(),
            config.revision,
            config.failures.saturating_add(1),
            next_poll,
            message,
        ],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changing_the_interval_makes_both_providers_due_immediately() {
        for provider in [Provider::Gmail, Provider::Calendar] {
            let db = Database::open_in_memory().unwrap();
            let mut settings = Settings {
                workspace_id: "workspace".into(),
                interval_secs: 300,
                query: String::new(),
                label_id: String::new(),
                calendar_id: "primary".into(),
                lead_minutes: 15,
            };
            connect(&db, provider, &settings, "id", "secret", "token").unwrap();
            let now = super::super::now();
            let initial = due(&db, provider, now).unwrap().unwrap();
            finish(&db, provider, &initial, now, Some("1234"), &[]).unwrap();
            assert!(due(&db, provider, now).unwrap().is_none());

            save(&db, provider, &settings, true).unwrap();
            assert!(due(&db, provider, now).unwrap().is_none());
            settings.interval_secs = 60;
            save(&db, provider, &settings, true).unwrap();
            let edited = due(&db, provider, now).unwrap().unwrap();
            assert_eq!(edited.settings.interval_secs, 60);
            assert_eq!(edited.cursor.as_deref(), Some("1234"));
        }
    }
}
