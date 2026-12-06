//! Persistence for verified inbound webhooks: the per-source signing secrets and
//! the delivery ledger that makes a replay a no-op.
//!
//! The delivery id is the PRIMARY KEY on purpose: `INSERT` on a duplicate id
//! fails, so the replay check is the database's uniqueness guarantee rather
//! than a read-then-write race. This is the idempotency key the ecosystem
//! research calls out for GitHub redeliveries and Slack retries.

use crate::db::Database;
use crate::error::{AppError, AppResult};
use rusqlite::OptionalExtension;

/// One configured inbound source. The secret is stored in the local SQLite
/// file (the listener binds 127.0.0.1, so nothing leaves the machine); the
/// keychain-backed store is a later refinement, not a blocker for a
/// loopback-only intake.
#[derive(Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebhookSource {
    pub name: String,
    #[serde(skip_serializing)]
    pub secret: String,
    pub tolerance_secs: u64,
    pub enabled: bool,
}

/// One stored, already-verified delivery.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebhookDelivery {
    pub id: String,
    pub source: String,
    pub timestamp: u64,
    pub body: String,
    pub received_at: i64,
    #[serde(skip)]
    pub(crate) connector: bool,
}

fn read_delivery(row: &rusqlite::Row<'_>) -> rusqlite::Result<WebhookDelivery> {
    Ok(WebhookDelivery {
        id: row.get(0)?,
        source: row.get(1)?,
        timestamp: row.get::<_, i64>(2)?.max(0) as u64,
        body: row.get(3)?,
        received_at: row.get(4)?,
        connector: row.get(5)?,
    })
}

impl Database {
    pub fn create_webhook_source(&self, s: &WebhookSource) -> AppResult<()> {
        let conn = self.lock_conn()?;
        let count = conn.execute(
            "INSERT INTO webhook_sources (name, secret, tolerance_secs, enabled)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(name) DO NOTHING",
            rusqlite::params![s.name, s.secret, s.tolerance_secs as i64, s.enabled as i32],
        )?;
        if count == 0 {
            return Err(AppError::InvalidInput(
                "A source with that name already exists".into(),
            ));
        }
        Ok(())
    }

    pub fn rotate_webhook_source(&self, s: &WebhookSource) -> AppResult<()> {
        let conn = self.lock_conn()?;
        let count = conn.execute(
            "UPDATE webhook_sources SET secret = ?2, tolerance_secs = ?3 WHERE name = ?1",
            rusqlite::params![s.name, s.secret, s.tolerance_secs as i64],
        )?;
        if count == 0 {
            return Err(AppError::InvalidInput(
                "Webhook source no longer exists".into(),
            ));
        }
        Ok(())
    }

    pub fn list_webhook_sources(&self) -> AppResult<Vec<WebhookSource>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT name, secret, tolerance_secs, enabled FROM webhook_sources ORDER BY name",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(WebhookSource {
                name: row.get(0)?,
                secret: row.get(1)?,
                tolerance_secs: row.get::<_, i64>(2)?.max(0) as u64,
                enabled: row.get::<_, i64>(3)? != 0,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn find_webhook_source(&self, name: &str) -> AppResult<Option<WebhookSource>> {
        use rusqlite::OptionalExtension;
        let conn = self.lock_conn()?;
        Ok(conn
            .query_row(
                "SELECT name, secret, tolerance_secs, enabled FROM webhook_sources WHERE name = ?1",
                [name],
                |row| {
                    Ok(WebhookSource {
                        name: row.get(0)?,
                        secret: row.get(1)?,
                        tolerance_secs: row.get::<_, i64>(2)?.max(0) as u64,
                        enabled: row.get(3)?,
                    })
                },
            )
            .optional()?)
    }

    pub fn set_webhook_source_enabled(&self, name: &str, enabled: bool) -> AppResult<()> {
        let conn = self.lock_conn()?;
        conn.execute(
            "UPDATE webhook_sources SET enabled = ?1 WHERE name = ?2",
            rusqlite::params![enabled, name],
        )?;
        Ok(())
    }

    pub fn delete_webhook_source(&self, name: &str) -> AppResult<()> {
        let conn = self.lock_conn()?;
        conn.execute(
            "DELETE FROM webhook_sources WHERE name = ?1",
            rusqlite::params![name],
        )?;
        Ok(())
    }

