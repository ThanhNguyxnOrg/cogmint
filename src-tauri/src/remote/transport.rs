//! Remote protocol and its port interface. The desktop pairing preview does
//! not start this listener.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::{error_code, cap_frame_text, hash_of, Device, RemoteError, RemoteRequest};
use crate::db::Database;

/// The pane operations available to the transport.
pub trait RemotePort: Send + Sync + 'static {
    /// Live panes, for the phone's list.
    fn panes(&self) -> Vec<PaneSummary>;
    /// Output since a byte offset, for the phone's scrollback.
    fn output(&self, pane_id: &str, since: u64) -> Result<PaneOutput, RemoteError>;
    fn subscribe_output(&self, _pane_id: &str) -> Result<Box<dyn OutputSubscription>, RemoteError> {
        Err(RemoteError::NotAllowed("no live pane"))
    }
    /// Write bytes to a pane (a prompt ends with a carriage return).
    fn write(&self, pane_id: &str, bytes: &[u8]) -> Result<(), RemoteError>;
    fn resize(&self, pane_id: &str, cols: u16, rows: u16) -> Result<(), RemoteError>;
    fn close(&self, pane_id: &str) -> Result<(), RemoteError>;
}

pub trait OutputSubscription: Send {
    /// Return buffered output immediately, or wait up to `timeout` for a change.
    fn next(&mut self, since: u64, timeout: Duration) -> Result<OutputUpdate, RemoteError>;
}

