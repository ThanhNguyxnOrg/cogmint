pub mod journal;
pub mod usage_cache;

use crate::error::{AppError, AppResult};
use rusqlite::Connection;
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::sync::Mutex;

pub use journal::{
    ApprovalEventRecord, ApprovalPolicyRecord, BootStatus, CustomHarnessRecord, PaneJournalRecord,
    ProjectRecord, SessionPresetRecord, TrustedWorkspaceRecord, WorkspaceRecord,
};
pub use usage_cache::{
    LooseEndRecord, PricingOverrideRecord, SessionEventRecord, StoredUsageRecord,
};

pub struct Database {
    pub(crate) conn: Mutex<Connection>,
    trust_changes: Mutex<()>,
}

impl Database {
    pub fn open(path: &Path) -> AppResult<Self> {
        #[cfg(unix)]
        prepare_private_database(path)?;
        #[cfg(not(unix))]
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        let db = Self {
            conn: Mutex::new(conn),
            trust_changes: Mutex::new(()),
        };
        db.init_pragmas_and_migrations()?;
        Ok(db)
    }

    pub fn open_in_memory() -> AppResult<Self> {
        let conn = Connection::open_in_memory()?;
        let db = Self {
            conn: Mutex::new(conn),
            trust_changes: Mutex::new(()),
        };
        db.init_pragmas_and_migrations()?;
        Ok(db)
    }

