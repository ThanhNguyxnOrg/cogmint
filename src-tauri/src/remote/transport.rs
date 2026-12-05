//! The remote transport: an HTTP listener that pairs devices, authorizes every
//! action against its scope, and drives the PTYs through a port the app owns.
//!
//! Hand-rolled like the other transports here — no new dependency in a crate we
//! cannot compile locally. Binds LAN or a Tailscale address; **off until the
//! user turns it on**, because a remote control surface that listens before you
//! ask for it is a hole, not a feature.
//!
//! The port trait is deliberate: the protocol and the authorization are testable
//! without a PTY, and the app's implementation is a thin adapter over the same
//! PtyManager the UI uses — never a second path into the panes.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::thread::JoinHandle;
use std::time::Duration;

use serde_json::{json, Value};

use super::{error_code, cap_frame_text, hash_of, Device, RemoteError, RemoteRequest};
use crate::db::Database;

/// What the listener can actually do. The app implements this over the PTYs.
pub trait RemotePort: Send + Sync + 'static {
    /// Live panes, for the phone's list.
    fn panes(&self) -> Vec<PaneSummary>;
    /// Output since a byte offset, for the phone's scrollback.
    fn output(&self, pane_id: &str, since: u64) -> Result<PaneOutput, RemoteError>;
    /// Write bytes to a pane (a prompt ends with a carriage return).
    fn write(&self, pane_id: &str, bytes: &[u8]) -> Result<(), RemoteError>;
    fn resize(&self, pane_id: &str, cols: u16, rows: u16) -> Result<(), RemoteError>;
    fn close(&self, pane_id: &str) -> Result<(), RemoteError>;
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PaneSummary {
    pub pane_id: String,
    pub title: String,
    pub harness_id: String,
    /// "running" | "needs_attention" | "closed".
    pub state: String,
    pub cwd: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaneOutput {
    pub text: String,
    /// The next offset to ask from.
    pub next_offset: u64,
    /// True when bytes before this slice were already dropped by the ring, so
    /// a reader knows it is seeing a tail and not the whole history.
    pub truncated: bool,
}

/// The always-available port: nothing is attached. Honest in headless mode and
/// in tests — a read returns nothing rather than pretending.
pub struct DetachedPort;

impl RemotePort for DetachedPort {
    fn panes(&self) -> Vec<PaneSummary> {
        vec![]
    }
    fn output(&self, _pane_id: &str, since: u64) -> Result<PaneOutput, RemoteError> {
        Ok(PaneOutput {
            text: String::new(),
            next_offset: since,
            truncated: false,
        })
    }
    fn write(&self, pane_id: &str, _bytes: &[u8]) -> Result<(), RemoteError> {
        Err(RemoteError::NotAllowed(match pane_id {
            "" => "no pane attached in this process",
            _ => "no PTY attached in this process",
        }))
    }
    fn resize(&self, _pane_id: &str, _cols: u16, _rows: u16) -> Result<(), RemoteError> {
        Err(RemoteError::NotAllowed("no PTY attached in this process"))
    }
    fn close(&self, _pane_id: &str) -> Result<(), RemoteError> {
        Err(RemoteError::NotAllowed("no PTY attached in this process"))
    }
}

/// Bind the listener. Port 0 picks an ephemeral port.
pub fn bind(bind: &str, port: u16) -> std::io::Result<(TcpListener, u16)> {
    let listener = TcpListener::bind((bind, port))?;
    let port = listener.local_addr()?.port();
    Ok((listener, port))
}

/// Serve the remote protocol forever on `listener`. The port is shared, so the
/// app's PTYs stay in one place.
pub fn spawn_remote_server(
    db_path: &Path,
    listener: TcpListener,
    port: std::sync::Arc<dyn RemotePort>,
) -> std::io::Result<RemoteServer> {
    let db_path = db_path.to_path_buf();
    let bound_port = listener.local_addr()?.port();
    let handle: JoinHandle<()> = std::thread::spawn(move || {
        for stream in listener.incoming() {
            let (db_path, port) = (db_path.clone(), port.clone());
            match stream {
                Ok(stream) => {
                    std::thread::spawn(move || {
                        if let Ok(db) = Database::open(&db_path) {
                            let _ = handle_connection(&db, port.as_ref(), stream);
                        }
                    });
                }
                Err(_) => continue,
            }
        }
    });
    Ok(RemoteServer {
        port: bound_port,
        handle,
    })
}

pub struct RemoteServer {
    pub port: u16,
    pub handle: JoinHandle<()>,
}

fn handle_connection(db: &Database, port: &dyn RemotePort, mut stream: TcpStream) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(30)))?;
    let request = read_request(&mut stream)?;

    // Pairing and actions are different trust levels: pairing is a code, an
    // action is a device token. They never share a code path.
    let _ = &request.method; // verbs beyond POST/GET carry no meaning here
    let response = if request.path.starts_with("/remote/pair/redeem") {
        route_pair_redeem(db, &request)
    } else if request.path.starts_with("/remote/action") {
        route_action(db, port, &request)
    } else if request.path.starts_with("/remote/panes") {
        route_panes(db, &request)
    } else if request.path.starts_with("/remote/healthz") {
        json_response(200, json!({ "ok": true }))
    } else {
        json_response(404, json!({ "ok": false, "reason": "unknown route" }))
    };

    respond(stream, response)
}

