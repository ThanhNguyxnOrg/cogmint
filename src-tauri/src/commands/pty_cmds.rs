use crate::db::{ApprovalEventRecord, Database};
use crate::error::{AppError, AppResult};
use crate::harness::auth::build_harness_env;
use crate::harness::resume_flags::{resume_flag, resumes_latest_only, strip_competing_resume_flags};
use crate::harness::{policy, resume};
use crate::pty::shell::{detect_available_shells, list_wsl_distros as get_wsl_distros, ShellProfile};
use crate::pty::{apply_permission_mode, ExitScanKey, PtyManager, PtyStreamEvent, SpawnPtyRequest};
use crate::trust::{canonical_directory, require_trusted_workspace, TrustCapability, TrustedWorkspace};
use serde::Serialize;
use std::ffi::OsStr;
use std::path::Path;
use tauri::ipc::Channel;
use tauri::{AppHandle, Manager, State};

use super::loose_ends_cmds::scan_exact_session;

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResumeFallback {
    discarded_session_id: String,
    replacement_session_id: Option<String>,
}

#[tauri::command]
pub fn spawn_pane_pty(
    app: AppHandle,
    db: State<'_, Database>,
    pty: State<'_, PtyManager>,
    request: SpawnPtyRequest,
    on_event: Channel<PtyStreamEvent>,
) -> AppResult<Option<ResumeFallback>> {
    spawn_workspace_pty(&db, &pty, request, move |event, scan| {
        if matches!(&event, PtyStreamEvent::Exit { exit_code: Some(0), .. } | PtyStreamEvent::Exit { closed: true, .. }) {
            if let Some(scan) = scan {
                if let Err(err) = scan_exact_session(
                    &app.state::<Database>(), &scan.harness, &scan.cwd, &scan.history, &scan.session_id,
                ) {
                    eprintln!("Failed to scan loose ends: {err}");
                }
            }
        }
        let _ = on_event.send(event);
    })
}

fn authorize_spawn(db: &Database, request: &mut SpawnPtyRequest) -> AppResult<TrustedWorkspace> {
    let capability = if request.automation {
        TrustCapability::Automation
    } else if request.program.as_deref().is_some_and(|program| !program.trim().is_empty()) {
        TrustCapability::AgentExecution
    } else {
        TrustCapability::Terminal
    };
    let trusted = require_trusted_workspace(db, &request.workspace_id, capability)?;
    let cwd = if request.cwd.is_empty() {
        trusted.canonical_path.clone()
    } else {
        canonical_directory(Path::new(&request.cwd))
            .filter(|path| path.starts_with(&trusted.canonical_path))
            .ok_or_else(|| AppError::InvalidInput(
                "The terminal directory must resolve within the trusted workspace.".into(),
            ))?
    };
    request.cwd = cwd.to_string_lossy().into_owned();
    Ok(trusted)
}

