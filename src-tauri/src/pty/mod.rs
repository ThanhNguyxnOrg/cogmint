pub mod shell;

use crate::db::ApprovalEventRecord;
use crate::error::{AppError, AppResult};
use crate::harness::attention::{AttentionState, AttentionTracker};
use crate::harness::policy::{
    answer_bytes, decide, ApprovalAction, ApprovalPolicy, ApprovalPromptDetector,
};
use crate::pty::shell::{build_wsl_command, detect_available_shells};
use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug, Serialize)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    tag = "event",
    content = "data"
)]
pub enum PtyStreamEvent {
    Output {
        data: String,
    },
    Exit {
        exit_code: Option<i32>,
    },
    Attention {
        state: String,
        latest_words: Option<String>,
    },
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpawnPtyRequest {
    pub pane_id: String,
    pub cwd: String,
    pub cols: u16,
    pub rows: u16,
    #[serde(default)]
    pub harness_id: Option<String>,
    pub program: Option<String>,
    #[serde(default)]
    pub args: Vec<String>,
    pub resume_arg_index: Option<usize>,
    #[serde(default)]
    pub env: HashMap<String, String>,
    pub shell_profile: Option<String>,
    /// Env vars to REMOVE from the child environment (profile Strip mode).
    #[serde(default)]
    pub strip_env: Vec<String>,
}

/// Decodes incoming PTY bytes into valid UTF-8, buffering any incomplete trailing
/// multi-byte UTF-8 sequence in `carry` until the next chunk arrives.
pub fn decode_utf8_chunk(carry: &mut Vec<u8>, incoming: &[u8]) -> String {
    if incoming.is_empty() && carry.is_empty() {
        return String::new();
    }

    let mut combined = Vec::with_capacity(carry.len() + incoming.len());
    combined.extend_from_slice(carry);
    combined.extend_from_slice(incoming);
    carry.clear();

    let mut out = String::new();
    let mut idx = 0;

    while idx < combined.len() {
        match std::str::from_utf8(&combined[idx..]) {
            Ok(valid) => {
                out.push_str(valid);
                break;
            }
            Err(err) => {
                let valid_len = err.valid_up_to();
                if valid_len > 0 {
                    out.push_str(
                        std::str::from_utf8(&combined[idx..idx + valid_len]).unwrap_or_default(),
                    );
                }
                idx += valid_len;
                match err.error_len() {
                    Some(invalid_len) => {
                        out.push('\u{FFFD}');
                        idx += invalid_len;
                    }
                    None => {
                        // Incomplete UTF-8 sequence at end of buffer — save for next chunk
                        carry.extend_from_slice(&combined[idx..]);
                        break;
                    }
                }
            }
        }
    }

    out
}

struct PtySession {
    cwd: std::path::PathBuf,
    child_pid: Option<u32>,
    master: Box<dyn MasterPty + Send>,
    writer_handle: Arc<Mutex<Box<dyn Write + Send>>>,
    child: Box<dyn Child + Send + Sync>,
}

fn terminate_process_tree(child: &mut Box<dyn Child + Send + Sync>, pid: Option<u32>) {
    #[cfg(target_os = "windows")]
    if let Some(id) = pid {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = std::process::Command::new("taskkill")
            .args(["/T", "/F", "/PID", &id.to_string()])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
    }
    #[cfg(not(target_os = "windows"))]
    let _ = pid;
    let _ = child.kill();
}

#[derive(Default)]
pub struct PtyManager {
    sessions: Arc<Mutex<HashMap<String, PtySession>>>,
    /// Approval policies per harness id (kept in memory, mirrored to SQLite).
    policies: Arc<Mutex<HashMap<String, ApprovalPolicy>>>,
}

#[derive(Default)]
enum ApprovalAttention {
    #[default]
    Normal,
    Deferred,
    Ignored,
}

fn answer_approval(
    detector: &mut ApprovalPromptDetector,
    output: &str,
    policy: &ApprovalPolicy,
    event: impl FnOnce(&str) -> AppResult<()>,
    writer: &Mutex<impl Write>,
) -> AppResult<ApprovalAttention> {
    let Some((prompt, preview)) = detector.on_output(output) else {
        return Ok(if policy.enabled
            && policy.rules.iter().any(|rule| rule.action == ApprovalAction::Ignore)
            && detector.has_pending_prompt()
        {
            ApprovalAttention::Deferred
        } else {
            ApprovalAttention::Normal
        });
    };
    let action = decide(policy, prompt);
    if action == ApprovalAction::Ignore {
        return Ok(ApprovalAttention::Ignored);
    }
    let Some(bytes) = answer_bytes(action) else {
        return Ok(ApprovalAttention::Normal);
    };
    let Ok(mut writer) = writer.try_lock() else {
        return Ok(ApprovalAttention::Normal);
    };
    event(preview)?;
    writer.write_all(bytes)?;
    writer.flush()?;
    Ok(ApprovalAttention::Normal)
}

fn track_output_attention(
    tracker: &mut AttentionTracker,
    deferred: &mut String,
    output: &str,
    now_ms: i64,
    approval: ApprovalAttention,
) -> Option<(AttentionState, Option<String>)> {
    if matches!(approval, ApprovalAttention::Normal) {
        if deferred.is_empty() {
            return tracker.on_output(output, now_ms);
        }
        deferred.push_str(output);
        return tracker.on_output(&std::mem::take(deferred), now_ms);
    }
    let (attention, tail) = if let Some(newline) = output.rfind('\n') {
        let (earlier, tail) = output.split_at(newline + 1);
        deferred.push_str(earlier);
        (tracker.on_output(&std::mem::take(deferred), now_ms), tail)
    } else {
        (None, output)
    };
    if matches!(approval, ApprovalAttention::Deferred) {
        deferred.push_str(tail);
    } else {
        deferred.clear();
    }
    attention
}

impl PtyManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_approval_policy(&self, policy: ApprovalPolicy) {
        if let Ok(mut map) = self.policies.lock() {
            map.insert(policy.harness_id.clone(), policy);
        }
    }

