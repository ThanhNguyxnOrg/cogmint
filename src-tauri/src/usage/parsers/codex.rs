use crate::db::{SessionEventRecord, StoredUsageRecord};
use crate::error::AppResult;
use crate::harness::resume::read_codex_rollout_header;
use crate::usage::parsers::{parse_timestamp_ms, read_complete_lines_from, EvidenceBatch};
use std::collections::HashSet;
use std::path::Path;

pub fn parse_codex_jsonl_incremental(
    path: &Path,
    start_offset: u64,
) -> AppResult<EvidenceBatch> {
    let (lines, new_offset) = read_complete_lines_from(path, start_offset)?;
    let session_id = codex_rollout_session_id(path);

    let mut records = Vec::new();
    let mut events = Vec::new();
    let mut snapshots = HashSet::new();
    for (idx, (line_offset, line)) in lines.iter().enumerate() {
        let Ok(val) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        if val.get("type").and_then(|t| t.as_str()) == Some("response_item") {
            if let Some(payload) = val.get("payload") {
                let ptype = payload.get("type").and_then(|t| t.as_str()).unwrap_or("");
                let (name, detail) = match ptype {
                    "function_call" => {
                        let name = payload.get("name").and_then(|n| n.as_str()).unwrap_or("tool");
                        let args = payload.get("arguments").and_then(|a| a.as_str()).unwrap_or("");
                        (name.to_string(), truncate_detail(args))
                    }
                    "custom_tool_call" => {
                        let name = payload.get("name").and_then(|n| n.as_str()).unwrap_or("tool");
                        let input = payload.get("input").and_then(|i| i.as_str()).unwrap_or("");
                        (name.to_string(), truncate_detail(input))
                    }
                    "web_search_call" => {
                        let detail = payload
                            .get("action")
                            .filter(|action| !action.is_null())
                            .map(|action| {
                                action.get("query").or_else(|| action.get("url"))
                                    .and_then(|value| value.as_str())
                                    .map(str::to_owned)
                                    .unwrap_or_else(|| action.to_string())
                            })
                            .unwrap_or_default();
                        ("web_search".to_string(), truncate_detail(&detail))
                    }
                    "local_shell_call" => {
                        let cmd = payload
                            .pointer("/action/Exec/command")
                            .and_then(|c| c.as_array())
                            .map(|a| {
                                a.iter()
                                    .filter_map(|v| v.as_str())
                                    .collect::<Vec<_>>()
                                    .join(" ")
                            })
                            .unwrap_or_default();
                        ("shell".to_string(), truncate_detail(&cmd))
                    }
                    _ => (String::new(), String::new()),
                };
                if !name.is_empty() {
                    let event_key = payload
                        .get("call_id")
                        .and_then(|v| v.as_str())
                        .or_else(|| payload.get("id").and_then(|v| v.as_str()))
                        .map(String::from)
                        .unwrap_or_else(|| format!("line-{line_offset}"));
                    let timestamp_ms = val.get("timestamp").map(parse_timestamp_ms).unwrap_or(0);
                    events.push(SessionEventRecord {
                        harness_id: "codex".into(),
                        session_id: session_id.clone(),
                        event_key,
                        kind: "tool".into(),
                        name,
                        detail,
                        timestamp_ms,
                    });
                }
            }
        }

        let usage = val
            .pointer("/payload/info/last_token_usage")
            .or_else(|| val.pointer("/payload/usage"))
            .or_else(|| val.get("usage"));
        let Some(usage) = usage else { continue };

        let input_tokens = usage
            .get("input_tokens")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let output_tokens = usage
            .get("output_tokens")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let cache_read_tokens = usage
            .get("cached_input_tokens")
            .or_else(|| usage.get("cache_read_tokens"))
            .and_then(|v| v.as_u64())
            .unwrap_or(0);

        if input_tokens == 0 && output_tokens == 0 && cache_read_tokens == 0 {
            continue;
        }

        let model_id = val
            .pointer("/payload/model")
            .or_else(|| val.get("model"))
            .and_then(|v| v.as_str())
            .unwrap_or("gpt-5-codex")
            .to_string();

        let snapshot = token_snapshot_key(&val);
        if snapshot.as_ref().is_some_and(|key| !snapshots.insert(key.clone())) {
            continue;
        }
        let message_id = snapshot.or_else(|| val
            .get("id")
            .or_else(|| val.pointer("/payload/id"))
            .and_then(|v| v.as_str())
            .map(String::from))
            .unwrap_or_else(|| format!("codex-{start_offset}-{idx}"));

        let timestamp_ms = val
            .get("timestamp")
            .map(parse_timestamp_ms)
            .unwrap_or_else(|| chrono::Utc::now().timestamp_millis());

        records.push(StoredUsageRecord {
            harness_id: "codex".into(),
            session_id: session_id.clone(),
            message_id,
            project_path: None,
            model_id,
            timestamp_ms,
            input_tokens,
            output_tokens,
            cache_read_tokens,
            cache_write_tokens: 0,
        });
    }

    Ok((records, events, new_offset))
}

pub(in crate::usage) fn codex_rollout_stem(path: &Path) -> &str {
    path.file_stem().and_then(|s| s.to_str()).unwrap_or("unknown")
}