// ------------------------------- routes ------------------------------------

fn route_pair_redeem(db: &Database, req: &Request) -> Response {
    let Ok(payload) = parse_json(&req.body) else {
        return json_response(400, json!({ "ok": false, "reason": "body is not JSON" }));
    };
    let code = payload.get("code").and_then(|c| c.as_str()).unwrap_or("");
    let label = payload.get("label").and_then(|l| l.as_str()).unwrap_or("paired device");
    let now = super::now_ms();

    let Some(offer) = db.find_valid_pairing(code, now).ok().flatten() else {
        return json_response(401, json!({ "ok": false, "reason": "code_expired_or_wrong" }));
    };
    let (device, token) = super::device_from_offer(&offer, label, now);
    if db.upsert_device(&device).is_err() {
        return json_response(500, json!({ "ok": false, "reason": "db" }));
    }
    let _ = db.delete_pairing(&offer.code);
    // The token leaves here exactly once and is never stored in plaintext.
    json_response(
        200,
        json!({ "ok": true, "deviceId": device.id, "scope": device.scope.label(), "token": token }),
    )
}

/// Authenticate a device from the bearer token, then authorize the action.
fn authenticate(db: &Database, req: &Request) -> Result<Device, &'static str> {
    let Some(auth) = req.header("authorization") else {
        return Err("missing_token");
    };
    let Some(token) = auth.strip_prefix("Bearer ").map(str::trim) else {
        return Err("missing_token");
    };
    // The id is part of the token's own hash prefix; a caller cannot claim
    // another device's id because the token must hash to THAT device's row.
    let hash = hash_of(token);
    let Some(mut device) = db
        .list_devices()
        .ok()
        .and_then(|devices| devices.into_iter().find(|d| d.token_hash == hash))
    else {
        return Err("bad_token");
    };
    match device.authenticate(token, super::now_ms()) {
        Ok(_) => {
            let _ = db.touch_device(&device.id, super::now_ms());
            Ok(device)
        }
        Err(e) => Err(error_code(&e)),
    }
}

