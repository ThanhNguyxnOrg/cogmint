use std::ffi::OsStr;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Encodes a workspace path the way Claude Code names project directories under ~/.claude/projects/
pub fn encode_claude_project_dir(cwd: &Path) -> String {
    let raw = cwd.to_string_lossy();
    raw.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c
            } else {
                '-'
            }
        })
        .collect()
}

fn newest_file_stem_in_dir(dir: &Path, ext: &str) -> Option<(String, PathBuf)> {
    let entries = std::fs::read_dir(dir).ok()?;
    let mut best: Option<(SystemTime, String, PathBuf)> = None;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some(ext) {
            continue;
        }
        let stem = path.file_stem()?.to_str()?.to_string();
        let mtime = entry
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .unwrap_or(SystemTime::UNIX_EPOCH);
        if best.as_ref().map(|(t, _, _)| mtime > *t).unwrap_or(true) {
            best = Some((mtime, stem, path));
        }
    }
    best.map(|(_, stem, path)| (stem, path))
}

fn newest_jsonl_recursive(
    dir: &Path,
    max_depth: usize,
    session_id: &impl Fn(&Path) -> Option<String>,
) -> Option<(SystemTime, String)> {
    if max_depth == 0 {
        return None;
    }
    let entries = std::fs::read_dir(dir).ok()?;
    let mut best: Option<(SystemTime, String)> = None;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(sub) = newest_jsonl_recursive(&path, max_depth - 1, session_id) {
                if best.as_ref().map(|(t, _)| sub.0 > *t).unwrap_or(true) {
                    best = Some(sub);
                }
            }
        } else if path.extension().and_then(|e| e.to_str()) == Some("jsonl") {
            let mtime = entry
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            if best.as_ref().map(|(t, _)| mtime > *t).unwrap_or(true) {
                if let Some(id) = session_id(&path) {
                    best = Some((mtime, id));
                }
            }
        }
    }
    best
}

fn codex_session_id(path: &Path, cwd: &Path) -> Option<String> {
    if !path.is_file() {
        return None;
    }
    read_codex_session_id(path, cwd).ok().flatten()
}

pub(crate) fn read_codex_session_id(path: &Path, cwd: &Path) -> std::io::Result<Option<String>> {
    let Some(CodexRolloutHeader { id, cwd: Some(recorded) }) = read_codex_rollout_header(path)? else {
        return Ok(None);
    };
    if !recorded.is_absolute()
        || (recorded != cwd && recorded.canonicalize().ok().as_deref() != Some(cwd))
    {
        return Ok(None);
    }
    Ok(Some(id))
}

pub(crate) struct CodexRolloutHeader {
    pub id: String,
    cwd: Option<PathBuf>,
}

pub(crate) fn read_codex_rollout_header(path: &Path) -> std::io::Result<Option<CodexRolloutHeader>> {
    #[derive(serde::Deserialize)]
    #[serde(tag = "type", content = "payload", rename_all = "snake_case")]
    enum Header {
        SessionMeta { id: String, cwd: Option<PathBuf> },
    }

    let file = std::fs::File::open(path)?;
    let Some(header) = BufReader::new(file).lines().next().transpose()? else {
        return Ok(None);
    };
    let Ok(Header::SessionMeta { id, cwd }) = serde_json::from_str(&header) else {
        return Ok(None);
    };
    Ok(uuid::Uuid::parse_str(&id).ok().map(|id| CodexRolloutHeader {
        id: id.to_string(),
        cwd,
    }))
}

pub(crate) fn session_home_env(harness_id: &str) -> Option<&'static str> {
    match harness_id {
        "claude" => Some("CLAUDE_CONFIG_DIR"),
        "codex" => Some("CODEX_HOME"),
        _ => None,
    }
}

fn session_home(
    default: PathBuf,
    cwd: &Path,
    pane_home: Option<&OsStr>,
    process_home: Option<&OsStr>,
) -> PathBuf {
    let configured = pane_home
        .or(process_home)
        .filter(|path| !path.is_empty());
    match configured {
        Some(path) => cwd.join(path),
        None => default,
    }
}

