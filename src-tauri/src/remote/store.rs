//! Persistence for paired devices. Tokens are stored only as hashes, so a
//! stolen database does not hand out remote control — the same rule the
//! webhook secrets follow.

use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};

use crate::db::Database;
use crate::error::AppResult;
use crate::remote::{Device, PairingOffer};

impl Database {
    /// A pairing offer waits in the DB (hash only) so a redeem can be verified
    /// across the command boundary. Expired rows are refused and cleaned lazily.
    pub fn upsert_pairing(&self, offer: &PairingOffer) -> AppResult<()> {
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO remote_pairings (code_hash, scope, expires_at_ms)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(code_hash) DO UPDATE SET
               scope = excluded.scope, expires_at_ms = excluded.expires_at_ms",
            rusqlite::params![offer.code_hash, offer.scope.label(), offer.expires_at_ms],
        )?;
        Ok(())
    }

    /// Resolve a presented code to its offer, refusing expired ones.
    pub fn find_valid_pairing(&self, code: &str, now_ms: i64) -> AppResult<Option<PairingOffer>> {
        let conn = self.lock_conn()?;
        let hash = crate::remote::hash_of(code);
        let mut stmt = conn.prepare(
            "SELECT scope, expires_at_ms FROM remote_pairings WHERE code_hash = ?1",
        )?;
        let row = stmt
            .query_row(rusqlite::params![hash], |row| {
                let scope: String = row.get(0)?;
                let expires_at_ms: i64 = row.get(1)?;
                Ok((scope, expires_at_ms))
            })
            .optional()?;
        let Some((scope, expires_at_ms)) = row else {
            return Ok(None);
        };
        if now_ms > expires_at_ms {
            return Ok(None);
        }
        Ok(Some(PairingOffer {
            code: code.to_string(),
            code_hash: hash,
            expires_at_ms,
            scope: if scope == "control" {
                crate::remote::DeviceScope::Control
            } else {
                crate::remote::DeviceScope::Observer
            },
        }))
    }

    pub fn delete_pairing(&self, code: &str) -> AppResult<()> {
        let conn = self.lock_conn()?;
        conn.execute(
            "DELETE FROM remote_pairings WHERE code_hash = ?1",
            rusqlite::params![crate::remote::hash_of(code)],
        )?;
        Ok(())
    }

    pub fn upsert_device(&self, device: &Device) -> AppResult<()> {
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO remote_devices (id, label, scope, token_hash, created_at, last_seen_at, revoked)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(id) DO UPDATE SET
               label = excluded.label,
               scope = excluded.scope,
               token_hash = excluded.token_hash,
               last_seen_at = excluded.last_seen_at,
               revoked = excluded.revoked",
            rusqlite::params![
                device.id,
                device.label,
                device.scope.label(),
                device.token_hash,
                device.created_at,
                device.last_seen_at,
                device.revoked as i32,
            ],
        )?;
        Ok(())
    }

    pub fn list_devices(&self) -> AppResult<Vec<Device>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, label, scope, token_hash, created_at, last_seen_at, revoked
             FROM remote_devices ORDER BY created_at DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            let scope: String = row.get(2)?;
            Ok(Device {
                id: row.get(0)?,
                label: row.get(1)?,
                scope: if scope == "control" {
                    crate::remote::DeviceScope::Control
                } else {
                    crate::remote::DeviceScope::Observer
                },
                token_hash: row.get(3)?,
                created_at: row.get(4)?,
                last_seen_at: row.get(5)?,
                revoked: row.get::<_, i64>(6)? != 0,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn find_device(&self, id: &str) -> AppResult<Option<Device>> {
        Ok(self.list_devices()?.into_iter().find(|d| d.id == id))
    }

    /// A device that authenticates is recorded with a fresh `last_seen_at`, so
    /// the UI can show "this phone is connected" without a live connection.
    pub fn touch_device(&self, id: &str, now_ms: i64) -> AppResult<()> {
        if let Some(mut device) = self.find_device(id)? {
            device.last_seen_at = Some(now_ms);
            self.upsert_device(&device)?;
        }
        Ok(())
    }

    pub fn revoke_device(&self, id: &str) -> AppResult<()> {
        let conn = self.lock_conn()?;
        conn.execute(
            "UPDATE remote_devices SET revoked = 1 WHERE id = ?1",
            rusqlite::params![id],
        )?;
        Ok(())
    }

    pub fn delete_device(&self, id: &str) -> AppResult<()> {
        let conn = self.lock_conn()?;
        conn.execute("DELETE FROM remote_devices WHERE id = ?1", rusqlite::params![id])?;
        Ok(())
    }
}

/// What the Settings panel needs to render one row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceView {
    pub id: String,
    pub label: String,
    pub scope: String,
    pub created_at: i64,
    pub last_seen_at: Option<i64>,
    pub revoked: bool,
}

impl From<&Device> for DeviceView {
    fn from(d: &Device) -> Self {
        Self {
            id: d.id.clone(),
            label: d.label.clone(),
            scope: d.scope.label().to_string(),
            created_at: d.created_at,
            last_seen_at: d.last_seen_at,
            revoked: d.revoked,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::{DeviceScope, PairingOffer};

    #[test]
    fn test_device_crud_and_revocation() {
        let db = Database::open_in_memory().unwrap();
        let offer = PairingOffer::new(1_000, DeviceScope::Control);
        let (mut device, token) = crate::remote::device_from_offer(&offer, "pixel", 1_000);
        assert!(device.authenticate(&token, 2_000).is_ok());

        db.upsert_device(&device).unwrap();
        assert_eq!(db.list_devices().unwrap().len(), 1);

        // authenticate again: the stored device updates last_seen_at
        device.last_seen_at = Some(2_000);
        db.upsert_device(&device).unwrap();
        let mut stored = db.find_device(&device.id).unwrap().unwrap();
        assert_eq!(stored.last_seen_at, Some(2_000));
        assert_eq!(stored.scope, DeviceScope::Control);
        assert!(stored.authenticate(&token, 3_000).is_ok());

        // revoke: the stored device refuses from then on, without deleting it
        db.revoke_device(&device.id).unwrap();
        let mut revoked = db.find_device(&device.id).unwrap().unwrap();
        assert!(revoked.revoked);
        assert!(revoked.authenticate(&token, 4_000).is_err());

        // delete removes it entirely
        db.delete_device(&device.id).unwrap();
        assert!(db.list_devices().unwrap().is_empty());
        assert!(db.find_device(&device.id).unwrap().is_none());
    }

    #[test]
    fn test_touch_device_updates_last_seen_only_for_known_ids() {
        let db = Database::open_in_memory().unwrap();
        db.touch_device("ghost", 1_000).unwrap(); // a no-op, not an error
        let offer = PairingOffer::new(1, DeviceScope::Observer);
        let (device, _t) = crate::remote::device_from_offer(&offer, "phone", 1);
        db.upsert_device(&device).unwrap();
        db.touch_device(&device.id, 9_999).unwrap();
        assert_eq!(db.find_device(&device.id).unwrap().unwrap().last_seen_at, Some(9_999));
    }

    #[test]
    fn test_device_view_mirrors_the_device() {
        let offer = PairingOffer::new(1, DeviceScope::Observer);
        let (device, _t) = crate::remote::device_from_offer(&offer, "phone", 1);
        let view = DeviceView::from(&device);
        assert_eq!(view.id, device.id);
        assert_eq!(view.scope, "observer");
        assert!(!view.revoked);
    }
}