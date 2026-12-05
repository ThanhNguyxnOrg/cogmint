//! Persistence for paired devices. Tokens are stored only as hashes, so a
//! stolen database does not hand out remote control — the same rule the
//! webhook secrets follow.

use rusqlite::{Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};

use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::remote::{
    constant_time_eq, device_from_offer, hash_of, Device, DeviceScope, PairingOffer,
};

impl Database {
    /// A pairing offer waits in the DB (hash only) so a redeem can be verified
    /// Starting a new offer invalidates the previous offer.
    pub fn replace_pairing(&self, offer: &PairingOffer) -> AppResult<()> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute("DELETE FROM remote_pairings", [])?;
        tx.execute(
            "INSERT INTO remote_pairings (code_hash, scope, expires_at_ms) VALUES (?1, ?2, ?3)",
            rusqlite::params![offer.code_hash, offer.scope.label(), offer.expires_at_ms],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Verify and consume the code in the same transaction that inserts the device.
    pub fn redeem_pairing(
        &self,
        code: &str,
        label: &str,
        now_ms: i64,
    ) -> AppResult<Option<(Device, String)>> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let stored = tx
            .query_row(
                "SELECT code_hash, scope FROM remote_pairings WHERE expires_at_ms > ?1",
                [now_ms],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
            )
            .optional()?;
        let Some((stored_hash, scope)) = stored else {
            return Ok(None);
        };
        if !constant_time_eq(hash_of(code).as_bytes(), stored_hash.as_bytes()) {
            return Ok(None);
        }
        let scope = if scope == "control" {
            DeviceScope::Control
        } else {
            DeviceScope::Observer
        };
        let (device, token) = device_from_offer(scope, label, now_ms)
            .map_err(|err| AppError::External(err.to_string()))?;
        insert_device(&tx, &device)?;
        tx.execute("DELETE FROM remote_pairings", [])?;
        tx.commit()?;
        Ok(Some((device, token)))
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
        let conn = self.lock_conn()?;
        conn.execute(
            "UPDATE remote_devices SET last_seen_at = ?1 WHERE id = ?2 AND revoked = 0",
            rusqlite::params![now_ms, id],
        )?;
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
        conn.execute(
            "DELETE FROM remote_devices WHERE id = ?1",
            rusqlite::params![id],
        )?;
        Ok(())
    }
}

fn insert_device(conn: &Connection, device: &Device) -> AppResult<()> {
    conn.execute(
        "INSERT INTO remote_devices (id, label, scope, token_hash, created_at, last_seen_at, revoked)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        rusqlite::params![
            device.id, device.label, device.scope.label(), device.token_hash,
            device.created_at, device.last_seen_at, device.revoked as i32,
        ],
    )?;
    Ok(())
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
        let offer = PairingOffer::new(1_000, DeviceScope::Control).unwrap();
        db.replace_pairing(&offer).unwrap();
        let (mut device, token) = db
            .redeem_pairing(&offer.code, "pixel", 1_000)
            .unwrap()
            .unwrap();
        assert!(device.authenticate(&token, 2_000).is_ok());

        assert_eq!(db.list_devices().unwrap().len(), 1);

        // authenticate again: the stored device updates last_seen_at
        db.touch_device(&device.id, 2_000).unwrap();
        let mut stored = db.find_device(&device.id).unwrap().unwrap();
        assert_eq!(stored.last_seen_at, Some(2_000));
        assert_eq!(stored.scope, DeviceScope::Control);
        assert!(stored.authenticate(&token, 3_000).is_ok());

        // revoke: the stored device refuses from then on, without deleting it
        db.revoke_device(&device.id).unwrap();
        db.touch_device(&device.id, 3_000).unwrap();
        let mut revoked = db.find_device(&device.id).unwrap().unwrap();
        assert!(revoked.revoked);
        assert_eq!(revoked.last_seen_at, Some(2_000));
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
        let offer = PairingOffer::new(1, DeviceScope::Observer).unwrap();
        db.replace_pairing(&offer).unwrap();
        let (device, _t) = db.redeem_pairing(&offer.code, "phone", 1).unwrap().unwrap();
        db.touch_device(&device.id, 9_999).unwrap();
        assert_eq!(
            db.find_device(&device.id).unwrap().unwrap().last_seen_at,
            Some(9_999)
        );
    }

    #[test]
    fn test_device_view_mirrors_the_device() {
        let (device, _t) = device_from_offer(DeviceScope::Observer, "phone", 1).unwrap();
        let view = DeviceView::from(&device);
        assert_eq!(view.id, device.id);
        assert_eq!(view.scope, "observer");
        assert!(!view.revoked);
    }

    #[test]
    fn pairing_rejects_wrong_replaced_expired_and_replayed_codes() {
        let db = Database::open_in_memory().unwrap();
        let first = PairingOffer::new(0, DeviceScope::Control).unwrap();
        let next = PairingOffer::new(1, DeviceScope::Observer).unwrap();
        db.replace_pairing(&first).unwrap();
        db.replace_pairing(&next).unwrap();
        assert!(db
            .redeem_pairing(&first.code, "phone", 2)
            .unwrap()
            .is_none());
        assert!(db.redeem_pairing("invalid", "phone", 2).unwrap().is_none());
        assert!(db
            .redeem_pairing(&next.code, "phone", next.expires_at_ms)
            .unwrap()
            .is_none());
        assert!(db.list_devices().unwrap().is_empty());

        let fresh = PairingOffer::new(next.expires_at_ms, DeviceScope::Observer).unwrap();
        db.replace_pairing(&fresh).unwrap();
        let now = fresh.expires_at_ms - 1;
        assert!(db
            .redeem_pairing(&fresh.code, "phone", now)
            .unwrap()
            .is_some());
        assert!(db
            .redeem_pairing(&fresh.code, "phone", now)
            .unwrap()
            .is_none());
        assert_eq!(db.list_devices().unwrap().len(), 1);
    }
}