pub(crate) fn session_history_dir(
    harness_id: &str,
    cwd: &Path,
    home_dir: &Path,
    pane_home: Option<&OsStr>,
) -> Option<PathBuf> {
    let key = session_home_env(harness_id)?;
    let home = session_home(
        home_dir.join(format!(".{harness_id}")),
        cwd,
        pane_home,
        std::env::var_os(key).as_deref(),
    );
    Some(if harness_id == "claude" {
        home.join("projects").join(encode_claude_project_dir(cwd))
    } else {
        home.join("sessions")
    })
}

pub fn resolve_latest_session_id(
    harness_id: &str,
    cwd: &Path,
    home_dir: &Path,
    pane_home: Option<&OsStr>,
) -> Option<String> {
    match harness_id {
        "claude" => {
            let proj_dir = session_history_dir(harness_id, cwd, home_dir, pane_home)?;
            newest_file_stem_in_dir(&proj_dir, "jsonl").map(|(stem, _)| stem)
        }
        "codex" => {
            let sessions_dir = session_history_dir(harness_id, cwd, home_dir, pane_home)?;
            let cwd = cwd.canonicalize().unwrap_or_else(|_| cwd.to_owned());
            newest_jsonl_recursive(&sessions_dir, 4, &|path| codex_session_id(path, &cwd))
                .map(|(_, id)| id)
        }
        "opencode" => {
            let storage = home_dir
                .join(".local")
                .join("share")
                .join("opencode")
                .join("storage")
                .join("session");
            newest_jsonl_recursive(&storage, 3, &|path| {
                Some(path.file_stem()?.to_str()?.into())
            })
            .map(|(_, stem)| stem)
        }
        "gemini" => Some("latest".to_string()),
        _ => None,
    }
}

/// Keep a resume request unless the harness history can confirm the id is absent.
pub fn session_exists(
    harness_id: &str,
    session_id: &str,
    cwd: &Path,
    home_dir: &Path,
    pane_home: Option<&OsStr>,
) -> bool {
    let trimmed = session_id.trim();
    if trimmed.is_empty() {
        return false;
    }
    if let Some(history) = session_history_dir(harness_id, cwd, home_dir, pane_home) {
        if harness_id == "claude" {
            return std::fs::read_dir(&history).is_err()
                || history.join(format!("{trimmed}.jsonl")).try_exists().unwrap_or(true);
        }
        let cwd = cwd.canonicalize().unwrap_or_else(|_| cwd.to_owned());
        return codex_session_exists(&history, 4, trimmed, &cwd).unwrap_or(true);
    }
    match harness_id {
        "opencode" => {
            let data = std::env::var_os("XDG_DATA_HOME")
                .filter(|path| !path.is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| home_dir.join(".local").join("share"))
                .join("opencode");
            let db = std::env::var_os("OPENCODE_DB").unwrap_or_else(|| "opencode.db".into());
            db == ":memory:" || opencode_session_exists(&data, &data.join(db), trimmed)
        }
        _ => true,
    }
}

fn opencode_session_exists(data: &Path, db: &Path, session_id: &str) -> bool {
    match db.try_exists() {
        Ok(true) => {
            let lookup = || -> rusqlite::Result<bool> {
                let conn = rusqlite::Connection::open_with_flags(
                    db,
                    rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
                )?;
                conn.busy_timeout(std::time::Duration::ZERO)?;
                let is_v2: bool = conn.query_row(
                    "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'session_v2')",
                    [],
                    |row| row.get(0),
                )?;
                let query = if is_v2 {
                    "SELECT EXISTS(SELECT 1 FROM session_v2 WHERE id = ?1)"
                } else {
                    "SELECT EXISTS(SELECT 1 FROM session WHERE id = ?1)"
                };
                conn.query_row(query, [session_id], |row| row.get(0))
            };
            return lookup().unwrap_or(true);
        }
        Err(_) => return true,
        Ok(false) => {}
    }
    let storage = data.join("storage").join("session");
    let filename = format!("{session_id}.json");
    if storage.join(session_id).is_dir() || storage.join(&filename).is_file() {
        return true;
    }
    match std::fs::read_dir(storage) {
        Ok(entries) => entries
            .flatten()
            .any(|entry| entry.path().join(&filename).is_file()),
        Err(err) => err.kind() != std::io::ErrorKind::NotFound,
    }
}