    /// Store a verified delivery. Returns `false` when this id was already
    /// seen — the caller answers 409 and drops the body, which is what makes
    /// a redelivered webhook harmless.
    pub fn record_webhook_delivery(
        &self,
        id: &str,
        source: &str,
        timestamp: u64,
        body: &str,
    ) -> AppResult<bool> {
        self.record_delivery(id, source, timestamp, body, DeliveryKind::Generic, None)
    }

    pub(crate) fn record_connector_delivery(
        &self,
        id: &str,
        source: &str,
        timestamp: u64,
        body: &str,
    ) -> AppResult<bool> {
        self.record_connector_delivery_with_digest(id, source, timestamp, body, None)
    }

    pub(super) fn record_connector_delivery_with_digest(
        &self,
        id: &str,
        source: &str,
        timestamp: u64,
        body: &str,
        body_digest: Option<&[u8]>,
    ) -> AppResult<bool> {
        self.record_delivery(id, source, timestamp, body, DeliveryKind::Connector, body_digest)
    }

    fn record_delivery(
        &self,
        id: &str,
        source: &str,
        timestamp: u64,
        body: &str,
        kind: DeliveryKind,
        body_digest: Option<&[u8]>,
    ) -> AppResult<bool> {
        let conn = self.lock_conn()?;
        insert_delivery(&conn, id, source, timestamp, body, kind, body_digest)
    }

    pub fn list_webhook_deliveries(&self, limit: i64) -> AppResult<Vec<WebhookDelivery>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, source, timestamp, body, received_at, connector FROM webhook_deliveries
             ORDER BY received_at DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map([limit], read_delivery)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub(crate) fn latest_connector_delivery(&self, source: &str) -> AppResult<Option<WebhookDelivery>> {
        Ok(self.lock_conn()?.query_row(
            "SELECT id, source, timestamp, body, received_at, connector FROM webhook_deliveries
             WHERE source = ?1 AND connector = 1
             ORDER BY received_at DESC, rowid DESC LIMIT 1",
            [source],
            read_delivery,
        ).optional()?)
    }

    /// Load a verified GitHub delivery eligible for connector replies and checks.
    pub(crate) fn verified_github_body(&self, id: &str) -> AppResult<Option<String>> {
        let conn = self.lock_conn()?;
        Ok(conn.query_row(
            "SELECT body FROM webhook_deliveries
             WHERE source = 'github' AND id = ?1 AND template_only = 0 AND body_digest IS NOT NULL",
            [id],
            |row| row.get(0),
        ).optional()?)
    }

    pub(crate) fn find_webhook_delivery(
        &self,
        source: &str,
        id: &str,
    ) -> AppResult<Option<WebhookDelivery>> {
        let conn = self.lock_conn()?;
        Ok(conn.query_row(
            "SELECT id, source, timestamp, body, received_at, connector FROM webhook_deliveries WHERE source = ?1 AND id = ?2",
            [source, id],
            read_delivery,
        ).optional()?)
    }

}

pub(crate) enum DeliveryKind {
    Generic,
    Connector,
    TemplateOnly,
}