    pub fn spawn<F, A>(&self, req: SpawnPtyRequest, on_event: F, audit: A) -> AppResult<()>
    where
        F: Fn(PtyStreamEvent) + Send + Sync + 'static,
        A: Fn(&ApprovalEventRecord) -> AppResult<()> + Send + 'static,
    {
        // Terminate existing session with same pane_id if present
        let _ = self.kill(&req.pane_id);

        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows: req.rows.max(4),
                cols: req.cols.max(20),
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| AppError::Pty(format!("Failed to open PTY: {e}")))?;

        let (program, args) = resolve_spawn_command(&req)?;
        let mut cmd = CommandBuilder::new(&program);
        for arg in &args {
            cmd.arg(arg);
        }
        if !req.cwd.is_empty() && std::path::Path::new(&req.cwd).exists() {
            cmd.cwd(&req.cwd);
        }
        cmd.env("TERM", "xterm-256color");
        // Profile Strip mode: remove the harness' own credential vars from the
        // child so an ambient key cannot silently turn a subscription into
        // pay-as-you-go (vibe-kanban's disable_api_key, generalized).
        for var in &req.strip_env {
            cmd.env_remove(var);
        }
        cmd.env("COLORTERM", "truecolor");
        for (k, v) in &req.env {
            cmd.env(k, v);
        }

        let child = pair
            .slave
            .spawn_command(cmd)
            .map_err(|e| AppError::Pty(format!("Failed to spawn '{program}': {e}")))?;
        drop(pair.slave);

        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(|e| AppError::Pty(format!("Failed to clone PTY reader: {e}")))?;
        let writer = pair
            .master
            .take_writer()
            .map_err(|e| AppError::Pty(format!("Failed to take PTY writer: {e}")))?;
        let writer_handle = Arc::new(Mutex::new(writer));

        let pane_id = req.pane_id.clone();
        let child_pid = child.process_id();
        let cwd_buf = std::path::PathBuf::from(&req.cwd);
        {
            let mut map = self
                .sessions
                .lock()
                .map_err(|e| AppError::Pty(format!("PTY mutex poisoned: {e}")))?;
            map.insert(
                pane_id.clone(),
                PtySession {
                    cwd: cwd_buf,
                    child_pid,
                    master: pair.master,
                    writer_handle: Arc::clone(&writer_handle),
                    child,
                },
            );
        }