    pub(crate) fn lock_conn(&self) -> AppResult<std::sync::MutexGuard<'_, Connection>> {
        self.conn
            .lock()
            .map_err(|e| AppError::External(format!("DB mutex poisoned: {e}")))
    }

    pub(crate) fn lock_trust_changes(&self) -> AppResult<std::sync::MutexGuard<'_, ()>> {
        self.trust_changes
            .lock()
            .map_err(|_| AppError::External("Workspace trust lock is unavailable.".into()))
    }

    fn init_pragmas_and_migrations(&self) -> AppResult<()> {
        let conn = self.lock_conn()?;
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA foreign_keys = ON;
            PRAGMA busy_timeout = 5000;

            CREATE TABLE IF NOT EXISTS schema_migrations (
                version INTEGER PRIMARY KEY,
                applied_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS boot_history (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                started_at INTEGER NOT NULL,
                clean INTEGER NOT NULL DEFAULT 0
            );

            CREATE TABLE IF NOT EXISTS projects (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                root_path TEXT NOT NULL UNIQUE,
                is_git_repo INTEGER NOT NULL DEFAULT 0,
                created_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS workspaces (
                id TEXT PRIMARY KEY,
                project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
                name TEXT NOT NULL,
                path TEXT NOT NULL UNIQUE,
                branch TEXT,
                is_git_repo INTEGER NOT NULL DEFAULT 0,
                is_worktree INTEGER NOT NULL DEFAULT 0,
                shell_profile TEXT
            );

            CREATE TABLE IF NOT EXISTS trusted_workspaces (
                canonical_path TEXT PRIMARY KEY,
                display_path TEXT NOT NULL,
                trusted_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS workspace_file_roots (
                project_id TEXT PRIMARY KEY REFERENCES projects(id) ON DELETE CASCADE,
                source_path TEXT NOT NULL,
                position INTEGER NOT NULL,
                label TEXT NOT NULL,
                default_harness TEXT,
                worktree_base_ref TEXT
            );

            CREATE TABLE IF NOT EXISTS panes (
                id TEXT PRIMARY KEY,
                workspace_id TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
                harness_id TEXT NOT NULL,
                title TEXT NOT NULL,
                pinned INTEGER NOT NULL DEFAULT 0,
                resume_session_id TEXT,
                last_summary TEXT,
                custom_args_json TEXT NOT NULL DEFAULT '[]',
                attention_state TEXT,
                shell_profile TEXT
            );

            CREATE TABLE IF NOT EXISTS layout_trees (
                workspace_id TEXT PRIMARY KEY REFERENCES workspaces(id) ON DELETE CASCADE,
                tree_json TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS custom_harnesses (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                command TEXT NOT NULL,
                default_args_json TEXT NOT NULL DEFAULT '[]',
                accent_color TEXT NOT NULL DEFAULT '#64748B',
                enabled INTEGER NOT NULL DEFAULT 1,
                icon_id TEXT
            );

            CREATE TABLE IF NOT EXISTS automations (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                prompt TEXT NOT NULL,
                harness_id TEXT NOT NULL,
                schedule_json TEXT NOT NULL,
                minute_of_day INTEGER NOT NULL DEFAULT 120,
                workspace_mode TEXT NOT NULL DEFAULT 'new_per_run',
                workspace_id TEXT,
                base_branch TEXT,
                precheck TEXT,
                missed_run_policy TEXT NOT NULL DEFAULT 'run_once_within_grace',
                missed_run_grace_minutes INTEGER NOT NULL DEFAULT 60,
                enabled INTEGER NOT NULL DEFAULT 1,
                next_run_at INTEGER NOT NULL,
                last_run_at INTEGER,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS webhook_sources (
                name TEXT PRIMARY KEY,
                secret TEXT NOT NULL,
                tolerance_secs INTEGER NOT NULL DEFAULT 300,
                enabled INTEGER NOT NULL DEFAULT 1
            );

            CREATE TABLE IF NOT EXISTS linear_settings (
                singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
                settings_json TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS linear_deliveries (
                id TEXT PRIMARY KEY,
                event_key TEXT NOT NULL UNIQUE
            );

            CREATE TABLE IF NOT EXISTS webhook_deliveries (
                id TEXT NOT NULL,
                source TEXT NOT NULL,
                timestamp INTEGER NOT NULL,
                body TEXT NOT NULL,
                received_at INTEGER NOT NULL,
                body_digest BLOB,
                connector INTEGER NOT NULL DEFAULT 0,
                template_only INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (source, id)
            );

            CREATE TABLE IF NOT EXISTS jobs (
                id TEXT PRIMARY KEY,
                intent_json TEXT NOT NULL,
                plan_json TEXT NOT NULL,
                status TEXT NOT NULL DEFAULT 'planned',
                reply_status TEXT,
                reply_summary TEXT,
                panes_json TEXT NOT NULL DEFAULT '[]',
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS headless_job_runs (
                job_id TEXT PRIMARY KEY REFERENCES jobs(id) ON DELETE CASCADE,
                run_json TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS recurring_templates (
                template_id TEXT PRIMARY KEY,
                repo TEXT NOT NULL,
                workspace_id TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
                cadence TEXT NOT NULL,
                minute_of_day INTEGER NOT NULL,
                enabled INTEGER NOT NULL,
                next_run_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS google_connectors (
                provider TEXT PRIMARY KEY,
                revision TEXT NOT NULL,
                settings_json TEXT NOT NULL,
                client_id TEXT NOT NULL,
                client_secret TEXT NOT NULL,
                refresh_token TEXT NOT NULL,
                enabled INTEGER NOT NULL DEFAULT 1,
                connected_at INTEGER NOT NULL,
                last_polled_at INTEGER,
                next_poll_at INTEGER NOT NULL DEFAULT 0,
                failures INTEGER NOT NULL DEFAULT 0,
                last_error TEXT,
                cursor TEXT
            );

            CREATE TABLE IF NOT EXISTS google_deliveries (
                provider TEXT NOT NULL REFERENCES google_connectors(provider) ON DELETE CASCADE,
                id TEXT NOT NULL,
                PRIMARY KEY (provider, id)
            );

            CREATE TABLE IF NOT EXISTS github_job_checks (
                job_id TEXT PRIMARY KEY REFERENCES jobs(id) ON DELETE CASCADE,
                app_id TEXT NOT NULL,
                check_id TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS quota_plans (
                id TEXT PRIMARY KEY,
                account TEXT NOT NULL,
                harness_id TEXT NOT NULL,
                period_json TEXT NOT NULL,
                limit_usd REAL NOT NULL,
                anchor_ms INTEGER NOT NULL,
                enabled INTEGER NOT NULL DEFAULT 1,
                created_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS remote_devices (
                id TEXT PRIMARY KEY,
                label TEXT NOT NULL,
                scope TEXT NOT NULL DEFAULT 'observer',
                token_hash TEXT NOT NULL,
                created_at INTEGER NOT NULL,
                last_seen_at INTEGER,
                revoked INTEGER NOT NULL DEFAULT 0
            );

            CREATE TABLE IF NOT EXISTS remote_pairings (
                code_hash TEXT PRIMARY KEY,
                scope TEXT NOT NULL,
                expires_at_ms INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS telegram_settings (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                bot_token TEXT NOT NULL DEFAULT '',
                secret_token TEXT NOT NULL DEFAULT '',
                allowed_chats_json TEXT NOT NULL DEFAULT '[]',
                enabled INTEGER NOT NULL DEFAULT 0
            );

            CREATE TABLE IF NOT EXISTS slack_settings (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                signing_secret TEXT NOT NULL DEFAULT '',
                bot_token TEXT NOT NULL DEFAULT '',
                bot_user_id TEXT NOT NULL DEFAULT '',
                allowed_channels_json TEXT NOT NULL DEFAULT '[]',
                command TEXT NOT NULL DEFAULT 'cogmint',
                mentions INTEGER NOT NULL DEFAULT 1,
                channel_messages INTEGER NOT NULL DEFAULT 0,
                slash_commands INTEGER NOT NULL DEFAULT 1,
                enabled INTEGER NOT NULL DEFAULT 0
            );

            CREATE TABLE IF NOT EXISTS github_settings (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                webhook_secret TEXT NOT NULL DEFAULT '',
                token TEXT NOT NULL DEFAULT '',
                bot_login TEXT NOT NULL DEFAULT '',
                allowed_repos_json TEXT NOT NULL DEFAULT '[]',
                command TEXT NOT NULL DEFAULT '/cogmint',
                issue_assigned INTEGER NOT NULL DEFAULT 1,
                issue_command INTEGER NOT NULL DEFAULT 1,
                pull_request_review INTEGER NOT NULL DEFAULT 1,
                enabled INTEGER NOT NULL DEFAULT 0
            );

            CREATE TABLE IF NOT EXISTS discord_settings (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                public_key TEXT NOT NULL DEFAULT '',
                allowed_channels_json TEXT NOT NULL DEFAULT '[]',
                command TEXT NOT NULL DEFAULT 'cogmint',
                slash_commands INTEGER NOT NULL DEFAULT 1,
                message_components INTEGER NOT NULL DEFAULT 1,
                enabled INTEGER NOT NULL DEFAULT 0
            );

            CREATE TABLE IF NOT EXISTS session_presets (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                harness_id TEXT NOT NULL,
                custom_args_json TEXT NOT NULL DEFAULT '[]',
                instructions TEXT NOT NULL DEFAULT '',
                worktree_mode TEXT NOT NULL DEFAULT 'none',
                accent_color TEXT NOT NULL DEFAULT '#64748B',
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS approval_policies (
                harness_id TEXT PRIMARY KEY,
                enabled INTEGER NOT NULL DEFAULT 0,
                rules_json TEXT NOT NULL DEFAULT '[]',
                updated_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS approval_events (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                pane_id TEXT NOT NULL,
                harness_id TEXT NOT NULL,
                prompt_preview TEXT NOT NULL,
                action TEXT NOT NULL,
                created_at INTEGER NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_approval_events_ts ON approval_events(created_at);

            CREATE TABLE IF NOT EXISTS usage_files (
                path TEXT PRIMARY KEY,
                harness_id TEXT NOT NULL,
                byte_offset INTEGER NOT NULL DEFAULT 0,
                mtime_ms INTEGER NOT NULL DEFAULT 0,
                evidence_indexed INTEGER NOT NULL DEFAULT 0
            );

            CREATE TABLE IF NOT EXISTS usage_records (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                harness_id TEXT NOT NULL,
                session_id TEXT NOT NULL,
                message_id TEXT NOT NULL,
                project_path TEXT,
                model_id TEXT NOT NULL,
                timestamp_ms INTEGER NOT NULL,
                input_tokens INTEGER NOT NULL DEFAULT 0,
                output_tokens INTEGER NOT NULL DEFAULT 0,
                cache_read_tokens INTEGER NOT NULL DEFAULT 0,
                cache_write_tokens INTEGER NOT NULL DEFAULT 0,
                UNIQUE(harness_id, session_id, message_id)
            );

            CREATE INDEX IF NOT EXISTS idx_usage_records_ts ON usage_records(timestamp_ms);
            CREATE INDEX IF NOT EXISTS idx_usage_records_harness ON usage_records(harness_id);

            CREATE TABLE IF NOT EXISTS loose_ends (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                harness_id TEXT NOT NULL,
                session_id TEXT NOT NULL,
                worktree_path TEXT NOT NULL,
                text TEXT NOT NULL,
                status TEXT NOT NULL DEFAULT 'open',
                created_at INTEGER NOT NULL,
                resolved_at INTEGER,
                UNIQUE(harness_id, session_id, text)
            );

            CREATE INDEX IF NOT EXISTS idx_loose_ends_status ON loose_ends(status);

            CREATE TABLE IF NOT EXISTS session_events (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                harness_id TEXT NOT NULL,
                session_id TEXT NOT NULL,
                event_key TEXT NOT NULL,
                kind TEXT NOT NULL,
                name TEXT NOT NULL,
                detail TEXT NOT NULL DEFAULT '',
                timestamp_ms INTEGER NOT NULL,
                UNIQUE(harness_id, session_id, event_key)
            );

            CREATE INDEX IF NOT EXISTS idx_session_events_ts ON session_events(timestamp_ms);
            CREATE INDEX IF NOT EXISTS idx_session_events_sid ON session_events(session_id);

            CREATE TABLE IF NOT EXISTS pricing_overrides (
                model_id TEXT PRIMARY KEY,
                provider TEXT NOT NULL,
                input_per_mtok REAL NOT NULL,
                output_per_mtok REAL NOT NULL,
                cache_read_per_mtok REAL NOT NULL,
                cache_write_per_mtok REAL NOT NULL
            );

            CREATE TABLE IF NOT EXISTS harness_auth_profiles (
                harness_id TEXT PRIMARY KEY,
                api_key TEXT,
                base_url TEXT,
                extra_env_json TEXT NOT NULL DEFAULT '{}',
                use_custom_env INTEGER NOT NULL DEFAULT 0,
                env_mode TEXT NOT NULL DEFAULT 'inject'
            );
            ",
        )?;
        // Non-destructive migration for existing DBs created before icon_id column existed
        let _ = conn.execute("ALTER TABLE custom_harnesses ADD COLUMN icon_id TEXT", []);
        let has_connector_provenance: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('webhook_deliveries') WHERE name = 'connector')",
            [],
            |row| row.get(0),
        )?;
        if !has_connector_provenance {
            conn.execute(
                "ALTER TABLE webhook_deliveries ADD COLUMN connector INTEGER NOT NULL DEFAULT 0",
                [],
            )?;
        }
        let has_template_provenance: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('webhook_deliveries') WHERE name = 'template_only')",
            [],
            |row| row.get(0),
        )?;
        if !has_template_provenance {
            conn.execute(
                "ALTER TABLE webhook_deliveries ADD COLUMN template_only INTEGER NOT NULL DEFAULT 0",
                [],
            )?;
        }
        let has_job_reply_status: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('jobs') WHERE name = 'reply_status')",
            [],
            |row| row.get(0),
        )?;
        if !has_job_reply_status {
            conn.execute("ALTER TABLE jobs ADD COLUMN reply_status TEXT", [])?;
        }
        let has_job_reply_summary: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('jobs') WHERE name = 'reply_summary')",
            [],
            |row| row.get(0),
        )?;
        if !has_job_reply_summary {
            conn.execute("ALTER TABLE jobs ADD COLUMN reply_summary TEXT", [])?;
        }
        // Reply tokens were added after the connector settings tables shipped.
        let has_slack_bot_token: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('slack_settings') WHERE name = 'bot_token')",
            [],
            |row| row.get(0),
        )?;
        if !has_slack_bot_token {
            conn.execute(
                "ALTER TABLE slack_settings ADD COLUMN bot_token TEXT NOT NULL DEFAULT ''",
                [],
            )?;
        }
        let has_github_token: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('github_settings') WHERE name = 'token')",
            [],
            |row| row.get(0),
        )?;
        if !has_github_token {
            conn.execute(
                "ALTER TABLE github_settings ADD COLUMN token TEXT NOT NULL DEFAULT ''",
                [],
            )?;
        }
        for column in ["app_id", "app_private_key"] {
            let exists: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_info('github_settings') WHERE name = ?1)",
                [column],
                |row| row.get(0),
            )?;
            if !exists {
                conn.execute(
                    &format!("ALTER TABLE github_settings ADD COLUMN {column} TEXT NOT NULL DEFAULT ''"),
                    [],
                )?;
            }
        }
        let has_body_digest: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('webhook_deliveries') WHERE name = 'body_digest')",
            [],
            |row| row.get(0),
        )?;
        if !has_body_digest {
            conn.execute("ALTER TABLE webhook_deliveries ADD COLUMN body_digest BLOB", [])?;
        }
        conn.execute(
            "CREATE UNIQUE INDEX IF NOT EXISTS idx_webhook_deliveries_body_digest
             ON webhook_deliveries (source, body_digest) WHERE body_digest IS NOT NULL",
            [],
        )?;
        conn.execute_batch(
            "UPDATE webhook_deliveries SET connector = 1
             WHERE connector = 0 AND source = 'github' AND body_digest IS NOT NULL AND template_only = 0;

             UPDATE jobs SET intent_json = json_set(intent_json, '$.replyTo', 'github')
             WHERE CASE WHEN json_valid(intent_json) THEN
                 json_extract(intent_json, '$.source') = 'webhook:github'
                 AND json_extract(intent_json, '$.replyTo') IS NULL
                 AND EXISTS (
                     SELECT 1 FROM webhook_deliveries
                     WHERE id = json_extract(jobs.intent_json, '$.deliveryId')
                       AND source = 'github' AND body_digest IS NOT NULL AND connector = 1
                 )
             ELSE 0 END;",
        )?;
        let has_evidence_indexed: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('usage_files') WHERE name = 'evidence_indexed')",
            [],
            |row| row.get(0),
        )?;
        if !has_evidence_indexed {
            conn.execute(
                "ALTER TABLE usage_files ADD COLUMN evidence_indexed INTEGER NOT NULL DEFAULT 0",
                [],
            )?;
        }
        let has_env_mode: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('harness_auth_profiles') WHERE name = 'env_mode')",
            [],
            |row| row.get(0),
        )?;
        if !has_env_mode {
            conn.execute(
                "ALTER TABLE harness_auth_profiles ADD COLUMN env_mode TEXT NOT NULL DEFAULT 'inject'",
                [],
            )?;
        }
        let has_attention_state: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('panes') WHERE name = 'attention_state')",
            [],
            |row| row.get(0),
        )?;
        if !has_attention_state {
            conn.execute("ALTER TABLE panes ADD COLUMN attention_state TEXT", [])?;
        }
        let has_shell_profile: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('panes') WHERE name = 'shell_profile')",
            [],
            |row| row.get(0),
        )?;
        if !has_shell_profile {
            conn.execute("ALTER TABLE panes ADD COLUMN shell_profile TEXT", [])?;
        }
        Ok(())
    }
}

