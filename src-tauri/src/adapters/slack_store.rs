//! Settings for the Slack channel: which events act, which channels, and which
//! bot id to ignore (a reply from us must never start another job).
//!
//! A separate table rather than new columns on `webhook_sources`, so the
//! existing sources — their schema, their queries — are untouched. One row: the
//! workspace's Slack configuration.

use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::db::Database;
use crate::error::AppResult;

/// Everything the Slack routes need, in one row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SlackSettings {
    /// The Slack app's Signing Secret (stored like every other source secret).
    pub signing_secret: String,
    /// The Slack app's **bot** token (`xoxb-…`, `chat:write`). Inbound
    /// verification never needs it — only posting a result back does.
    #[serde(default)]
    pub bot_token: String,
    pub bot_user_id: String,
    pub allowed_channels: Vec<String>,
    pub command: String,
    pub mentions: bool,
    pub channel_messages: bool,
    pub slash_commands: bool,
    pub enabled: bool,
}

impl Default for SlackSettings {
    fn default() -> Self {
        Self {
            signing_secret: String::new(),
            bot_token: String::new(),
            bot_user_id: String::new(),
            allowed_channels: vec![],
            command: "cogmint".into(),
            mentions: true,
            channel_messages: false,
            slash_commands: true,
            enabled: false,
        }
    }
}

impl SlackSettings {
    /// The adapter's trigger shape, so the routes and the tests read one thing.
    pub fn triggers(&self) -> crate::adapters::slack::SlackTriggers {
        crate::adapters::slack::SlackTriggers {
            mentions: self.mentions,
            channel_messages: self.channel_messages,
            slash_commands: self.slash_commands,
            bot_user_id: self.bot_user_id.clone(),
            allowed_channels: self.allowed_channels.clone(),
            command: self.command.clone(),
        }
    }

    /// A settings row is usable only with a secret, a bot id and at least one
    /// channel — otherwise the routes would accept everything or nothing. The
    /// bot token is deliberately not part of this: it is what a *reply* costs,
    /// not what an accepted delivery does.
    pub fn is_complete(&self) -> bool {
        !self.signing_secret.trim().is_empty()
            && !self.bot_user_id.trim().is_empty()
            && !self.allowed_channels.is_empty()
    }
}

pub(crate) fn read_slack_settings(conn: &Connection) -> AppResult<SlackSettings> {
    let row = conn
        .query_row(
            "SELECT signing_secret, bot_token, bot_user_id, allowed_channels_json, command,
                    mentions, channel_messages, slash_commands, enabled
             FROM slack_settings WHERE id = 1",
            [],
            |row| {
                let channels_json: String = row.get(3)?;
                Ok(SlackSettings {
                    signing_secret: row.get(0)?,
                    bot_token: row.get(1)?,
                    bot_user_id: row.get(2)?,
                    allowed_channels: serde_json::from_str(&channels_json).unwrap_or_default(),
                    command: row.get(4)?,
                    mentions: row.get::<_, i64>(5)? != 0,
                    channel_messages: row.get::<_, i64>(6)? != 0,
                    slash_commands: row.get::<_, i64>(7)? != 0,
                    enabled: row.get::<_, i64>(8)? != 0,
                })
            },
        )
        .optional()?;
    Ok(row.unwrap_or_default())
}

impl Database {
    pub fn get_slack_settings(&self) -> AppResult<SlackSettings> {
        let conn = self.lock_conn()?;
        read_slack_settings(&conn)
    }

    pub fn save_slack_settings(&self, settings: &SlackSettings) -> AppResult<()> {
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO slack_settings (id, signing_secret, bot_token, bot_user_id,
                                         allowed_channels_json, command, mentions,
                                         channel_messages, slash_commands, enabled)
             VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(id) DO UPDATE SET
               signing_secret = excluded.signing_secret,
               bot_token = excluded.bot_token,
               bot_user_id = excluded.bot_user_id,
               allowed_channels_json = excluded.allowed_channels_json,
               command = excluded.command,
               mentions = excluded.mentions,
               channel_messages = excluded.channel_messages,
               slash_commands = excluded.slash_commands,
               enabled = excluded.enabled",
            rusqlite::params![
                settings.signing_secret,
                settings.bot_token,
                settings.bot_user_id,
                serde_json::to_string(&settings.allowed_channels).unwrap_or_else(|_| "[]".into()),
                settings.command,
                settings.mentions as i32,
                settings.channel_messages as i32,
                settings.slash_commands as i32,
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
    fn test_settings_default_when_absent_and_round_trip() {
        let db = Database::open_in_memory().unwrap();
        // nothing stored yet: honest defaults, disabled, no channels
        let fresh = db.get_slack_settings().unwrap();
        assert!(!fresh.enabled);
        assert!(fresh.allowed_channels.is_empty());
        assert!(fresh.command == "cogmint");
        assert!(!fresh.is_complete());

        // save and read back
        let settings = SlackSettings {
            signing_secret: "8f742231b10e8888abcd99yyyzzz85a5".into(),
            bot_token: "xoxb-TEST-not-a-real-token".into(),
            bot_user_id: "U_BOT".into(),
            allowed_channels: vec!["C123".into(), "C456".into()],
            command: "cogmint".into(),
            mentions: true,
            channel_messages: true,
            slash_commands: true,
            enabled: true,
        };
        db.save_slack_settings(&settings).unwrap();
        let back = db.get_slack_settings().unwrap();
        assert_eq!(back, settings);
        assert_eq!(back.bot_token, "xoxb-TEST-not-a-real-token");
        assert!(back.is_complete());
        assert_eq!(back.triggers().bot_user_id, "U_BOT");
        assert_eq!(back.triggers().allowed_channels, vec!["C123", "C456"]);

        // a second save updates the single row, never duplicates it
        let mut edited = settings.clone();
        edited.enabled = false;
        edited.allowed_channels = vec!["C_ONLY".into()];
        db.save_slack_settings(&edited).unwrap();
        let after = db.get_slack_settings().unwrap();
        assert_eq!(after, edited);
        assert_eq!(after.allowed_channels, vec!["C_ONLY"]);
    }

    #[test]
    fn test_a_secret_alone_is_not_complete() {
        // no channel allowlist means nothing may act; that must read as incomplete
        let mut s = SlackSettings {
            signing_secret: "secret".into(),
            bot_user_id: "U".into(),
            ..Default::default()
        };
        assert!(!s.is_complete());
        s.allowed_channels.push("C1".into());
        assert!(s.is_complete());
    }
}