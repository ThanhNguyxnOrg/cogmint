//! Settings for the Discord channel. Its own table, like Slack's and
//! Telegram's, so the existing webhook sources are untouched.

use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::db::Database;
use crate::error::AppResult;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscordSettings {
    /// The app's public key, hex, exactly as the Developer Portal shows it —
    /// the Ed25519 key every interaction is verified against.
    pub public_key: String,
    pub allowed_channels: Vec<String>,
    pub command: String,
    pub slash_commands: bool,
    pub message_components: bool,
    pub enabled: bool,
}

impl Default for DiscordSettings {
    fn default() -> Self {
        Self {
            public_key: String::new(),
            allowed_channels: vec![],
            command: "cogmint".into(),
            slash_commands: true,
            message_components: true,
            enabled: false,
        }
    }
}

impl DiscordSettings {
    /// The adapter's trigger shape, so the route and the tests read one thing.
    pub fn triggers(&self) -> crate::adapters::discord::DiscordTriggers {
        crate::adapters::discord::DiscordTriggers {
            slash_commands: self.slash_commands,
            message_components: self.message_components,
            allowed_channels: self.allowed_channels.clone(),
            command: self.command.clone(),
        }
    }

    /// A settings row is usable only with a public key and at least one channel:
    /// without the key nothing can be verified, and with an empty allowlist
    /// nothing may act.
    pub fn is_complete(&self) -> bool {
        !self.public_key.trim().is_empty() && !self.allowed_channels.is_empty()
    }
}

pub(crate) fn read_discord_settings(conn: &Connection) -> AppResult<DiscordSettings> {
    let row = conn
        .query_row(
            "SELECT public_key, allowed_channels_json, command,
                    slash_commands, message_components, enabled
             FROM discord_settings WHERE id = 1",
            [],
            |row| {
                let channels_json: String = row.get(1)?;
                Ok(DiscordSettings {
                    public_key: row.get(0)?,
                    allowed_channels: serde_json::from_str(&channels_json).unwrap_or_default(),
                    command: row.get(2)?,
                    slash_commands: row.get::<_, i64>(3)? != 0,
                    message_components: row.get::<_, i64>(4)? != 0,
                    enabled: row.get::<_, i64>(5)? != 0,
                })
            },
        )
        .optional()?;
    Ok(row.unwrap_or_default())
}

impl Database {
    pub fn get_discord_settings(&self) -> AppResult<DiscordSettings> {
        let conn = self.lock_conn()?;
        read_discord_settings(&conn)
    }

    pub fn save_discord_settings(&self, settings: &DiscordSettings) -> AppResult<()> {
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO discord_settings (id, public_key, allowed_channels_json, command,
                                           slash_commands, message_components, enabled)
             VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(id) DO UPDATE SET
               public_key = excluded.public_key,
               allowed_channels_json = excluded.allowed_channels_json,
               command = excluded.command,
               slash_commands = excluded.slash_commands,
               message_components = excluded.message_components,
               enabled = excluded.enabled",
            rusqlite::params![
                settings.public_key,
                serde_json::to_string(&settings.allowed_channels).unwrap_or_else(|_| "[]".into()),
                settings.command,
                settings.slash_commands as i32,
                settings.message_components as i32,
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
        let fresh = db.get_discord_settings().unwrap();
        assert!(!fresh.enabled);
        assert!(!fresh.is_complete());

        let settings = DiscordSettings {
            public_key: "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".into(),
            allowed_channels: vec!["C123".into(), "C456".into()],
            command: "cogmint".into(),
            slash_commands: true,
            message_components: true,
            enabled: true,
        };
        db.save_discord_settings(&settings).unwrap();
        let back = db.get_discord_settings().unwrap();
        assert_eq!(back, settings);
        assert!(back.is_complete());
        assert_eq!(back.triggers().allowed_channels, vec!["C123", "C456"]);
        assert_eq!(back.triggers().command, "cogmint");

        // a second save updates the single row, never duplicates it
        let mut edited = settings;
        edited.enabled = false;
        edited.allowed_channels = vec![];
        db.save_discord_settings(&edited).unwrap();
        let after = db.get_discord_settings().unwrap();
        assert_eq!(after, edited);
        assert!(!after.is_complete(), "no allowlist means nothing may act");
    }

    #[test]
    fn test_a_public_key_alone_is_not_complete() {
        // no channel allowlist means nothing may act; that must read as incomplete
        let mut s = DiscordSettings {
            public_key: "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".into(),
            ..Default::default()
        };
        assert!(!s.is_complete());
        s.allowed_channels.push("C123".into());
        assert!(s.is_complete());
    }
}