#[cfg(unix)]
fn prepare_private_database(path: &Path) -> std::io::Result<()> {
    use std::fs::{self, DirBuilder, OpenOptions, Permissions};
    use std::io::ErrorKind;

    static PREPARE: Mutex<()> = Mutex::new(());
    let _prepare = PREPARE
        .lock()
        .map_err(|_| std::io::Error::other("Database permission setup lock poisoned"))?;
    if let Some(parent) = path.parent() {
        DirBuilder::new().recursive(true).mode(0o700).create(parent)?;
    }
    let private = Permissions::from_mode(0o600);
    // Closing another descriptor for a live SQLite file releases this process's fcntl locks.
    match fs::set_permissions(path, private.clone()) {
        Ok(()) => {}
        Err(error) if error.kind() == ErrorKind::NotFound => {
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(path)
            {
                Ok(file) => drop(file),
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
            fs::set_permissions(path, private.clone())?;
        }
        Err(error) => return Err(error),
    }
    for suffix in ["-wal", "-shm"] {
        let mut sidecar = path.as_os_str().to_os_string();
        sidecar.push(suffix);
        match fs::set_permissions(sidecar, private.clone()) {
            Ok(()) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

#[cfg(all(test, unix))]
mod permission_tests {
    use super::*;
    use std::fs;

    #[test]
    fn database_open_protects_new_and_existing_sqlite_files() {
        let root = tempfile::tempdir().unwrap();
        let app_data = root.path().join("cogmint");
        let db_path = app_data.join("cogmint.db");
        let mode = |path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        let db = Database::open(&db_path).unwrap();
        assert_eq!(mode(&app_data), 0o700);
        let files = [
            db_path.clone(),
            app_data.join("cogmint.db-wal"),
            app_data.join("cogmint.db-shm"),
        ];
        for file in &files {
            assert_eq!(mode(file), 0o600);
            fs::set_permissions(file, fs::Permissions::from_mode(0o644)).unwrap();
        }
        let reopened = Database::open(&db_path).unwrap();
        for file in &files {
            assert_eq!(mode(file), 0o600);
        }
        drop((reopened, db));
    }

    #[test]
    fn permission_setup_preserves_live_sqlite_locks() {
        const PROBE_PATH: &str = "COGMINT_TEST_SQLITE_LOCK_PATH";
        if let Some(path) = std::env::var_os(PROBE_PATH) {
            let conn = Connection::open(path).unwrap();
            conn.busy_timeout(std::time::Duration::ZERO).unwrap();
            let mode =
                conn.query_row("PRAGMA journal_mode = DELETE", [], |row| row.get::<_, String>(0));
            assert!(
                matches!(
                    &mode,
                    Err(rusqlite::Error::SqliteFailure(error, _))
                        if error.code == rusqlite::ErrorCode::DatabaseBusy
                ),
                "SQLite changed the journal mode while another process held the DB: {mode:?}"
            );
            return;
        }

        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("cogmint.db");
        let _db = Database::open(&path).unwrap();
        prepare_private_database(&path).unwrap();
        let probe = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "db::permission_tests::permission_setup_preserves_live_sqlite_locks",
            ])
            .env(PROBE_PATH, &path)
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&probe.stdout);
        assert!(probe.status.success() && stdout.contains("1 passed"), "{stdout}");
    }
}
