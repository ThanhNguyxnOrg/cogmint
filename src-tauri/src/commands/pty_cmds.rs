use crate::db::Database;
use crate::error::AppResult;
use crate::harness::auth::build_harness_env;
use crate::pty::shell::{detect_available_shells, list_wsl_distros as get_wsl_distros, ShellProfile};
use crate::pty::{PtyManager, PtyStreamEvent, SpawnPtyRequest};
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
    sanitize_resume_request(&mut request);
    pty.spawn(request, move |event| {
        let _ = on_event.send(event);
    })
}

/// If the request asks the harness to `--resume <id>` but that session no longer
/// exists in local storage, drop the resume flag instead of letting the CLI die
/// on a stale id (the pane would wedge at "Process exited" forever).
/// Resume flags per harness mirror `harness::build_launch_argv`.
fn sanitize_resume_request(request: &mut SpawnPtyRequest) {
    let Some(harness_id) = request.harness_id.clone() else {
        return;
    };
    let Some(program) = request.program.clone() else {
        return;
    };
    if !program.eq_ignore_ascii_case(harness_id.as_str())
        && !program.ends_with(&format!("{harness_id}.cmd"))
        && !program.ends_with(&format!("{harness_id}.exe"))
    {
        return;
    }

    let resume_flag = match harness_id.as_str() {
        "claude" | "opencode" => "--resume",
        "codex" => "resume",
        _ => return,
    };

    let mut resume_id: Option<String> = None;
    let mut idx = 0;
    while idx < request.args.len() {
        if request.args[idx] == resume_flag {
            request.args.remove(idx);
            if idx < request.args.len() {
                resume_id = Some(request.args.remove(idx));
            }
            break;
        }
        idx += 1;
    }

    let Some(id) = resume_id else { return };
    if id.trim().is_empty() {
        return;
    }
    let home = dirs::home_dir().unwrap_or_default();
    if crate::harness::resume::session_exists(
        &harness_id,
        &id,
        std::path::Path::new(&request.cwd),
        &home,
    ) {
        // Session is real — restore the flags exactly as they were.
        let mut restored = vec![resume_flag.to_string(), id];
        restored.extend(request.args.drain(..));
        request.args = restored;
    } else {
        eprintln!(
            "[cogmint] dropping stale {resume_flag} id ({id}) for {harness_id}: session no longer in local storage"
        );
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
