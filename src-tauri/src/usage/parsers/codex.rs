use crate::db::{SessionEventRecord, StoredUsageRecord};
use crate::error::AppResult;
use crate::usage::parsers::{parse_timestamp_ms, read_complete_lines_from};
use std::path::Path;

pub fn parse_codex_jsonl_incremental(
    path: &Path,
    start_offset: u64,
) -> AppResult<(Vec<StoredUsageRecord>, Vec<SessionEventRecord>, u64)> {
    let (lines, new_offset) = read_complete_lines_from(path, start_offset)?;
    let session_id = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("unknown")
        .to_string();

    let mut records = Vec::new();
    let mut events = Vec::new();
    for (idx, line) in lines.iter().enumerate() {
        let Ok(val) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        // Session evidence: tool calls the agent made. Verified format from
        // codex-rs/protocol/src/models.rs: response_item payloads of type
        // function_call (name + arguments JSON string) and local_shell_call
        // (command array).
        if val.get("type").and_then(|t| t.as_str()) == Some("response_item") {
            if let Some(payload) = val.get("payload") {
                let ptype = payload.get("type").and_then(|t| t.as_str()).unwrap_or("");
                let (name, detail) = match ptype {
                    "function_call" => {
                        let name = payload.get("name").and_then(|n| n.as_str()).unwrap_or("tool");
                        let args = payload.get("arguments").and_then(|a| a.as_str()).unwrap_or("");
                        (name.to_string(), truncate_detail(args))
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
                        .map(String::from)
                        .unwrap_or_else(|| format!("line-{start_offset}-{idx}-{name}"));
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

        let message_id = val
            .get("id")
            .or_else(|| val.pointer("/payload/id"))
            .and_then(|v| v.as_str())
            .map(String::from)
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

    #[test]
    fn test_codex_parser_emits_tool_events_from_rollout() {
        let tmp = tempfile::tempdir().unwrap();
        let f = tmp.path().join("rollout-2026-12-04.jsonl");
        // Rollout shape verified in codex-rs/protocol/src/models.rs tests.
        let content = concat!(
            r#"{"type":"session_meta","payload":{"id":"sid-1","cwd":"/repo"}}"#, "\n",
            r#"{"timestamp":"2026-12-04T10:00:00Z","type":"response_item","payload":{"type":"function_call","name":"shell","arguments":"{\"command\":[\"cargo\",\"test\"]}","call_id":"call-1"}}"#, "\n",
            r#"{"timestamp":"2026-12-04T10:00:01Z","type":"response_item","payload":{"type":"local_shell_call","action":{"Exec":{"command":["rg","TODO"]}},"call_id":"call-2"}}"#, "\n",
        );
        std::fs::write(&f, content).unwrap();
        let (_, events, _) = parse_codex_jsonl_incremental(&f, 0).unwrap();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].name, "shell");
        assert_eq!(events[0].event_key, "call-1");
        assert!(events[0].detail.contains("cargo"));
        assert_eq!(events[1].detail, "rg TODO");
    }
}