pub(in crate::usage) fn codex_rollout_session_id(path: &Path) -> String {
    read_codex_rollout_header(path)
        .ok()
        .flatten()
        .map(|header| header.id)
        .unwrap_or_else(|| codex_rollout_stem(path).to_owned())
}

fn token_snapshot_key(record: &serde_json::Value) -> Option<String> {
    if record.get("type")?.as_str()? != "event_msg"
        || record.pointer("/payload/type")?.as_str()? != "token_count"
    {
        return None;
    }
    let total = record.pointer("/payload/info/total_token_usage")?;
    let tokens = total.get("total_tokens")?.as_u64()?;
    let counter = |name| total.get(name).and_then(serde_json::Value::as_u64).unwrap_or(0);
    Some(format!(
        "codex-total-{tokens}-{}-{}-{}-{}-{}",
        counter("input_tokens"),
        counter("cached_input_tokens"),
        counter("cache_write_input_tokens"),
        counter("output_tokens"),
        counter("reasoning_output_tokens"),
    ))
}

fn truncate_detail(text: &str) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() > 160 {
        trimmed.chars().take(160).collect::<String>() + "…"
    } else {
        trimmed.to_string()
    }
}

#[cfg(test)]
mod codex_events_tests {
    use super::*;
    use crate::db::Database;
    use std::io::Write;

    #[test]
    fn test_repeated_usage_snapshots_do_not_replace_first_occurrence_across_scans() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rollout.jsonl");
        let db = Database::open_in_memory().unwrap();
        let snapshot = |timestamp: &str, total: u64| serde_json::json!({
            "timestamp": timestamp, "type": "event_msg",
            "payload": {"type": "token_count", "info": {
                "total_token_usage": {"total_tokens": total},
                "last_token_usage": {"input_tokens": 90, "output_tokens": 10}
            }}
        });
        let mut log = std::fs::File::create(&path).unwrap();
        let first = snapshot("2026-12-04T10:00:00Z", 100);
        writeln!(log, "{first}").unwrap();
        let (initial, _, offset) = parse_codex_jsonl_incremental(&path, 0).unwrap();
        db.insert_usage_records(&initial).unwrap();

        let mut repeated = snapshot("2026-12-04T10:00:01Z", 100);
        repeated["payload"]["rate_limits"] = serde_json::json!({"limit_id": "codex"});
        writeln!(log, "{repeated}").unwrap();
        writeln!(log, "{repeated}").unwrap();
        writeln!(log, "{}", snapshot("2026-12-04T10:00:02Z", 200)).unwrap();
        let (appended, _, _) = parse_codex_jsonl_incremental(&path, offset).unwrap();
        assert_eq!(appended.len(), 2);
        db.insert_usage_records(&appended).unwrap();

        let stored = db.query_usage_records(0).unwrap();
        assert_eq!(stored.len(), 2);
        assert_eq!(stored[0], initial[0]);
        assert_eq!(stored[1].input_tokens, initial[0].input_tokens);
    }

    #[test]
    fn test_codex_parser_emits_custom_tool_and_web_search_events() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("rollout.jsonl");
        let content = concat!(
            r#"{"type":"response_item","payload":{"type":"custom_tool_call","name":"apply_patch","input":"*** Begin Patch","call_id":"patch-1"}}"#, "\n",
            r#"{"type":"response_item","payload":{"type":"web_search_call","id":"ws-1","action":{"type":"search","query":"rust docs"}}}"#, "\n",
        );
        std::fs::write(&path, content).unwrap();
        let (_, events, _) = parse_codex_jsonl_incremental(&path, 0).unwrap();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].name, "apply_patch");
        assert_eq!(events[0].event_key, "patch-1");
        assert_eq!(events[0].detail, "*** Begin Patch");
        assert_eq!(events[1].name, "web_search");
        assert_eq!(events[1].event_key, "ws-1");
        assert_eq!(events[1].detail, "rust docs");
    }

    #[test]
    fn test_codex_parser_emits_tool_events_from_rollout() {
        let tmp = tempfile::tempdir().unwrap();
        let f = tmp.path().join("rollout-2026-12-04.jsonl");
        // Rollout shape verified in codex-rs/protocol/src/models.rs tests.
        let content = concat!(
            r#"{"type":"session_meta","payload":{"id":"0b1c2d3e-4567-4a89-abcd-0123456789ab","cwd":"/repo"}}"#, "\n",
            r#"{"timestamp":"2026-12-04T10:00:00Z","type":"response_item","payload":{"type":"function_call","name":"shell","arguments":"{\"command\":[\"cargo\",\"test\"]}","call_id":"call-1"}}"#, "\n",
            r#"{"timestamp":"2026-12-04T10:00:01Z","type":"response_item","payload":{"type":"local_shell_call","action":{"Exec":{"command":["rg","TODO"]}},"call_id":"call-2"}}"#, "\n",
        );
        std::fs::write(&f, content).unwrap();
        let (_, events, _) = parse_codex_jsonl_incremental(&f, 0).unwrap();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].name, "shell");
        assert_eq!(events[0].session_id, "0b1c2d3e-4567-4a89-abcd-0123456789ab");
        assert_eq!(events[0].event_key, "call-1");
        assert!(events[0].detail.contains("cargo"));
        assert_eq!(events[1].detail, "rg TODO");
    }
}
