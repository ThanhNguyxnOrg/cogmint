use crate::db::Database;
use crate::error::AppResult;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

/// One "left undone" item parsed from an agent's final message.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LooseEndRecord {
    pub id: i64,
    pub harness_id: String,
    pub session_id: String,
    pub worktree_path: String,
    pub text: String,
    /// "open" | "acknowledged" | "force_dismissed"
    pub status: String,
    pub created_at: i64,
    pub resolved_at: Option<i64>,
}

impl Database {
    pub fn insert_loose_ends(&self, items: &[LooseEndRecord]) -> AppResult<usize> {
        if items.is_empty() {
            return Ok(0);
        }
        let conn = self.lock_conn()?;
        let mut inserted = 0usize;
        for it in items {
            inserted += conn.execute(
                "INSERT OR IGNORE INTO loose_ends
                    (harness_id, session_id, worktree_path, text, status, created_at)
                 VALUES (?1, ?2, ?3, ?4, 'open', ?5)",
                params![
                    it.harness_id,
                    it.session_id,
                    it.worktree_path,
                    it.text,
                    it.created_at
                ],
            )?;
        }
        Ok(inserted)
    }

    pub fn list_loose_ends(&self, status: Option<&str>) -> AppResult<Vec<LooseEndRecord>> {
        let conn = self.lock_conn()?;
        let map_row = |row: &rusqlite::Row<'_>| {
            Ok(LooseEndRecord {
                id: row.get(0)?,
                harness_id: row.get(1)?,
                session_id: row.get(2)?,
                worktree_path: row.get(3)?,
                text: row.get(4)?,
                status: row.get(5)?,
                created_at: row.get(6)?,
                resolved_at: row.get(7)?,
            })
        };
        let out = match status {
            Some("open") => {
                let mut stmt = conn.prepare(
                    "SELECT id, harness_id, session_id, worktree_path, text, status, created_at, resolved_at
                     FROM loose_ends WHERE status = 'open' ORDER BY id DESC",
                )?;
                let rows = stmt.query_map([], map_row)?;
                rows.collect::<Result<Vec<_>, _>>()?
            }
            Some(st) => {
                let mut stmt = conn.prepare(
                    "SELECT id, harness_id, session_id, worktree_path, text, status, created_at, resolved_at
                     FROM loose_ends WHERE status = ?1 ORDER BY id DESC LIMIT 200",
                )?;
                let rows = stmt.query_map(params![st], map_row)?;
                rows.collect::<Result<Vec<_>, _>>()?
            }
            None => {
                let mut stmt = conn.prepare(
                    "SELECT id, harness_id, session_id, worktree_path, text, status, created_at, resolved_at
                     FROM loose_ends ORDER BY id DESC LIMIT 200",
                )?;
                let rows = stmt.query_map([], map_row)?;
                rows.collect::<Result<Vec<_>, _>>()?
            }
        };
        Ok(out)
    }

    /// Open loose ends that must block removing this exact worktree.
    pub fn open_loose_ends_for_path(&self, worktree_path: &str) -> AppResult<Vec<LooseEndRecord>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, harness_id, session_id, worktree_path, text, status, created_at, resolved_at
             FROM loose_ends WHERE worktree_path = ?1 AND status = 'open' ORDER BY id",
        )?;
        let rows = stmt.query_map(params![worktree_path], |row| {
            Ok(LooseEndRecord {
                id: row.get(0)?,
                harness_id: row.get(1)?,
                session_id: row.get(2)?,
                worktree_path: row.get(3)?,
                text: row.get(4)?,
                status: row.get(5)?,
                created_at: row.get(6)?,
                resolved_at: row.get(7)?,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn resolve_loose_end(&self, id: i64, status: &str) -> AppResult<()> {
        let conn = self.lock_conn()?;
        let now = chrono::Utc::now().timestamp_millis();
        conn.execute(
            "UPDATE loose_ends SET status = ?1, resolved_at = ?2 WHERE id = ?3",
            params![status, now, id],
        )?;
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StoredUsageRecord {
    pub harness_id: String,
    pub session_id: String,
    pub message_id: String,
    pub project_path: Option<String>,
    pub model_id: String,
    pub timestamp_ms: i64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
}

/// One observable thing an agent did inside a session (tool call, file touch,
/// prompt). Derived from the same local logs the usage scanners already read —
/// zero telemetry, zero mock data.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SessionEventRecord {
    pub harness_id: String,
    pub session_id: String,
    /// Dedupe key: the CLI's own tool_use id (or line id). UNIQUE per session.
    pub event_key: String,
    /// "tool" | "file" | "prompt" | "exit"
    pub kind: String,
    /// Tool name / file name / one-line label.
    pub name: String,
    /// Primary target: file path, command, pattern…
    pub detail: String,
    pub timestamp_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PricingOverrideRecord {
    pub model_id: String,
    pub provider: String,
    pub input_per_mtok: f64,
    pub output_per_mtok: f64,
    pub cache_read_per_mtok: f64,
    pub cache_write_per_mtok: f64,
}

impl Database {
    pub fn get_usage_file_offset(&self, path: &str) -> AppResult<Option<(u64, i64, bool)>> {
        let conn = self.lock_conn()?;
        let res = conn
            .query_row(
                "SELECT byte_offset, mtime_ms, evidence_indexed FROM usage_files WHERE path = ?1",
                params![path],
                |row| Ok((row.get::<_, i64>(0)? as u64, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        Ok(res)
    }

    pub fn set_usage_file_offset(
        &self,
        path: &str,
        harness_id: &str,
        byte_offset: u64,
        mtime_ms: i64,
    ) -> AppResult<()> {
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO usage_files (path, harness_id, byte_offset, mtime_ms, evidence_indexed)
             VALUES (?1, ?2, ?3, ?4, 1)
             ON CONFLICT(path) DO UPDATE SET
               byte_offset = excluded.byte_offset,
               mtime_ms = excluded.mtime_ms,
               evidence_indexed = excluded.evidence_indexed",
            params![path, harness_id, byte_offset as i64, mtime_ms],
        )?;
        Ok(())
    }

    pub fn insert_usage_records(&self, records: &[StoredUsageRecord]) -> AppResult<()> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO usage_records (
                    harness_id, session_id, message_id, project_path, model_id,
                    timestamp_ms, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                 ON CONFLICT(harness_id, session_id, message_id) DO UPDATE SET
                    model_id = excluded.model_id,
                    timestamp_ms = excluded.timestamp_ms,
                    input_tokens = excluded.input_tokens,
                    output_tokens = excluded.output_tokens,
                    cache_read_tokens = excluded.cache_read_tokens,
                    cache_write_tokens = excluded.cache_write_tokens
                 WHERE excluded.harness_id != 'codex'
                    OR excluded.message_id NOT GLOB 'codex-total-*'",
            )?;
            for rec in records {
                stmt.execute(params![
                    rec.harness_id,
                    rec.session_id,
                    rec.message_id,
                    rec.project_path,
                    rec.model_id,
                    rec.timestamp_ms,
                    rec.input_tokens as i64,
                    rec.output_tokens as i64,
                    rec.cache_read_tokens as i64,
                    rec.cache_write_tokens as i64,
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn migrate_codex_usage_session_id(&self, stem: &str, session_id: &str) -> AppResult<()> {
        if stem == session_id {
            return Ok(());
        }
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;
        tx.execute(
            "UPDATE OR IGNORE usage_records SET session_id = ?2
             WHERE harness_id = 'codex' AND session_id = ?1",
            params![stem, session_id],
        )?;
        tx.execute(
            "DELETE FROM usage_records WHERE harness_id = 'codex' AND session_id = ?1",
            params![stem],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn query_usage_records(&self, since_ms: i64) -> AppResult<Vec<StoredUsageRecord>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT harness_id, session_id, message_id, project_path, model_id,
                    timestamp_ms, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens
             FROM usage_records
             WHERE timestamp_ms >= ?1
             ORDER BY timestamp_ms ASC",
        )?;
        let rows = stmt.query_map(params![since_ms], |row| {
            Ok(StoredUsageRecord {
                harness_id: row.get(0)?,
                session_id: row.get(1)?,
                message_id: row.get(2)?,
                project_path: row.get(3)?,
                model_id: row.get(4)?,
                timestamp_ms: row.get(5)?,
                input_tokens: row.get::<_, i64>(6)?.max(0) as u64,
                output_tokens: row.get::<_, i64>(7)?.max(0) as u64,
                cache_read_tokens: row.get::<_, i64>(8)?.max(0) as u64,
                cache_write_tokens: row.get::<_, i64>(9)?.max(0) as u64,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn insert_session_events(&self, events: &[SessionEventRecord]) -> AppResult<usize> {
        if events.is_empty() {
            return Ok(0);
        }
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;
        let mut inserted = 0usize;
        {
            let mut stmt = tx.prepare(
                "INSERT OR IGNORE INTO session_events
                    (harness_id, session_id, event_key, kind, name, detail, timestamp_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            )?;
            for ev in events {
                inserted += stmt.execute(params![
                    ev.harness_id,
                    ev.session_id,
                    ev.event_key,
                    ev.kind,
                    ev.name,
                    ev.detail,
                    ev.timestamp_ms
                ])?;
            }
        }
        tx.commit()?;
        Ok(inserted)
    }

    /// Audit trail: newest first, optionally filtered by session and harness.
    pub fn query_session_events(
        &self,
        session_id: Option<&str>,
        harness_id: Option<&str>,
        limit: i64,
    ) -> AppResult<Vec<SessionEventRecord>> {
        let conn = self.lock_conn()?;
        let map_row = |row: &rusqlite::Row<'_>| {
            Ok(SessionEventRecord {
                harness_id: row.get(0)?,
                session_id: row.get(1)?,
                event_key: row.get(2)?,
                kind: row.get(3)?,
                name: row.get(4)?,
                detail: row.get(5)?,
                timestamp_ms: row.get(6)?,
            })
        };
        let filter = match (session_id, harness_id) {
            (Some(_), Some(_)) => "WHERE session_id = ?1 AND harness_id = ?2",
            (Some(_), None) => "WHERE session_id = ?1",
            (None, Some(_)) => "WHERE harness_id = ?2",
            (None, None) => "",
        };
        let mut stmt = conn.prepare(&format!(
            "SELECT harness_id, session_id, event_key, kind, name, detail, timestamp_ms
             FROM session_events {filter}
             ORDER BY timestamp_ms DESC, id DESC LIMIT ?3"
        ))?;
        let rows = stmt.query_map(params![session_id, harness_id, limit.max(1)], map_row)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn upsert_pricing_override(&self, rec: &PricingOverrideRecord) -> AppResult<()> {
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO pricing_overrides (model_id, provider, input_per_mtok, output_per_mtok, cache_read_per_mtok, cache_write_per_mtok)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(model_id) DO UPDATE SET
               provider = excluded.provider,
               input_per_mtok = excluded.input_per_mtok,
               output_per_mtok = excluded.output_per_mtok,
               cache_read_per_mtok = excluded.cache_read_per_mtok,
               cache_write_per_mtok = excluded.cache_write_per_mtok",
            params![
                rec.model_id,
                rec.provider,
                rec.input_per_mtok,
                rec.output_per_mtok,
                rec.cache_read_per_mtok,
                rec.cache_write_per_mtok,
            ],
        )?;
        Ok(())
    }

    pub fn list_pricing_overrides(&self) -> AppResult<Vec<PricingOverrideRecord>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT model_id, provider, input_per_mtok, output_per_mtok, cache_read_per_mtok, cache_write_per_mtok
             FROM pricing_overrides",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(PricingOverrideRecord {
                model_id: row.get(0)?,
                provider: row.get(1)?,
                input_per_mtok: row.get(2)?,
                output_per_mtok: row.get(3)?,
                cache_read_per_mtok: row.get(4)?,
                cache_write_per_mtok: row.get(5)?,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_includes_open_items_older_than_two_hundred_other_rows() {
        let db = Database::open_in_memory().unwrap();
        let items: Vec<_> = (0..202)
            .map(|i| LooseEndRecord {
                id: 0,
                harness_id: "claude".into(),
                session_id: "session".into(),
                worktree_path: "/worktree".into(),
                text: format!("task {i}"),
                status: "open".into(),
                created_at: i,
                resolved_at: None,
            })
            .collect();
        db.insert_loose_ends(&items).unwrap();
        let open = db.list_loose_ends(Some("open")).unwrap();
        assert_eq!(open.len(), 202);
        assert_eq!(open.last().unwrap().text, "task 0");
    }

    #[test]
    fn test_usage_record_deduplicates_by_harness_and_message_id() {
        let db = Database::open_in_memory().unwrap();
        let rec1 = StoredUsageRecord {
            harness_id: "claude".into(),
            session_id: "sess-1".into(),
            message_id: "msg-42".into(),
            project_path: Some("/repo".into()),
            model_id: "claude-sonnet-4-5".into(),
            timestamp_ms: 1_700_000_000_000,
            input_tokens: 1_000,
            output_tokens: 200,
            cache_read_tokens: 500,
            cache_write_tokens: 0,
        };
        let mut rec2 = rec1.clone();
        rec2.output_tokens = 450;

        db.insert_usage_records(&[rec1]).unwrap();
        db.insert_usage_records(&[rec2.clone()]).unwrap();

        let all = db.query_usage_records(0).unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].output_tokens, 450);
    }
}