fn spawn_workspace_pty(
    db: &Database,
    pty: &PtyManager,
    mut request: SpawnPtyRequest,
    on_event: impl Fn(PtyStreamEvent, Option<&ExitScanKey>) + Send + Sync + 'static,
) -> AppResult<Option<ResumeFallback>> {
    let _trust = db.lock_trust_changes()?;
    let trusted = authorize_spawn(db, &mut request)?;
    if request.automation && !crate::harness::builtin_harnesses().iter().any(|h| {
        request.harness_id.as_deref() == Some(h.id.as_str())
            && request.program.as_deref() == Some(h.command.as_str())
            && request.args == h.default_args
    }) {
        return Err(crate::error::AppError::InvalidInput(
            "Automations require a built-in agent with its original command and arguments".into(),
        ));
    }
    // Inject COGMINT-managed per-harness API keys / base URL / extra env vars into this PTY only
    if let Some(ref hid) = request.harness_id {
        if let Ok(Some(profile)) = db.get_harness_auth_profile(hid) {
            // Strip mode removes the harness' own credential vars from the child
            // environment so an ambient key cannot silently turn a subscription
            // into pay-as-you-go (vibe-kanban's disable_api_key, generalized).
            for var in crate::harness::env_mode::vars_to_strip_for_program(
                hid,
                request.program.as_deref(),
                &profile,
            ) {
                request.strip_env.push(var);
            }
            let injected = build_harness_env(hid, &profile);
            for (k, v) in injected {
                request.env.entry(k).or_insert(v);
            }
        }
    }
    strip_managed_resume_conflicts(&mut request);
    let fallback = dirs::home_dir().and_then(|home| {
        let pane_home = request.harness_id.as_deref()
            .and_then(resume::session_home_env)
            .and_then(|key| request.env.get(key))
            .cloned();
        sanitize_resume_request(&mut request, |harness_id, id, cwd| {
            resume::session_exists(
                harness_id,
                id,
                cwd,
                &home,
                pane_home.as_deref().map(OsStr::new),
            )
        })
    });
    let exit_scan = dirs::home_dir().and_then(|home| {
        let (harness, session_id) = exit_scan_session(&mut request)?;
        let cwd = std::path::PathBuf::from(&request.cwd);
        let pane_home = resume::session_home_env(&harness)
            .and_then(|key| request.env.get(key))
            .map(OsStr::new);
        let history = resume::session_history_dir(&harness, &cwd, &home, pane_home)?;
        Some((harness, session_id, cwd, history))
    });
    let pane_id = request.pane_id.clone();
    let harness_id = request.harness_id.clone().filter(|id| policy::supports(id));
    let applied = if let Some(id) = &harness_id {
        db.get_approval_policy(id)?
            .as_ref()
            .and_then(policy::NativePolicy::from_record)
            .map(|config| policy::apply(&mut request, config))
            .transpose()?
            .flatten()
    } else {
        None
    };
    let requires_direct_launch = harness_id.as_deref() == Some("claude") && applied.is_some();
    if applied.is_none() && !request.skip_approval_policy {
        request = apply_permission_mode(request);
    }
    let scan_key = exit_scan.as_ref().map(|(harness, session_id, cwd, history)| ExitScanKey {
        harness: harness.clone(),
        session_id: session_id.clone(),
        cwd: cwd.clone(),
        history: history.clone(),
    });
    let event_scan = scan_key.clone();
    pty.spawn(request, trusted.canonical_path, requires_direct_launch, scan_key, move |event| {
        on_event(event, event_scan.as_ref());
    })?;
    if let (Some(profile), Some(harness_id)) = (applied, harness_id) {
        if let Err(err) = db.record_approval_event(&ApprovalEventRecord {
            id: 0,
            pane_id: pane_id.clone(),
            harness_id,
            prompt_preview: profile,
            action: "native_policy_applied".into(),
            created_at: chrono::Utc::now().timestamp_millis(),
        }) {
            eprintln!("Could not journal native approval policy: {err}");
        }
    }
    if let Some(fallback) = &fallback {
        if let Err(err) = db.replace_pane_resume_session(
            &pane_id,
            &fallback.discarded_session_id,
            fallback.replacement_session_id.as_deref(),
        ) {
            eprintln!("Failed to journal PTY resume fallback: {err}");
        }
    }
    Ok(fallback)
}

fn strip_managed_resume_conflicts(request: &mut SpawnPtyRequest) {
    let Some(index) = request.resume_arg_index else { return };
    let Some(harness) = request.harness_id.as_deref() else { return };
    if !uses_harness_command(request, harness)
        || (uses_wsl(request) && !resumes_latest_only(harness))
    {
        return;
    }
    let Some([flag, _, tail @ ..]) = request.args.get(index..) else { return };
    if resume_flag(harness) != Some(flag.as_str()) || request.args[..index].iter().any(|arg| arg == "--") {
        return;
    }
    let mut args = strip_competing_resume_flags(harness, &request.args[..index]);
    request.resume_arg_index = Some(args.len());
    args.push(flag.clone());
    args.push(if resumes_latest_only(harness) { "latest".into() } else { request.args[index + 1].clone() });
    args.extend_from_slice(tail);
    request.args = args;
}

