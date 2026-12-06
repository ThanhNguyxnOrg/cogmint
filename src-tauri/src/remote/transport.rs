//! Opt-in loopback HTTP transport for paired phones behind Tailscale Serve.

use std::borrow::Cow;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{IpAddr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use ring::signature::KeyPair;
use serde_json::{json, Value};

use super::draft_bridge::{DraftAction, DraftQueue};
use super::{cap_frame_text, error_code, hash_of, Device, RemoteError, RemoteRequest};
use crate::db::Database;
use crate::pty::PtyManager;

const MAX_CONNECTIONS: usize = 8 + MAX_OUTPUT_STREAMS;
const MAX_PHONE_DRAFT_BYTES: usize = 4_000;
const IO_TIMEOUT: Duration = Duration::from_secs(3);

/// The pane operations available to the transport.
pub trait RemotePort: Send + Sync + 'static {
    /// Live panes, for the phone's list.
    fn panes(&self) -> Vec<PaneSummary>;
    /// Output since a byte offset, for the phone's scrollback.
    fn output(&self, pane_id: &str, since: u64) -> Result<PaneOutput, RemoteError>;
    fn subscribe_output(&self, _pane_id: &str) -> Result<Box<dyn OutputSubscription>, RemoteError> {
        Err(RemoteError::NotAllowed("no live pane"))
    }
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
}

pub struct PhoneListener {
    db_path: PathBuf,
    pty: PtyManager,
    drafts: DraftQueue,
    server: Mutex<Option<RemoteServer>>,
}

impl PhoneListener {
    pub fn new(db_path: PathBuf, pty: PtyManager, drafts: DraftQueue) -> Self {
        Self {
            db_path,
            pty,
            drafts,
            server: Mutex::new(None),
        }
    }

    pub fn address(&self) -> Option<SocketAddr> {
        let state = self.server.lock().ok()?;
        state
            .as_ref()
            .filter(|server| server.is_running())
            .map(|server| server.address)
    }

    pub fn start(&self, address: &str, port: u16) -> io::Result<SocketAddr> {
        let mut state = self
            .server
            .lock()
            .map_err(|_| io::Error::other("listener state unavailable"))?;
        if state.as_ref().is_some_and(RemoteServer::is_running) {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "phone listener is already running",
            ));
        }
        let (listener, _) = bind(address, port)?;
        let server = spawn_remote_server(
            &self.db_path,
            listener,
            Arc::new(self.pty.clone()),
            self.drafts.clone(),
        )?;
        let address = server.address;
        *state = Some(server);
        Ok(address)
    }

    pub fn stop(&self) -> io::Result<()> {
        let mut state = self
            .server
            .lock()
            .map_err(|_| io::Error::other("listener state unavailable"))?;
        drop(state.take());
        Ok(())
    }
}

/// Bind the listener. Port 0 picks an ephemeral port.
pub fn bind(bind: &str, port: u16) -> io::Result<(TcpListener, u16)> {
    let ip = bind
        .trim()
        .parse::<IpAddr>()
        .ok()
        .filter(IpAddr::is_loopback)
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "enter a loopback IP address (127.0.0.1 or ::1)",
            )
        })?;
    let listener = TcpListener::bind(SocketAddr::new(ip, port))?;
    let port = listener.local_addr()?.port();
    Ok((listener, port))
}

pub fn spawn_remote_server(
    db_path: &Path,
    listener: TcpListener,
    port: Arc<dyn RemotePort>,
    drafts: DraftQueue,
) -> io::Result<RemoteServer> {
    let address = listener.local_addr()?;
    if !address.ip().is_loopback() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "phone listener requires a loopback IP address",
        ));
    }
    listener.set_nonblocking(true)?;
    let db = Arc::new(Database::open(db_path).map_err(io::Error::other)?);
    let stop = Arc::new(AtomicBool::new(false));
    let stopping = Arc::clone(&stop);
    let handle = thread::Builder::new()
        .name("phone-listener".into())
        .spawn(move || {
            let active_streams = Arc::new(AtomicUsize::new(0));
            let mut workers = Vec::<(TcpStream, JoinHandle<()>)>::new();
            while !stopping.load(Ordering::Relaxed) {
                let mut index = 0;
                while index < workers.len() {
                    if workers[index].1.is_finished() {
                        let _ = workers.swap_remove(index).1.join();
                    } else {
                        index += 1;
                    }
                }
                match listener.accept() {
                    Ok((stream, peer))
                        if workers.len() < MAX_CONNECTIONS && peer.ip().is_loopback() =>
                    {
                        if let Ok(socket) = stream.try_clone() {
                            let (db, port, stopping, drafts) =
                                (db.clone(), port.clone(), stopping.clone(), drafts.clone());
                            let active_streams = Arc::clone(&active_streams);
                            if let Ok(worker) = thread::Builder::new().spawn(move || {
                                let _ = handle_connection(
                                    &db,
                                    port.as_ref(),
                                    &drafts,
                                    stream,
                                    &stopping,
                                    &active_streams,
                                );
                            }) {
                                workers.push((socket, worker));
                            }
                        }
                    }
                    Ok(_) => {}
                    Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                        thread::park_timeout(Duration::from_millis(20))
                    }
                    Err(_) => break,
                }
            }
            drop(listener);
            for (socket, _) in &workers {
                let _ = socket.shutdown(Shutdown::Both);
            }
        })?;
    Ok(RemoteServer {
        address,
        stop,
        handle: Some(handle),
    })
}

pub struct RemoteServer {
    address: SocketAddr,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl RemoteServer {
    fn is_running(&self) -> bool {
        self.handle
            .as_ref()
            .is_some_and(|handle| !handle.is_finished())
    }
}

impl Drop for RemoteServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            handle.thread().unpark();
            let _ = handle.join();
        }
    }
}

