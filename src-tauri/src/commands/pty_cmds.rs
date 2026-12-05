use crate::db::{ApprovalEventRecord, Database};
use crate::error::AppResult;
use crate::harness::auth::build_harness_env;
use crate::harness::{policy, resume};
use crate::pty::shell::{detect_available_shells, list_wsl_distros as get_wsl_distros, ShellProfile};
use crate::pty::{PtyManager, PtyStreamEvent, SpawnPtyRequest};
use serde::Serialize;
use std::ffi::OsStr;
use std::path::Path;
use tauri::ipc::Channel;
use tauri::State;

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResumeFallback {
    discarded_session_id: String,
    replacement_session_id: Option<String>,
}

#[tauri::command]
pub fn spawn_pane_pty(
    db: State<'_, Database>,
    pty: State<'_, PtyManager>,
    mut request: SpawnPtyRequest,
    on_event: Channel<PtyStreamEvent>,
) -> AppResult<Option<ResumeFallback>> {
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
    pty.spawn(request, requires_direct_launch, move |event| {
        let _ = on_event.send(event);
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

fn sanitize_resume_request(
    request: &mut SpawnPtyRequest,
    session_exists: impl FnOnce(&str, &str, &Path) -> bool,
) -> Option<ResumeFallback> {
    let index = request.resume_arg_index?;
    let harness_id = request.harness_id.as_deref()?;
    let program = request.program.as_deref()?;
    if request
        .shell_profile
        .as_deref()
        .is_some_and(|profile| profile.starts_with("wsl:"))
        || (!program.eq_ignore_ascii_case(harness_id)
            && !program.ends_with(&format!("{harness_id}.cmd"))
            && !program.ends_with(&format!("{harness_id}.exe")))
    {
        return None;
    }

    let resume_flag = match harness_id {
        "claude" => "--resume",
        "codex" => "resume",
        "opencode" => "-s",
        _ => return None,
    };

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
        std::fs::create_dir_all(cwd.join(".codex/sessions")).unwrap();
        let args = ["--config", "resume", "--other"];
        let mut req = request("codex", cwd, &args, None);
        assert!(sanitize_resume_request(&mut req, |_, _, _| panic!("no managed resume")).is_none());
        assert_eq!(req.args, args);

        let mut req = request("codex", cwd, &["--config", "resume", "resume", "missing"], Some(2));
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
            &["--model", "example", "-s", "missing"],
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
