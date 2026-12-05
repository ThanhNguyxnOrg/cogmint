pub mod parsers;
pub mod pricing;

use crate::db::Database;
use crate::error::AppResult;
use crate::usage::parsers::claude::parse_claude_jsonl_incremental;
use crate::usage::parsers::codex::{
    codex_rollout_session_id, codex_rollout_stem, parse_codex_jsonl_incremental,
};
use crate::usage::parsers::opencode::parse_opencode_logs;
use crate::usage::parsers::EvidenceBatch;
use crate::usage::pricing::PricingCatalog;
use chrono::{DateTime, Datelike, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HarnessUsage {
    pub harness_id: String,
    pub cost_usd: f64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub message_count: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ModelUsage {
    pub model_id: String,
    pub cost_usd: f64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DailySpend {
    pub date: String,
    pub cost_usd: f64,
    pub by_harness: BTreeMap<String, f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UsageSummary {
    pub total_cost_usd: f64,
    pub month_to_date_usd: f64,
    pub total_input_tokens: u64,
    pub total_output_tokens: u64,
    pub total_cache_read_tokens: u64,
    pub total_cache_write_tokens: u64,
    pub by_harness: Vec<HarnessUsage>,
    pub by_model: Vec<ModelUsage>,
    pub by_day: Vec<DailySpend>,
    pub pricing_updated_at: String,
}

fn file_mtime_ms(metadata: &std::fs::Metadata) -> i64 {
    metadata
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn collect_jsonl_files(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth == 0 || !dir.exists() {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            collect_jsonl_files(&p, depth - 1, out);
        } else if p.extension().and_then(|e| e.to_str()) == Some("jsonl") {
            out.push(p);
        }
    }
}

type EvidenceParser = fn(&Path, u64) -> AppResult<EvidenceBatch>;

fn scan_evidence_file(
    db: &Database,
    file: &Path,
    harness: &str,
    parse: EvidenceParser,
) -> AppResult<()> {
    let path = file.to_string_lossy();
    let Ok(metadata) = file.metadata() else {
        return Ok(());
    };
    let mtime = file_mtime_ms(&metadata);
    let previous = db.get_usage_file_offset(&path)?;
    let (offset, previous_mtime, evidence_indexed) = previous.unwrap_or((0, 0, false));
    let unchanged = previous.is_some() && mtime == previous_mtime && metadata.len() == offset;
    if unchanged && evidence_indexed {
        return Ok(());
    }
    let (records, mut events, new_offset) = if unchanged {
        (Vec::new(), Vec::new(), offset)
    } else {
        let Ok(batch) = parse(file, offset) else {
            return Ok(());
        };
        batch
    };
    if !evidence_indexed && (offset != 0 || unchanged) {
        // Backfill evidence only; old usage IDs can depend on the original scan offset.
        let Ok((_, history, _)) = parse(file, 0) else {
            return Ok(());
        };
        events = history;
    }
    if !evidence_indexed && previous.is_some() && harness == "codex" {
        let session_id = codex_rollout_session_id(file);
        let stem = codex_rollout_stem(file);
        db.migrate_codex_usage_session_id(stem, &session_id)?;
    }
    if !records.is_empty() {
        db.insert_usage_records(&records)?;
    }
    db.insert_session_events(&events)?;
    db.set_usage_file_offset(&path, harness, new_offset, mtime)
}

/// Incrementally scans Claude Code, Codex, and OpenCode local log directories into SQLite cache.
pub fn scan_local_logs_into_db(db: &Database, home_dir: &Path) -> AppResult<()> {
    // 1. Claude Code (~/.claude/projects/**/*.jsonl)
    let mut claude_files = Vec::new();
    collect_jsonl_files(&home_dir.join(".claude").join("projects"), 3, &mut claude_files);
    for file in claude_files {
        scan_evidence_file(db, &file, "claude", parse_claude_jsonl_incremental)?;
    }

    // 2. Codex (~/.codex/sessions/**/*.jsonl)
    let mut codex_files = Vec::new();
    collect_jsonl_files(&home_dir.join(".codex").join("sessions"), 4, &mut codex_files);
    for file in codex_files {
        scan_evidence_file(db, &file, "codex", parse_codex_jsonl_incremental)?;
    }

    // 3. OpenCode (~/.local/share/opencode/storage/message)
    let opencode_dir = home_dir
        .join(".local")
        .join("share")
        .join("opencode")
        .join("storage")
        .join("message");
    if opencode_dir.exists() {
        if let Ok(recs) = parse_opencode_logs(&opencode_dir) {
            if !recs.is_empty() {
                db.insert_usage_records(&recs)?;
            }
        }
    }

    Ok(())
}

/// One session's real cost + what it touched. Derived, never a second DB.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SessionAttribution {
    pub harness_id: String,
    pub session_id: String,
    pub cost_usd: f64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub message_count: u64,
    /// Tool names seen in this session (from the evidence ledger).
    pub tools: Vec<String>,
    pub first_seen_ms: i64,
    pub last_seen_ms: i64,
}

/// Groups usage records by (harness, session) and attaches the tool names the
/// evidence ledger recorded for the same session.
pub fn attribute_usage_by_session(
    db: &Database,
    catalog: &PricingCatalog,
    days: u32,
) -> AppResult<Vec<SessionAttribution>> {
    let now_ms = Utc::now().timestamp_millis();
    let window_ms = (days.max(1) as i64) * 86_400_000;
    let records = db.query_usage_records(now_ms.saturating_sub(window_ms))?;

    let mut map: BTreeMap<(String, String), SessionAttribution> = BTreeMap::new();
    for rec in records {
        let cost = catalog.compute_cost(&rec);
        let key = (rec.harness_id.clone(), rec.session_id.clone());
        let entry = map.entry(key).or_insert_with(|| SessionAttribution {
            harness_id: rec.harness_id.clone(),
            session_id: rec.session_id.clone(),
            cost_usd: 0.0,
            input_tokens: 0,
            output_tokens: 0,
            message_count: 0,
            tools: Vec::new(),
            first_seen_ms: rec.timestamp_ms,
            last_seen_ms: rec.timestamp_ms,
        });
        entry.cost_usd += cost;
        entry.input_tokens += rec.input_tokens;
        entry.output_tokens += rec.output_tokens;
        entry.message_count += 1;
        entry.first_seen_ms = entry.first_seen_ms.min(rec.timestamp_ms);
        entry.last_seen_ms = entry.last_seen_ms.max(rec.timestamp_ms);
    }

    // Attach the tools each session actually used (bounded per session).
    for entry in map.values_mut() {
        if let Ok(events) =
            db.query_session_events(Some(&entry.session_id), Some(&entry.harness_id), 200)
        {
            let mut seen: Vec<String> = Vec::new();
            for ev in events.iter().filter(|e| e.kind == "tool") {
                if !seen.contains(&ev.name) {
                    seen.push(ev.name.clone());
                }
                if seen.len() >= 12 {
                    break;
                }
            }
            entry.tools = seen;
        }
    }

    let mut out: Vec<SessionAttribution> = map.into_values().collect();
    out.sort_by(|a, b| b.cost_usd.total_cmp(&a.cost_usd));
    Ok(out)
}

/// Aggregates real usage records from SQLite for the last `days` days. Returns zero/empty with NO mock data.
pub fn aggregate_usage(
    db: &Database,
    catalog: &PricingCatalog,
    days: u32,
) -> AppResult<UsageSummary> {
    aggregate_usage_at(db, catalog, days, Utc::now())
}

fn aggregate_usage_at(
    db: &Database,
    catalog: &PricingCatalog,
    days: u32,
    now: DateTime<Utc>,
) -> AppResult<UsageSummary> {
    let now_ms = now.timestamp_millis();
    let month_start_ms = Utc
        .with_ymd_and_hms(now.year(), now.month(), 1, 0, 0, 0)
        .single()
        .expect("valid UTC month start")
        .timestamp_millis();
    let window_ms = (days.max(1) as i64) * 86_400_000;
    let since_ms = now_ms.saturating_sub(window_ms);

    let records = db.query_usage_records(since_ms.min(month_start_ms))?;

    let mut total_cost = 0.0;
    let mut month_to_date_usd = 0.0;
    let mut total_in = 0u64;
    let mut total_out = 0u64;
    let mut total_cr = 0u64;
    let mut total_cw = 0u64;

    let mut harness_map: BTreeMap<String, HarnessUsage> = BTreeMap::new();
    let mut model_map: BTreeMap<String, ModelUsage> = BTreeMap::new();
    let mut day_map: BTreeMap<String, DailySpend> = BTreeMap::new();

    for rec in records {
        let cost = catalog.compute_cost(&rec);
        if (month_start_ms..=now_ms).contains(&rec.timestamp_ms) {
            month_to_date_usd += cost;
        }
        if rec.timestamp_ms < since_ms {
            continue;
        }
        total_cost += cost;
        total_in += rec.input_tokens;
        total_out += rec.output_tokens;
        total_cr += rec.cache_read_tokens;
        total_cw += rec.cache_write_tokens;

        let h = harness_map
            .entry(rec.harness_id.clone())
            .or_insert_with(|| HarnessUsage {
                harness_id: rec.harness_id.clone(),
                cost_usd: 0.0,
                input_tokens: 0,
                output_tokens: 0,
                cache_read_tokens: 0,
                cache_write_tokens: 0,
                message_count: 0,
            });
        h.cost_usd += cost;
        h.input_tokens += rec.input_tokens;
        h.output_tokens += rec.output_tokens;
        h.cache_read_tokens += rec.cache_read_tokens;
        h.cache_write_tokens += rec.cache_write_tokens;
        h.message_count += 1;

        let m = model_map
            .entry(rec.model_id.clone())
            .or_insert_with(|| ModelUsage {
                model_id: rec.model_id.clone(),
                cost_usd: 0.0,
                input_tokens: 0,
                output_tokens: 0,
                cache_read_tokens: 0,
                cache_write_tokens: 0,
            });
        m.cost_usd += cost;
        m.input_tokens += rec.input_tokens;
        m.output_tokens += rec.output_tokens;
        m.cache_read_tokens += rec.cache_read_tokens;
        m.cache_write_tokens += rec.cache_write_tokens;

        let date = Utc
            .timestamp_millis_opt(rec.timestamp_ms)
            .single()
            .unwrap_or_else(Utc::now)
            .format("%Y-%m-%d")
            .to_string();
        let d = day_map.entry(date.clone()).or_insert_with(|| DailySpend {
            date,
            cost_usd: 0.0,
            by_harness: BTreeMap::new(),
        });
        d.cost_usd += cost;
        *d.by_harness.entry(rec.harness_id).or_insert(0.0) += cost;
    }

    let mut by_harness: Vec<_> = harness_map.into_values().collect();
    by_harness.sort_by(|a, b| b.cost_usd.total_cmp(&a.cost_usd));

    let mut by_model: Vec<_> = model_map.into_values().collect();
    by_model.sort_by(|a, b| b.cost_usd.total_cmp(&a.cost_usd));

    let by_day: Vec<_> = day_map.into_values().collect();

    Ok(UsageSummary {
        total_cost_usd: total_cost,
        month_to_date_usd,
        total_input_tokens: total_in,
        total_output_tokens: total_out,
        total_cache_read_tokens: total_cr,
        total_cache_write_tokens: total_cw,
        by_harness,
        by_model,
        by_day,
        pricing_updated_at: catalog.updated_at.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::StoredUsageRecord;

    #[test]
    fn test_upgrade_backfills_events_without_replaying_historical_usage() {
        use std::io::Write;

        let home = tempfile::tempdir().unwrap();
        let session_id = "0b1c2d3e-4567-4a89-abcd-0123456789ab";
        let claude = home
            .path()
            .join(".claude")
            .join("projects")
            .join("repo")
            .join(format!("{session_id}.jsonl"));
        let codex = home.path().join(".codex").join("sessions").join("shared.jsonl");
        std::fs::create_dir_all(claude.parent().unwrap()).unwrap();
        std::fs::create_dir_all(codex.parent().unwrap()).unwrap();
        let db_path = home.path().join("test.db");
        let legacy = rusqlite::Connection::open(&db_path).unwrap();
        legacy
            .execute_batch(
                "CREATE TABLE usage_files (
                    path TEXT PRIMARY KEY, harness_id TEXT NOT NULL,
                    byte_offset INTEGER NOT NULL, mtime_ms INTEGER NOT NULL
                );",
            )
            .unwrap();
        for (path, harness, line) in [
            (
                &claude,
                "claude",
                r#"{"message":{"content":[{"type":"tool_use","name":"Edit"}],"usage":{"input_tokens":100}}}"#,
            ),
            (
                &codex,
                "codex",
                r#"{"type":"response_item","payload":{"type":"function_call","name":"shell","arguments":"{}","call_id":"a"},"usage":{"input_tokens":100}}"#,
            ),
        ] {
            let header = if harness == "codex" {
                format!("{{\"type\":\"session_meta\",\"payload\":{{\"id\":\"{session_id}\"}}}}\n")
            } else {
                String::new()
            };
            std::fs::write(path, format!("{header}{line}\n")).unwrap();
            let metadata = path.metadata().unwrap();
            legacy
                .execute(
                    "INSERT INTO usage_files VALUES (?1, ?2, ?3, ?4)",
                    rusqlite::params![
                        path.to_string_lossy(),
                        harness,
                        metadata.len() as i64,
                        file_mtime_ms(&metadata)
                    ],
                )
                .unwrap();
        }
        drop(legacy);
        let db = Database::open(&db_path).unwrap();
        let now = Utc::now().timestamp_millis();
        for (harness, model) in [("claude", "claude-sonnet-4-5"), ("codex", "gpt-5-codex")] {
            db.insert_usage_records(&[StoredUsageRecord {
                harness_id: harness.into(),
                session_id: if harness == "codex" { "shared" } else { session_id }.into(),
                message_id: "from-an-earlier-incremental-read".into(),
                project_path: None,
                model_id: model.into(),
                timestamp_ms: now,
                input_tokens: 100,
                output_tokens: 0,
                cache_read_tokens: 0,
                cache_write_tokens: 0,
            }])
            .unwrap();
        }
        assert!(db.query_session_events(None, None, 10).unwrap().is_empty());
        let mut log = std::fs::OpenOptions::new().append(true).open(&codex).unwrap();
        log.write_all(
            concat!(
                r#"{"type":"response_item","payload":{"type":"function_call","name":"search","arguments":"{}"},"usage":{"input_tokens":50}}"#,
                "\n"
            )
            .as_bytes(),
        )
        .unwrap();

        scan_local_logs_into_db(&db, home.path()).unwrap();
        scan_local_logs_into_db(&db, home.path()).unwrap();

        assert_eq!(db.query_session_events(None, None, 10).unwrap().len(), 3);
        assert_eq!(db.query_usage_records(0).unwrap().len(), 3);
        for path in [&claude, &codex] {
            let (offset, _, indexed) = db
                .get_usage_file_offset(&path.to_string_lossy())
                .unwrap()
                .unwrap();
            assert!(indexed);
            assert_eq!(offset, path.metadata().unwrap().len());
        }

        let rows = attribute_usage_by_session(&db, &PricingCatalog::bundled(), 30).unwrap();
        assert_eq!(rows.len(), 2);
        let claude = rows.iter().find(|row| row.harness_id == "claude").unwrap();
        let codex = rows.iter().find(|row| row.harness_id == "codex").unwrap();
        assert_eq!(claude.session_id, session_id);
        assert_eq!(codex.session_id, session_id);
        let filtered_events = db.query_session_events(Some(session_id), Some("codex"), 10).unwrap();
        assert_eq!(filtered_events.len(), 2);
        assert_eq!(claude.tools, ["Edit"]);
        assert_eq!(claude.message_count, 1);
        assert!(claude.cost_usd > 0.0);
        assert!(codex.tools.iter().any(|tool| tool == "shell"));
        assert!(codex.tools.iter().any(|tool| tool == "search"));
        assert_eq!(codex.tools.len(), 2);
        assert_eq!(codex.message_count, 2);
        assert!(codex.cost_usd > 0.0);
    }

    #[test]
    fn test_month_to_date_includes_first_day_outside_rolling_window() {
        let db = Database::open_in_memory().unwrap();
        for (day, timestamp, input_tokens) in [
            ("prior", "2026-12-31T23:59:59Z", 4_000_000),
            ("first", "2027-01-01T00:00:00Z", 1_000_000),
            ("last", "2027-01-31T08:00:00Z", 2_000_000),
        ] {
            db.insert_usage_records(&[StoredUsageRecord {
                harness_id: "claude".into(),
                session_id: "session".into(),
                message_id: day.into(),
                project_path: None,
                model_id: "claude-sonnet-4-5".into(),
                timestamp_ms: DateTime::parse_from_rfc3339(timestamp).unwrap().timestamp_millis(),
                input_tokens,
                output_tokens: 0,
                cache_read_tokens: 0,
                cache_write_tokens: 0,
            }]).unwrap();
        }
        let now = Utc.with_ymd_and_hms(2027, 1, 31, 12, 0, 0).unwrap();
        let summary = aggregate_usage_at(&db, &PricingCatalog::bundled(), 30, now).unwrap();
        assert_eq!(summary.month_to_date_usd, 9.0);
        assert_eq!(summary.total_cost_usd, 6.0);
        assert_eq!(summary.by_day.len(), 1);
        assert_eq!(summary.by_day[0].date, "2027-01-31");
    }

    #[test]
    fn test_usage_summary_returns_zero_with_no_mock_data_when_empty() {
        let db = Database::open_in_memory().unwrap();
        let summary = aggregate_usage(&db, &PricingCatalog::bundled(), 30).unwrap();
        assert_eq!(summary.total_cost_usd, 0.0);
        assert!(summary.by_day.is_empty());
        assert!(summary.by_harness.is_empty());
        assert!(summary.by_model.is_empty());
    }
}