fn handle_connection(
    db: &Database,
    port: &dyn RemotePort,
    drafts: &DraftQueue,
    mut stream: TcpStream,
    stopping: &AtomicBool,
    active_streams: &AtomicUsize,
) -> io::Result<()> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(IO_TIMEOUT))?;
    stream.set_write_timeout(Some(IO_TIMEOUT))?;
    let address = stream.local_addr()?;
    let request = read_request(&mut stream)?;
    if stopping.load(Ordering::Relaxed) {
        return Ok(());
    }
    if request.path.split('?').next() == Some("/remote/output") {
        if !trusted_origin(address, &request) {
            return respond(stream, untrusted_origin());
        }
        return route_output_stream(db, port, &request, stream, active_streams);
    }
    respond(stream, route(db, port, drafts, address, &request))
}

fn allowed_host(host: &str, address: SocketAddr) -> bool {
    host.parse::<SocketAddr>().is_ok_and(|host| host == address)
        || address.port() == 80
            && host
                .trim_start_matches('[')
                .trim_end_matches(']')
                .parse::<IpAddr>()
                .is_ok_and(|ip| ip == address.ip())
}

fn is_tailscale_host(host: &str) -> bool {
    let name = if let Some((name, port)) = host.rsplit_once(':') {
        if port.is_empty()
            || !port.bytes().all(|byte| byte.is_ascii_digit())
            || port.parse::<u16>().is_err()
        {
            return false;
        }
        name
    } else {
        host
    };
    name.len() <= 253
        && name.to_ascii_lowercase().ends_with(".ts.net")
        && name.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
}

fn trusted_origin(address: SocketAddr, req: &Request) -> bool {
    let host = req.header("host").unwrap_or("");
    let scheme = if allowed_host(host, address) {
        Some("http")
    } else if address.ip().is_loopback() && is_tailscale_host(host) {
        Some("https")
    } else {
        None
    };
    scheme.is_some_and(|scheme| {
        req.header("origin")
            .is_none_or(|origin| origin == format!("{scheme}://{host}"))
    })
}

fn untrusted_origin() -> Response {
    json_response(403, json!({ "ok": false, "reason": "untrusted_origin" }))
}

fn route(
    db: &Database,
    port: &dyn RemotePort,
    drafts: &DraftQueue,
    address: SocketAddr,
    req: &Request,
) -> Response {
    if !trusted_origin(address, req) {
        return untrusted_origin();
    }
    if req.method == "POST" && req.header("content-type") != Some("application/json") {
        return json_response(415, json!({ "ok": false, "reason": "expected_json" }));
    }

    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/phone") => phone_asset("text/html; charset=utf-8", include_bytes!("phone.html")),
        ("GET", "/phone.css") => {
            phone_asset("text/css; charset=utf-8", include_bytes!("phone.css"))
        }
        ("GET", "/phone.js") => {
            phone_asset("text/javascript; charset=utf-8", include_bytes!("phone.js"))
        }
        ("GET", "/phone/manifest.webmanifest") => phone_asset(
            "application/manifest+json",
            include_bytes!("phone.webmanifest"),
        ),
        ("GET", "/phone/icon-192.png") => {
            phone_asset("image/png", include_bytes!("phone-icon-192.png"))
        }
        ("GET", "/phone/icon-512.png") => {
            phone_asset("image/png", include_bytes!("phone-icon-512.png"))
        }
        ("GET", "/phone/icon-maskable-512.png") => {
            phone_asset("image/png", include_bytes!("phone-icon-maskable-512.png"))
        }
        ("GET", "/remote/panes") => route_panes(db, req),
        ("GET", "/remote/healthz") => match authenticate(db, req) {
            Ok(_) => json_response(200, json!({ "ok": true })),
            Err(code) => json_response(401, json!({ "ok": false, "reason": code })),
        },
        ("POST", "/remote/pair/redeem") => route_pair_redeem(db, req),
        ("POST", "/remote/action") => route_action(db, port, drafts, req),
        _ => json_response(404, json!({ "ok": false, "reason": "unknown route" })),
    }
}

// ------------------------------- routes ------------------------------------

fn route_pair_redeem(db: &Database, req: &Request) -> Response {
    let Ok(payload) = parse_json(&req.body) else {
        return json_response(400, json!({ "ok": false, "reason": "body is not JSON" }));
    };
    let code = payload.get("code").and_then(|c| c.as_str()).unwrap_or("");
    let label = payload
        .get("label")
        .and_then(|l| l.as_str())
        .unwrap_or("paired device");
    let now = super::now_ms();

    let (device, token) = match db.redeem_pairing(code, label, now) {
        Ok(Some(pair)) => pair,
        Ok(None) => {
            return json_response(
                401,
                json!({ "ok": false, "reason": "code_expired_or_wrong" }),
            )
        }
        Err(_) => return json_response(500, json!({ "ok": false, "reason": "db" })),
    };
    // The token leaves here exactly once and is never stored in plaintext.
    json_response(
        200,
        json!({ "ok": true, "deviceId": device.id, "scope": device.scope.label(), "token": token }),
    )
}

/// Authenticate a device from the bearer token, then authorize the action.
fn authenticate<'a>(db: &Database, req: &'a Request) -> Result<(Device, &'a str), &'static str> {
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
            Ok((device, token))
        }
        Err(e) => Err(error_code(&e)),
    }
}

