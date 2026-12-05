pub mod shell;

use crate::error::{AppError, AppResult};
use crate::harness::attention::{AttentionState, AttentionTracker};
use crate::pty::shell::{build_wsl_command, detect_available_shells};
use crate::remote::transport::{OutputSubscription, OutputUpdate, PaneOutput, PaneSummary, RemotePort};
use crate::remote::{RemoteError, FRAME_TEXT_CAP};
use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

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
        closed: bool,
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
    #[serde(default)]
    pub workspace_id: String,
    #[serde(default)]
    pub cwd: String,
    #[serde(default)]
    pub automation: bool,
    pub cols: u16,
    pub rows: u16,
    #[serde(default)]
    pub harness_id: Option<String>,
    pub program: Option<String>,
    #[serde(default)]
    pub args: Vec<String>,
    pub resume_arg_index: Option<usize>,
    #[serde(default)]
    pub skip_approval_policy: bool,
    #[serde(default)]
    pub env: HashMap<String, String>,
    pub shell_profile: Option<String>,
    /// Env vars to REMOVE from the child environment (profile Strip mode).
    #[serde(skip)]
    pub strip_env: Vec<String>,
    /// "ask" | "auto" | "yolo" — autonomy for this launch (default: ask).
    #[serde(default)]
    pub permission_mode: Option<String>,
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

/// How much output a pane remembers for readers that are not the UI: a phone
/// polling for new text, or an MCP client asking what happened since offset N.
/// The UI keeps its own buffer; this exists so "read" does not require the
/// desktop's memory.
pub const SCROLLBACK_CAP: usize = 256 * 1024;

/// A bounded ring of a pane's raw output with a monotonic byte offset.
struct Scrollback {
    bytes: std::collections::VecDeque<u8>,
    /// Absolute end offset of this pane's current output.
    total: u64,
    finished: bool,
}

impl Scrollback {
    fn new() -> Self {
        Self {
            bytes: std::collections::VecDeque::new(),
            total: 0,
            finished: false,
        }
    }

    fn push(&mut self, chunk: &[u8]) {
        if chunk.len() >= SCROLLBACK_CAP {
            // A single chunk larger than the ring: keep only its tail.
            let start = chunk.len() - SCROLLBACK_CAP;
            self.bytes.clear();
            self.bytes.extend(chunk[start..].iter().copied());
            self.total += chunk.len() as u64;
            return;
        }
        for &byte in chunk {
            if self.bytes.len() == SCROLLBACK_CAP {
                self.bytes.pop_front();
            }
            self.bytes.push_back(byte);
        }
        self.total += chunk.len() as u64;
    }

    /// Everything from `since` onward, and the offset the next read starts from.
    /// `truncated` is true when the ring has already dropped bytes before
    /// `since`, so the caller knows the middle is missing rather than assuming
    /// it saw everything.
    fn slice(&self, since: u64) -> (String, u64, bool) {
        self.slice_bounded(since, SCROLLBACK_CAP, false)
    }

    fn slice_bounded(&self, since: u64, limit: usize, finished: bool) -> (String, u64, bool) {
        let available = self.total.saturating_sub(self.bytes.len() as u64);
        // Bytes were dropped before `since` — the reader is asking for history
        // this ring no longer has. That is the only case worth flagging; a
        // `since` inside the surviving window is an ordinary read.
        let truncated = since < available;
        let from = since.clamp(available, self.total);
        let skip = (from - available) as usize;
        let bytes: Vec<_> = self.bytes.iter().skip(skip).take(limit).copied().collect();
        let end = from + bytes.len() as u64;
        let mut carry = Vec::new();
        let mut text = decode_utf8_chunk(&mut carry, &bytes);
        if finished && end == self.total {
            text.push_str(&String::from_utf8_lossy(&carry));
            carry.clear();
        }
        (text, end - carry.len() as u64, truncated)
    }
}

struct PaneScrollback {
    ring: Mutex<Scrollback>,
    changed: Condvar,
}

impl PaneScrollback {
    fn new(base: u64) -> Self {
        Self {
            ring: Mutex::new(Scrollback { total: base, ..Scrollback::new() }),
            changed: Condvar::new(),
        }
    }

    fn push(&self, bytes: &[u8]) {
        if let Ok(mut ring) = self.ring.lock() {
            if !ring.finished {
                ring.push(bytes);
                self.changed.notify_all();
            }
        }
    }

    fn finish(&self) -> Option<u64> {
        let mut ring = self.ring.lock().ok()?;
        ring.finished = true;
        self.changed.notify_all();
        Some(ring.total)
    }
}

