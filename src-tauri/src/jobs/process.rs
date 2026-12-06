use cogmint_headless_argv::HeadlessHarness;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use tokio::sync::watch;

const LOG_BYTES: usize = 64 * 1024;
const EVENT_BYTES: usize = 1024 * 1024;
pub const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(10);

#[derive(Default)]
struct Transcript {
    log: Vec<u8>,
    line: Vec<u8>,
    oversized: bool,
    completed: bool,
    failed: bool,
    answer: String,
}

impl Transcript {
    fn push(&mut self, harness: HeadlessHarness, bytes: &[u8]) {
        push_tail(&mut self.log, bytes);
        for part in bytes.split_inclusive(|&byte| byte == b'\n') {
            if !self.oversized && self.line.len() + part.len() <= EVENT_BYTES {
                self.line.extend_from_slice(part);
            } else {
                self.oversized = true;
            }
            if part.ends_with(b"\n") {
                self.finish_line(harness);
            }
        }
    }

    fn finish_line(&mut self, harness: HeadlessHarness) {
        if !self.oversized {
            if let Ok(event) = serde_json::from_slice::<Value>(&self.line) {
                match (harness, event["type"].as_str()) {
                    (HeadlessHarness::Claude, Some("assistant")) => {
                        if let Some(content) = event["message"]["content"].as_array() {
                            let text = content
                                .iter()
                                .filter(|block| block["type"] == "text")
                                .filter_map(|block| block["text"].as_str())
                                .collect::<Vec<_>>()
                                .join("\n");
                            if !text.trim().is_empty() {
                                self.answer = bounded_text(&text);
                            }
                        }
                    }
                    (HeadlessHarness::Claude, Some("result")) => {
                        self.completed = true;
                        self.failed = event["is_error"].as_bool() != Some(false);
                        if let Some(answer) = event["result"].as_str() {
                            self.answer = bounded_text(answer);
                        }
                    }
                    (HeadlessHarness::Codex, Some("item.completed"))
                        if event["item"]["type"] == "agent_message" =>
                    {
                        if let Some(answer) = event["item"]["text"].as_str() {
                            self.answer = bounded_text(answer);
                        }
                    }
                    (HeadlessHarness::Codex, Some("turn.completed")) => self.completed = true,
                    (HeadlessHarness::Codex, Some("turn.failed")) => self.failed = true,
                    _ => {}
                }
            }
        }
        self.line.clear();
        self.oversized = false;
    }
}

fn bounded_text(text: &str) -> String {
    text.chars().take(LOG_BYTES / 4).collect()
}

