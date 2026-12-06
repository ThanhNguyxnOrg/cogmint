//! Settings for the GitHub channel. Its own table, like the other connectors',
//! so the existing webhook sources are untouched.

use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};

use crate::db::Database;
use crate::error::AppResult;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitHubSettings {
    pub webhook_secret: String,
    /// A personal access token (`issues: write` on the allowed repos) used to
    /// post results back as issue comments.
    #[serde(default)]
    pub token: String,
    #[serde(default)]
    pub app_id: String,
    #[serde(default, skip_serializing)]
    pub app_private_key: String,
    /// The login an assignment must name to start a job.
    pub bot_login: String,
    pub allowed_repos: Vec<String>,
    /// The comment command (usually "cogmint").
    pub command: String,
    pub issue_assigned: bool,
    pub issue_command: bool,
    pub pull_request_review: bool,
    pub enabled: bool,
}

impl GitHubSettings {
    pub fn triggers(&self) -> crate::adapters::github::GitHubTriggers {
        crate::adapters::github::GitHubTriggers {
            issue_assigned: self.issue_assigned,
            issue_command: self.issue_command,
            pull_request_review: self.pull_request_review,
            command: normalize_command(&self.command),
            bot_login: self.bot_login.clone(),
            allowed_repos: self.allowed_repos.clone(),
        }
    }

    /// A secret, a bot login and at least one repo — or the endpoint stays off.
    pub fn is_complete(&self) -> bool {
        !self.webhook_secret.trim().is_empty()
            && !self.bot_login.trim().is_empty()
            && !self.allowed_repos.is_empty()
    }
}

impl Default for GitHubSettings {
    /// The command defaults to "/cogmint", never an empty string: an empty
    /// command would match every comment body, and a blank settings row would
    /// read as "no command at all".
    fn default() -> Self {
        Self {
            webhook_secret: String::new(),
            token: String::new(),
            app_id: String::new(),
            app_private_key: String::new(),
            bot_login: String::new(),
            allowed_repos: vec![],
            command: "/cogmint".into(),
            issue_assigned: true,
            issue_command: true,
            pull_request_review: true,
            enabled: false,
        }
    }
}

/// The command as the parser needs it: leading slash, no spaces.
pub fn normalize_command(command: &str) -> String {
    let trimmed = command.trim().trim_start_matches('/');
    if trimmed.is_empty() {
        "/cogmint".into()
    } else {
        format!("/{trimmed}")
    }
}

impl Database {
    pub fn get_github_settings(&self) -> AppResult<GitHubSettings> {
        let conn = self.lock_conn()?;
        read_github_settings(&conn)
    }
}

pub(crate) fn read_github_settings(conn: &rusqlite::Connection) -> AppResult<GitHubSettings> {
    let row = conn
        .query_row(
            "SELECT webhook_secret, token, bot_login, allowed_repos_json, command,
                    issue_assigned, issue_command, pull_request_review, enabled,
                    app_id, app_private_key
             FROM github_settings WHERE id = 1",
            [],
            |row| {
                let repos_json: String = row.get(3)?;
                Ok(GitHubSettings {
                    webhook_secret: row.get(0)?,
                    token: row.get(1)?,
                    bot_login: row.get(2)?,
                    allowed_repos: serde_json::from_str(&repos_json).unwrap_or_default(),
                    command: row.get(4)?,
                    issue_assigned: row.get::<_, i64>(5)? != 0,
                    issue_command: row.get::<_, i64>(6)? != 0,
                    pull_request_review: row.get::<_, i64>(7)? != 0,
                    enabled: row.get::<_, i64>(8)? != 0,
                    app_id: row.get(9)?,
                    app_private_key: row.get(10)?,
                })
            },
        )
        .optional()?;
    // A stored empty command would parse as "no command"; normalize on read
    // (and on the no-row default, so a fresh DB reads the documented one).
    Ok(row
        .map(|mut s| {
            s.command = normalize_command(&s.command);
            s
        })
        .unwrap_or_else(|| GitHubSettings {
            command: normalize_command(""),
            ..Default::default()
        }))
}

impl Database {
    pub fn save_github_settings(&self, settings: &GitHubSettings) -> AppResult<()> {
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO github_settings (id, webhook_secret, token, bot_login,
                                          allowed_repos_json, command, issue_assigned,
                                          issue_command, pull_request_review, enabled,
                                          app_id, app_private_key)
             VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT(id) DO UPDATE SET
               webhook_secret = excluded.webhook_secret,
               token = excluded.token,
               bot_login = excluded.bot_login,
               allowed_repos_json = excluded.allowed_repos_json,
               command = excluded.command,
               issue_assigned = excluded.issue_assigned,
               issue_command = excluded.issue_command,
               pull_request_review = excluded.pull_request_review,
               enabled = excluded.enabled,
               app_id = excluded.app_id,
               app_private_key = excluded.app_private_key",
            rusqlite::params![
                settings.webhook_secret,
                settings.token,
                settings.bot_login,
                serde_json::to_string(&settings.allowed_repos).unwrap_or_else(|_| "[]".into()),
                normalize_command(&settings.command),
                settings.issue_assigned as i32,
                settings.issue_command as i32,
                settings.pull_request_review as i32,
                settings.enabled as i32,
                settings.app_id,
                settings.app_private_key,
            ],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_command_normalization() {
        assert_eq!(normalize_command("cogmint"), "/cogmint");
        assert_eq!(normalize_command("/cogmint"), "/cogmint");
        assert_eq!(normalize_command("  /cogmint  "), "/cogmint");
        assert_eq!(normalize_command(""), "/cogmint");
        assert_eq!(normalize_command("  "), "/cogmint");
    }

    #[test]
    fn test_settings_round_trip_and_completeness() {
        let db = Database::open_in_memory().unwrap();
        let fresh = db.get_github_settings().unwrap();
        assert!(!fresh.enabled);
        assert!(!fresh.is_complete());
        // the default command reads back normalized, never empty
        assert_eq!(fresh.command, "/cogmint");

        let settings = GitHubSettings {
            webhook_secret: "It's a Secret to Everybody".into(),
            token: "ghp_reply_token".into(),
            bot_login: "cogmint[bot]".into(),
            allowed_repos: vec!["octocat/hello-world".into()],
            command: "cogmint".into(),
            issue_assigned: true,
            issue_command: true,
            pull_request_review: true,
            enabled: true,
            app_id: "123".into(),
            app_private_key: "test key placeholder".into(),
        };
        db.save_github_settings(&settings).unwrap();
        let back = db.get_github_settings().unwrap();
        assert_eq!(back.command, "/cogmint");
        assert_eq!(back.token, "ghp_reply_token");
        assert_eq!(back.app_id, "123");
        assert_eq!(back.app_private_key, "test key placeholder");
        assert!(serde_json::to_value(&back).unwrap().get("appPrivateKey").is_none());
        assert!(back.is_complete());
        assert_eq!(back.triggers().bot_login, "cogmint[bot]");
        assert_eq!(back.triggers().allowed_repos, vec!["octocat/hello-world"]);

        // a second save updates the single row, never duplicates it
        let mut edited = settings;
        edited.allowed_repos = vec![];
        edited.enabled = false;
        db.save_github_settings(&edited).unwrap();
        let after = db.get_github_settings().unwrap();
        assert!(!after.is_complete(), "no allowlist means nothing may act");
        assert_eq!(after.allowed_repos.len(), 0);
    }
}