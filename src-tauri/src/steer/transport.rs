//! Minimal HTTP transport for the steering server. Std-only on purpose: one
//! more dependency in the Tauri crate is one more thing that can break a build
//! we cannot compile locally, and JSON for three endpoints is trivial.

use super::server::{SteerPane, SteerState};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;

/// Start the server on an ephemeral port; returns the port. The thread serves
/// until the process exits — the phone app is stateless and the pairing code is
//// the only secret.
pub fn start(state: Arc<Mutex<SteerState>>) -> std::io::Result<u16> {
    let listener = TcpListener::bind("0.0.0.0:0")?;
    let port = listener.local_addr()?.port();
    thread::spawn(move || serve(listener, state));
    Ok(port)
}

fn serve(listener: TcpListener, state: Arc<Mutex<SteerState>>) {
    for stream in listener.incoming().flatten() {
        let state = Arc::clone(&state);
        thread::spawn(move || {
            let _ = handle(stream, state);
        });
    }
}

fn handle(stream: TcpStream, state: Arc<Mutex<SteerState>>) -> std::io::Result<()> {
    stream.set_read_timeout(Some(std::time::Duration::from_secs(5)))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request_line = String::new();
    reader.read_line(&mut request_line)?;

    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let target = parts.next().unwrap_or("/").to_string();

    // Read (and ignore) headers up to the blank line; then read the body if any.
    let mut content_length = 0usize;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            break;
        }
        let l = line.trim().to_lowercase();
        if l.is_empty() {
            break;
        }
        if let Some(v) = l.strip_prefix("content-length:") {
            content_length = v.trim().parse().unwrap_or(0);
        }
    }
    let mut body = String::new();
    if content_length > 0 && content_length < 16 * 1024 {
        let mut buf = vec![0u8; content_length];
        reader.read_exact(&mut buf)?;
        body = String::from_utf8_lossy(&buf).to_string();
    }

    let (status, payload) = route(&method, &target, &body, &state);
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        payload.len(),
        payload
    );
    let mut writer = stream;
    writer.write_all(response.as_bytes())?;
    writer.flush()?;
    Ok(())
}

fn json_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

fn route(method: &str, target: &str, body: &str, state: &Arc<Mutex<SteerState>>) -> (&'static str, String) {
    let mut st = match state.lock() {
        Ok(g) => g,
        Err(poisoned) => poisoned.into_inner(),
    };
    match (method, target) {
        ("GET", "/state") => {
            let panes: Vec<String> = st
                .panes()
                .iter()
                .map(|p| {
                    let latest = p.latest_words.clone().unwrap_or_default();
                    let branch = p.branch.clone().unwrap_or_default();
                    format!(
                        r#"{{"paneId":"{}","title":"{}","workspace":"{}","branch":"{}","attention":"{}","latestWords":"{}","queued":{}}}"#,
                        json_escape(&p.pane_id),
                        json_escape(&p.title),
                        json_escape(&p.workspace),
                        json_escape(&branch),
                        json_escape(&p.attention),
                        json_escape(&latest),
                        p.queued
                    )
                })
                .collect();
            ("200 OK", format!(r#"{{"paired":{},"panes":[{}]}}"#, st.is_paired(), panes.join(",")))
        }
        ("POST", "/pair") => {
            let code = extract_json_str(body, "code").unwrap_or_default();
            match st.pair(&code) {
                Ok(()) => ("200 OK", r#"{"ok":true}"#.to_string()),
                Err(e) => ("403 Forbidden", format!(r#"{{"ok":false,"error":"{e}"}}"#)),
            }
        }
        ("POST", "/answer") => {
            let pane = extract_json_str(body, "paneId").unwrap_or_default();
            let choice = extract_json_str(body, "choice").unwrap_or_default();
            match st.answer(&pane, &choice) {
                Ok(bytes) => {
                    let preview = String::from_utf8_lossy(bytes).trim().to_string();
                    ("200 OK", format!(r#"{{"ok":true,"sent":"{preview}"}}"#))
                }
                Err(e) => ("403 Forbidden", format!(r#"{{"ok":false,"error":"{e}"}}"#)),
            }
        }
        ("POST", "/unpair") => {
            st.unpair();
            ("200 OK", r#"{"ok":true}"#.to_string())
        }
        _ => ("404 Not Found", r#"{"error":"not found"}"#.to_string()),
    }
}

/// Tiny JSON string field reader (the router only needs three fields).
fn extract_json_str(body: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let i = body.find(&needle)? + needle.len();
    let rest = &body[i..];
    let colon = rest.find(':')?;
    let after = rest[colon + 1..].trim_start();
    if !after.starts_with('"') {
        return None;
    }
    let inner = &after[1..];
    let end = inner.find('"')?;
    Some(inner[..end].replace("\\\"", "\"").replace("\\\\", "\\"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_json_str_reads_fields() {
        let b = r#"{"code":" 123 456 ","paneId":"p1","choice":"y"}"#;
        assert_eq!(extract_json_str(b, "code").as_deref(), Some(" 123 456 "));
        assert_eq!(extract_json_str(b, "paneId").as_deref(), Some("p1"));
        assert_eq!(extract_json_str(b, "choice").as_deref(), Some("y"));
        assert_eq!(extract_json_str(b, "missing"), None);
    }

    #[test]
    fn test_json_escape_quotes() {
        assert_eq!(json_escape(r#"a"b\c"#), r#"a\"b\\c"#);
    }
}