fn codex_session_exists(
    dir: &Path, max_depth: usize, session_id: &str, cwd: &Path,
) -> std::io::Result<bool> {
    if max_depth == 0 {
        return Ok(false);
    }
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        let metadata = path.metadata()?;
        if metadata.is_dir() {
            if codex_session_exists(&path, max_depth - 1, session_id, cwd)? {
                return Ok(true);
            }
        } else if metadata.is_file() && path.extension().and_then(|e| e.to_str()) == Some("jsonl")
            && read_codex_session_id(&path, cwd)?.as_deref() == Some(session_id)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;
    use std::time::Duration;

    fn write_rollout(home: &Path, day: &str, cwd: &Path, mtime: u64) -> String {
        let id = uuid::Uuid::new_v4().to_string();
        let dir = home.join(".codex/sessions/2026/11").join(day);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("rollout-2026-11-{day}T12-00-00-{id}.jsonl"));
        let header = serde_json::json!({"type": "session_meta", "payload": {"cwd": cwd, "id": id}});
        std::fs::write(&path, format!("{header}\n{{}}\n")).unwrap();
        std::fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(mtime))
            .unwrap();
        id
    }

    #[test]
    fn codex_resumes_newest_session_in_requested_directory() {
        let tmp = tempfile::tempdir().unwrap();
        let cwd = tmp.path().join("project");
        std::fs::create_dir_all(cwd.join("nested")).unwrap();
        write_rollout(tmp.path(), "20", &cwd, 1);
        let latest = write_rollout(tmp.path(), "21", &cwd, 2);
        write_rollout(tmp.path(), "21", &cwd.join("nested"), 3);

        assert_eq!(
            resolve_latest_session_id("codex", &cwd, tmp.path(), Some(OsStr::new(""))),
            Some(latest)
        );
    }

    #[test]
    fn codex_returns_none_without_a_matching_session_header() {
        let tmp = tempfile::tempdir().unwrap();
        let cwd = tmp.path().join("project");
        let id = write_rollout(tmp.path(), "21", &tmp.path().join("other"), 1);
        let dir = tmp.path().join(".codex/sessions/2026/11/21");
        std::fs::write(dir.join("broken.jsonl"), "not JSON\n").unwrap();
        std::fs::write(
            dir.join("no-cwd.jsonl"),
            serde_json::json!({
                "type": "session_meta", "payload": {"id": id}
            })
            .to_string(),
        )
        .unwrap();
        std::fs::write(
            dir.join("event.jsonl"),
            serde_json::json!({
                "type": "event_msg", "payload": {"cwd": cwd, "id": id}
            })
            .to_string(),
        )
        .unwrap();

        assert_eq!(
            resolve_latest_session_id("codex", &cwd, tmp.path(), Some(OsStr::new(""))),
            None
        );
    }

    #[test]
    fn test_resolve_latest_claude_session_from_fixture_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let cwd = PathBuf::from("/repos/cogmint");
        let encoded = encode_claude_project_dir(&cwd);
        let proj_dir = tmp.path().join(".claude").join("projects").join(encoded);
        std::fs::create_dir_all(&proj_dir).unwrap();

        std::fs::write(proj_dir.join("older-session.jsonl"), "{}\n").unwrap();
        thread::sleep(Duration::from_millis(30));
        std::fs::write(proj_dir.join("newest-session.jsonl"), "{}\n").unwrap();

        let resolved = resolve_latest_session_id("claude", &cwd, tmp.path(), Some(OsStr::new("")));
        assert_eq!(resolved.as_deref(), Some("newest-session"));
    }

    #[test]
    fn test_session_exists_checks_claude_project_storage() {
        let tmp = tempfile::tempdir().unwrap();
        let cwd = PathBuf::from("/repos/cogmint");
        let encoded = encode_claude_project_dir(&cwd);
        let proj_dir = tmp.path().join(".claude").join("projects").join(encoded);
        std::fs::create_dir_all(&proj_dir).unwrap();
        std::fs::write(proj_dir.join("real-session.jsonl"), "{}\n").unwrap();

        let default_home = Some(OsStr::new(""));
        assert!(session_exists("claude", "real-session", &cwd, tmp.path(), default_home));
        assert!(!session_exists("claude", "missing-session", &cwd, tmp.path(), default_home));
        assert!(!session_exists("claude", "  ", &cwd, tmp.path(), None));
    }

    #[test]
    fn test_session_exists_unknown_harness_is_permissive() {
        let tmp = tempfile::tempdir().unwrap();
        // Unknown harnesses have no readable storage: assume present (never strip user intent)
        assert!(session_exists(
            "custom-cli",
            "whatever",
            &PathBuf::from("/nowhere"),
            tmp.path(),
            None,
        ));
    }

    #[test]
    fn codex_resume_checks_configured_session_home() {
        let home = tempfile::tempdir().unwrap();
        let cwd = home.path().join("project");
        std::fs::create_dir(&cwd).unwrap();
        let configured = home.path().join("relocated");
        let id = write_rollout(&configured, "20", &cwd, 1);
        std::fs::rename(configured.join(".codex/sessions"), configured.join("sessions")).unwrap();
        std::fs::create_dir_all(home.path().join(".codex/sessions")).unwrap();

        assert!(session_exists("codex", &id, &cwd, home.path(), Some(configured.as_os_str())));
        assert!(!session_exists("codex", &id, &cwd, home.path(), Some(OsStr::new(""))));
        assert_eq!(
            resolve_latest_session_id("codex", &cwd, home.path(), Some(configured.as_os_str())),
            Some(id),
        );
    }

    #[test]
    fn claude_resume_checks_configured_session_home() {
        let home = tempfile::tempdir().unwrap();
        let cwd = home.path().join("project");
        let configured = home.path().join("custom-claude");
        let project = configured.join("projects").join(encode_claude_project_dir(&cwd));
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(project.join("custom-session.jsonl"), "{}\n").unwrap();
        let pane_home = Some(configured.as_os_str());
        assert!(session_exists("claude", "custom-session", &cwd, home.path(), pane_home));
        assert_eq!(
            resolve_latest_session_id("claude", &cwd, home.path(), pane_home).as_deref(),
            Some("custom-session"),
        );
    }

    #[test]
    fn session_home_prefers_pane_then_process() {
        let cwd = Path::new("project");
        let home = Path::new("home");
        let process_home = Some(OsStr::new("process-home"));
        assert_eq!(
            session_home(home.to_owned(), cwd, Some(OsStr::new("pane-home")), process_home),
            cwd.join("pane-home"),
        );
        assert_eq!(
            session_home(home.to_owned(), cwd, None, process_home),
            cwd.join("process-home"),
        );
        assert_eq!(
            session_home(home.to_owned(), cwd, Some(OsStr::new("")), process_home),
            home,
        );
    }

    #[test]
    fn opencode_checks_legacy_project_session_files() {
        let temp = tempfile::tempdir().unwrap();
        let data = temp.path();
        let db = data.join("opencode.db");
        let legacy = data.join("storage/session/project-id");
        std::fs::create_dir_all(&legacy).unwrap();
        std::fs::write(legacy.join("real.json"), "{}").unwrap();

        assert!(opencode_session_exists(data, &db, "real"));
        assert!(!opencode_session_exists(data, &db, "missing"));
        assert!(!db.exists());
    }

    #[test]
    fn opencode_checks_both_sqlite_session_layouts() {
        for table in ["session", "session_v2"] {
            let temp = tempfile::tempdir().unwrap();
            let data = temp.path();
            let db = data.join("opencode.db");
            let conn = rusqlite::Connection::open(&db).unwrap();
            conn.execute_batch(&format!(
                "CREATE TABLE {table} (id TEXT PRIMARY KEY);
                 INSERT INTO {table} VALUES ('real');"
            ))
            .unwrap();

            assert!(opencode_session_exists(data, &db, "real"));
            assert!(!opencode_session_exists(data, &db, "missing"));
        }
    }
}