fn route_action(
    db: &Database,
    port: &dyn RemotePort,
    drafts: &DraftQueue,
    req: &Request,
) -> Response {
    let (device, token) = match authenticate(db, req) {
        Ok(d) => d,
        Err(code) => return json_response(401, json!({ "ok": false, "reason": code })),
    };
    let Ok(request): Result<RemoteRequest, _> = serde_json::from_slice(&req.body) else {
        return json_response(400, json!({ "ok": false, "reason": "bad_request" }));
    };
    let id = request.request_id.clone();

    // Authorize before reading a pane or creating a draft.
    if let Err(e) = device.may(&request.action) {
        return json_response(
            403,
            json!({ "ok": false, "reason": error_code(&e), "requestId": id }),
        );
    }

    let needs_repair = device.scope == super::DeviceScope::Control
        && matches!(
            request.action,
            super::Action::ListPanes
                | super::Action::SendPrompt { .. }
                | super::Action::AnswerInput { .. }
        )
        && !super::pairing_key(token)
            .is_some_and(|key| device.id == super::signing_device_id(key.public_key().as_ref()));
    if needs_repair && !matches!(request.action, super::Action::ListPanes) {
        return json_response(
            403,
            json!({ "ok": false, "reason": "repair_required", "requestId": id }),
        );
    }

    let payload = match request.action {
        super::Action::ListPanes => {
            let mut panes = port.panes();
            panes.sort_by(|a, b| a.pane_id.cmp(&b.pane_id));
            if let Ok(journal) = db.list_panes() {
                for entry in journal {
                    if let Some(pane) = panes.iter_mut().find(|pane| pane.pane_id == entry.id) {
                        pane.title = entry.title;
                    }
                }
            }
            let mut payload = json!({ "panes": panes, "scope": device.scope.label() });
            if needs_repair {
                payload["scope"] = json!(super::DeviceScope::Observer.label());
                payload["repairRequired"] = json!(true);
            }
            payload
        }
        super::Action::ReadOutput { pane_id, since } => match port.output(&pane_id, since) {
            Ok(out) => json!({
                "paneId": pane_id,
                "text": out.text,
                "nextOffset": out.next_offset,
                "truncated": out.truncated
            }),
            Err(e) => {
                return json_response(
                    404,
                    json!({ "ok": false, "reason": error_code(&e), "requestId": id }),
                )
            }
        },
        super::Action::SendPrompt { pane_id, text } => {
            if text.len() > MAX_PHONE_DRAFT_BYTES {
                return json_response(
                    413,
                    json!({ "ok": false, "reason": "text_too_long", "maxBytes": MAX_PHONE_DRAFT_BYTES, "requestId": id }),
                );
            }
            if text.trim().is_empty() || text.chars().any(char::is_control) {
                return json_response(
                    400,
                    json!({ "ok": false, "reason": "invalid_text", "requestId": id }),
                );
            }
            return queue_input(
                db,
                drafts,
                token,
                DraftAction::SendPrompt { pane_id, text },
                &id,
            );
        }
        super::Action::AnswerInput { pane_id, key } => {
            return queue_input(
                db,
                drafts,
                token,
                DraftAction::ReplyKey { pane_id, key },
                &id,
            );
        }
        super::Action::Resize { .. } | super::Action::ClosePane { .. } => {
            return json_response(
                403,
                json!({ "ok": false, "reason": "not_allowed", "requestId": id }),
            );
        }
    };
    json_response(
        200,
        json!({ "ok": true, "requestId": id, "payload": payload }),
    )
}

fn queue_input(
    db: &Database,
    drafts: &DraftQueue,
    token: &str,
    action: DraftAction,
    id: &str,
) -> Response {
    match drafts.enqueue_phone(db, token, action) {
        Ok(draft_id) => json_response(
            200,
            json!({ "ok": true, "requestId": id, "payload": { "draftId": draft_id, "status": "pending_local_review" } }),
        ),
        Err(reason) => {
            let status = match reason.as_str() {
                "not_paired" | "not_allowed" => 403,
                "invalid_draft" | "invalid_request" => 400,
                "queue_full" => 409,
                _ => 500,
            };
            json_response(
                status,
                json!({ "ok": false, "reason": reason, "requestId": id }),
            )
        }
    }
}

fn route_panes(db: &Database, req: &Request) -> Response {
    let Ok((device, _)) = authenticate(db, req) else {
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
            match active.compare_exchange_weak(
                count,
                count + 1,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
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
            "paneId" if pane_id.is_none() && !value.is_empty() => {
                pane_id = Some(value.into_owned())
            }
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
        Ok((device, _)) => device,
        Err(code) => {
            return respond(
                stream,
                json_response(401, json!({ "ok": false, "reason": code })),
            )
        }
    };
    if req.method != "GET" {
        return respond(
            stream,
            json_response(400, json!({ "ok": false, "reason": "expected_get" })),
        );
    }
    let Some((pane_id, mut since)) = stream_target(req) else {
        return respond(
            stream,
            json_response(400, json!({ "ok": false, "reason": "bad_request" })),
        );
    };
    let action = super::Action::ReadOutput {
        pane_id: pane_id.clone(),
        since,
    };
    if let Err(err) = device.may(&action) {
        return respond(
            stream,
            json_response(403, json!({ "ok": false, "reason": error_code(&err) })),
        );
    }
    let Some(_slot) = StreamSlot::acquire(active_streams) else {
        return respond(
            stream,
            json_response(503, json!({ "ok": false, "reason": "stream_limit" })),
        );
    };
    let mut subscription = match port.subscribe_output(&pane_id) {
        Ok(subscription) => subscription,
        Err(err) => {
            return respond(
                stream,
                json_response(404, json!({ "ok": false, "reason": error_code(&err) })),
            )
        }
    };

    stream.set_write_timeout(Some(STREAM_HEARTBEAT))?;
    stream.write_all(
        b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
    )?;
    let mut last_auth = Instant::now();
    loop {
        let update = subscription.next(since, STREAM_HEARTBEAT.saturating_sub(last_auth.elapsed()));
        if last_auth.elapsed() >= STREAM_HEARTBEAT {
            if !db
                .find_device(&device.id)
                .ok()
                .flatten()
                .is_some_and(|current| {
                    current.token_hash == device.token_hash && current.may(&action).is_ok()
                })
            {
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
                stream.write_all(
                    format!("id: {}\nevent: output\ndata: {data}\n\n", out.next_offset).as_bytes(),
                )?;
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
    content_type: &'static str,
    body: Cow<'static, [u8]>,
}

fn phone_asset(content_type: &'static str, body: &'static [u8]) -> Response {
    Response {
        status: 200,
        content_type,
        body: Cow::Borrowed(body),
    }
}

fn json_response(status: u16, body: Value) -> Response {
    Response {
        status,
        content_type: "application/json",
        body: Cow::Owned(body.to_string().into_bytes()),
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
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "request line or headers exceed the size limit",
        ));
    }
    if !line.ends_with('\n') {
        return Err(std::io::Error::new(
            std::io::ErrorKind::UnexpectedEof,
            "incomplete request line or headers",
        ));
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
                content_length = v
                    .trim()
                    .parse::<usize>()
                    .ok()
                    .filter(|size| *size <= MAX_BODY)
                    .ok_or_else(|| {
                        std::io::Error::new(
                            std::io::ErrorKind::InvalidData,
                            "invalid or oversized Content-Length",
                        )
                    })?;
            }
            headers.push((k.trim().to_string(), v.trim().to_string()));
        }
    }
    let mut body = vec![0; content_length];
    reader.read_exact(&mut body)?;
    Ok(Request {
        method,
        path,
        headers,
        body,
    })
}