fn uses_wsl(request: &SpawnPtyRequest) -> bool {
    request.shell_profile.as_deref().is_some_and(|profile| profile.starts_with("wsl:"))
}

fn uses_harness_command(request: &SpawnPtyRequest, harness_id: &str) -> bool {
    request.program.as_deref().is_some_and(|program| {
        crate::harness::matches_harness_command(program, harness_id)
    })
}

fn exit_scan_session(request: &mut SpawnPtyRequest) -> Option<(String, String)> {
    let harness = request.harness_id.as_deref()?;
    let program = Path::new(request.program.as_deref()?).file_name()?.to_str()?;
    if !matches!(harness, "claude" | "codex")
        || ![harness.to_owned(), format!("{harness}.cmd"), format!("{harness}.exe")]
            .iter().any(|name| program.eq_ignore_ascii_case(name))
        || uses_wsl(request)
    {
        return None;
    }
    let args = &request.args;
    if harness == "codex" {
        let [flag, id, ..] = args.get(request.resume_arg_index?..)? else { return None };
        return (flag == "resume"
            && !args.iter().any(|arg| matches!(arg.as_str(), "--last" | "--fork" | "--")))
            .then(|| uuid::Uuid::parse_str(id).ok().map(|id| (harness.to_owned(), id.to_string())))
            .flatten();
    }
    let mut session_id = None;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let (flag, value) = arg.split_once('=').map_or((arg.as_str(), None), |(f, v)| (f, Some(v)));
        match flag {
            "--" | "--continue" | "-c" | "--fork-session" | "--no-session-persistence"
            | "auth" | "setup-token" => return None,
            "--session-id" | "--resume" | "-r" => {
                let id = uuid::Uuid::parse_str(value.or_else(|| args.next().map(String::as_str))?).ok()?;
                if session_id.replace(id).is_some() {
                    return None;
                }
            }
            _ => {}
        }
    }
    let id = session_id.map(|id| id.to_string()).unwrap_or_else(|| {
        let id = uuid::Uuid::new_v4().to_string();
        request.args.extend(["--session-id".into(), id.clone()]);
        id
    });
    Some((harness.to_owned(), id))
}
fn sanitize_resume_request(
    request: &mut SpawnPtyRequest,
    session_exists: impl FnOnce(&str, &str, &Path) -> bool,
) -> Option<ResumeFallback> {
    let index = request.resume_arg_index?;
    let harness_id = request.harness_id.as_deref()?;
    if uses_wsl(request) || !uses_harness_command(request, harness_id) {
        return None;
    }

    if !matches!(harness_id, "claude" | "codex" | "opencode") {
        return None;
    }
    let resume_flag = resume_flag(harness_id)?;

    if harness_id == "opencode"
        && ["XDG_DATA_HOME", "OPENCODE_DB"]
            .iter()
            .any(|key| request.env.contains_key(*key))
    {
        return None;
    }

    let [flag, id, ..] = request.args.get(index..)? else {
        return None;
    };
    if flag != resume_flag
        || id.trim().is_empty()
        || session_exists(harness_id, id, Path::new(&request.cwd))
    {
        return None;
    }

    let discarded_session_id = id.clone();
    request.args.drain(index..index + 2);
    let replacement_session_id = if harness_id == "claude"
        && !request.args.iter().any(|arg| {
            matches!(
                arg.split('=').next(),
                Some(
                    "--" | "--session-id" | "--resume" | "-r" | "--continue" | "-c"
                    | "--no-session-persistence"
                )
            )
        })
    {
        let id = uuid::Uuid::new_v4().to_string();
        request.args.extend(["--session-id".into(), id.clone()]);
        Some(id)
    } else {
        None
    };
    Some(ResumeFallback {
        discarded_session_id,
        replacement_session_id,
    })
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
    pty.close(&pane_id)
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
    use crate::commands::workspace_cmds::{revoke_path_and_stop_panes, revoke_workspace_and_stop_panes};
    use crate::trust::register_test_workspace;

    #[test]
    fn spawn_requires_a_registered_trusted_workspace_and_contained_cwd() {
        let db = Database::open_in_memory().unwrap();
        let pty = PtyManager::new();
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("repo");
        let outside = temp.path().join("repo-other");
        std::fs::create_dir(&root).unwrap();
        std::fs::create_dir(&outside).unwrap();
        register_test_workspace(&db, "ws", &root);
        let mut spawn = request("claude", &root, &[], None);
        assert!(matches!(
            spawn_workspace_pty(&db, &pty, spawn.clone(), |_, _| {}),
            Err(AppError::NotFound(_))
        ));
        spawn.workspace_id = "ws".into();
        assert!(spawn_workspace_pty(&db, &pty, spawn.clone(), |_, _| {})
            .unwrap_err().to_string().contains("Restricted Mode"));
        db.trust_path(&root).unwrap();
        spawn.cwd = outside.to_str().unwrap().into();
        assert!(spawn_workspace_pty(&db, &pty, spawn.clone(), |_, _| {})
            .unwrap_err().to_string().contains("within the trusted workspace"));
        #[cfg(unix)]
        {
            let escape = root.join("escape");
            std::os::unix::fs::symlink(&outside, &escape).unwrap();
            spawn.cwd = escape.to_str().unwrap().into();
            assert!(authorize_spawn(&db, &mut spawn).is_err());
        }
        let nested = root.join("nested");
        std::fs::create_dir(&nested).unwrap();
        spawn.cwd = nested.to_str().unwrap().into();
        assert!(authorize_spawn(&db, &mut spawn).is_ok());
    }

    #[test]
    fn revoking_a_path_stops_its_pty_and_rejects_another_spawn() {
        use crate::remote::transport::{OutputUpdate, RemotePort};

        let db = Database::open_in_memory().unwrap();
        let pty = PtyManager::new();
        let root = tempfile::tempdir().unwrap();
        register_test_workspace(&db, "ws", root.path());
        db.trust_path(root.path()).unwrap();
        let mut spawn = request("", Path::new(""), &[], None);
        spawn.workspace_id = "ws".into();
        spawn.harness_id = None;
        if cfg!(windows) {
            spawn.program = Some("cmd.exe".into());
            spawn.args = vec!["/K".into()];
        } else {
            spawn.program = Some("/bin/sh".into());
            spawn.args = vec!["-c".into(), "sleep 30".into()];
        }
        spawn_workspace_pty(&db, &pty, spawn.clone(), |_, _| {}).unwrap();
        assert!(pty.write("pane", b"").is_ok());
        let mut output = pty.subscribe_output("pane").unwrap();
        let canonical = canonical_directory(root.path()).unwrap();
        revoke_path_and_stop_panes(&db, &pty, canonical.to_str().unwrap()).unwrap();
        assert!(matches!(pty.write("pane", b""), Err(AppError::NotFound(_))));
        assert!(pty.subscribe_output("pane").is_err());
        let mut cursor = 0;
        loop {
            match output.next(cursor, std::time::Duration::ZERO).unwrap() {
                OutputUpdate::Output(frame) => cursor = frame.next_offset,
                OutputUpdate::Closed => break,
                OutputUpdate::Idle => panic!("Revoked pane output subscription remained open"),
            }
        }
        assert!(spawn_workspace_pty(&db, &pty, spawn.clone(), |_, _| {})
            .unwrap_err().to_string().contains("Restricted Mode"));
        db.trust_path(root.path()).unwrap();
        spawn_workspace_pty(&db, &pty, spawn.clone(), |_, _| {}).unwrap();
        assert!(!revoke_workspace_and_stop_panes(&db, &pty, "ws").unwrap().trusted);
        assert!(matches!(pty.write("pane", b""), Err(AppError::NotFound(_))));
        assert!(spawn_workspace_pty(&db, &pty, spawn, |_, _| {}).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn revoking_trust_stops_a_background_process_that_ignores_hangup() {
        let db = Database::open_in_memory().unwrap();
        let pty = PtyManager::new();
        let root = tempfile::tempdir().unwrap();
        register_test_workspace(&db, "ws", root.path());
        db.trust_path(root.path()).unwrap();
        let mut spawn = request("", root.path(), &["-c", "sh -c 'trap \"\" HUP; echo $$; exec sleep 30' & wait"], None);
        spawn.workspace_id = "ws".into();
        spawn.program = Some("/bin/sh".into());
        spawn.harness_id = None;
        let (send, receive) = std::sync::mpsc::channel();
        spawn_workspace_pty(&db, &pty, spawn, move |event, _| {
            if let PtyStreamEvent::Output { data } = event {
                let _ = send.send(data);
            }
        }).unwrap();
        let mut output = String::new();
        while !output.contains('\n') {
            output.push_str(&receive.recv_timeout(std::time::Duration::from_secs(3)).unwrap());
        }
        let pid = output.trim().parse::<libc::pid_t>().unwrap();
        assert!(pid > 1);
        let is_running = || {
            let process = std::process::Command::new("ps")
                .args(["-o", "stat=", "-p", &pid.to_string()])
                .output().unwrap();
            process.status.success() && !String::from_utf8_lossy(&process.stdout).trim().starts_with('Z')
        };
        assert!(is_running());
        revoke_workspace_and_stop_panes(&db, &pty, "ws").unwrap();
        for _ in 0..100 {
            if !is_running() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        // Clean up even if the regression reappears.
        unsafe { libc::kill(pid, libc::SIGKILL) };
        panic!("Background process survived workspace trust revocation");
    }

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
    fn exit_scan_tracks_an_assigned_or_explicit_session_without_guessing() {
        let cwd = Path::new("project");
        let mut fresh = request("claude", cwd, &[], None);
        let (_, id) = exit_scan_session(&mut fresh).unwrap();
        assert_eq!(fresh.args, ["--session-id", &id]);
        let mut resumed = request("codex", cwd, &["resume", &id], Some(0));
        assert_eq!(exit_scan_session(&mut resumed), Some(("codex".into(), id)));
        assert!(exit_scan_session(&mut request("codex", cwd, &[], None)).is_none());
        assert!(exit_scan_session(&mut request("claude", cwd, &["--continue"], None)).is_none());
    }

    #[test]
    fn codex_does_not_scan_custom_args_for_resume() {
        let home = tempfile::tempdir().unwrap();
        let cwd = home.path();
        std::fs::create_dir_all(cwd.join(".codex/sessions")).unwrap();
        let args = ["--config", "resume", "--other"];
        let mut req = request("codex", cwd, &args, None);
        assert!(sanitize_resume_request(&mut req, |_, _, _| panic!("no managed resume")).is_none());
        assert_eq!(req.args, args);

        let mut req = request("codex", cwd, &["--config", "resume", "resume", "missing"], Some(2));
        strip_managed_resume_conflicts(&mut req);
        let fallback = sanitize_resume_request(&mut req, |harness, id, cwd| {
            assert_eq!(id, "missing");
            crate::harness::resume::session_exists(
                harness, id, cwd, home.path(), Some(OsStr::new("")),
            )
        }).unwrap();
        assert_eq!(req.args, ["--config", "resume"]);
        assert_eq!(fallback.discarded_session_id, "missing");
        assert_eq!(fallback.replacement_session_id, None);
    }

    #[test]
    fn managed_gemini_resume_uses_latest_and_strips_competing_options() {
        let mut req = request("gemini", Path::new("."), &["--resume=old", "--model", "sample", "--resume", "stored"], Some(3));
        strip_managed_resume_conflicts(&mut req);
        assert_eq!(req.args, ["--model", "sample", "--resume", "latest"]);
        assert_eq!(req.resume_arg_index, Some(2));
    }

    #[test]
    fn wsl_gemini_resume_replaces_the_preset_target() {
        let args = ["--resume", "2", "--model", "sample", "--resume", "latest", "--", "prompt"];
        let mut req = request("gemini", Path::new("."), &args, Some(4));
        req.shell_profile = Some("wsl:Ubuntu".into());
        strip_managed_resume_conflicts(&mut req);
        assert_eq!(req.args, ["--model", "sample", "--resume", "latest", "--", "prompt"]);
        assert_eq!(req.resume_arg_index, Some(2));
    }

    #[test]
    fn managed_resume_is_preserved_until_configured_history_is_readable() {
        let home = tempfile::tempdir().unwrap();
        let cwd = home.path();
        let configured = cwd.join("relocated");
        for (harness, flag, history) in [
            ("codex", "resume", configured.join("sessions")),
            (
                "claude", "--resume",
                configured.join("projects").join(resume::encode_claude_project_dir(cwd)),
            ),
        ] {
            let args = [flag, "saved-session"];
            let mut req = request(harness, cwd, &args, Some(0));
            let lookup = |harness: &str, id: &str, cwd: &Path| {
                resume::session_exists(harness, id, cwd, home.path(), Some(configured.as_os_str()))
            };
            assert!(sanitize_resume_request(&mut req, lookup).is_none());
            assert_eq!(req.args, args);
            std::fs::create_dir_all(history).unwrap();
            assert!(sanitize_resume_request(&mut req, lookup).is_some());
        }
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
        let fallback = sanitize_resume_request(&mut req, |harness, id, cwd| {
            crate::harness::resume::session_exists(
                harness, id, cwd, home.path(), Some(OsStr::new("")),
            )
        });
        assert_eq!(req.args, args);
        assert!(fallback.is_none());
    }

    #[test]
    fn opencode_stale_generated_session_uses_short_flag() {
        let home = tempfile::tempdir().unwrap();
        let mut req = request(
            "opencode",
            home.path(),
            &["--model", "example", "--session", "missing"],
            Some(2),
        );
        let fallback = sanitize_resume_request(&mut req, |harness, id, _| {
            assert_eq!((harness, id), ("opencode", "missing"));
            false
        }).unwrap();
        assert_eq!(req.args, ["--model", "example"]);
        assert_eq!(fallback.replacement_session_id, None);
    }

    #[test]
    fn claude_fallback_assigns_and_reports_a_new_session_id() {
        let cwd = Path::new("project");
        let mut req = request("claude", cwd, &["--model", "opus", "--resume", "stale"], Some(2));
        let fallback = sanitize_resume_request(&mut req, |_, _, _| false).unwrap();
        let replacement = fallback.replacement_session_id.as_deref().unwrap();
        assert_eq!(fallback.discarded_session_id, "stale");
        assert!(uuid::Uuid::parse_str(replacement).is_ok());
        assert_eq!(req.args, ["--model", "opus", "--session-id", replacement]);
    }

    #[test]
    fn claude_fallback_does_not_override_explicit_session_options() {
        let cwd = Path::new("project");
        let mut req = request("claude", cwd, &["--session-id=custom", "--resume", "stale"], Some(1));
        let fallback = sanitize_resume_request(&mut req, |_, _, _| false).unwrap();
        assert_eq!(fallback.replacement_session_id, None);
        assert_eq!(req.args, ["--session-id=custom"]);
    }
}
