use crate::db::Database;
use crate::error::AppResult;
use crate::harness::auth::build_harness_env;
use crate::pty::shell::{detect_available_shells, list_wsl_distros as get_wsl_distros, ShellProfile};
use crate::pty::{PtyManager, PtyStreamEvent, SpawnPtyRequest};
use std::ffi::OsStr;
use std::path::Path;
use tauri::ipc::Channel;
use tauri::State;

#[tauri::command]
pub fn spawn_pane_pty(
    db: State<'_, Database>,
    pty: State<'_, PtyManager>,
    mut request: SpawnPtyRequest,
    on_event: Channel<PtyStreamEvent>,
) -> AppResult<()> {
    // Inject COGMINT-managed per-harness API keys / base URL / extra env vars into this PTY only
    if let Some(ref hid) = request.harness_id {
        if let Ok(Some(profile)) = db.get_harness_auth_profile(hid) {
            let injected = build_harness_env(hid, &profile);
            for (k, v) in injected {
                request.env.entry(k).or_insert(v);
            }
        }
    }
    if let Some(home) = dirs::home_dir() {
        let codex_home = request.env.get("CODEX_HOME").cloned();
        sanitize_resume_request(&mut request, |harness_id, id, cwd| {
            crate::harness::resume::session_exists(
                harness_id,
                id,
                cwd,
                &home,
                codex_home.as_deref().map(OsStr::new),
            )
        });
    }
    pty.spawn(request, move |event| {
        let _ = on_event.send(event);
    })
}

fn sanitize_resume_request(
    request: &mut SpawnPtyRequest,
    session_exists: impl FnOnce(&str, &str, &Path) -> bool,
) {
    let Some(index) = request.resume_arg_index else {
        return;
    };
    let (Some(harness_id), Some(program)) =
        (request.harness_id.as_deref(), request.program.as_deref())
    else {
        return;
    };
    if request
        .shell_profile
        .as_deref()
        .is_some_and(|profile| profile.starts_with("wsl:"))
        || (!program.eq_ignore_ascii_case(harness_id)
            && !program.ends_with(&format!("{harness_id}.cmd"))
            && !program.ends_with(&format!("{harness_id}.exe")))
    {
        return;
    }

    let resume_flag = match harness_id {
        "claude" => "--resume",
        "codex" => "resume",
        "opencode" => "-s",
        _ => return,
    };

    if harness_id == "opencode"
        && ["XDG_DATA_HOME", "OPENCODE_DB"]
            .iter()
            .any(|key| request.env.contains_key(*key))
    {
        return;
    }

    let Some([flag, id]) = request.args.get(index..).and_then(|args| args.get(..2)) else {
        return;
    };
    if flag == resume_flag
        && !id.trim().is_empty()
        && !session_exists(harness_id, id, Path::new(&request.cwd))
    {
        request.args.drain(index..index + 2);
    }
}

#[tauri::command]
pub fn write_pty(pty: State<'_, PtyManager>, pane_id: String, data: String) -> AppResult<()> {
    pty.write(&pane_id, data.as_bytes())
}

#[tauri::command]
pub fn resize_pty(
    pty: State<'_, PtyManager>,
    pane_id: String,
    cols: u16,
    rows: u16,
) -> AppResult<()> {
    pty.resize(&pane_id, cols, rows)
}

#[tauri::command]
pub fn kill_pty(pty: State<'_, PtyManager>, pane_id: String) -> AppResult<()> {
    pty.kill(&pane_id)
}

#[tauri::command]
pub fn detect_shells() -> Vec<ShellProfile> {
    detect_available_shells()
}

#[tauri::command]
pub fn list_wsl_distros() -> Vec<String> {
    get_wsl_distros()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(harness: &str, cwd: &Path, args: &[&str], index: Option<usize>) -> SpawnPtyRequest {
        serde_json::from_value(serde_json::json!({
            "paneId": "pane",
            "cwd": cwd,
            "cols": 80,
            "rows": 24,
            "harnessId": harness,
            "program": harness,
            "args": args,
            "resumeArgIndex": index,
        }))
        .unwrap()
    }

    #[test]
    fn codex_does_not_scan_custom_args_for_resume() {
        let home = tempfile::tempdir().unwrap();
        let cwd = home.path();
        let args = ["--config", "resume", "--other"];
        let mut req = request("codex", cwd, &args, None);
        sanitize_resume_request(&mut req, |_, _, _| panic!("no managed resume"));
        assert_eq!(req.args, args);

        let mut req = request("codex", cwd, &["--config", "resume", "resume", "missing"], Some(2));
        sanitize_resume_request(&mut req, |harness, id, cwd| {
            assert_eq!(id, "missing");
            crate::harness::resume::session_exists(
                harness, id, cwd, home.path(), Some(OsStr::new("")),
            )
        });
        assert_eq!(req.args, ["--config", "resume"]);
    }

    #[test]
    fn valid_codex_resume_keeps_its_position() {
        let home = tempfile::tempdir().unwrap();
        let cwd = home.path().canonicalize().unwrap();
        let sessions = home.path().join(".codex/sessions/2026/12/05");
        std::fs::create_dir_all(&sessions).unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        let header = serde_json::json!({"type": "session_meta", "payload": {"cwd": cwd, "id": id}});
        std::fs::write(sessions.join("rollout.jsonl"), format!("{header}\n")).unwrap();
        let args = ["--config", "resume", "resume", &id];
        let mut req = request("codex", &cwd, &args, Some(2));
        sanitize_resume_request(&mut req, |harness, id, cwd| {
            crate::harness::resume::session_exists(
                harness, id, cwd, home.path(), Some(OsStr::new("")),
            )
        });
        assert_eq!(req.args, args);
    }

    #[test]
    fn opencode_stale_generated_session_uses_short_flag() {
        let home = tempfile::tempdir().unwrap();
        let mut req = request(
            "opencode",
            home.path(),
            &["--model", "example", "-s", "missing"],
            Some(2),
        );
        sanitize_resume_request(&mut req, |harness, id, _| {
            assert_eq!((harness, id), ("opencode", "missing"));
            false
        });
        assert_eq!(req.args, ["--model", "example"]);
    }
}
