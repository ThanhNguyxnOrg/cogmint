//! Settings for the Telegram channel. Its own table, like Slack's, so the
//! existing webhook sources are untouched.

use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::db::Database;
use crate::error::AppResult;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TelegramSettings {
    pub bot_token: String,
    pub secret_token: String,
    pub allowed_chats: Vec<i64>,
    pub enabled: bool,
}



impl TelegramSettings {
    pub fn triggers(&self) -> crate::adapters::telegram::TelegramTriggers {
        crate::adapters::telegram::TelegramTriggers {
            allowed_chats: self.allowed_chats.clone(),
            command: "start".into(),
        }
    }

    /// Same completeness rule as Slack: without a token, a secret and a chat
    /// allowlist there is nothing safe to accept.
    pub fn is_complete(&self) -> bool {
        !self.bot_token.trim().is_empty()
            && self.has_valid_secret_token()
            && !self.allowed_chats.is_empty()
    }

    pub fn has_valid_secret_token(&self) -> bool {
        (32..=256).contains(&self.secret_token.len())
            && self.secret_token.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    }
}

pub(crate) fn read_telegram_settings(conn: &Connection) -> AppResult<TelegramSettings> {
    let row = conn
        .query_row(
            "SELECT bot_token, secret_token, allowed_chats_json, enabled
             FROM telegram_settings WHERE id = 1",
            [],
            |row| {
                let chats_json: String = row.get(2)?;
                Ok(TelegramSettings {
                    bot_token: row.get(0)?,
                    secret_token: row.get(1)?,
                    allowed_chats: serde_json::from_str(&chats_json).unwrap_or_default(),
                    enabled: row.get::<_, i64>(3)? != 0,
                })
            },
        )
        .optional()?;
    Ok(row.unwrap_or_default())
}

impl Database {
    pub fn get_telegram_settings(&self) -> AppResult<TelegramSettings> {
        let conn = self.lock_conn()?;
        read_telegram_settings(&conn)
    }

    pub fn save_telegram_settings(&self, settings: &TelegramSettings) -> AppResult<()> {
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO telegram_settings (id, bot_token, secret_token, allowed_chats_json, enabled)
             VALUES (1, ?1, ?2, ?3, ?4)
             ON CONFLICT(id) DO UPDATE SET
               bot_token = excluded.bot_token,
               secret_token = excluded.secret_token,
               allowed_chats_json = excluded.allowed_chats_json,
               enabled = excluded.enabled",
            rusqlite::params![
                settings.bot_token,
                settings.secret_token,
                serde_json::to_string(&settings.allowed_chats).unwrap_or_else(|_| "[]".into()),
                settings.enabled as i32,
            ],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_settings_round_trip_and_completeness() {
        let db = Database::open_in_memory().unwrap();
        let fresh = db.get_telegram_settings().unwrap();
        assert!(!fresh.enabled);
        assert!(!fresh.is_complete());

        let settings = TelegramSettings {
            bot_token: "123:ABC".into(),
            secret_token: "AlPhAbEt-123_01234567890123456789".into(),
            allowed_chats: vec![123, 456],
            enabled: true,
        };
        db.save_telegram_settings(&settings).unwrap();
        assert_eq!(db.get_telegram_settings().unwrap(), settings);
        assert!(db.get_telegram_settings().unwrap().is_complete());

        let mut edited = settings;
        edited.allowed_chats = vec![];
        edited.enabled = false;
        db.save_telegram_settings(&edited).unwrap();
        let after = db.get_telegram_settings().unwrap();
        assert_eq!(after, edited);
        assert!(!after.is_complete(), "no allowlist means nothing may act");
    }

    #[test]
    fn test_webhook_secret_token_format() {
        for (secret_token, valid) in [
            ("a".repeat(31), false),
            ("a".repeat(32), true),
            ("-".repeat(256), true),
            ("a".repeat(257), false),
            (format!("{}!", "_".repeat(31)), false),
        ] {
            let settings = TelegramSettings { secret_token, ..Default::default() };
            assert_eq!(settings.has_valid_secret_token(), valid);
        }
    }
}