impl OutputSubscription for Arc<PaneScrollback> {
    fn next(&mut self, since: u64, timeout: Duration) -> Result<OutputUpdate, RemoteError> {
        let mut ring = self.ring.lock().map_err(|_| RemoteError::NotAllowed("PTY output unavailable"))?;
        let chunk = |ring: &Scrollback| {
            // One invalid input byte can decode to a three-byte replacement.
            ring.slice_bounded(since, FRAME_TEXT_CAP / 3, ring.finished)
        };
        let (mut text, mut next_offset, mut truncated) = chunk(&ring);
        if next_offset == since && !truncated && !ring.finished {
            let total = ring.total;
            (ring, _) = self
                .changed
                .wait_timeout_while(ring, timeout, |ring| ring.total == total && !ring.finished)
                .map_err(|_| RemoteError::NotAllowed("PTY output unavailable"))?;
            (text, next_offset, truncated) = chunk(&ring);
        }
        Ok(if next_offset != since || truncated {
            OutputUpdate::Output(PaneOutput { text, next_offset, truncated })
        } else if ring.finished {
            OutputUpdate::Closed
        } else {
            OutputUpdate::Idle
        })
    }
}

/// One read of a pane's remembered output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaneOutputSlice {
    pub text: String,
    /// Pass as `since` next time.
    pub next_offset: u64,
    /// True when bytes before this slice were already dropped.
    pub truncated: bool,
}

struct PtySession {
    scrollback: Arc<PaneScrollback>,
    harness_id: Option<String>,
    needs_attention: Arc<AtomicBool>,
    closed: Arc<AtomicBool>,
    scan_key: Option<ExitScanKey>,
    cwd: PathBuf,
    workspace_id: String,
    canonical_path: PathBuf,
    child_pid: Option<u32>,
    master: Box<dyn MasterPty + Send>,
    writer_handle: Arc<Mutex<Box<dyn Write + Send>>>,
    child: Box<dyn Child + Send + Sync>,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ExitScanKey {
    pub harness: String,
    pub session_id: String,
    pub cwd: std::path::PathBuf,
    pub history: std::path::PathBuf,
}

fn scan_replaced_session(old: Option<&ExitScanKey>, next: Option<&ExitScanKey>) -> bool {
    old.is_some() && old != next
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn kill_session_member(pid: libc::pid_t, session_id: libc::pid_t) {
    unsafe {
        if pid > 1 && pid != libc::getpid() && libc::getsid(pid) == session_id {
            libc::kill(pid, libc::SIGKILL);
        }
    }
}

#[cfg(target_os = "linux")]
fn kill_session_members(session_id: libc::pid_t) {
    let Ok(entries) = std::fs::read_dir("/proc") else { return };
    for entry in entries.flatten() {
        let Some(pid) = entry.file_name().to_str().and_then(|name| name.parse::<libc::pid_t>().ok())
            .filter(|&pid| pid > 1) else { continue };
        let Ok(stat) = std::fs::read(entry.path().join("stat")) else { continue };
        // The command name can contain spaces and parentheses. The fields after it
        // start with state, parent PID, process group, and session ID.
        let Some(end) = stat.iter().rposition(|&byte| byte == b')') else { continue };
        let sid = std::str::from_utf8(&stat[end + 1..]).ok()
            .and_then(|fields| fields.split_ascii_whitespace().nth(3))
            .and_then(|field| field.parse::<libc::pid_t>().ok());
        if sid == Some(session_id) {
            // Recheck membership just before signaling in case the PID was recycled.
            kill_session_member(pid, session_id);
        }
    }
}

#[cfg(target_os = "macos")]
fn kill_session_members(session_id: libc::pid_t) {
    let count = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
    if count <= 0 {
        return;
    }
    let mut pids = vec![0 as libc::pid_t; count as usize + 64];
    let Ok(bytes) = libc::c_int::try_from(std::mem::size_of_val(pids.as_slice())) else {
        return;
    };
    let count = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), bytes) };
    for pid in pids.into_iter().take(count.max(0) as usize) {
        kill_session_member(pid, session_id);
    }
}

#[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
fn kill_session_members(session_id: libc::pid_t) {
    let _ = std::process::Command::new("pkill")
        .args(["-KILL", "-s", &session_id.to_string()])
        .output();
}

fn terminate_process_tree(session: &mut PtySession) {
    #[cfg(unix)]
    if let Some(pid) = session.child_pid.and_then(|pid| libc::pid_t::try_from(pid).ok()).filter(|&pid| pid > 1) {
        // portable-pty calls setsid before exec, so the child starts as its process-group leader.
        let foreground = session.master.process_group_leader();
        // The live child owns the session and the PTY reports its current foreground group.
        let killed = unsafe {
            if let Some(group) = foreground.filter(|&group| group > 1 && group != pid) {
                libc::kill(-group, libc::SIGKILL);
            }
            libc::kill(-pid, libc::SIGKILL) == 0
        };
        kill_session_members(pid);
        if killed {
            let _ = session.child.wait();
            return;
        }
    }
    #[cfg(target_os = "windows")]
    if let Some(id) = session.child_pid {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = std::process::Command::new("taskkill")
            .args(["/T", "/F", "/PID", &id.to_string()])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
    }
    let _ = session.child.kill();
}