fn route_action(db: &Database, port: &dyn RemotePort, req: &Request) -> Response {
    let device = match authenticate(db, req) {
        Ok(d) => d,
        Err(code) => return json_response(401, json!({ "ok": false, "reason": code })),
    };
    let Ok(request): Result<RemoteRequest, _> = serde_json::from_slice(&req.body) else {
        return json_response(400, json!({ "ok": false, "reason": "bad_request" }));
    };
    let id = request.request_id.clone();

    // Authorize BEFORE touching a pane: an observer's send_prompt must not
    // reach a PTY and fail afterwards.
    if let Err(e) = device.may(&request.action) {
        return json_response(403, json!({ "ok": false, "reason": error_code(&e), "requestId": id }));
    }

    let payload = match request.action {
        super::Action::ListPanes => json!({ "panes": port.panes() }),
        super::Action::ReadOutput { pane_id, since } => match port.output(&pane_id, since) {
            Ok(out) => json!({
                "paneId": pane_id,
                "text": out.text,
                "nextOffset": out.next_offset,
                "truncated": out.truncated
            }),
            Err(e) => return json_response(404, json!({ "ok": false, "reason": error_code(&e), "requestId": id })),
        },
        super::Action::AnswerPrompt { pane_id, choice } => {
            // Only the two safe choices, and a carriage return so the harness reads it.
            let bytes: &[u8] = match choice.as_str() {
                "y" | "yes" => b"y\r",
                "n" | "no" => b"n\r",
                _ => return json_response(400, json!({ "ok": false, "reason": "bad_choice", "requestId": id })),
            };
            match port.write(&pane_id, bytes) {
                Ok(()) => json!({ "answered": choice }),
                Err(e) => {
                    return json_response(404, json!({ "ok": false, "reason": error_code(&e), "requestId": id }))
                }
            }
        }
        super::Action::SendPrompt { pane_id, text } => {
            let mut bytes = text.into_bytes();
            if !bytes.ends_with(b"\r") {
                bytes.push(b'\r');
            }
            match port.write(&pane_id, &bytes) {
                Ok(()) => json!({ "sent": true }),
                Err(e) => {
                    return json_response(404, json!({ "ok": false, "reason": error_code(&e), "requestId": id }))
                }
            }
        }
        super::Action::Resize { pane_id, cols, rows } => match port.resize(&pane_id, cols, rows) {
            Ok(()) => json!({ "resized": true }),
            Err(e) => return json_response(404, json!({ "ok": false, "reason": error_code(&e), "requestId": id })),
        },
        super::Action::ClosePane { pane_id } => match port.close(&pane_id) {
            Ok(()) => json!({ "closed": true }),
            Err(e) => return json_response(404, json!({ "ok": false, "reason": error_code(&e), "requestId": id })),
        },
    };
    json_response(200, json!({ "ok": true, "requestId": id, "payload": payload }))
}

fn route_panes(db: &Database, req: &Request) -> Response {
    let Ok(device) = authenticate(db, req) else {
        return json_response(401, json!({ "ok": false, "reason": "bad_token" }));
    };
    if device.may(&super::Action::ListPanes).is_err() {
        return json_response(403, json!({ "ok": false, "reason": "revoked" }));
    }
    json_response(200, json!({ "ok": true, "device": device.id }))
}

// ------------------------------ HTTP guts ----------------------------------

struct Request {
    /// Kept for the request line; routing uses the path.
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

struct Response {
    status: u16,
    body: String,
}

fn json_response(status: u16, body: Value) -> Response {
    Response {
        status,
        body: body.to_string(),
    }
}

fn parse_json(body: &[u8]) -> serde_json::Result<Value> {
    serde_json::from_slice(body)
}

fn read_request(stream: &mut TcpStream) -> std::io::Result<Request> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request_line = String::new();
    reader.read_line(&mut request_line)?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let path = parts.next().unwrap_or("").to_string();

    let mut headers = Vec::new();
    let mut content_length = 0u64;
    loop {
        let mut line = String::new();
        reader.read_line(&mut line)?;
        if line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                content_length = v.trim().parse().unwrap_or(0);
            }
            headers.push((k.trim().to_string(), v.trim().to_string()));
        }
    }
    let mut body = Vec::new();
    if content_length > 0 {
        reader.take(content_length).read_to_end(&mut body)?;
    }
    Ok(Request { method, path, headers, body })
}

fn respond(mut stream: TcpStream, res: Response) -> std::io::Result<()> {
    let payload = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        res.status,
        reason(res.status),
        res.body.len(),
        res.body
    );
    stream.write_all(payload.as_bytes())?;
    stream.flush()
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        500 => "Internal Server Error",
        _ => "OK",
    }
}