        let sessions_ref = Arc::clone(&self.sessions);
        let policies_ref = Arc::clone(&self.policies);
        let on_event = Arc::new(on_event);
        let harness_label = req.program.clone().unwrap_or_else(|| "shell".into());
        let approval_harness_id = req.harness_id.clone();
        std::thread::Builder::new()
            .name(format!("pty-reader-{}", pane_id))
            .spawn(move || {
                let mut buf = [0u8; 4096];
                let mut carry = Vec::new();
                let mut tracker = AttentionTracker::new(harness_label);
                let mut approval = ApprovalPromptDetector::default();
                let mut deferred_attention = String::new();
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            let text = decode_utf8_chunk(&mut carry, &buf[..n]);
                            if !text.is_empty() {
                                let now_ms = chrono::Utc::now().timestamp_millis();
                                let mut approval_attention = ApprovalAttention::Normal;
                                if let Some(harness_id) = &approval_harness_id {
                                    let policy = policies_ref
                                        .lock()
                                        .ok()
                                        .and_then(|policies| policies.get(harness_id).cloned());
                                    if let Some(policy) = policy {
                                        match answer_approval(
                                            &mut approval,
                                            &text,
                                            &policy,
                                            |preview| audit(&ApprovalEventRecord {
                                                id: 0,
                                                pane_id: pane_id.clone(),
                                                harness_id: harness_id.clone(),
                                                prompt_preview: preview.to_owned(),
                                                action: "auto_approve".into(),
                                                created_at: now_ms,
                                            }),
                                            &writer_handle,
                                        ) {
                                            Ok(attention) => approval_attention = attention,
                                            Err(err) => eprintln!("Could not auto-answer approval: {err}"),
                                        }
                                    } else {
                                        approval = ApprovalPromptDetector::default();
                                    }
                                }
                                if let Some((state, latest_words)) = track_output_attention(
                                    &mut tracker, &mut deferred_attention, &text, now_ms, approval_attention,
                                ) {
                                    on_event(PtyStreamEvent::Attention {
                                        state: state.as_str().to_string(),
                                        latest_words,
                                    });
                                }
                                on_event(PtyStreamEvent::Output { data: text });
                            }
                        }
                        Err(_) => break,
                    }
                }
                if !carry.is_empty() {
                    let trailing = String::from_utf8_lossy(&carry).to_string();
                    on_event(PtyStreamEvent::Output { data: trailing });
                }

                let exit_code = sessions_ref
                    .lock()
                    .ok()
                    .and_then(|mut map| map.remove(&pane_id))
                    .and_then(|mut sess| sess.child.wait().ok())
                    .map(|status| status.exit_code() as i32);

                let (final_state, latest_words) = tracker.on_exit(exit_code);
                on_event(PtyStreamEvent::Attention {
                    state: final_state.as_str().to_string(),
                    latest_words,
                });
                on_event(PtyStreamEvent::Exit { exit_code });
            })
            .map_err(|e| AppError::Pty(format!("Failed to spawn PTY reader thread: {e}")))?;

        Ok(())
    }

    pub fn write(&self, pane_id: &str, data: &[u8]) -> AppResult<()> {
        let writer = self
            .sessions
            .lock()
            .map_err(|e| AppError::Pty(format!("PTY mutex poisoned: {e}")))?
            .get(pane_id)
            .map(|sess| Arc::clone(&sess.writer_handle))
            .ok_or_else(|| AppError::NotFound(format!("PTY session '{pane_id}' not found")))?;
        let mut writer = writer
            .lock()
            .map_err(|e| AppError::Pty(format!("PTY writer mutex poisoned: {e}")))?;
        writer
            .write_all(data)
            .map_err(|e| AppError::Pty(format!("PTY write failed: {e}")))?;
        writer
            .flush()
            .map_err(|e| AppError::Pty(format!("PTY flush failed: {e}")))?;
        Ok(())
    }

    pub fn resize(&self, pane_id: &str, cols: u16, rows: u16) -> AppResult<()> {
        let map = self
            .sessions
            .lock()
            .map_err(|e| AppError::Pty(format!("PTY mutex poisoned: {e}")))?;
        let sess = map
            .get(pane_id)
            .ok_or_else(|| AppError::NotFound(format!("PTY session '{pane_id}' not found")))?;
        sess.master
            .resize(PtySize {
                rows: rows.max(4),
                cols: cols.max(20),
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| AppError::Pty(format!("PTY resize failed: {e}")))?;
        Ok(())
    }

    pub fn kill(&self, pane_id: &str) -> AppResult<()> {
        let mut map = self
            .sessions
            .lock()
            .map_err(|e| AppError::Pty(format!("PTY mutex poisoned: {e}")))?;
        if let Some(mut sess) = map.remove(pane_id) {
            let pid = sess.child_pid;
            terminate_process_tree(&mut sess.child, pid);
            drop(sess);
        }
        Ok(())
    }

    pub fn kill_in_cwd(&self, dir: &std::path::Path) {
        if let Ok(mut map) = self.sessions.lock() {
            let target_ids: Vec<String> = map
                .iter()
                .filter(|(_, s)| s.cwd == dir || s.cwd.starts_with(dir))
                .map(|(id, _)| id.clone())
                .collect();
            for id in target_ids {
                if let Some(mut sess) = map.remove(&id) {
                    let pid = sess.child_pid;
                    terminate_process_tree(&mut sess.child, pid);
                }
            }
        }
    }

    pub fn kill_all(&self) {
        if let Ok(mut map) = self.sessions.lock() {
            for (_, mut sess) in map.drain() {
                let pid = sess.child_pid;
                terminate_process_tree(&mut sess.child, pid);
            }
        }
    }
}