fn respond(mut stream: TcpStream, res: Response) -> std::io::Result<()> {
    let headers = format!(
        concat!(
            "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\n",
            "Content-Security-Policy: default-src 'none'; script-src 'self'; style-src 'self'; ",
            "connect-src 'self'; manifest-src 'self'; img-src 'self'; ",
            "base-uri 'none'; form-action 'none'; frame-ancestors 'none'\r\n",
            "X-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\n",
            "Cache-Control: no-store\r\nConnection: close\r\n\r\n",
        ),
        res.status,
        reason(res.status),
        res.content_type,
        res.body.len(),
    );
    stream.write_all(headers.as_bytes())?;
    stream.write_all(res.body.as_ref())?;
    stream.flush()?;
    stream.shutdown(Shutdown::Write)
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        409 => "Conflict",
        413 => "Payload Too Large",
        415 => "Unsupported Media Type",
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
    use crate::remote::draft_bridge::DraftBridge;
    use crate::remote::{DeviceScope, PairingOffer, FRAME_TEXT_CAP, PAIRING_TTL_SECS};
    struct FixturePort;

    impl RemotePort for FixturePort {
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
    }

    fn seed_pairing(db: &Database, scope: DeviceScope) -> String {
        let offer = PairingOffer::new(crate::remote::now_ms(), scope).unwrap();
        db.replace_pairing(&offer).unwrap();
        offer.code
    }

    fn pair_device(db: &Database, scope: DeviceScope, label: &str) -> (Device, String) {
        let code = seed_pairing(db, scope);
        db.redeem_pairing(&code, label, crate::remote::now_ms())
            .unwrap()
            .unwrap()
    }

    /// A database file that stays alive for the test's lifetime.
    fn db() -> (Database, std::path::PathBuf, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cogmint.db");
        (Database::open(&path).unwrap(), path.clone(), dir)
    }

    fn post(
        server: &RemoteServer,
        path: &str,
        headers: &[(String, String)],
        body: &str,
    ) -> (u16, String) {
        let (status, _, body) = request(server, "POST", path, headers, body);
        (status, body)
    }

    fn request(
        server: &RemoteServer,
        method: &str,
        path: &str,
        headers: &[(String, String)],
        body: &str,
    ) -> (u16, String, String) {
        let (status, headers, bytes) = request_bytes(server, method, path, headers, body);
        (status, headers, String::from_utf8(bytes).unwrap())
    }

    fn request_bytes(
        server: &RemoteServer,
        method: &str,
        path: &str,
        headers: &[(String, String)],
        body: &str,
    ) -> (u16, String, Vec<u8>) {
        let address = server.address;
        let mut stream = TcpStream::connect(address).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let mut req = format!(
            "{method} {path} HTTP/1.1\r\nContent-Length: {}\r\n",
            body.len()
        );
        if !headers
            .iter()
            .any(|(key, _)| key.eq_ignore_ascii_case("host"))
        {
            req.push_str(&format!("Host: {address}\r\n"));
        }
        if !headers
            .iter()
            .any(|(key, _)| key.eq_ignore_ascii_case("content-type"))
        {
            req.push_str("Content-Type: application/json\r\n");
        }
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
        let mut response = Vec::new();
        reader.read_to_end(&mut response).unwrap();
        let split = response
            .windows(4)
            .position(|part| part == b"\r\n\r\n")
            .unwrap();
        let headers = std::str::from_utf8(&response[..split]).unwrap().to_owned();
        (status, headers, response.split_off(split + 4))
    }

    fn start(db_path: &Path, drafts: &DraftBridge) -> RemoteServer {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        spawn_remote_server(db_path, listener, Arc::new(FixturePort), drafts.queue()).unwrap()
    }

    #[test]
    fn test_pair_redeem_returns_a_token_once() {
        let (_db, db_path, _dir) = db();
        let port = start(&db_path, &DraftBridge::new(db_path.clone()));
        let code = {
            let d = Database::open(&db_path).unwrap();
            seed_pairing(&d, DeviceScope::Control)
        };

        let (status, body) = post(
            &port,
            "/remote/pair/redeem",
            &[],
            &serde_json::json!({ "code": code, "label": "pixel" }).to_string(),
        );
        assert_eq!(status, 200, "{body}");
        assert!(body.contains("\"token\""));
        // the same code cannot be redeemed twice
        let (status2, _) = post(
            &port,
            "/remote/pair/redeem",
            &[],
            &serde_json::json!({ "code": code, "label": "pixel" }).to_string(),
        );
        assert_eq!(status2, 401);
    }

    #[test]
    fn test_an_action_without_a_token_is_refused() {
        let (_db, db_path, _dir) = db();
        let port = start(&db_path, &DraftBridge::new(db_path.clone()));
        let (status, body) = post(
            &port,
            "/remote/action",
            &[],
            &serde_json::json!({"requestId":"r1","action":{"kind":"list_panes"}}).to_string(),
        );
        assert_eq!(status, 401, "{body}");
        assert!(body.contains("missing_token"));
    }

    #[test]
    fn test_only_control_can_queue_text_for_a_pane() {
        let (_db, db_path, _dir) = db();

        // pair one of each
        let (control_token, observer_token) = {
            let d = Database::open(&db_path).unwrap();
            let (_, ct) = pair_device(&d, DeviceScope::Control, "laptop");
            let (_, ot) = pair_device(&d, DeviceScope::Observer, "phone");
            (ct, ot)
        };

        let drafts = DraftBridge::new(db_path.clone());
        let port = start(&db_path, &drafts);

        // observer tries to send a prompt: refused with a stable code
        let (status, body) = post(
            &port,
            "/remote/action",
            &[("Authorization".to_string(), format!("Bearer {observer_token}"))],
            &serde_json::json!({"requestId":"r2","action":{"kind":"send_prompt","pane_id":"p1","text":"go"}})
                .to_string(),
        );
        assert_eq!(status, 403, "{body}");
        assert!(body.contains("not_allowed"), "{body}");
        assert!(
            drafts.list().is_empty(),
            "a refused action must not add a draft"
        );

        let (status, body) = post(
            &port,
            "/remote/action",
            &[("Authorization".to_string(), format!("Bearer {control_token}"))],
            &serde_json::json!({"requestId":"r3","action":{"kind":"send_prompt","pane_id":"p1","text":"hello"}})
                .to_string(),
        );
        assert_eq!(status, 200, "{body}");
        let response: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(response["payload"]["status"], "pending_local_review");
        let draft = serde_json::to_value(&drafts.list()[0]).unwrap();
        assert_eq!(draft["id"], response["payload"]["draftId"]);
        assert_eq!(draft["paneId"], "p1");
        assert_eq!(draft["text"], "hello");
        assert!(draft.get("replyKey").is_none());

        let (status, _) = post(
            &port,
            "/remote/action",
            &[("Authorization".into(), format!("Bearer {control_token}"))],
            &json!({"requestId":"r4","action":{"kind":"send_prompt","pane_id":"p1","text":"line\nline"}}).to_string(),
        );
        assert_eq!(status, 400);
        assert_eq!(drafts.list().len(), 1);
    }

    #[test]
    fn test_legacy_control_pairing_can_read_but_must_repair_to_queue() {
        let (db, db_path, _dir) = db();
        let (device, token) = pair_device(&db, DeviceScope::Control, "legacy phone");
        rusqlite::Connection::open(&db_path)
            .unwrap()
            .execute(
                "UPDATE remote_devices SET id = 'dev-legacy' WHERE id = ?1",
                [device.id],
            )
            .unwrap();
        let drafts = DraftBridge::new(db_path.clone());
        let server = start(&db_path, &drafts);
        let action = |action| {
            let (status, body) = post(
                &server,
                "/remote/action",
                &[("Authorization".into(), format!("Bearer {token}"))],
                &json!({"requestId":"legacy","action":action}).to_string(),
            );
            (status, serde_json::from_str::<Value>(&body).unwrap())
        };
        let (status, list) = action(json!({"kind":"list_panes"}));
        assert_eq!(status, 200);
        assert_eq!(list["payload"]["scope"], "observer");
        assert_eq!(list["payload"]["repairRequired"], true);
        assert_eq!(
            action(json!({"kind":"read_output","pane_id":"p1","since":0})).0,
            200
        );
        for input in [
            json!({"kind":"send_prompt","pane_id":"p1","text":"hello"}),
            json!({"kind":"answer_input","pane_id":"p1","key":"enter"}),
        ] {
            let (status, body) = action(input);
            assert_eq!(status, 403);
            assert_eq!(body["reason"], "repair_required");
        }
        assert!(drafts.list().is_empty());
    }

    #[test]
    fn test_phone_drafts_reject_over_limit_utf8_without_truncating() {
        let (db, db_path, _dir) = db();
        let (_, control) = pair_device(&db, DeviceScope::Control, "control phone");
        let drafts = DraftBridge::new(db_path.clone());
        let server = start(&db_path, &drafts);
        let send = |text: &str| {
            post(
                &server,
                "/remote/action",
                &[("Authorization".into(), format!("Bearer {control}"))],
                &json!({"requestId":"size","action":{"kind":"send_prompt","pane_id":"p1","text":text}}).to_string(),
            )
        };
        let fits = "é".repeat(2_000);
        let (status, body) = send(&format!("{fits}x"));
        assert_eq!(status, 413);
        assert_eq!(
            serde_json::from_str::<Value>(&body).unwrap()["maxBytes"],
            4_000
        );
        assert!(drafts.list().is_empty());
        assert_eq!(send(&fits).0, 200);
        assert_eq!(
            serde_json::to_value(&drafts.list()[0]).unwrap()["text"],
            fits
        );
    }

    #[test]
    fn test_neither_scope_can_answer_approval_prompts() {
        let (db, db_path, _dir) = db();
        let drafts = DraftBridge::new(db_path.clone());
        let port = start(&db_path, &drafts);

        for scope in [DeviceScope::Observer, DeviceScope::Control] {
            let (_, token) = pair_device(&db, scope, "phone");
            for choice in ["y", "n", "invalid"] {
                let (status, body) = post(
                    &port,
                    "/remote/action",
                    &[("Authorization".to_string(), format!("Bearer {token}"))],
                    &json!({"requestId":"r4","action":{"kind":"answer_prompt","pane_id":"p1","choice":choice}}).to_string(),
                );
                assert_eq!(status, 400, "{body}");
                assert!(body.contains("bad_request"), "{body}");
            }
        }
        assert!(drafts.list().is_empty());
    }

    #[test]
    fn test_only_control_can_queue_fixed_reply_keys() {
        let (db, db_path, _dir) = db();
        let (_, observer) = pair_device(&db, DeviceScope::Observer, "observer phone");
        let (_, control) = pair_device(&db, DeviceScope::Control, "control phone");
        let drafts = DraftBridge::new(db_path.clone());
        let server = start(&db_path, &drafts);
        let reply = |token: &str, key: &str| {
            let (status, _) = post(
                &server,
                "/remote/action",
                &[("Authorization".into(), format!("Bearer {token}"))],
                &json!({"requestId":"reply","action":{"kind":"answer_input","pane_id":"p1","key":key}}).to_string(),
            );
            status
        };
        assert_eq!(reply(&observer, "y"), 403);
        assert_eq!(reply(&control, "invalid"), 400);
        assert!(drafts.list().is_empty());
        for key in ["y", "n", "enter", "esc", "ctrl_c"] {
            assert_eq!(reply(&control, key), 200, "{key}");
        }
        let queued = serde_json::to_value(drafts.list()).unwrap();
        assert!(queued
            .as_array()
            .unwrap()
            .iter()
            .all(|draft| draft["paneId"] == "p1"));
        let bytes: Vec<_> = queued
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|draft| {
                drafts
                    .reply(draft["id"].as_str().unwrap())
                    .unwrap()
                    .1
                    .bytes()
                    .iter()
                    .copied()
            })
            .collect();
        assert_eq!(bytes, b"yn\r\x1b\x03");
    }

    #[test]
    fn test_loopback_address_guard() {
        for addr in ["127.0.0.1", "::1"] {
            assert!(addr.parse::<IpAddr>().unwrap().is_loopback(), "{addr}");
        }
        for addr in [
            "10.0.0.1",
            "172.16.0.1",
            "172.31.255.255",
            "192.168.0.1",
            "169.254.1.2",
            "100.64.0.0",
            "100.127.255.255",
            "fd7a:115c:a1e0::1",
            "fe80::1",
            "0.0.0.0",
            "::",
            "8.8.8.8",
            "172.15.0.1",
            "172.32.0.1",
            "100.63.255.255",
            "100.128.0.0",
            "2001:4860::1",
            "fc00::2",
            "::ffff:127.0.0.1",
        ] {
            assert_eq!(
                bind(addr, 0).unwrap_err().kind(),
                io::ErrorKind::InvalidInput
            );
        }
        assert_eq!(
            bind("localhost", 0).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
    }

    #[test]
    fn test_spawn_rejects_a_prebound_non_loopback_socket() {
        let (_db, db_path, _dir) = db();
        let socket = TcpListener::bind("0.0.0.0:0").unwrap();
        let result = spawn_remote_server(
            &db_path,
            socket,
            Arc::new(DetachedPort),
            DraftQueue::default(),
        );
        assert_eq!(result.err().unwrap().kind(), io::ErrorKind::InvalidInput);
    }

    #[test]
    fn test_phone_routes_have_csp_and_reject_foreign_origins() {
        let (_db, db_path, _dir) = db();
        let (listener, _) = bind("127.0.0.1", 0).unwrap();
        let server = spawn_remote_server(
            &db_path,
            listener,
            Arc::new(DetachedPort),
            DraftQueue::default(),
        )
        .unwrap();
        let (status, headers, body) = request(&server, "GET", "/phone", &[], "");
        assert_eq!(status, 200);
        assert!(headers.contains("Content-Type: text/html"));
        assert!(headers.contains("Content-Security-Policy: default-src 'none';"));
        assert!(headers.contains("frame-ancestors 'none'"));
        assert!(headers.contains("Cache-Control: no-store"));
        assert!(body.contains("Pane console"));
        for (path, mime) in [("/phone.css", "text/css"), ("/phone.js", "text/javascript")] {
            let (status, headers, _) = request(&server, "GET", path, &[], "");
            assert_eq!(status, 200);
            assert!(headers.contains(mime));
        }
        assert_eq!(
            request(
                &server,
                "GET",
                "/phone",
                &[("Host".into(), "example.com".into())],
                ""
            )
            .0,
            403
        );
        assert_eq!(
            request(
                &server,
                "POST",
                "/remote/action",
                &[("Origin".into(), "http://example.com".into())],
                "{}"
            )
            .0,
            403
        );
        assert_eq!(request(&server, "POST", "/phone", &[], "").0, 404);
        assert_eq!(request(&server, "GET", "/remote/healthz", &[], "").0, 401);
    }

    #[test]
    fn test_tailscale_https_requires_loopback_and_exact_origin() {
        let db = Database::open_in_memory().unwrap();
        let drafts = DraftQueue::default();
        for (bind, host, origin, expected) in [
            (
                "127.0.0.1:7810",
                "desktop.tailnet.ts.net",
                "https://desktop.tailnet.ts.net",
                200,
            ),
            (
                "[::1]:7810",
                "desktop.tailnet.ts.net:8443",
                "https://desktop.tailnet.ts.net:8443",
                200,
            ),
            (
                "192.168.1.1:7810",
                "desktop.tailnet.ts.net",
                "https://desktop.tailnet.ts.net",
                403,
            ),
            (
                "100.64.0.1:7810",
                "desktop.tailnet.ts.net",
                "https://desktop.tailnet.ts.net",
                403,
            ),
            (
                "127.0.0.1:7810",
                "desktop.tailnet.ts.net",
                "https://other.tailnet.ts.net",
                403,
            ),
            (
                "127.0.0.1:7810",
                "desktop.tailnet.ts.net",
                "http://desktop.tailnet.ts.net",
                403,
            ),
            (
                "127.0.0.1:7810",
                "desktop..ts.net",
                "https://desktop..ts.net",
                403,
            ),
            (
                "127.0.0.1:7810",
                "desktop.ts.net.evil.test",
                "https://desktop.ts.net.evil.test",
                403,
            ),
            (
                "127.0.0.1:7810",
                "127.0.0.1:7810",
                "https://127.0.0.1:7810",
                403,
            ),
        ] {
            let req = Request {
                method: "GET".into(),
                path: "/phone".into(),
                headers: vec![
                    ("Host".into(), host.into()),
                    ("Origin".into(), origin.into()),
                ],
                body: vec![],
            };
            assert_eq!(
                route(&db, &DetachedPort, &drafts, bind.parse().unwrap(), &req).status,
                expected,
                "{bind} {host} {origin}"
            );
        }
    }

    #[test]
    fn test_phone_manifest_and_png_icons_are_available_without_a_token() {
        let (_db, db_path, _dir) = db();
        let server = start(&db_path, &DraftBridge::new(db_path.clone()));
        let (_, headers, html) = request(&server, "GET", "/phone", &[], "");
        assert!(html.contains("href=\"/phone/manifest.webmanifest\""));
        assert!(html.contains("rel=\"apple-touch-icon\""));
        assert!(headers.contains("manifest-src 'self'; img-src 'self'"));

        let (status, headers, body) =
            request(&server, "GET", "/phone/manifest.webmanifest", &[], "");
        assert_eq!(status, 200);
        assert!(headers.contains("Content-Type: application/manifest+json"));
        let manifest: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(manifest["name"], "cogmint");
        assert_eq!(manifest["start_url"], "/phone");
        assert_eq!(manifest["scope"], "/phone");
        assert_eq!(manifest["display"], "standalone");
        let icons = manifest["icons"].as_array().unwrap();
        assert_eq!(icons.len(), 3);
        assert!(icons.iter().any(|icon| icon["purpose"] == "maskable"));
        for icon in icons {
            let path = icon["src"].as_str().unwrap();
            let (status, headers, body) = request_bytes(&server, "GET", path, &[], "");
            assert_eq!(status, 200);
            assert!(headers.contains("Content-Type: image/png"));
            assert!(headers.contains(&format!("Content-Length: {}", body.len())));
            assert_eq!(&body[..8], b"\x89PNG\r\n\x1a\n");
            let size = icon["sizes"].as_str().unwrap().split_once('x').unwrap();
            assert_eq!(
                u32::from_be_bytes(body[16..20].try_into().unwrap()),
                size.0.parse::<u32>().unwrap()
            );
            assert_eq!(
                u32::from_be_bytes(body[20..24].try_into().unwrap()),
                size.1.parse::<u32>().unwrap()
            );
        }
    }

    #[test]
    fn test_phone_listener_starts_off_and_releases_address_on_stop() {
        let (_db, db_path, _dir) = db();
        let listener = PhoneListener::new(db_path, PtyManager::new(), DraftQueue::default());
        assert!(listener.address().is_none());
        let address = listener.start("127.0.0.1", 0).unwrap();
        assert_eq!(listener.address(), Some(address));
        assert_eq!(
            listener.start("127.0.0.1", 0).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        listener.stop().unwrap();
        assert!(listener.address().is_none());
        assert!(TcpStream::connect(address).is_err());
        assert_eq!(
            listener.start("127.0.0.1", address.port()).unwrap(),
            address
        );
        listener.stop().unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn test_phone_reads_a_live_pty_and_does_not_deliver_drafts() {
        use crate::pty::{PtyStreamEvent, SpawnPtyRequest};
        use std::sync::mpsc;

        let (db, db_path, dir) = db();
        let (_, token) = pair_device(&db, DeviceScope::Control, "test phone");
        let pty = PtyManager::new();
        let cwd = crate::trust::canonical_directory(dir.path()).unwrap();
        let req: SpawnPtyRequest = serde_json::from_value(json!({
            "paneId": "live", "workspaceId": "test-workspace", "cwd": cwd, "cols": 80, "rows": 24,
            "program": "/bin/sh",
            "args": ["-c", "printf 'Continue [y/n]? '; read -r value; printf 'Answer: %s\\n' \"$value\"; read -r end"],
        }))
        .unwrap();
        let (tx, rx) = mpsc::channel();
        pty.spawn(req, cwd, false, None, move |event| {
            let _ = tx.send(event);
        })
        .unwrap();
        assert!(matches!(
            rx.recv_timeout(Duration::from_secs(5)).unwrap(),
            PtyStreamEvent::Attention { state, .. } if state == "needs_attention"
        ));
        let (listener, _) = bind("127.0.0.1", 0).unwrap();
        let drafts = DraftBridge::new(db_path.clone());
        let server =
            spawn_remote_server(&db_path, listener, Arc::new(pty.clone()), drafts.queue()).unwrap();
        let action = |action: Value| {
            let (status, body) = post(
                &server,
                "/remote/action",
                &[("Authorization".into(), format!("Bearer {token}"))],
                &json!({"requestId":"live","action":action}).to_string(),
            );
            assert_eq!(status, 200, "{body}");
            serde_json::from_str::<Value>(&body).unwrap()["payload"].clone()
        };
        let listed = action(json!({"kind":"list_panes"}));
        assert_eq!(listed["panes"][0]["paneId"], "live");
        assert_eq!(listed["panes"][0]["state"], "needs_attention");
        let before = action(json!({"kind":"read_output","pane_id":"live","since":0}));
        assert!(before["text"].as_str().unwrap().contains("Continue [y/n]?"));
        let text =
            action(json!({"kind":"send_prompt","pane_id":"live","text":"must not reach the PTY"}));
        assert_eq!(text["status"], "pending_local_review");
        let replies: Vec<_> = ["y", "enter"]
            .into_iter()
            .map(|key| action(json!({"kind":"answer_input","pane_id":"live","key":key})))
            .collect();
        assert_eq!(drafts.list().len(), 3);
        let after_queue =
            action(json!({"kind":"read_output","pane_id":"live","since":before["nextOffset"]}));
        assert_eq!(after_queue["text"], "");
        for reply in replies {
            let (pane, key) = drafts.reply(reply["draftId"].as_str().unwrap()).unwrap();
            pty.write(&pane, key.bytes()).unwrap();
        }
        let mut output = String::new();
        while !output.contains("Answer: y") {
            if let PtyStreamEvent::Output { data } =
                rx.recv_timeout(Duration::from_secs(5)).unwrap()
            {
                output.push_str(&data);
            }
        }
        let after =
            action(json!({"kind":"read_output","pane_id":"live","since":before["nextOffset"]}));
        assert!(after["text"].as_str().unwrap().contains("Answer: y"));
        pty.close("live").unwrap();
    }

    #[test]
    fn test_observer_reads_output_with_truncation_and_next_offset() {
        let (db, db_path, _dir) = db();
        let (_, token) = pair_device(&db, DeviceScope::Observer, "phone");
        let port = start(&db_path, &DraftBridge::new(db_path.clone()));
        for (since, truncated) in [(0, true), (7, false)] {
            let (status, body) = post(
                &port,
                "/remote/action",
                &[("Authorization".to_string(), format!("Bearer {token}"))],
                &json!({"requestId":"r5","action":{"kind":"read_output","pane_id":"p1","since":since}}).to_string(),
            );
            assert_eq!(status, 200, "{body}");
            let response: Value = serde_json::from_str(&body).unwrap();
            assert_eq!(
                response["payload"],
                json!({
                    "paneId": "p1", "text": "tail of p1", "nextOffset": since + 7, "truncated": truncated,
                })
            );
        }
    }

    fn get_stream(port: u16, target: &str, headers: &str) -> (u16, BufReader<TcpStream>) {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        write!(
            stream,
            "GET {target} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{headers}\r\n"
        )
        .unwrap();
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
        let server = spawn_remote_server(
            &db_path,
            listener,
            Arc::new(DetachedPort),
            DraftQueue::default(),
        )
        .unwrap();
        let path = "/remote/output?paneId=p1";
        let auth = format!("Authorization: Bearer {token}\r\n");
        let port = server.address.port();
        assert_eq!(get_stream(port, path, "").0, 401);
        assert_eq!(
            get_stream(port, path, "Origin: https://foreign.example\r\n").0,
            403
        );
        assert_eq!(get_stream(port, path, &auth).0, 404);
        assert_eq!(
            get_stream(port, "/remote/output?paneId=p1&since=-1", &auth).0,
            400
        );
        db.revoke_device(&device.id).unwrap();
        assert_eq!(get_stream(port, path, &auth).0, 401);
    }

    #[cfg(unix)]
    fn read_event(reader: &mut BufReader<TcpStream>) -> (String, Option<u64>, Value) {
        let mut event = String::new();
        let mut id = None;
        let mut data = None;
        loop {
            let mut line = String::new();
            assert_ne!(
                reader.read_line(&mut line).unwrap(),
                0,
                "stream ended early"
            );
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
        let server =
            spawn_remote_server(&db_path, listener, manager.clone(), DraftQueue::default())
                .unwrap();
        let path = "/remote/output?paneId=pane%2Ba&since=0";
        let auth = format!("Authorization: Bearer {token}\r\n");
        let (status, mut initial) = get_stream(server.address.port(), path, &auth);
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
            server.address.port(),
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
            format!(
                "GET / HTTP/1.1\r\n{}\r\n",
                "X: value\r\n".repeat(MAX_HEADERS / 10 + 1)
            ),
            format!(
                "POST / HTTP/1.1\r\nContent-Length: {}\r\n\r\n",
                MAX_BODY + 1
            ),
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
        let (_db, db_path, _dir) = db();
        let port = start(&db_path, &DraftBridge::new(db_path.clone()));
        let (status, body) = post(
            &port,
            "/remote/action",
            &[(
                "Authorization".to_string(),
                "Bearer not-a-real-token".to_string(),
            )],
            &serde_json::json!({"requestId":"r6","action":{"kind":"list_panes"}}).to_string(),
        );
        assert_eq!(status, 401, "{body}");
        assert!(body.contains("bad_token"), "{body}");
    }

    #[test]
    fn test_a_revoked_device_is_refused() {
        let (_db, db_path, _dir) = db();
        let token = {
            let d = Database::open(&db_path).unwrap();
            let (device, token) = pair_device(&d, DeviceScope::Control, "old");
            d.revoke_device(&device.id).unwrap();
            token
        };
        let port = start(&db_path, &DraftBridge::new(db_path.clone()));
        let (status, body) = post(
            &port,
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