pub enum OutputUpdate {
    Output(PaneOutput),
    Idle,
    Closed,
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
    port: Arc<dyn RemotePort>,
) -> std::io::Result<RemoteServer> {
    let db_path = db_path.to_path_buf();
    let bound_port = listener.local_addr()?.port();
    let handle: JoinHandle<()> = std::thread::spawn(move || {
        let active_streams = Arc::new(AtomicUsize::new(0));
        for stream in listener.incoming() {
            let (db_path, port) = (db_path.clone(), port.clone());
            match stream {
                Ok(stream) => {
                    let active_streams = Arc::clone(&active_streams);
                    std::thread::spawn(move || {
                        if let Ok(db) = Database::open(&db_path) {
                            let _ = handle_connection(&db, port.as_ref(), stream, &active_streams);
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

fn handle_connection(
    db: &Database,
    port: &dyn RemotePort,
    mut stream: TcpStream,
    active_streams: &AtomicUsize,
) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(30)))?;
    let request = read_request(&mut stream)?;

    if request.path.split('?').next() == Some("/remote/output") {
        return route_output_stream(db, port, &request, stream, active_streams);
    }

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

    let (device, token) = match db.redeem_pairing(code, label, now) {
        Ok(Some(pair)) => pair,
        Ok(None) => return json_response(401, json!({ "ok": false, "reason": "code_expired_or_wrong" })),
        Err(_) => return json_response(500, json!({ "ok": false, "reason": "db" })),
    };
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
        super::Action::SendPrompt { .. } => {
            return json_response(403, json!({ "ok": false, "reason": "not_allowed", "requestId": id }));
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

const MAX_OUTPUT_STREAMS: usize = 16;
const STREAM_HEARTBEAT: Duration = Duration::from_secs(5);

struct StreamSlot<'a>(&'a AtomicUsize);

impl<'a> StreamSlot<'a> {
    fn acquire(active: &'a AtomicUsize) -> Option<Self> {
        let mut count = active.load(Ordering::Relaxed);
        while count < MAX_OUTPUT_STREAMS {
            match active.compare_exchange_weak(count, count + 1, Ordering::Relaxed, Ordering::Relaxed) {
                Ok(_) => return Some(Self(active)),
                Err(current) => count = current,
            }
        }
        None
    }
}

impl Drop for StreamSlot<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

fn stream_target(req: &Request) -> Option<(String, u64)> {
    let url = tauri::Url::parse(&format!("http://localhost{}", req.path)).ok()?;
    let mut pane_id = None;
    let mut since = None;
    for (key, value) in url.query_pairs() {
        match key.as_ref() {
            "paneId" if pane_id.is_none() && !value.is_empty() => pane_id = Some(value.into_owned()),
            "since" if since.is_none() => since = Some(value.parse().ok()?),
            _ => return None,
        }
    }
    let offset = match req.header("last-event-id") {
        Some(id) => id.parse().ok()?,
        None => since.unwrap_or(0),
    };
    Some((pane_id?, offset))
}

fn route_output_stream(
    db: &Database,
    port: &dyn RemotePort,
    req: &Request,
    mut stream: TcpStream,
    active_streams: &AtomicUsize,
) -> std::io::Result<()> {
    let device = match authenticate(db, req) {
        Ok(device) => device,
        Err(code) => return respond(stream, json_response(401, json!({ "ok": false, "reason": code }))),
    };
    if req.method != "GET" {
        return respond(stream, json_response(400, json!({ "ok": false, "reason": "expected_get" })));
    }
    let Some((pane_id, mut since)) = stream_target(req) else {
        return respond(stream, json_response(400, json!({ "ok": false, "reason": "bad_request" })));
    };
    let action = super::Action::ReadOutput { pane_id: pane_id.clone(), since };
    if let Err(err) = device.may(&action) {
        return respond(stream, json_response(403, json!({ "ok": false, "reason": error_code(&err) })));
    }
    let Some(_slot) = StreamSlot::acquire(active_streams) else {
        return respond(stream, json_response(503, json!({ "ok": false, "reason": "stream_limit" })));
    };
    let mut subscription = match port.subscribe_output(&pane_id) {
        Ok(subscription) => subscription,
        Err(err) => return respond(stream, json_response(404, json!({ "ok": false, "reason": error_code(&err) }))),
    };

    stream.set_write_timeout(Some(STREAM_HEARTBEAT))?;
    stream.write_all(
        b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
    )?;
    let mut last_auth = Instant::now();
    loop {
        let update = subscription.next(since, STREAM_HEARTBEAT.saturating_sub(last_auth.elapsed()));
        if last_auth.elapsed() >= STREAM_HEARTBEAT {
            if !db.find_device(&device.id).ok().flatten().is_some_and(|current| {
                current.token_hash == device.token_hash && current.may(&action).is_ok()
            }) {
                return Ok(());
            }
            last_auth = Instant::now();
        }
        match update {
            Ok(OutputUpdate::Output(out)) => {
                let data = json!({
                    "paneId": pane_id,
                    "text": out.text,
                    "nextOffset": out.next_offset,
                    "truncated": out.truncated,
                });
                stream.write_all(format!("id: {}\nevent: output\ndata: {data}\n\n", out.next_offset).as_bytes())?;
                since = out.next_offset;
            }
            Ok(OutputUpdate::Idle) => stream.write_all(b": keepalive\n\n")?,
            Ok(OutputUpdate::Closed) => {
                let data = json!({ "paneId": pane_id, "nextOffset": since });
                return stream.write_all(format!("event: closed\ndata: {data}\n\n").as_bytes());
            }
            Err(_) => return Ok(()),
        }
    }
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
    parse_request(&mut reader)
}

const MAX_REQUEST_LINE: usize = 8 * 1024;
const MAX_HEADERS: usize = 16 * 1024;
const MAX_BODY: usize = 64 * 1024;

fn bounded_line(reader: &mut impl BufRead, limit: usize) -> std::io::Result<String> {
    let mut line = String::new();
    let count = reader.take(limit as u64 + 1).read_line(&mut line)?;
    if count > limit {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "request line or headers exceed the size limit"));
    }
    if !line.ends_with('\n') {
        return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "incomplete request line or headers"));
    }
    Ok(line)
}

fn parse_request(reader: &mut impl BufRead) -> std::io::Result<Request> {
    let request_line = bounded_line(reader, MAX_REQUEST_LINE)?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let path = parts.next().unwrap_or("").to_string();

    let mut headers = Vec::new();
    let mut content_length = 0;
    let mut remaining = MAX_HEADERS;
    loop {
        let line = bounded_line(reader, remaining)?;
        remaining -= line.len();
        if line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                content_length = v.trim().parse::<usize>().ok().filter(|size| *size <= MAX_BODY)
                    .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidData, "invalid or oversized Content-Length"))?;
            }
            headers.push((k.trim().to_string(), v.trim().to_string()));
        }
    }
    let mut body = vec![0; content_length];
    reader.read_exact(&mut body)?;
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
        503 => "Service Unavailable",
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
        DeviceScope, PairingOffer, FRAME_TEXT_CAP, PAIRING_TTL_SECS,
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
                truncated: since == 0,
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
        let offer = PairingOffer::new(crate::remote::now_ms(), scope).unwrap();
        db.replace_pairing(&offer).unwrap();
        offer.code
    }

    fn pair_device(db: &Database, scope: DeviceScope, label: &str) -> (Device, String) {
        let code = seed_pairing(db, scope);
        db.redeem_pairing(&code, label, crate::remote::now_ms()).unwrap().unwrap()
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
        reader.read_to_string(&mut response).unwrap();
        let (_, body) = response.split_once("\r\n\r\n").unwrap();
        (status, body.to_string())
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
    fn test_neither_scope_can_send_text_to_a_pane() {
        let recorder: &'static RecordingPort = Box::leak(Box::new(RecordingPort::new()));
        let (_db, db_path, _dir) = db();

        // pair one of each
        let (control_token, observer_token) = {
            let d = Database::open(&db_path).unwrap();
            let (_, ct) = pair_device(&d, DeviceScope::Control, "laptop");
            let (_, ot) = pair_device(&d, DeviceScope::Observer, "phone");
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

        // Raw input cannot bypass the transport's approval refusal.
        let (status, body) = post(
            port,
            "/remote/action",
            &[("Authorization".to_string(), format!("Bearer {control_token}"))],
            &serde_json::json!({"requestId":"r3","action":{"kind":"send_prompt","pane_id":"p1","text":"y"}})
                .to_string(),
        );
        assert_eq!(status, 403, "{body}");
        assert!(recorder.written.lock().unwrap().is_empty());
    }

    #[test]
    fn test_neither_scope_can_answer_approval_prompts() {
        let recorder: &'static RecordingPort = Box::leak(Box::new(RecordingPort::new()));
        let (db, db_path, _dir) = db();
        let port = start(&db_path, recorder);

        for scope in [DeviceScope::Observer, DeviceScope::Control] {
            let (_, token) = pair_device(&db, scope, "phone");
            for choice in ["y", "n", "invalid"] {
                let (status, body) = post(
                    port,
                    "/remote/action",
                    &[("Authorization".to_string(), format!("Bearer {token}"))],
                    &json!({"requestId":"r4","action":{"kind":"answer_prompt","pane_id":"p1","choice":choice}}).to_string(),
                );
                assert_eq!(status, 400, "{body}");
                assert!(body.contains("bad_request"), "{body}");
            }
        }
        assert!(recorder.written.lock().unwrap().is_empty());
    }

    #[test]
    fn test_observer_reads_output_with_truncation_and_next_offset() {
        let recorder: &'static RecordingPort = Box::leak(Box::new(RecordingPort::new()));
        let (db, db_path, _dir) = db();
        let (_, token) = pair_device(&db, DeviceScope::Observer, "phone");
        let port = start(&db_path, recorder);
        for (since, truncated) in [(0, true), (7, false)] {
            let (status, body) = post(
                port,
                "/remote/action",
                &[("Authorization".to_string(), format!("Bearer {token}"))],
                &json!({"requestId":"r5","action":{"kind":"read_output","pane_id":"p1","since":since}}).to_string(),
            );
            assert_eq!(status, 200, "{body}");
            let response: Value = serde_json::from_str(&body).unwrap();
            assert_eq!(response["payload"], json!({
                "paneId": "p1", "text": "tail of p1", "nextOffset": since + 7, "truncated": truncated,
            }));
        }
    }

    fn get_stream(port: u16, target: &str, headers: &str) -> (u16, BufReader<TcpStream>) {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        write!(stream, "GET {target} HTTP/1.1\r\nHost: localhost\r\n{headers}\r\n").unwrap();
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let status = line.split_whitespace().nth(1).unwrap().parse().unwrap();
        let mut content_type = String::new();
        loop {
            line.clear();
            assert_ne!(reader.read_line(&mut line).unwrap(), 0);
            if line == "\r\n" {
                break;
            }
            if line.starts_with("Content-Type: ") {
                content_type = line.clone();
            }
        }
        if status == 200 {
            assert_eq!(content_type.trim_end(), "Content-Type: text/event-stream");
        }
        (status, reader)
    }

    #[test]
    fn stream_rejects_missing_or_revoked_tokens_and_unknown_panes() {
        let (db, db_path, _dir) = db();
        let (device, token) = pair_device(&db, DeviceScope::Observer, "phone");
        let (listener, _) = bind("127.0.0.1", 0).unwrap();
        let server = spawn_remote_server(&db_path, listener, Arc::new(DetachedPort)).unwrap();
        let path = "/remote/output?paneId=p1";
        let auth = format!("Authorization: Bearer {token}\r\n");
        assert_eq!(get_stream(server.port, path, "").0, 401);
        assert_eq!(get_stream(server.port, path, &auth).0, 404);
        assert_eq!(get_stream(server.port, "/remote/output?paneId=p1&since=-1", &auth).0, 400);
        db.revoke_device(&device.id).unwrap();
        assert_eq!(get_stream(server.port, path, &auth).0, 401);
    }

    #[cfg(unix)]
    fn read_event(reader: &mut BufReader<TcpStream>) -> (String, Option<u64>, Value) {
        let mut event = String::new();
        let mut id = None;
        let mut data = None;
        loop {
            let mut line = String::new();
            assert_ne!(reader.read_line(&mut line).unwrap(), 0, "stream ended early");
            if let Some(value) = line.strip_prefix("event: ") {
                event = value.trim_end().into();
            } else if let Some(value) = line.strip_prefix("id: ") {
                id = Some(value.trim_end().parse().unwrap());
            } else if let Some(value) = line.strip_prefix("data: ") {
                data = Some(serde_json::from_str(value).unwrap());
            } else if line == "\n" {
                if let Some(data) = data {
                    return (event, id, data);
                }
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn streams_real_pty_output_and_resumes_from_the_polling_cursor() {
        use crate::pty::{PtyManager, SpawnPtyRequest};

        let (db, db_path, dir) = db();
        let (_, token) = pair_device(&db, DeviceScope::Observer, "phone");
        let manager = Arc::new(PtyManager::new());
        let pane_id = "pane+a";
        let cwd = crate::trust::canonical_directory(dir.path()).unwrap();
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
                args: vec!["-c".into(), "stty -echo; printf READY; read line; printf DONE".into()],
                resume_arg_index: None,
                permission_mode: None,
                skip_approval_policy: false,
                env: Default::default(),
                shell_profile: None,
                strip_env: Vec::new(),
            },
            cwd,
            false,
            None,
            |_| {},
        ).unwrap();
        let (listener, _) = bind("127.0.0.1", 0).unwrap();
        let server = spawn_remote_server(&db_path, listener, manager.clone()).unwrap();
        let path = "/remote/output?paneId=pane%2Ba&since=0";
        let auth = format!("Authorization: Bearer {token}\r\n");
        let (status, mut initial) = get_stream(server.port, path, &auth);
        assert_eq!(status, 200);
        let mut ready = String::new();
        let offset = loop {
            let (event, id, data) = read_event(&mut initial);
            assert_eq!(event, "output");
            assert_eq!(data["paneId"], pane_id);
            assert_eq!(data["truncated"], false);
            ready.push_str(data["text"].as_str().unwrap());
            if ready.ends_with("READY") {
                assert_eq!(data["nextOffset"], id.unwrap());
                break id.unwrap();
            }
        };
        let poll = RemotePort::output(manager.as_ref(), pane_id, 0).unwrap();
        assert_eq!(poll.text, ready);
        assert_eq!(poll.next_offset, offset);
        drop(initial);

        let (status, mut resumed) = get_stream(
            server.port,
            path,
            &format!("{auth}Last-Event-ID: {offset}\r\n"),
        );
        assert_eq!(status, 200);
        manager.write(pane_id, b"go\n").unwrap();
        let mut tail = String::new();
        let mut cursor = offset;
        loop {
            let (event, id, data) = read_event(&mut resumed);
            if event == "closed" {
                assert_eq!(id, None);
                assert_eq!(data["nextOffset"], cursor);
                break;
            }
            assert_eq!(event, "output");
            tail.push_str(data["text"].as_str().unwrap());
            cursor = id.unwrap();
        }
        assert_eq!(tail, "DONE");
        assert_eq!(cursor, offset + 4);
        assert_eq!(resumed.read(&mut [0u8]).unwrap(), 0);
    }

    #[test]
    fn concurrent_stream_slots_are_bounded_and_released() {
        let active = AtomicUsize::new(0);
        let mut slots: Vec<_> = (0..MAX_OUTPUT_STREAMS)
            .map(|_| StreamSlot::acquire(&active).unwrap())
            .collect();
        assert!(StreamSlot::acquire(&active).is_none());
        drop(slots.pop());
        assert!(StreamSlot::acquire(&active).is_some());
    }

    #[test]
    fn test_request_parser_bounds_input() {
        for input in [
            format!("GET /{} HTTP/1.1\r\n\r\n", "a".repeat(MAX_REQUEST_LINE)),
            format!("GET / HTTP/1.1\r\n{}\r\n", "X: value\r\n".repeat(MAX_HEADERS / 10 + 1)),
            format!("POST / HTTP/1.1\r\nContent-Length: {}\r\n\r\n", MAX_BODY + 1),
        ] {
            let result = parse_request(&mut input.as_bytes());
            assert!(matches!(result, Err(err) if err.kind() == std::io::ErrorKind::InvalidData));
        }
    }

    #[test]
    fn test_request_parser_rejects_incomplete_headers() {
        let mut input = &b"GET / HTTP/1.1\r\nHost: localhost\r\n"[..];
        let result = parse_request(&mut input);
        assert!(matches!(result, Err(err) if err.kind() == std::io::ErrorKind::UnexpectedEof));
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
            let (device, token) = pair_device(&d, DeviceScope::Control, "old");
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