fn resolve_spawn_command(req: &SpawnPtyRequest) -> AppResult<(String, Vec<String>)> {
    if let Some(profile) = &req.shell_profile {
        if let Some(distro) = profile.strip_prefix("wsl:") {
            let mut argv = Vec::new();
            if let Some(prog) = &req.program {
                argv.push(prog.clone());
                argv.extend(req.args.iter().cloned());
            }
            return Ok(build_wsl_command(distro, &req.cwd, &argv));
        }
    }

    if let Some(prog) = &req.program {
        if !prog.trim().is_empty() {
            #[cfg(target_os = "windows")]
            {
                let resolved = crate::harness::detect::detect_command_path(prog)
                    .unwrap_or_else(|| prog.clone());
                let lower = resolved.to_ascii_lowercase();
                if lower.ends_with(".cmd") || lower.ends_with(".bat") {
                    let mut cmd_args = vec!["/C".to_string(), resolved];
                    cmd_args.extend(req.args.iter().cloned());
                    return Ok(("cmd.exe".to_string(), cmd_args));
                }
                return Ok((resolved, req.args.clone()));
            }
            #[cfg(not(target_os = "windows"))]
            {
                let resolved = crate::harness::detect::detect_command_path(prog)
                    .unwrap_or_else(|| prog.clone());
                return Ok((resolved, req.args.clone()));
            }
        }
    }

    let shells = detect_available_shells();
    if let Some(profile) = &req.shell_profile {
        if let Some(found) = shells.iter().find(|s| &s.id == profile) {
            return Ok((found.program.clone(), found.args.clone()));
        }
    }
    let default = shells
        .into_iter()
        .next()
        .ok_or_else(|| AppError::Pty("No usable shell found on this system".into()))?;
    Ok((default.program, default.args))
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_recognized_approval_is_answered_after_audit() {
        let db = crate::db::Database::open_in_memory().unwrap();
        let mut policy = ApprovalPolicy::default_for("claude", 0);
        policy.enabled = true;
        policy.rules.push(crate::harness::policy::ApprovalRule {
            pattern: "read file".into(),
            action: crate::harness::policy::ApprovalAction::AutoApprove,
        });
        let mut detector = ApprovalPromptDetector::default();
        let written = Mutex::new(Vec::new());
        for text in [
            "Waiting for approval to read a file\x07\n",
            "Do you want to proceed? [y/N]\n",
            "read file [y/N]\n",
            "Example: Allow read file? [y/N]\n",
            "Allow read file? [y/N]\nThis is a log entry\n",
            "Allow read file? [y/",
        ] {
            answer_approval(&mut detector, text, &policy, |_| panic!("unexpected audit"), &written)
                .unwrap();
        }
        assert!(written.lock().unwrap().is_empty());

        let audit = |preview: &str| db.record_approval_event(&ApprovalEventRecord {
            id: 0,
            pane_id: "pane-1".into(),
            harness_id: "claude".into(),
            prompt_preview: preview.into(),
            action: "auto_approve".into(),
            created_at: 42,
        });
        answer_approval(&mut detector, "N]\x07", &policy, audit, &written).unwrap();
        answer_approval(&mut detector, "\x07", &policy, audit, &written).unwrap();
        assert_eq!(&*written.lock().unwrap(), b"y\r");
        let events = db.list_approval_events(10).unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].pane_id, "pane-1");
        assert_eq!(events[0].harness_id, "claude");
        assert_eq!(events[0].prompt_preview, "Allow …? [y/n]");
        assert_eq!(events[0].action, "auto_approve");
    }

    #[test]
    fn audit_failure_prevents_auto_answer() {
        let mut policy = ApprovalPolicy::default_for("claude", 0);
        policy.enabled = true;
        policy.rules.push(crate::harness::policy::ApprovalRule {
            pattern: "read file".into(),
            action: crate::harness::policy::ApprovalAction::AutoApprove,
        });
        let written = Mutex::new(Vec::new());
        let result = answer_approval(
            &mut ApprovalPromptDetector::default(),
            "Approve read file? (y/N)",
            &policy,
            |_| Err(AppError::External("audit unavailable".into())),
            &written,
        );
        assert!(result.is_err());
        assert!(written.lock().unwrap().is_empty());
    }

    #[test]
    fn approval_processing_does_not_wait_for_a_busy_writer() {
        let mut policy = ApprovalPolicy::default_for("claude", 0);
        policy.enabled = true;
        policy.rules.push(crate::harness::policy::ApprovalRule {
            pattern: "read file".into(),
            action: crate::harness::policy::ApprovalAction::AutoApprove,
        });
        let writer = Mutex::new(Vec::<u8>::new());
        let busy = writer.lock().unwrap();
        answer_approval(
            &mut ApprovalPromptDetector::default(),
            "Allow read file? [y/N]",
            &policy,
            |_| panic!("no reply should be audited while the writer is busy"),
            &writer,
        )
        .unwrap();
        assert!(busy.is_empty());
    }

    #[test]
    fn ignored_approval_does_not_alert_or_send_input() {
        let mut policy = ApprovalPolicy::default_for("claude", 0);
        policy.enabled = true;
        policy.rules.push(crate::harness::policy::ApprovalRule {
            pattern: "read file".into(),
            action: ApprovalAction::Ignore,
        });
        let writer = Mutex::new(Vec::new());
        let mut detector = ApprovalPromptDetector::default();
        let mut tracker = AttentionTracker::new("claude");
        let mut deferred = String::new();
        for text in ["Allow read", " file? [y/N]\x07"] {
            let approval = answer_approval(
                &mut detector, text, &policy, |_| panic!("ignored prompt must not answer"), &writer,
            ).unwrap();
            assert!(track_output_attention(&mut tracker, &mut deferred, text, 0, approval).is_none());
        }
        assert!(writer.lock().unwrap().is_empty());
        let text = "\nAllow write file? [y/N]\x07";
        let approval = answer_approval(
            &mut detector, text, &policy, |_| panic!("unmatched prompt must not answer"), &writer,
        ).unwrap();
        assert_eq!(
            track_output_attention(&mut tracker, &mut deferred, text, 1, approval).unwrap().0,
            AttentionState::NeedsAttention,
        );
    }
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn test_pty_utf8_boundary_buffering() {
        let full = "Tiếng Việt ──▶ ok".as_bytes();
        let split = 4; // mid-codepoint of 'ế'
        let mut carry = Vec::new();
        let part1 = decode_utf8_chunk(&mut carry, &full[..split]);
        let part2 = decode_utf8_chunk(&mut carry, &full[split..]);
        assert_eq!(format!("{part1}{part2}"), "Tiếng Việt ──▶ ok");
        assert!(carry.is_empty());
    }

    #[test]
    fn test_pty_kill_cleans_up_session_and_closes_channel() {
        let mgr = PtyManager::new();
        let (tx, rx) = mpsc::channel();

        let (prog, args) = if cfg!(target_os = "windows") {
            ("cmd.exe".to_string(), vec!["/K".into(), "echo".into(), "hello_pty".into()])
        } else {
            ("/bin/sh".to_string(), vec!["-c".into(), "echo hello_pty; sleep 30".into()])
        };

        mgr.spawn(
            SpawnPtyRequest {
                pane_id: "pane-test".into(),
                cwd: std::env::temp_dir().to_string_lossy().to_string(),
                cols: 80,
                rows: 24,
                harness_id: None,
                program: Some(prog),
                args,
                resume_arg_index: None,
                env: HashMap::new(),
                shell_profile: None,
            },
            move |evt| {
                let _ = tx.send(evt);
            },
            |_| Ok(()),
        )
        .unwrap();

        let mut collected = String::new();
        for _ in 0..30 {
            if let Ok(PtyStreamEvent::Output { data }) = rx.recv_timeout(Duration::from_millis(250)) {
                if data.contains("\x1b[6n") {
                    // ConPTY waits for terminal DSR cursor-position response in headless tests
                    let _ = mgr.write("pane-test", b"\x1b[1;1R");
                }
                collected.push_str(&data);
                if collected.contains("hello_pty") {
                    break;
                }
            }
        }
        assert!(
            collected.contains("hello_pty"),
            "expected PTY output containing hello_pty, got: {collected:?}"
        );

        mgr.kill("pane-test").unwrap();
        let err = mgr.write("pane-test", b"hi\n").unwrap_err();
        assert!(matches!(err, AppError::NotFound(_)));
    }
}