#[derive(Default)]
struct PtySessions {
    live: HashMap<String, PtySession>,
    next_base: HashMap<String, u64>,
}

impl PtySessions {
    fn remove(&mut self, pane_id: &str) -> Option<PtySession> {
        let session = self.live.remove(pane_id)?;
        if let Some(end) = session.scrollback.finish() {
            // Leave every cursor from the old PTY before the new ring's window.
            self.next_base.insert(pane_id.into(), end + 1);
        }
        Some(session)
    }
}

#[derive(Default)]
/// A handle: cloning it shares the same session table, which is what the
/// remote listener needs to drive panes from its own thread.
#[derive(Clone)]
pub struct PtyManager {
    sessions: Arc<Mutex<PtySessions>>,
}

impl PtyManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub(crate) fn spawn<F>(
        &self,
        req: SpawnPtyRequest,
        canonical_path: PathBuf,
        require_direct_launch: bool,
        scan_key: Option<ExitScanKey>,
        on_event: F,
    ) -> AppResult<()>
    where
        F: Fn(PtyStreamEvent) + Send + Sync + 'static,
    {
        let cwd = Path::new(&req.cwd);
        if !cwd.is_dir() {
            return Err(AppError::InvalidInput("The terminal directory is unavailable.".into()));
        }
        let (program, args) = resolve_spawn_command(&req, require_direct_launch)?;
        // Terminate existing session with same pane_id if present
        let _ = self.stop(&req.pane_id, |old_key| scan_replaced_session(old_key, scan_key.as_ref()));

        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows: req.rows.max(4),
                cols: req.cols.max(20),
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| AppError::Pty(format!("Failed to open PTY: {e}")))?;

        let mut cmd = CommandBuilder::new(&program);
        for arg in &args {
            cmd.arg(arg);
        }
        cmd.cwd(cwd);
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        for (k, v) in &req.env {
            cmd.env(k, v);
        }
        for var in &req.strip_env {
            cmd.env_remove(var);
        }

        if !cwd.is_dir() {
            return Err(AppError::InvalidInput("The terminal directory is unavailable.".into()));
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
        let closed = Arc::new(AtomicBool::new(false));
        let needs_attention = Arc::new(AtomicBool::new(false));
        let reader_scrollback = {
            let mut map = self
                .sessions
                .lock()
                .map_err(|e| AppError::Pty(format!("PTY mutex poisoned: {e}")))?;
            if let Some(mut replaced) = map.remove(&pane_id) {
                let scan = scan_replaced_session(replaced.scan_key.as_ref(), scan_key.as_ref());
                replaced.closed.store(scan, Ordering::Release);
                terminate_process_tree(&mut replaced);
            }
            let base = map.next_base.remove(&pane_id).unwrap_or_default();
            let scrollback = Arc::new(PaneScrollback::new(base));
            map.live.insert(
                pane_id.clone(),
                PtySession {
                    scrollback: Arc::clone(&scrollback),
                    harness_id: req.harness_id.clone(),
                    needs_attention: Arc::clone(&needs_attention),
                    closed: Arc::clone(&closed),
                    scan_key,
                    cwd: cwd.to_path_buf(),
                    workspace_id: req.workspace_id,
                    canonical_path,
                    child_pid,
                    master: pair.master,
                    writer_handle,
                    child,
                },
            );
            scrollback
        };

        let sessions_ref = Arc::clone(&self.sessions);
        let on_event = Arc::new(on_event);
        let harness_label = req.program.clone().unwrap_or_else(|| "shell".into());
        std::thread::Builder::new()
            .name(format!("pty-reader-{}", pane_id))
            .spawn(move || {
                let mut buf = [0u8; 4096];
                let mut carry = Vec::new();
                let mut tracker = AttentionTracker::new(harness_label);
                let scrollback = reader_scrollback;
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            scrollback.push(&buf[..n]);
                            let text = decode_utf8_chunk(&mut carry, &buf[..n]);
                            if !text.is_empty() {
                                let now_ms = chrono::Utc::now().timestamp_millis();
                                if let Some((state, latest_words)) = tracker.on_output(&text, now_ms) {
                                    needs_attention.store(state == AttentionState::NeedsAttention, Ordering::Relaxed);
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
                let _ = scrollback.finish();
                if !carry.is_empty() {
                    let trailing = String::from_utf8_lossy(&carry).to_string();
                    on_event(PtyStreamEvent::Output { data: trailing });
                }

                let exit_code = sessions_ref
                    .lock()
                    .ok()
                    .and_then(|mut map| {
                        if map.live.get(&pane_id).is_some_and(|session| Arc::ptr_eq(&session.closed, &closed)) {
                            map.remove(&pane_id)
                        } else {
                            None
                        }
                    })
                    .and_then(|mut sess| sess.child.wait().ok())
                    .map(|status| status.exit_code() as i32);

                let (final_state, latest_words) = tracker.on_exit(exit_code);
                on_event(PtyStreamEvent::Attention {
                    state: final_state.as_str().to_string(),
                    latest_words,
                });
                on_event(PtyStreamEvent::Exit { exit_code, closed: closed.load(Ordering::Acquire) });
            })
            .map_err(|e| AppError::Pty(format!("Failed to spawn PTY reader thread: {e}")))?;

        Ok(())
    }

    /// Read a pane's remembered output since `since` (a byte offset this method
    /// handed out). For readers that are not the UI: a phone polling, or an MCP
    /// client asking what happened. `truncated` says the ring had already
    /// dropped bytes before the slice, so nobody mistakes a tail for the whole.
    pub fn output(&self, pane_id: &str, since: u64) -> AppResult<PaneOutputSlice> {
        let sessions = self
            .sessions
            .lock()
            .map_err(|e| AppError::Pty(format!("PTY mutex poisoned: {e}")))?;
        let Some(session) = sessions.live.get(pane_id) else {
            return Err(AppError::Pty(format!("no live pane: {pane_id}")));
        };
        let scrollback = session
            .scrollback
            .ring
            .lock()
            .map_err(|e| AppError::Pty(format!("PTY mutex poisoned: {e}")))?;
        let (text, next_offset, truncated) = scrollback.slice(since);
        Ok(PaneOutputSlice {
            text,
            next_offset,
            truncated,
        })
    }

    pub fn write(&self, pane_id: &str, data: &[u8]) -> AppResult<()> {
        let writer = self
            .sessions
            .lock()
            .map_err(|e| AppError::Pty(format!("PTY mutex poisoned: {e}")))?
            .live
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
            .live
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

    pub fn close(&self, pane_id: &str) -> AppResult<()> {
        self.stop(pane_id, |_| true)
    }

    fn stop(&self, pane_id: &str, should_scan: impl FnOnce(Option<&ExitScanKey>) -> bool) -> AppResult<()> {
        let mut map = self
            .sessions
            .lock()
            .map_err(|e| AppError::Pty(format!("PTY mutex poisoned: {e}")))?;
        if let Some(mut sess) = map.remove(pane_id) {
            sess.closed.store(should_scan(sess.scan_key.as_ref()), Ordering::Release);
            terminate_process_tree(&mut sess);
            drop(sess);
        }
        Ok(())
    }

    pub fn kill_for_workspace(&self, workspace_id: Option<&str>, canonical_path: Option<&Path>) {
        if let Ok(mut map) = self.sessions.lock() {
            let target_ids: Vec<String> = map
                .live
                .iter()
                .filter(|(_, s)| {
                    workspace_id == Some(s.workspace_id.as_str())
                        || canonical_path == Some(s.canonical_path.as_path())
                })
                .map(|(id, _)| id.clone())
                .collect();
            for id in target_ids {
                if let Some(mut sess) = map.remove(&id) {
                    terminate_process_tree(&mut sess);
                }
            }
        }
    }

    pub fn kill_all(&self) {
        if let Ok(mut map) = self.sessions.lock() {
            let ids: Vec<_> = map.live.keys().cloned().collect();
            for id in ids {
                if let Some(mut sess) = map.remove(&id) {
                    terminate_process_tree(&mut sess);
                }
            }
        }
    }
}

impl RemotePort for PtyManager {
    fn panes(&self) -> Vec<PaneSummary> {
        self.sessions.lock().map_or_else(
            |_| Vec::new(),
            |sessions| {
                sessions.live.iter().map(|(pane_id, session)| PaneSummary {
                    pane_id: pane_id.clone(),
                    title: session.harness_id.clone().unwrap_or_else(|| "Shell".into()),
                    harness_id: session.harness_id.clone().unwrap_or_else(|| "shell".into()),
                    state: if session.needs_attention.load(Ordering::Relaxed) {
                        "needs_attention".into()
                    } else {
                        "running".into()
                    },
                    cwd: session.cwd.to_string_lossy().into_owned(),
                }).collect()
            },
        )
    }

    fn output(&self, pane_id: &str, since: u64) -> Result<PaneOutput, RemoteError> {
        let out = PtyManager::output(self, pane_id, since)
            .map_err(|_| RemoteError::NotAllowed("PTY output unavailable"))?;
        Ok(PaneOutput { text: out.text, next_offset: out.next_offset, truncated: out.truncated })
    }

    fn subscribe_output(&self, pane_id: &str) -> Result<Box<dyn OutputSubscription>, RemoteError> {
        let sessions = self.sessions.lock().map_err(|_| RemoteError::NotAllowed("PTY unavailable"))?;
        let session = sessions.live.get(pane_id).ok_or(RemoteError::NotAllowed("no live pane"))?;
        Ok(Box::new(Arc::clone(&session.scrollback)))
    }

    fn write(&self, pane_id: &str, bytes: &[u8]) -> Result<(), RemoteError> {
        PtyManager::write(self, pane_id, bytes).map_err(|_| RemoteError::NotAllowed("PTY write failed"))
    }

    fn resize(&self, pane_id: &str, cols: u16, rows: u16) -> Result<(), RemoteError> {
        PtyManager::resize(self, pane_id, cols, rows).map_err(|_| RemoteError::NotAllowed("PTY resize failed"))
    }

    fn close(&self, pane_id: &str) -> Result<(), RemoteError> {
        PtyManager::close(self, pane_id).map_err(|_| RemoteError::NotAllowed("PTY close failed"))
    }
}


/// Defense in depth for harness autonomy: strips bypass flags the human did not
/// opt into, then appends the harness' *verified* flags for the chosen mode.
/// Unsupported harnesses/modes are a no-op — never an invented flag.
pub fn apply_permission_mode(mut req: SpawnPtyRequest) -> SpawnPtyRequest {
    use crate::harness::permissions::{apply_mode_args, PermissionMode};

    let Some(harness_id) = req.harness_id.as_deref() else {
        return req;
    };
    if !req.program.as_deref().is_some_and(|program| {
        crate::harness::matches_harness_command(program, harness_id)
    }) {
        return req;
    }
    let mode = match req.permission_mode.as_deref() {
        Some("auto") => PermissionMode::Auto,
        Some("yolo") => PermissionMode::Yolo,
        _ => PermissionMode::Ask,
    };
    let (args, removed) = apply_mode_args(harness_id, &req.args, mode);
    if !removed.is_empty() {
        eprintln!(
            "[cogmint] removed conflicting permission options from launch args: {}",
            removed.join(" ")
        );
    }
    req.args = args;
    req
}

fn resolve_spawn_command(
    req: &SpawnPtyRequest,
    #[cfg_attr(not(windows), allow(unused_variables))] require_direct_launch: bool,
) -> AppResult<(String, Vec<String>)> {
    if let Some(profile) = &req.shell_profile {
        if let Some(distro) = profile.strip_prefix("wsl:") {
            let mut argv = Vec::new();
            if let Some(prog) = &req.program {
                argv.push(prog.clone());
                argv.extend(req.args.iter().cloned());
            }
            return Ok(build_wsl_command(distro, &req.cwd, &argv, &req.strip_env));
        }
    }

    if let Some(prog) = &req.program {
        if !prog.trim().is_empty() {
            #[cfg(target_os = "windows")]
            {
                let resolved = crate::harness::detect::detect_command_path(prog);
                if require_direct_launch {
                    let native = resolve_windows_claude_policy_program(
                        prog,
                        resolved.as_deref(),
                        dirs::home_dir().as_deref(),
                    )?;
                    return Ok((native, req.args.clone()));
                }
                let resolved = resolved.unwrap_or_else(|| prog.clone());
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

#[cfg(any(windows, test))]
fn resolve_windows_claude_policy_program(
    requested: &str,
    resolved: Option<&str>,
    home: Option<&std::path::Path>,
) -> AppResult<String> {
    if let Some(native) = resolved.filter(|path| path.to_ascii_lowercase().ends_with(".exe")) {
        return Ok(native.to_owned());
    }
    if requested.eq_ignore_ascii_case("claude") || requested.eq_ignore_ascii_case("claude.exe") {
        if let Some(native) = home
            .map(|dir| dir.join(".local").join("bin").join("claude.exe"))
            .filter(|path| path.is_file())
        {
            return Ok(native.to_string_lossy().into_owned());
        }
    }
    Err(AppError::InvalidInput(
        "Claude permission rules require native claude.exe on Windows. Select it as the harness command or clear the rules before launching through a command shim.".into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn windows_claude_policy_prefers_native_install_over_automatic_shim() {
        let home = tempfile::tempdir().unwrap();
        let native_dir = home.path().join(".local").join("bin");
        std::fs::create_dir_all(&native_dir).unwrap();
        let native = native_dir.join("claude.exe");
        std::fs::File::create(&native).unwrap();
        assert_eq!(
            resolve_windows_claude_policy_program("claude", Some("claude.cmd"), Some(home.path())).unwrap(),
            native.to_string_lossy(),
        );
        assert_eq!(
            resolve_windows_claude_policy_program("claude.exe", None, Some(home.path())).unwrap(),
            native.to_string_lossy(),
        );
        assert!(resolve_windows_claude_policy_program("claude", Some("claude.cmd"), None).is_err());
        assert!(resolve_windows_claude_policy_program("claude.bat", Some("claude.bat"), Some(home.path())).is_err());
    }

    // ---------------------------- scrollback -------------------------------

    #[test]
    fn scrollback_keeps_offsets_monotonic_across_reads() {
        let mut ring = Scrollback::new();
        ring.push(b"first ");
        let (text, next, truncated) = ring.slice(0);
        assert_eq!(text, "first ");
        assert_eq!(next, 6);
        assert!(!truncated);

        ring.push(b"second");
        // reading from the offset we were handed returns only what is new
        let (text, next, truncated) = ring.slice(6);
        assert_eq!(text, "second");
        assert_eq!(next, 12);
        assert!(!truncated);

        // an offset from the past still works, and never re-reads what was sent
        let (text, next, _) = ring.slice(0);
        assert_eq!(text, "first second");
        assert_eq!(next, 12);

        // the current offset is a no-op: nothing new, not truncated
        let (text, next, truncated) = ring.slice(12);
        assert_eq!(text, "");
        assert_eq!(next, 12);
        assert!(!truncated);
    }

    #[test]
    fn scrollback_reports_truncation_instead_of_faking_history() {
        let mut ring = Scrollback::new();
        // a chunk larger than the ring keeps only its tail
        let big = vec![b'x'; SCROLLBACK_CAP + 10];
        ring.push(&big);
        let (text, next, truncated) = ring.slice(0);
        assert_eq!(text.len(), SCROLLBACK_CAP);
        assert_eq!(next, (SCROLLBACK_CAP + 10) as u64);
        assert!(truncated, "a reader must know the head is gone");

        // many small chunks drop the same way, once the ring is full
        let mut ring = Scrollback::new();
        for _ in 0..(SCROLLBACK_CAP / 64 + 2) {
            ring.push(&[b'a'; 64]);
        }
        let (_, next, truncated) = ring.slice(0);
        assert_eq!(next, ((SCROLLBACK_CAP / 64 + 2) * 64) as u64);
        assert!(truncated);
        // asking from inside the surviving window is NOT truncated
        let (_, _, truncated) = ring.slice(next - 64);
        assert!(!truncated);
    }

    #[test]
    fn scrollback_slices_are_valid_utf8_even_when_a_chunk_is_split() {
        // "é" is two bytes; a split chunk must not produce a broken character
        let mut ring = Scrollback::new();
        ring.push(&[b'c', b'a', b'f', 0xc3]);
        assert_eq!(ring.slice(0), ("caf".into(), 3, false));
        ring.push(&[0xa9, b' ']);
        assert_eq!(ring.slice(3), ("é ".into(), 6, false));
        let (text, _, _) = ring.slice(0);
        assert_eq!(text, "café ");
        // from the middle of the multi-byte character: lossy, never invalid
        let (text, next, _) = ring.slice(4);
        assert_eq!(next, 6);
        assert_eq!(text, "� ");
    }

    #[test]
    fn subscription_bounds_frames_and_recovers_after_ring_overrun() {
        let mut subscription = Arc::new(PaneScrollback::new(0));
        assert!(matches!(subscription.next(0, Duration::ZERO).unwrap(), OutputUpdate::Idle));
        subscription.push(&vec![b'x'; SCROLLBACK_CAP + 5]);
        let OutputUpdate::Output(first) = subscription.next(0, Duration::ZERO).unwrap() else {
            panic!("expected the surviving ring contents");
        };
        assert!(first.truncated);
        assert!(!first.text.is_empty());
        assert!(first.text.len() <= FRAME_TEXT_CAP);
        assert_eq!(first.next_offset, 5 + first.text.len() as u64);
        let OutputUpdate::Output(next) = subscription.next(first.next_offset, Duration::ZERO).unwrap() else {
            panic!("expected more buffered output");
        };
        assert!(!next.truncated);
        assert_eq!(next.next_offset, first.next_offset + next.text.len() as u64);
    }

    #[test]
    fn subscription_finishes_pending_utf8_on_exit() {
        let mut subscription = Arc::new(PaneScrollback::new(0));
        subscription.push(b"\xc3");
        assert!(matches!(subscription.next(0, Duration::ZERO).unwrap(), OutputUpdate::Idle));
        subscription.finish();
        let OutputUpdate::Output(out) = subscription.next(0, Duration::ZERO).unwrap() else {
            panic!("expected trailing output");
        };
        assert_eq!(out.text, "�");
        assert_eq!(out.next_offset, 1);
        assert!(matches!(subscription.next(1, Duration::ZERO).unwrap(), OutputUpdate::Closed));
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn workspace_revocation_kills_a_background_job_in_its_own_process_group() {
        let manager = PtyManager::new();
        let cwd = tempfile::tempdir().unwrap();
        let path = crate::trust::canonical_directory(cwd.path()).unwrap();
        let (tx, rx) = mpsc::channel();
        manager.spawn(
            SpawnPtyRequest {
                pane_id: "job-control".into(),
                workspace_id: "test-workspace".into(),
                cwd: path.to_string_lossy().into_owned(),
                automation: false,
                cols: 80,
                rows: 24,
                harness_id: None,
                program: Some("/bin/bash".into()),
                args: vec!["-c".into(), "trap '' HUP; set -m; sleep 300 & echo $!; wait".into()],
                resume_arg_index: None,
                permission_mode: None,
                skip_approval_policy: false,
                env: HashMap::new(),
                shell_profile: None,
                strip_env: Vec::new(),
            },
            path,
            false,
            None,
            move |event| {
                if let PtyStreamEvent::Output { data } = event {
                    let _ = tx.send(data);
                }
            },
        ).unwrap();
        let mut output = String::new();
        while !output.contains('\n') {
            output.push_str(&rx.recv_timeout(Duration::from_secs(3)).unwrap());
        }
        let pid = output.lines().next().unwrap().trim().parse::<libc::pid_t>().unwrap();
        let (leader, foreground) = {
            let sessions = manager.sessions.lock().unwrap();
            let shell = &sessions.live["job-control"];
            (libc::pid_t::try_from(shell.child_pid.unwrap()).unwrap(), shell.master.process_group_leader())
        };
        let (sid, group) = unsafe { (libc::getsid(pid), libc::getpgid(pid)) };
        assert_eq!(sid, leader);
        assert_eq!(group, pid);
        assert_ne!(group, leader);
        assert_ne!(Some(group), foreground);

        manager.kill_for_workspace(Some("test-workspace"), None);
        for _ in 0..100 {
            let status = std::process::Command::new("ps")
                .args(["-o", "stat=", "-p", &pid.to_string()])
                .output().unwrap();
            if !status.status.success() || String::from_utf8_lossy(&status.stdout).trim().starts_with('Z') {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        unsafe {
            if libc::getsid(pid) == leader {
                libc::kill(pid, libc::SIGKILL);
            }
        }
        panic!("Background job survived workspace trust revocation");
    }

    #[cfg(unix)]
    #[test]
    fn replacement_pane_does_not_skip_startup_output_when_resuming() {
        let manager = PtyManager::new();
        let pane_id = "reused-pane";
        let cwd = crate::trust::canonical_directory(&std::env::temp_dir()).unwrap();
        let spawn = |startup: &str| {
            let (tx, rx) = mpsc::channel();
            manager.spawn(
                SpawnPtyRequest {
                    pane_id: pane_id.into(),
                    workspace_id: "test-workspace".into(),
                    cwd: cwd.to_string_lossy().into_owned(),
                    automation: false,
                    cols: 80,
                    rows: 24,
                    harness_id: None,
                    program: Some("/bin/sh".into()),
                    args: vec!["-c".into(), format!("printf '{startup}'; read line")],
                    resume_arg_index: None,
                    permission_mode: None,
                    skip_approval_policy: false,
                    env: HashMap::new(),
                    shell_profile: None,
                    strip_env: Vec::new(),
                },
                cwd.clone(),
                false,
                None,
                move |event| {
                    let _ = tx.send(event);
                },
            ).unwrap();
            let mut output = String::new();
            while output.len() < startup.len() {
                if let PtyStreamEvent::Output { data } = rx.recv_timeout(Duration::from_secs(3)).unwrap() {
                    output.push_str(&data);
                }
            }
            assert_eq!(output, startup);
        };

        spawn("old");
        let cursor = manager.output(pane_id, 0).unwrap().next_offset;
        let mut old_stream = manager.subscribe_output(pane_id).unwrap();
        spawn("new startup");

        assert!(matches!(old_stream.next(cursor, Duration::ZERO).unwrap(), OutputUpdate::Closed));
        let mut updated_stream = manager.subscribe_output(pane_id).unwrap();
        let OutputUpdate::Output(first) = updated_stream.next(cursor, Duration::ZERO).unwrap() else {
            panic!("expected replacement startup");
        };
        assert_eq!(first.text, "new startup");
        assert!(first.truncated);
        assert_eq!(first.next_offset, cursor + 1 + first.text.len() as u64);
        assert!(matches!(updated_stream.next(first.next_offset, Duration::ZERO).unwrap(), OutputUpdate::Idle));
        let polling = manager.output(pane_id, cursor).unwrap();
        assert_eq!(polling.text, first.text);
        assert_eq!(polling.next_offset, first.next_offset);
        assert!(polling.truncated);
        manager.close(pane_id).unwrap();
    }

    #[test]
    fn a_dead_pane_is_not_readable() {
        let pty = PtyManager::new();
        let err = pty.output("ghost", 0).unwrap_err();
        assert!(err.to_string().contains("no live pane"), "{err}");
    }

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
        assert_pty_stop_reports_close(true);
    }

    #[test]
    fn test_pty_replacement_stop_is_not_a_user_close() {
        assert_pty_stop_reports_close(false);
    }

    #[test]
    fn test_replacement_scans_only_a_known_session_that_will_not_resume() {
        let original = ExitScanKey {
            harness: "claude".into(),
            session_id: "original".into(),
            cwd: "workspace".into(),
            history: "history".into(),
        };
        let next = ExitScanKey { session_id: "next".into(), ..original.clone() };
        assert!(!scan_replaced_session(Some(&original), Some(&original)));
        assert!(!scan_replaced_session(None, Some(&next)));
        assert!(scan_replaced_session(Some(&original), Some(&next)));
        assert!(scan_replaced_session(Some(&original), None));
    }

    fn assert_pty_stop_reports_close(explicit: bool) {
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
                workspace_id: "workspace-test".into(),
                cwd: std::env::temp_dir().to_string_lossy().to_string(),
                automation: false,
                cols: 80,
                rows: 24,
                harness_id: None,
                program: Some(prog),
                args,
                resume_arg_index: None,
                permission_mode: None,
                skip_approval_policy: false,
                env: HashMap::new(),
                shell_profile: None,
                strip_env: Vec::new(),
            },
            std::env::temp_dir(),
            false,
            None,
            move |evt| {
                let _ = tx.send(evt);
            },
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

        if explicit {
            mgr.close("pane-test").unwrap();
        } else {
            mgr.stop("pane-test", |key| scan_replaced_session(key, None)).unwrap();
        }
        let err = mgr.write("pane-test", b"hi\n").unwrap_err();
        assert!(matches!(err, AppError::NotFound(_)));
        while let Ok(event) = rx.recv_timeout(Duration::from_secs(3)) {
            if let PtyStreamEvent::Exit { closed, .. } = event {
                assert_eq!(closed, explicit);
                return;
            }
        }
        panic!("missing explicit-close exit event");
    }
}

#[cfg(test)]
mod apply_permission_mode_tests {
    use super::*;

    #[test]
    fn test_spawn_guard_strips_smuggled_yolo_in_ask_mode() {
        let req = apply_permission_mode(SpawnPtyRequest {
            harness_id: Some("claude".into()),
            args: vec![
                "--dangerously-skip-permissions".into(),
                "--model".into(),
                "opus".into(),
            ],
            permission_mode: None,
            resume_arg_index: None,
            skip_approval_policy: false,
            pane_id: "p".into(),
            workspace_id: "workspace-test".into(),
            cwd: "/tmp".into(),
            automation: false,
            cols: 80,
            rows: 24,
            program: Some("claude".into()),
            env: Default::default(),
            shell_profile: None,
            strip_env: Vec::new(),
        });
        assert!(!req.args.contains(&"--dangerously-skip-permissions".to_string()));
        assert_eq!(req.args, vec!["--model".to_string(), "opus".to_string()]);
    }

    #[test]
    fn test_spawn_guard_appends_verified_flags_per_mode() {
        let mk = |mode: Option<&str>| SpawnPtyRequest {
            harness_id: Some("claude".into()),
            args: vec![],
            permission_mode: mode.map(String::from),
            resume_arg_index: None,
            skip_approval_policy: false,
            pane_id: "p".into(),
            workspace_id: "workspace-test".into(),
            cwd: "/tmp".into(),
            automation: false,
            cols: 80,
            rows: 24,
            program: Some("claude".into()),
            env: Default::default(),
            shell_profile: None,
            strip_env: Vec::new(),
        };
        let auto = apply_permission_mode(mk(Some("auto")));
        assert_eq!(
            auto.args,
            vec!["--permission-mode".to_string(), "acceptEdits".to_string()]
        );
        let ask = apply_permission_mode(mk(None));
        assert!(ask.args.is_empty());
    }

    #[test]
    fn test_spawn_guard_noops_for_unsupported_harness() {
        let req = apply_permission_mode(SpawnPtyRequest {
            harness_id: Some("custom-cli".into()),
            args: vec![],
            permission_mode: Some("yolo".into()),
            resume_arg_index: None,
            skip_approval_policy: false,
            pane_id: "p".into(),
            workspace_id: "workspace-test".into(),
            cwd: "/tmp".into(),
            automation: false,
            cols: 80,
            rows: 24,
            program: Some("custom-cli".into()),
            env: Default::default(),
            shell_profile: None,
            strip_env: Vec::new(),
        });
        assert!(req.args.is_empty(), "no invented flags for unknown harnesses");
    }

    #[test]
    fn codex_mode_replaces_conflicting_options_only_for_the_matching_command() {
        let mk = |program: &str, mode: &str| {
            serde_json::from_value::<SpawnPtyRequest>(serde_json::json!({
                "paneId": "p", "cwd": ".", "cols": 80, "rows": 24,
                "harnessId": "codex", "program": program, "permissionMode": mode,
                "args": ["--yolo", "-a", "untrusted", "-a=untrusted", "-auntrusted", "-sread-only",
                         "-s=read-only", "--sandbox=read-only", "--full-auto", "resume", "session", "--", "--yolo"]
            })).unwrap()
        };
        let auto = apply_permission_mode(mk("codex", "auto"));
        assert_eq!(auto.args, ["--sandbox", "workspace-write", "--ask-for-approval", "on-request", "resume", "session", "--", "--yolo"]);
        for shim in ["CoDeX.BAT", "codex.cmd", "codex.exe", "codex.ps1"] {
            let yolo = apply_permission_mode(mk(&format!("C:\\bin\\{shim}"), "yolo"));
            assert_eq!(yolo.args, ["--dangerously-bypass-approvals-and-sandbox", "resume", "session", "--", "--yolo"]);
        }
        let custom = mk("wrapper", "auto");
        assert_eq!(apply_permission_mode(custom.clone()).args, custom.args);
    }
}