pub(crate) fn insert_delivery(
    conn: &rusqlite::Connection,
    id: &str,
    source: &str,
    timestamp: u64,
    body: &str,
    kind: DeliveryKind,
    body_digest: Option<&[u8]>,
) -> AppResult<bool> {
    let inserted = conn.execute(
        "INSERT INTO webhook_deliveries (id, source, timestamp, body, received_at, body_digest, connector, template_only)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) ON CONFLICT DO NOTHING",
        rusqlite::params![
            id,
            source,
            timestamp as i64,
            body,
            chrono::Utc::now().timestamp_millis(),
            body_digest,
            matches!(kind, DeliveryKind::Connector),
            matches!(kind, DeliveryKind::TemplateOnly),
        ],
    )?;
    Ok(inserted > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upgrading_a_database_without_connector_provenance_backfills_verified_github_deliveries() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("legacy.db");
        let db = Database::open(&path).unwrap();
        let body = r#"{"repository":{"full_name":"octocat/hello-world"},"issue":{"number":42}}"#;
        db.record_connector_delivery_with_digest("legacy", "github", 1, body, Some(b"digest"))
            .unwrap();
        db.record_webhook_delivery("generic", "github", 2, body).unwrap();
        db.lock_conn().unwrap()
            .execute_batch(
                "ALTER TABLE webhook_deliveries DROP COLUMN connector;
                 ALTER TABLE webhook_deliveries DROP COLUMN template_only;",
            )
            .unwrap();
        drop(db);

        let db = Database::open(&path).unwrap();
        assert_eq!(db.latest_connector_delivery("github").unwrap().unwrap().id, "legacy");
        assert_eq!(db.verified_github_body("legacy").unwrap().as_deref(), Some(body));
        assert!(db.verified_github_body("generic").unwrap().is_none());
    }

    #[test]
    fn generic_delivery_named_github_cannot_provide_app_metadata() {
        let db = Database::open_in_memory().unwrap();
        db.record_webhook_delivery("generic", "github", 1, r#"{"installation":{"id":42}}"#)
            .unwrap();
        assert!(db.verified_github_body("generic").unwrap().is_none());
        assert!(db.latest_connector_delivery("github").unwrap().is_none());
    }

    #[test]
    fn test_source_creation_rejects_duplicates_and_rotation_updates_only_existing_sources() {
        let db = Database::open_in_memory().unwrap();
        db.create_webhook_source(&WebhookSource {
            name: "generic".into(),
            secret: "s3cret".into(),
            tolerance_secs: 300,
            enabled: true,
        })
        .unwrap();
        assert_eq!(db.list_webhook_sources().unwrap().len(), 1);

        let rotation = WebhookSource {
            name: "generic".into(),
            secret: "rotated".into(),
            tolerance_secs: 120,
            enabled: false,
        };
        assert!(db.create_webhook_source(&rotation).is_err());
        assert_eq!(
            db.find_webhook_source("generic").unwrap().unwrap().secret,
            "s3cret"
        );
        assert!(db
            .rotate_webhook_source(&WebhookSource {
                name: "missing".into(),
                ..rotation.clone()
            })
            .is_err());
        db.set_webhook_source_enabled("generic", false).unwrap();
        db.rotate_webhook_source(&WebhookSource {
            enabled: true,
            ..rotation
        })
        .unwrap();
        let all = db.list_webhook_sources().unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].secret, "rotated");
        assert_eq!(all[0].tolerance_secs, 120);
        assert!(!all[0].enabled);

        // lookup by name and delete
        assert!(db.find_webhook_source("generic").unwrap().is_some());
        assert!(db.find_webhook_source("nope").unwrap().is_none());
        db.delete_webhook_source("generic").unwrap();
        assert!(db.list_webhook_sources().unwrap().is_empty());
    }

    #[test]
    fn test_a_replayed_delivery_id_is_dropped() {
        let db = Database::open_in_memory().unwrap();
        assert!(db
            .record_webhook_delivery("msg_1", "generic", 1_700_000_000, "{\"a\":1}")
            .unwrap());
        // the redelivery: same id, different body — still refused by the PK
        assert!(!db
            .record_webhook_delivery("msg_1", "generic", 1_700_000_000, "{\"a\":2}")
            .unwrap());

        let stored = db.list_webhook_deliveries(10).unwrap();
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].id, "msg_1");
        assert_eq!(stored[0].body, "{\"a\":1}");
        assert_eq!(stored[0].source, "generic");

        // a genuinely new delivery still lands
        assert!(db
            .record_webhook_delivery("msg_2", "generic", 1_700_000_001, "{}")
            .unwrap());
        assert_eq!(db.list_webhook_deliveries(10).unwrap().len(), 2);
    }

    #[test]
    fn test_latest_delivery_filters_by_source_before_limiting() {
        let db = Database::open_in_memory().unwrap();
        db.record_connector_delivery("slack-1", "slack", 1, "{}").unwrap();
        db.record_connector_delivery("slack-2", "slack", 2, "{}").unwrap();
        for id in 0..51 {
            db.record_webhook_delivery(&id.to_string(), "github", 3, "{}").unwrap();
        }
        db.lock_conn().unwrap().execute(
            "UPDATE webhook_deliveries SET received_at = CASE source WHEN 'slack' THEN 1 ELSE 2 END",
            [],
        ).unwrap();

        assert!(db.list_webhook_deliveries(50).unwrap().iter().all(|d| d.source == "github"));
        assert_eq!(db.latest_connector_delivery("slack").unwrap().unwrap().id, "slack-2");
        assert!(db.latest_connector_delivery("telegram").unwrap().is_none());
    }
}