/// Truncation helper re-exported for the stream route (a phone scrollback is
/// capped per frame so a runaway pane cannot flood a connection).
pub fn frame_cap(text: &str) -> String {
    cap_frame_text(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::{
        device_from_offer, DeviceScope, PairingOffer, FRAME_TEXT_CAP, PAIRING_TTL_SECS,
    };
    use std::sync::Mutex;

    /// A recording port: proves the transport reaches the PTYs (or doesn't).
    struct RecordingPort {
        written: Mutex<Vec<(String, Vec<u8>)>>,
        resized: Mutex<Vec<(String, u16, u16)>>,
        closed: Mutex<Vec<String>>,
    }

    impl RecordingPort {
        fn new() -> Self {
            Self {
                written: Mutex::new(vec![]),
                resized: Mutex::new(vec![]),
                closed: Mutex::new(vec![]),
            }
        }
    }

    impl RemotePort for RecordingPort {
        fn panes(&self) -> Vec<PaneSummary> {
            vec![PaneSummary {
                pane_id: "p1".into(),
                title: "claude".into(),
                harness_id: "claude".into(),
                state: "needs_attention".into(),
                cwd: "/repo".into(),
            }]
        }
        fn output(&self, pane_id: &str, since: u64) -> Result<PaneOutput, RemoteError> {
            Ok(PaneOutput {
                text: format!("tail of {pane_id}"),
                next_offset: since + 7,
                truncated: false,
            })
        }
        fn write(&self, pane_id: &str, bytes: &[u8]) -> Result<(), RemoteError> {
            self.written.lock().unwrap().push((pane_id.to_string(), bytes.to_vec()));
            Ok(())
        }
        fn resize(&self, pane_id: &str, cols: u16, rows: u16) -> Result<(), RemoteError> {
            self.resized.lock().unwrap().push((pane_id.to_string(), cols, rows));
            Ok(())
        }
        fn close(&self, pane_id: &str) -> Result<(), RemoteError> {
            self.closed.lock().unwrap().push(pane_id.to_string());
            Ok(())
        }
    }

    fn seed_pairing(db: &Database, scope: DeviceScope) -> String {
        let offer = PairingOffer::new(crate::remote::now_ms(), scope);
        db.upsert_pairing(&offer).unwrap();
        offer.code
    }

    /// A database file that stays alive for the test's lifetime.
    fn db() -> (Database, std::path::PathBuf, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cogmint.db");
        (Database::open(&path).unwrap(), path.clone(), dir)
    }

    fn post(
        port: u16,
        path: &str,
        headers: &[(String, String)],
        body: &str,
    ) -> (u16, String) {
        use std::io::Write;
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let mut req = format!(
            "POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: {}\r\n",
            body.len()
        );
        for (k, v) in headers {
            req.push_str(&format!("{k}: {v}\r\n"));
        }
        req.push_str("Connection: close\r\n\r\n");
        stream.write_all(req.as_bytes()).unwrap();
        stream.write_all(body.as_bytes()).unwrap();
        stream.flush().unwrap();

        let mut reader = BufReader::new(stream);
        let mut status_line = String::new();
        reader.read_line(&mut status_line).unwrap();
        let status = status_line
            .split_whitespace()
            .nth(1)
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        let mut response = String::new();
        let _ = reader.read_to_string(&mut response);
        (status, response)
    }

    fn start(db_path: &std::path::Path, recorder: &'static RecordingPort) -> u16 {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port: std::sync::Arc<dyn RemotePort> = std::sync::Arc::new(RecorderHandle(recorder));
        let server = spawn_remote_server(db_path, listener, port).unwrap();
        server.port
    }

    /// A `RemotePort` wrapper so a leaked recorder can be shared by reference.
    struct RecorderHandle(&'static RecordingPort);
    impl RemotePort for RecorderHandle {
        fn panes(&self) -> Vec<PaneSummary> {
            self.0.panes()
        }
        fn output(&self, pane_id: &str, since: u64) -> Result<PaneOutput, RemoteError> {
            self.0.output(pane_id, since)
        }
        fn write(&self, pane_id: &str, bytes: &[u8]) -> Result<(), RemoteError> {
            self.0.write(pane_id, bytes)
        }
        fn resize(&self, pane_id: &str, cols: u16, rows: u16) -> Result<(), RemoteError> {
            self.0.resize(pane_id, cols, rows)
        }
        fn close(&self, pane_id: &str) -> Result<(), RemoteError> {
            self.0.close(pane_id)
        }
    }

    #[test]
    fn test_pair_redeem_returns_a_token_once() {
        let recorder: &'static RecordingPort = Box::leak(Box::new(RecordingPort::new()));
        let (_db, db_path, _dir) = db();
        let port = start(&db_path, recorder);
        let code = {
            let d = Database::open(&db_path).unwrap();
            seed_pairing(&d, DeviceScope::Control)
        };

        let (status, body) = post(
            port,
            "/remote/pair/redeem",
            &[],
            &serde_json::json!({ "code": code, "label": "pixel" }).to_string(),
        );
        assert_eq!(status, 200, "{body}");
        assert!(body.contains("\"token\""));
        // the same code cannot be redeemed twice
        let (status2, _) = post(
            port,
            "/remote/pair/redeem",
            &[],
            &serde_json::json!({ "code": code, "label": "pixel" }).to_string(),
        );
        assert_eq!(status2, 401);
    }

    #[test]
    fn test_an_action_without_a_token_is_refused() {
        let recorder: &'static RecordingPort = Box::leak(Box::new(RecordingPort::new()));
        let (_db, db_path, _dir) = db();
        let port = start(&db_path, recorder);
        let (status, body) = post(
            port,
            "/remote/action",
            &[],
            &serde_json::json!({"requestId":"r1","action":{"kind":"list_panes"}}).to_string(),
        );
        assert_eq!(status, 401, "{body}");
        assert!(body.contains("missing_token"));
    }

    #[test]
    fn test_a_control_device_can_send_a_prompt_and_an_observer_cannot() {
        let recorder: &'static RecordingPort = Box::leak(Box::new(RecordingPort::new()));
        let (_db, db_path, _dir) = db();

        // pair one of each
        let (control_token, observer_token) = {
            let d = Database::open(&db_path).unwrap();
            let _code_c = seed_pairing(&d, DeviceScope::Control);
            let _code_o = seed_pairing(&d, DeviceScope::Observer);
            let now = crate::remote::now_ms();
            let (cd, ct) = device_from_offer(&PairingOffer::new(now, DeviceScope::Control), "laptop", now);
            d.upsert_device(&cd).unwrap();
            let (od, ot) = device_from_offer(&PairingOffer::new(now, DeviceScope::Observer), "phone", now);
            d.upsert_device(&od).unwrap();
            (ct, ot)
        };

        let port = start(&db_path, recorder);

        // observer tries to send a prompt: refused with a stable code
        let (status, body) = post(
            port,
            "/remote/action",
            &[("Authorization".to_string(), format!("Bearer {observer_token}"))],
            &serde_json::json!({"requestId":"r2","action":{"kind":"send_prompt","pane_id":"p1","text":"go"}})
                .to_string(),
        );
        assert_eq!(status, 403, "{body}");
        assert!(body.contains("not_allowed"), "{body}");
        assert!(
            recorder.written.lock().unwrap().is_empty(),
            "a refused action must not reach the PTY"
        );

        // control sends one: it lands, with the carriage return the harness needs
        let (status, body) = post(
            port,
            "/remote/action",
            &[("Authorization".to_string(), format!("Bearer {control_token}"))],
            &serde_json::json!({"requestId":"r3","action":{"kind":"send_prompt","pane_id":"p1","text":"go"}})
                .to_string(),
        );
        assert_eq!(status, 200, "{body}");
        let written = recorder.written.lock().unwrap();
        assert_eq!(written.len(), 1);
        assert_eq!(written[0].0, "p1");
        assert_eq!(written[0].1, b"go\r");
    }

    #[test]
    fn test_answering_accepts_only_y_or_n() {
        let recorder: &'static RecordingPort = Box::leak(Box::new(RecordingPort::new()));
        let (_db, db_path, _dir) = db();
        let (observer, token) = {
            let d = Database::open(&db_path).unwrap();
            let now = crate::remote::now_ms();
            let (device, token) = device_from_offer(&PairingOffer::new(now, DeviceScope::Observer), "phone", now);
            d.upsert_device(&device).unwrap();
            (device, token)
        };
        assert!(!observer.revoked);
        let port = start(&db_path, recorder);

        let (status, body) = post(
            port,
            "/remote/action",
            &[("Authorization".to_string(), format!("Bearer {token}"))],
            &serde_json::json!({"requestId":"r4","action":{"kind":"answer_prompt","pane_id":"p1","choice":"rm -rf /"}})
                .to_string(),
        );
        assert_eq!(status, 400, "{body}");
        assert!(body.contains("bad_choice"), "{body}");
        assert!(recorder.written.lock().unwrap().is_empty());

        // "y" is the one thing a phone is FOR: it lands
        let (status, _) = post(
            port,
            "/remote/action",
            &[("Authorization".to_string(), format!("Bearer {token}"))],
            &serde_json::json!({"requestId":"r5","action":{"kind":"answer_prompt","pane_id":"p1","choice":"y"}})
                .to_string(),
        );
        assert_eq!(status, 200);
        assert_eq!(recorder.written.lock().unwrap()[0].1, b"y\r");
    }

    #[test]
    fn test_a_wrong_token_is_a_401_not_a_500() {
        let recorder: &'static RecordingPort = Box::leak(Box::new(RecordingPort::new()));
        let (_db, db_path, _dir) = db();
        let port = start(&db_path, recorder);
        let (status, body) = post(
            port,
            "/remote/action",
            &[("Authorization".to_string(), "Bearer not-a-real-token".to_string())],
            &serde_json::json!({"requestId":"r6","action":{"kind":"list_panes"}}).to_string(),
        );
        assert_eq!(status, 401, "{body}");
        assert!(body.contains("bad_token"), "{body}");
    }

    #[test]
    fn test_a_revoked_device_is_refused() {
        let recorder: &'static RecordingPort = Box::leak(Box::new(RecordingPort::new()));
        let (_db, db_path, _dir) = db();
        let token = {
            let d = Database::open(&db_path).unwrap();
            let now = crate::remote::now_ms();
            let (device, token) = device_from_offer(&PairingOffer::new(now, DeviceScope::Control), "old", now);
            d.upsert_device(&device).unwrap();
            d.revoke_device(&device.id).unwrap();
            token
        };
        let port = start(&db_path, recorder);
        let (status, body) = post(
            port,
            "/remote/action",
            &[("Authorization".to_string(), format!("Bearer {token}"))],
            &serde_json::json!({"requestId":"r7","action":{"kind":"list_panes"}}).to_string(),
        );
        assert_eq!(status, 401, "{body}");
        assert!(body.contains("revoked"), "{body}");
    }

    #[test]
    fn test_detached_port_fails_honestly() {
        let port = DetachedPort;
        assert!(port.panes().is_empty());
        let out = port.output("p1", 0).unwrap();
        assert_eq!(out.text, "");
        assert!(matches!(
            port.write("p1", b"x"),
            Err(RemoteError::NotAllowed(_))
        ));
    }

    #[test]
    fn test_frame_cap_helper() {
        assert_eq!(frame_cap("short"), "short");
        let long = "é".repeat(FRAME_TEXT_CAP + 10);
        let capped = frame_cap(&long);
        assert!(capped.len() <= FRAME_TEXT_CAP);
        assert!(capped.is_char_boundary(capped.len()));
    }

    #[test]
    fn test_pairing_ttl_is_two_minutes() {
        assert_eq!(PAIRING_TTL_SECS, 120);
    }
}