fn push_tail(log: &mut Vec<u8>, bytes: &[u8]) {
    let bytes = &bytes[bytes.len().saturating_sub(LOG_BYTES)..];
    let excess = (log.len() + bytes.len()).saturating_sub(LOG_BYTES);
    log.drain(..excess);
    log.extend_from_slice(bytes);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepStatus {
    Running,
    Succeeded,
    Failed,
    TimedOut,
    Cancelled,
}

pub struct ProcessResult {
    pub status: StepStatus,
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub answer: String,
    pub error: Option<String>,
    pub retryable: bool,
}

async fn wait_for_active_timeout(mut remaining: Duration) {
    while !remaining.is_zero() {
        let slice = remaining.min(HEARTBEAT_INTERVAL);
        tokio::time::sleep(slice).await;
        remaining -= slice;
    }
}

pub async fn run(
    harness: HeadlessHarness,
    program: &Path,
    cwd: &Path,
    writable: bool,
    prompt: &str,
    deadline: Duration,
    cancel: &mut watch::Receiver<bool>,
) -> ProcessResult {
    let mut transcript = Transcript::default();
    let mut stderr = Vec::new();
    let mut exit_code = None;
    let mut started = false;
    let (status, error) = if *cancel.borrow() {
        (StepStatus::Cancelled, None)
    } else {
        let mut command = Command::new(program);
        command
            .args(harness.args(writable))
            .current_dir(cwd)
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        command.creation_flags(0x0800_0000);
        #[cfg(unix)]
        command.process_group(0);
        match command.spawn() {
            Err(err) => (
                StepStatus::Failed,
                Some(format!("Could not start harness: {err}")),
            ),
            Ok(mut child) => {
                started = true;
                let pid = child.id();
                let mut stdin = child.stdin.take().expect("piped stdin");
                let stdout = child.stdout.take().expect("piped stdout");
                let errors = child.stderr.take().expect("piped stderr");
                let communicate = async {
                    let (_, _, _, status) = tokio::try_join!(
                        async move {
                            let result = stdin.write_all(prompt.as_bytes()).await;
                            if result
                                .as_ref()
                                .is_err_and(|err| err.kind() == std::io::ErrorKind::BrokenPipe)
                            {
                                return Ok(());
                            }
                            result
                        },
                        drain(stdout, |bytes| transcript.push(harness, bytes)),
                        drain(errors, |bytes| push_tail(&mut stderr, bytes)),
                        async {
                            let status = child.wait().await?;
                            exit_code = status.code();
                            Ok(status)
                        },
                    )?;
                    Ok::<_, std::io::Error>(status)
                };
                let outcome = tokio::select! {
                    biased;
                    _ = cancel.changed() => (StepStatus::Cancelled, None),
                    result = communicate => match result {
                        Err(err) => (StepStatus::Failed, Some(format!("Harness I/O failed: {err}"))),
                        Ok(status) if !status.success() => (StepStatus::Failed, Some(format!("Harness exited with {status}"))),
                        Ok(_) => (StepStatus::Succeeded, None),
                    },
                    _ = wait_for_active_timeout(deadline) => {
                        (StepStatus::TimedOut, Some("Harness exceeded its time limit".into()))
                    }
                };
                if outcome.0 != StepStatus::Succeeded {
                    if let Some(pid) = pid {
                        kill_process_tree(pid).await;
                    }
                    let _ = child.kill().await;
                }
                outcome
            }
        }
    };
    transcript.finish_line(harness);
    let (status, error) = if status == StepStatus::Succeeded
        && (!transcript.completed || transcript.failed || transcript.answer.trim().is_empty())
    {
        (
            StepStatus::Failed,
            Some("Harness did not return a successful final answer".into()),
        )
    } else {
        (status, error)
    };
    ProcessResult {
        status,
        exit_code,
        error,
        stdout: String::from_utf8_lossy(&transcript.log).into_owned(),
        stderr: String::from_utf8_lossy(&stderr).into_owned(),
        answer: transcript.answer,
        retryable: started && status == StepStatus::Failed,
    }
}

async fn kill_process_tree(pid: u32) {
    #[cfg(unix)]
    let mut command = {
        let mut command = Command::new("/bin/kill");
        command.args(["-KILL", "--", &format!("-{pid}")]);
        command
    };
    #[cfg(windows)]
    let mut command = {
        let mut command = Command::new("taskkill.exe");
        command
            .args(["/F", "/T", "/PID", &pid.to_string()])
            .creation_flags(0x0800_0000);
        command
    };
    let _ = tokio::time::timeout(
        Duration::from_secs(2),
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .status(),
    )
    .await;
}

async fn drain(
    mut stream: impl AsyncRead + Unpin,
    mut consume: impl FnMut(&[u8]),
) -> std::io::Result<()> {
    let mut buf = [0; 8192];
    loop {
        let len = stream.read(&mut buf).await?;
        if len == 0 {
            return Ok(());
        }
        consume(&buf[..len]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_split_codex_events_and_caps_log() {
        let mut transcript = Transcript::default();
        transcript.push(HeadlessHarness::Codex, &vec![b'x'; EVENT_BYTES]);
        transcript.push(HeadlessHarness::Codex, b"\n{\"type\":\"item.completed\",");
        transcript.push(
            HeadlessHarness::Codex,
            br#""item":{"type":"agent_message","text":"only this"}} "#,
        );
        transcript.push(HeadlessHarness::Codex, b"\n{\"type\":\"turn.completed\"}");
        transcript.finish_line(HeadlessHarness::Codex);
        assert_eq!(transcript.log.len(), LOG_BYTES);
        assert_eq!(transcript.answer, "only this");
        assert!(transcript.completed && !transcript.failed);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn captures_exit_status_and_cancels_or_times_out() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let executable = dir.path().join("harness");
        let script = |body| {
            std::fs::write(&executable, body).unwrap();
            std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700)).unwrap();
        };
        let (tx, mut rx) = watch::channel(false);
        script("#!/bin/sh\nread -r input\n[ \"$input\" = 'literal prompt' ] || exit 1\nprintf '%s\\n' '{\"type\":\"result\",\"is_error\":false,\"result\":\"done\"}'\nprintf 'diagnostic' >&2\n");
        let result = run(
            HeadlessHarness::Claude,
            &executable,
            dir.path(),
            false,
            "literal prompt\n",
            Duration::from_secs(5),
            &mut rx,
        )
        .await;
        assert_eq!(result.status, StepStatus::Succeeded);
        assert_eq!(result.exit_code, Some(0));
        assert!(!result.retryable);
        assert_eq!(result.answer, "done");
        assert_eq!(result.stderr, "diagnostic");
        script("#!/bin/sh\nexit 3\n");
        let result = run(
            HeadlessHarness::Claude,
            &executable,
            dir.path(),
            false,
            "x",
            Duration::from_secs(5),
            &mut rx,
        )
        .await;
        assert_eq!(result.exit_code, Some(3));
        assert!(result.retryable);
        assert_eq!(
            run(
                HeadlessHarness::Claude,
                &executable,
                dir.path(),
                false,
                "x",
                Duration::from_secs(5),
                &mut rx
            )
            .await
            .status,
            StepStatus::Failed
        );
        script("#!/bin/sh\nexec sleep 30\n");
        assert_eq!(
            run(
                HeadlessHarness::Claude,
                &executable,
                dir.path(),
                false,
                "x",
                Duration::from_millis(50),
                &mut rx
            )
            .await
            .status,
            StepStatus::TimedOut
        );
        let (_, result) = tokio::join!(
            async {
                tokio::time::sleep(Duration::from_millis(50)).await;
                tx.send(true).unwrap();
            },
            run(
                HeadlessHarness::Claude,
                &executable,
                dir.path(),
                false,
                "x",
                Duration::from_secs(5),
                &mut rx
            )
        );
        assert_eq!(result.status, StepStatus::Cancelled);
        assert_eq!(result.exit_code, None);
        assert!(!result.retryable);
    }

    #[test]
    fn retains_last_claude_message_when_the_final_event_is_missing() {
        let mut transcript = Transcript::default();
        for event in [
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"first"}]}}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"last"},{"type":"text","text":"paragraph"},{"type":"tool_use","name":"Read"}]}}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Read"}]}}"#,
        ] {
            transcript.push(HeadlessHarness::Claude, event.as_bytes());
            transcript.push(HeadlessHarness::Claude, b"\n");
        }
        assert_eq!(transcript.answer, "last\nparagraph");
        assert!(!transcript.completed);
    }
}
