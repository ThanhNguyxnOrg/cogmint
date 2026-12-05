pub mod claude;
pub mod codex;
pub mod opencode;

use crate::db::{SessionEventRecord, StoredUsageRecord};
use crate::error::AppResult;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

pub(super) type EvidenceBatch = (Vec<StoredUsageRecord>, Vec<SessionEventRecord>, u64);
type LogLine = (u64, String);

/// Reads complete newline-terminated lines and their byte offsets.
/// Never advances the returned offset past an incomplete trailing line (live-written file safety).
pub fn read_complete_lines_from(
    path: &Path,
    start_offset: u64,
) -> AppResult<(Vec<LogLine>, u64)> {
    let mut file = std::fs::File::open(path)?;
    let file_len = file.metadata()?.len();
    let effective_start = if start_offset > file_len { 0 } else { start_offset };
    file.seek(SeekFrom::Start(effective_start))?;

    let mut buf = Vec::new();
    file.read_to_end(&mut buf)?;

    let Some(last_nl) = buf.iter().rposition(|&b| b == b'\n') else {
        return Ok((Vec::new(), effective_start));
    };

    let mut offset = effective_start;
    let lines = buf[..=last_nl]
        .split_inclusive(|&b| b == b'\n')
        .filter_map(|bytes| {
            let line_offset = offset;
            offset += bytes.len() as u64;
            let line = String::from_utf8_lossy(bytes);
            let trimmed = line.trim();
            (!trimmed.is_empty()).then(|| (line_offset, trimmed.to_owned()))
        })
        .collect();

    Ok((lines, effective_start + (last_nl as u64) + 1))
}

pub fn parse_timestamp_ms(val: &serde_json::Value) -> i64 {
    if let Some(n) = val.as_i64() {
        return if n < 10_000_000_000 { n * 1000 } else { n };
    }
    if let Some(s) = val.as_str() {
        if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(s) {
            return dt.timestamp_millis();
        }
    }
    chrono::Utc::now().timestamp_millis()
}
