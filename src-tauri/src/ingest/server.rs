//! A loopback-only HTTP listener for verified inbound webhooks.
//!
//! Hand-rolled like the other transports here: one more dependency in the
//! Tauri crate is one more thing that can break a build we cannot compile
//! locally, and the subset we need is tiny — read a request, verify a
//! signature, store a delivery, answer a status line.
//!
//! Binds **127.0.0.1 by default and only that**: no public ingress, so a
//! tunnel (smee/ngrok) is an explicit, user-chosen step. Every delivery must
//! pass `ingest::verify_webhook` before it is stored, and the store's primary
//! key on the delivery id makes a replay a 409 instead of a second job.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, TcpListener, TcpStream};
use std::path::Path;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::{decode_secret, verify_webhook, IngestError};
use crate::adapters::reply::ReplyTarget;
use crate::jobs::{coordinator::{ConnectorJob, Coordinator}, Capability};
use crate::recurring::{record_chat_template, ChatEvent, TemplateIntake, VerifiedChat};

/// Default intake port (chosen to avoid the common 3000/8000 collisions).
pub const DEFAULT_WEBHOOK_PORT: u16 = 7808;
/// Refuse to buffer more than this many header bytes.
const MAX_HEADER_BYTES: u64 = 64 * 1024;
/// Refuse to buffer more than this many body bytes.
const MAX_BODY_BYTES: u64 = 1024 * 1024;
/// A stuck peer must not hold a thread forever.
const IO_TIMEOUT: Duration = Duration::from_secs(5);
const HEADER_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_CONNECTIONS: usize = 4;

pub struct WebhookServer {
    pub port: u16,
    pub handle: JoinHandle<()>,
    pub(crate) coordinator: Arc<Coordinator>,
}

/// Bind the intake socket. Port 0 picks an ephemeral port (tests).
pub fn bind_webhook_listener(bind: &str, port: u16) -> std::io::Result<(TcpListener, u16)> {
    let ip: IpAddr = bind.parse().map_err(|_| invalid_request())?;
    if !ip.is_loopback() {
        return Err(invalid_request());
    }
    let listener = TcpListener::bind((ip, port))?;
    let port = listener.local_addr()?.port();
    Ok((listener, port))
}

/// Serve verified webhooks forever on `listener`, opening its own connection to
/// the database at `db_path` (WAL + busy_timeout make a second connection to
/// the same file safe — the GUI keeps its own).
pub fn spawn_webhook_server(
    db_path: &Path,
    listener: TcpListener,
) -> std::io::Result<WebhookServer> {
    let addr = listener.local_addr()?;
    if !addr.ip().is_loopback() {
        return Err(invalid_request());
    }
    let port = addr.port();
    let db = Arc::new(crate::db::Database::open(db_path).map_err(std::io::Error::other)?);
    let coordinator = Arc::new(Coordinator::new(db).map_err(std::io::Error::other)?);
    let dispatch = Arc::clone(&coordinator);
    let handle = std::thread::spawn(move || {
        std::thread::scope(|scope| {
            for _ in 0..MAX_CONNECTIONS {
                scope.spawn(|| {
                    for stream in listener.incoming() {
                        let Ok(stream) = stream else { break };
                        let _ = handle_connection(&dispatch, stream);
                    }
                });
            }
        });
    });
    Ok(WebhookServer { port, handle, coordinator })
}

struct Request {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

fn handle_connection(coordinator: &Arc<Coordinator>, mut stream: TcpStream) -> std::io::Result<()> {
    stream.set_write_timeout(Some(IO_TIMEOUT))?;
    let response = match read_request(&mut stream) {
        Ok(request) => route(&coordinator.db, &request, Some(coordinator)),
        Err(_) => Response {
            status: 400,
            reason: "Bad Request",
            body: "invalid request".into(),
        },
    };
    respond(stream, response)
}

struct DeadlineReader<'a>(&'a mut TcpStream, Instant);

impl Read for DeadlineReader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let remaining = self
            .1
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
            .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::TimedOut))?;
        self.0.set_read_timeout(Some(remaining))?;
        self.0.read(buf)
    }
}

fn invalid_request() -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::InvalidData,
        "invalid webhook request or bind address",
    )
}

fn read_request(stream: &mut TcpStream) -> std::io::Result<Request> {
    let mut reader = BufReader::new(DeadlineReader(stream, Instant::now() + HEADER_TIMEOUT));
    let mut head = (&mut reader).take(MAX_HEADER_BYTES);
    let mut request_line = String::new();
    head.read_line(&mut request_line)?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next().ok_or_else(invalid_request)?.to_string();
    let path = parts.next().ok_or_else(invalid_request)?.to_string();
    let version = parts.next().ok_or_else(invalid_request)?;
    if !matches!(version, "HTTP/1.0" | "HTTP/1.1") || parts.next().is_some() {
        return Err(invalid_request());
    }

    let mut headers: Vec<(String, String)> = Vec::new();
    let mut content_length: Option<u64> = None;
    let mut expect_continue = false;
    loop {
        let mut line = String::new();
        if head.read_line(&mut line)? == 0 || !line.ends_with("\r\n") {
            return Err(invalid_request());
        }
        if line == "\r\n" {
            break;
        }
        let (k, v) = line.split_once(':').ok_or_else(invalid_request)?;
        if k.is_empty()
            || !k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            || k.eq_ignore_ascii_case("transfer-encoding")
        {
            return Err(invalid_request());
        }
        if k.eq_ignore_ascii_case("content-length") {
            if content_length.is_some() {
                return Err(invalid_request());
            }
            content_length = Some(v.trim().parse::<u64>().map_err(|_| invalid_request())?);
        }
        if k.eq_ignore_ascii_case("expect") {
            if version != "HTTP/1.1" || !v.trim().eq_ignore_ascii_case("100-continue") {
                return Err(invalid_request());
            }
            expect_continue = true;
        }
        headers.push((k.to_string(), v.trim().to_string()));
    }

    // Only a body with a length we can read in full (no chunked encoding here).
    let mut body = Vec::new();
    if method.eq_ignore_ascii_case("POST") {
        let len = content_length.ok_or_else(invalid_request)?;
        if len > MAX_BODY_BYTES {
            return Err(invalid_request());
        }
        if expect_continue && len != 0 {
            reader
                .get_mut()
                .0
                .write_all(b"HTTP/1.1 100 Continue\r\n\r\n")?;
        }
        reader.get_mut().1 = Instant::now() + IO_TIMEOUT;
        body.resize(len as usize, 0);
        reader.read_exact(&mut body)?;
    }

    Ok(Request {
        method,
        path,
        headers,
        body,
    })
}

struct Response {
    status: u16,
    reason: &'static str,
    body: String,
}

/// Slack verifies with its own scheme: `x-slack-signature` is `v0=` + hex
/// HMAC-SHA256 of `v0:{timestamp}:{body}`, ±5 minutes. The `url_verification`
/// challenge is echoed only AFTER the request is authenticated, so an unsigned
/// request cannot activate the endpoint.
fn route_slack(db: &crate::db::Database, req: &Request, slash: bool, coordinator: Option<&Arc<Coordinator>>) -> Response {
    if !req.method.eq_ignore_ascii_case("POST") {
        return Response { status: 405, reason: "Method Not Allowed", body: "POST only".into() };
    }
    let settings = db.get_slack_settings().unwrap_or_default();
    if !settings.enabled || !settings.is_complete() {
        return Response { status: 404, reason: "Not Found", body: "slack is not enabled".into() };
    }
    let now = chrono::Utc::now().timestamp().max(0) as u64;
    let verified = match crate::adapters::slack::verify_delivery(
        settings.signing_secret.as_bytes(),
        &req.headers,
        &req.body,
        now,
    ) {
        Ok(verified) => verified,
        Err(err) => return status_for_slack_error(err),
    };
    if !slash {
        if let Some(challenge) = crate::adapters::slack::challenge_reply(&verified) {
            return Response {
                status: 200,
                reason: "OK",
                body: serde_json::json!({ "challenge": challenge }).to_string(),
            };
        }
    }
    let request = match if slash {
        crate::adapters::slack::parse_slash_command(&verified, &settings.triggers())
    } else {
        crate::adapters::slack::parse_event(&verified, &settings.triggers())
    } {
        // A signed delivery we choose not to act on is a 200: Slack must not
        // retry it, and it is not an error.
        Err(_) => return Response { status: 200, reason: "OK", body: "{\"ok\":true}".into() },
        Ok(request) => request,
    };
    let body_text = String::from_utf8_lossy(&req.body).to_string();
    let digest = request.channel.as_deref().zip(request.message_ts.as_deref()).map(|(channel, ts)| {
        let identity = serde_json::json!([channel, ts]).to_string();
        ring::digest::digest(&ring::digest::SHA256, identity.as_bytes())
    });
    if let Some(result) = request.channel.as_deref().and_then(|destination| {
        record_chat_template(db, VerifiedChat::Slack(&settings), ChatEvent {
            id: &request.event_id,
            destination,
            instruction: &request.instruction,
            digest: digest.as_ref().map(AsRef::as_ref),
        })
    }) {
        return chat_template_response(result, false);
    }
    match db.record_connector_delivery_with_digest(
        &request.event_id,
        "slack",
        now,
        &body_text,
        digest.as_ref().map(AsRef::as_ref),
    ) {
        Ok(true) => accepted(coordinator, ConnectorJob {
            source: "slack",
            delivery_id: &request.event_id,
            actor: request.user.as_deref(),
            may_request_publish: false,
            review_revisions: None,
            instruction: &request.instruction,
            capability: Capability::Worktree,
            target: ReplyTarget::from_slack_request(&request, &verified),
        }),
        Ok(false) => Response {
            status: 200,
            reason: "OK",
            body: "{\"ok\":true,\"duplicate\":true}".into(),
        },
        Err(e) => Response { status: 500, reason: "Internal Server Error", body: e.to_string() },
    }
}

fn status_for_slack_error(err: crate::adapters::slack::SlackError) -> Response {
    use crate::adapters::slack::SlackError;
    let (status, reason) = match err {
        SlackError::SignatureMismatch => (401, "Unauthorized"),
        SlackError::MissingHeader(_)
        | SlackError::BadSignatureFormat
        | SlackError::BadTimestamp
        | SlackError::OutOfWindow { .. } => (400, "Bad Request"),
        _ => (200, "OK"),
    };
    Response { status, reason, body: format!("{{\"ok\":false,\"reason\":\"{err}\"}}") }
}

/// Telegram verifies with a plain secret-token header — no HMAC, so the body is
/// not bound and a captured request would replay. The honest answer is
/// Telegram's update id, strictly increasing per bot: the dedup key.
fn route_telegram(db: &crate::db::Database, req: &Request, coordinator: Option<&Arc<Coordinator>>) -> Response {
    if !req.method.eq_ignore_ascii_case("POST") {
        return Response { status: 405, reason: "Method Not Allowed", body: "POST only".into() };
    }
    let settings = db.get_telegram_settings().unwrap_or_default();
    if !settings.enabled || !settings.is_complete() {
        return Response { status: 404, reason: "Not Found", body: "telegram is not enabled".into() };
    }
    if let Err(err) = crate::adapters::telegram::verify_delivery(&settings.secret_token, &req.headers) {
        let (status, reason) = match err {
            crate::adapters::telegram::TelegramError::SecretMismatch => (401, "Unauthorized"),
            _ => (400, "Bad Request"),
        };
        return Response { status, reason, body: format!("{{\"ok\":false,\"reason\":\"{err}\"}}") };
    }
    let request = match crate::adapters::telegram::parse_update(&req.body, &settings.triggers()) {
        Err(_) => return Response { status: 200, reason: "OK", body: "{\"ok\":true}".into() },
        Ok(request) => request,
    };
    let body_text = String::from_utf8_lossy(&req.body).to_string();
    let now = chrono::Utc::now().timestamp().max(0) as u64;
    let update_id = request.update_id.to_string();
    if let Some(result) = request.chat_id.and_then(|chat| {
        record_chat_template(db, VerifiedChat::Telegram(&settings), ChatEvent {
            id: &update_id,
            destination: &chat.to_string(),
            instruction: &request.instruction,
            digest: None,
        })
    }) {
        return chat_template_response(result, false);
    }
    match db.record_connector_delivery(&update_id, "telegram", now, &body_text) {
        Ok(true) => accepted(coordinator, ConnectorJob {
            source: "telegram",
            delivery_id: &update_id,
            actor: request.user_id.map(|id| id.to_string()).as_deref(),
            may_request_publish: false,
            review_revisions: None,
            instruction: &request.instruction,
            capability: Capability::Worktree,
            target: ReplyTarget::from_telegram_request(&request),
        }),
        Ok(false) => Response {
            status: 200,
            reason: "OK",
            body: "{\"ok\":true,\"duplicate\":true}".into(),
        },
        Err(e) => Response { status: 500, reason: "Internal Server Error", body: e.to_string() },
    }
}

/// GitHub verifies with `X-Hub-Signature-256`: `sha256=` + hex HMAC-SHA256 of
/// the raw body, keyed with the webhook secret. The legacy SHA-1 header is
/// accepted for nothing (GitHub's own docs mark it legacy-only).
fn route_github(db: &crate::db::Database, req: &Request, coordinator: Option<&Arc<Coordinator>>) -> Response {
    use crate::adapters::github::{parse_action, verified_delivery, GitHubError};
    use crate::recurring::record_github_delivery;

    if !req.method.eq_ignore_ascii_case("POST") {
        return Response { status: 405, reason: "Method Not Allowed", body: "POST only".into() };
    }
    let settings = db.get_github_settings().unwrap_or_default();
    if !settings.enabled || !settings.is_complete() {
        return Response { status: 404, reason: "Not Found", body: "github is not enabled".into() };
    }
    let delivery = match verified_delivery(
        settings.webhook_secret.as_bytes(),
        &req.headers,
        &req.body,
    ) {
        Err(err) => {
            let (status, reason) = match err {
                GitHubError::SignatureMismatch => (401, "Unauthorized"),
                GitHubError::MissingHeader(_) | GitHubError::BadSignatureFormat => (400, "Bad Request"),
                _ => (200, "OK"),
            };
            return Response {
                status,
                reason,
                body: format!("{{\"ok\":false,\"reason\":\"{err}\"}}"),
            };
        }
        Ok(delivery) => delivery,
    };
    let request = parse_action(&delivery.body, delivery.event, delivery.id, &settings.triggers()).ok();
    match (record_github_delivery(db, &settings, &delivery, request.is_some()), request) {
        (Ok(TemplateIntake::Stored), Some(request)) => accepted(coordinator, ConnectorJob {
            source: "github",
            delivery_id: &request.delivery_id,
            actor: request.sender.as_deref(),
            may_request_publish: request.event == "issue_comment" && request.action.as_deref() == Some("created"),
            review_revisions: request.review_revisions.as_ref(),
            instruction: &request.instruction,
            capability: if request.capability == "read" { Capability::Read } else { Capability::Worktree },
            target: ReplyTarget::from_github_request(&request),
        }),
        (Ok(TemplateIntake::Stored | TemplateIntake::Ignored), _) => Response {
            status: 200,
            reason: "OK",
            body: "{\"ok\":true}".into(),
        },
        (Ok(TemplateIntake::Duplicate), _) => Response {
            status: 200,
            reason: "OK",
            body: "{\"ok\":true,\"duplicate\":true}".into(),
        },
        (Err(e), _) => Response { status: 500, reason: "Internal Server Error", body: e.to_string() },
    }
}

/// Discord verifies with Ed25519: `X-Signature-Ed25519` is a hex signature over
/// `X-Signature-Timestamp` + the raw body, checked against the app's public key
/// from the Developer Portal. Failure is a 401, as Discord's docs require — and
/// Discord sends invalid signatures on purpose to check that we do.
///
/// The PING handshake is answered only AFTER the signature verified, so an
/// unsigned request cannot activate the Interactions Endpoint URL.
fn route_discord(db: &crate::db::Database, req: &Request) -> Response {
    if !req.method.eq_ignore_ascii_case("POST") {
        return Response { status: 405, reason: "Method Not Allowed", body: "POST only".into() };
    }
    let settings = db.get_discord_settings().unwrap_or_default();
    if !settings.enabled || !settings.is_complete() {
        return Response { status: 404, reason: "Not Found", body: "discord is not enabled".into() };
    }
    let Ok(public_key) = crate::adapters::discord::parse_public_key(&settings.public_key) else {
        return Response {
            status: 400,
            reason: "Bad Request",
            body: "discord's public key is not hex".into(),
        };
    };
    let verified = match crate::adapters::discord::verify_delivery(
        crate::adapters::discord::verify_ed25519,
        &public_key,
        &req.headers,
        &req.body,
    ) {
        Ok(verified) => verified,
        Err(err) => return status_for_discord_error(err),
    };
    if let Some(pong) = crate::adapters::discord::ping_reply(&verified) {
        return Response { status: 200, reason: "OK", body: pong.into() };
    }
    let request = match crate::adapters::discord::parse_interaction(&verified, &settings.triggers()) {
        Err(_) => return Response {
            status: 200,
            reason: "OK",
            body: crate::adapters::discord::reply_body("No delivery recorded."),
        },
        Ok(request) => request,
    };
    if let Some(result) = request.channel.as_deref().and_then(|destination| {
        record_chat_template(db, VerifiedChat::Discord(&settings), ChatEvent {
            id: &request.interaction_id,
            destination,
            instruction: &request.instruction,
            digest: None,
        })
    }) {
        return chat_template_response(result, true);
    }
    let body_text = String::from_utf8_lossy(&req.body).to_string();
    let now = chrono::Utc::now().timestamp().max(0) as u64;
    match db.record_connector_delivery(&request.interaction_id, "discord", now, &body_text) {
        Ok(true) => Response {
            status: 200,
            reason: "OK",
            body: crate::adapters::discord::reply_body("Delivery recorded in Cogmint."),
        },
        Ok(false) => Response {
            status: 200,
            reason: "OK",
            body: crate::adapters::discord::reply_body("Delivery already recorded in Cogmint."),
        },
        Err(e) => Response { status: 500, reason: "Internal Server Error", body: e.to_string() },
    }
}

fn chat_template_response(result: crate::error::AppResult<TemplateIntake>, discord: bool) -> Response {
    let (status, message) = match result {
        Ok(TemplateIntake::Stored) => ("stored", "Read-only template plan saved in Cogmint."),
        Ok(TemplateIntake::Duplicate) => ("duplicate", "Template request already recorded in Cogmint."),
        Ok(TemplateIntake::Ignored) => ("ignored", "No enabled template matches this request."),
        Err(err) => return Response { status: 500, reason: "Internal Server Error", body: err.to_string() },
    };
    let body = if discord {
        crate::adapters::discord::reply_body(message)
    } else {
        serde_json::json!({ "ok": true, "template": status }).to_string()
    };
    Response { status: 200, reason: "OK", body }
}

fn status_for_discord_error(err: crate::adapters::discord::DiscordError) -> Response {
    use crate::adapters::discord::DiscordError;
    let (status, reason) = match err {
        DiscordError::SignatureMismatch
        | DiscordError::MissingHeader(_)
        | DiscordError::BadSignatureFormat => (401, "Unauthorized"),
        DiscordError::BadPublicKey => (400, "Bad Request"),
        _ => (200, "OK"),
    };
    Response { status, reason, body: format!("{{\"ok\":false,\"reason\":\"{err}\"}}") }
}

fn accepted(coordinator: Option<&Arc<Coordinator>>, request: ConnectorJob<'_>) -> Response {
    let body = format!(
        "{{\"ok\":true,\"instruction\":{}}}",
        serde_json::Value::from(request.instruction)
    );
    if let Some(coordinator) = coordinator {
        if let Err(err) = coordinator.dispatch(request) {
            eprintln!("Cogmint could not start a connector job: {err}");
        }
    }
    Response { status: 200, reason: "OK", body }
}

fn route(db: &crate::db::Database, req: &Request, coordinator: Option<&Arc<Coordinator>>) -> Response {
    if req.path == crate::adapters::linear::EVENT_PATH {
        let (status, reason, body) =
            crate::adapters::linear::handle_delivery(db, &req.method, &req.headers, &req.body);
        return Response {
            status,
            reason,
            body: body.into(),
        };
    }
    let path = req.path.split_once('?').map_or(req.path.as_str(), |(path, _)| path);
    match path {
        "/github/events" => return route_github(db, req, coordinator),
        "/discord/interactions" => return route_discord(db, req),
        "/slack/events" => return route_slack(db, req, false, coordinator),
        "/slack/commands" => return route_slack(db, req, true, coordinator),
        "/telegram/updates" => return route_telegram(db, req, coordinator),
        _ => {}
    }
    if req.method.eq_ignore_ascii_case("GET") && req.path == "/healthz" {
        return Response {
            status: 200,
            reason: "OK",
            body: "ok".into(),
        };
    }
    // An unknown route is a 404 whatever the verb; the verb only matters
    // once we know where it was aimed.
    let Some(source) = req.path.strip_prefix("/webhooks/") else {
        return Response {
            status: 404,
            reason: "Not Found",
            body: "unknown route".into(),
        };
    };
    if !req.method.eq_ignore_ascii_case("POST") {
        return Response {
            status: 405,
            reason: "Method Not Allowed",
            body: "POST only".into(),
        };
    }

    let Some(config) = db.find_webhook_source(source).ok().flatten() else {
        return Response {
            status: 404,
            reason: "Not Found",
            body: format!("no source named {source}"),
        };
    };
    if !config.enabled {
        return Response {
            status: 404,
            reason: "Not Found",
            body: format!("source {source} is disabled"),
        };
    }

    let now = chrono::Utc::now().timestamp().max(0) as u64;
    let Some(key) = decode_secret(&config.secret) else {
        return status_for_ingest_error(&IngestError::SignatureMismatch);
    };
    match verify_webhook(&req.headers, &key, &req.body, now, config.tolerance_secs) {
        Ok(verified) => {
            let Ok(body_text) = std::str::from_utf8(&verified.body) else {
                return Response {
                    status: 400,
                    reason: "Bad Request",
                    body: "expected UTF-8 body".into(),
                };
            };
            match db.record_webhook_delivery(&verified.id, source, verified.timestamp, body_text) {
                Ok(true) => Response {
                    status: 202,
                    reason: "Accepted",
                    body: format!(
                        "{{\"ok\":true,\"id\":{}}}",
                        serde_json::Value::from(verified.id)
                    ),
                },
                Ok(false) => Response {
                    status: 409,
                    reason: "Conflict",
                    body: format!(
                        "{{\"ok\":false,\"reason\":\"duplicate delivery\",\"id\":{}}}",
                        serde_json::Value::from(verified.id)
                    ),
                },
                Err(_) => Response {
                    status: 500,
                    reason: "Internal Server Error",
                    body: "could not store delivery".into(),
                },
            }
        }
        Err(err) => status_for_ingest_error(&err),
    }
}

/// Honest status codes: 401 when the signature is wrong, 410 when the
/// timestamp is stale, 409 when the id was already stored.
fn status_for_ingest_error(err: &IngestError) -> Response {
    match err {
        IngestError::SignatureMismatch => Response {
            status: 401,
            reason: "Unauthorized",
            body: "{\"ok\":false,\"reason\":\"signature mismatch\"}".into(),
        },
        IngestError::TooOld { .. } => Response {
            status: 410,
            reason: "Gone",
            body: "{\"ok\":false,\"reason\":\"timestamp outside tolerance\"}".into(),
        },
        other => Response {
            status: 400,
            reason: "Bad Request",
            body: format!(
                "{{\"ok\":false,\"reason\":{}}}",
                serde_json::Value::from(other.to_string())
            ),
        },
    }
}

fn respond(mut stream: TcpStream, res: Response) -> std::io::Result<()> {
    let payload = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        res.status,
        res.reason,
        res.body.len(),
        res.body
    );
    stream.write_all(payload.as_bytes())?;
    stream.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ingest::{delivery_headers, sign_delivery, DEFAULT_TOLERANCE_SECS};

    fn temp_db() -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cogmint.db");
        (dir, path)
    }

    fn seed_source(db_path: &std::path::Path, name: &str, secret: &str) {
        let db = crate::db::Database::open(db_path).unwrap();
        db.create_webhook_source(&crate::ingest::store::WebhookSource {
            name: name.into(),
            secret: secret.into(),
            tolerance_secs: DEFAULT_TOLERANCE_SECS,
            enabled: true,
        })
        .unwrap();
    }

    /// A raw HTTP/1.1 POST from a plain socket: the same bytes Sentry, Vercel
    /// or a CI system would put on the wire.
    fn post(port: u16, path: &str, headers: &[(String, String)], body: &[u8]) -> u16 {
        post_response(port, path, headers, body).0
    }

    fn post_response(port: u16, path: &str, headers: &[(String, String)], body: &[u8]) -> (u16, String) {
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
        stream.write_all(body).unwrap();
        stream.flush().unwrap();

        let mut reader = BufReader::new(stream);
        let mut status_line = String::new();
        reader.read_line(&mut status_line).unwrap();
        // "HTTP/1.1 202 Accepted"
        let status = status_line
            .split_whitespace()
            .nth(1)
            .and_then(|s| s.parse().ok())
            .unwrap_or_else(|| panic!("no status in: {status_line}"));
        let mut response = String::new();
        reader.read_to_string(&mut response).unwrap();
        let (_, body) = response.split_once("\r\n\r\n").unwrap();
        (status, body.into())
    }

    fn get(port: u16, path: &str) -> u16 {
        use std::io::Write;
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        stream
            .write_all(
                format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
                    .as_bytes(),
            )
            .unwrap();
        stream.flush().unwrap();
        let mut reader = BufReader::new(stream);
        let mut status_line = String::new();
        reader.read_line(&mut status_line).unwrap();
        status_line
            .split_whitespace()
            .nth(1)
            .and_then(|s| s.parse().ok())
            .unwrap_or_else(|| panic!("no status in: {status_line}"))
    }

    #[test]
    fn test_healthz_answers_on_the_loopback_port() {
        let (_dir, db_path) = temp_db();
        let (listener, port) = bind_webhook_listener("127.0.0.1", 0).unwrap();
        let server = spawn_webhook_server(&db_path, listener).unwrap();
        assert_eq!(get(port, "/healthz"), 200);
        assert_eq!(get(port, "/nope"), 404);
        drop(server);
    }

    #[test]
    fn test_linear_webhook_routes_only_the_exact_path() {
        let (_dir, db_path) = temp_db();
        let (listener, port) = bind_webhook_listener("127.0.0.1", 0).unwrap();
        let _server = spawn_webhook_server(&db_path, listener).unwrap();
        assert_eq!(get(port, "/linear/events"), 405);
        assert_eq!(get(port, "/linear/events-extra"), 404);
        assert_eq!(get(port, "/linear/events?other=true"), 404);
    }

    #[test]
    fn test_signed_delivery_is_accepted_and_a_replay_is_a_409() {
        let (_dir, db_path) = temp_db();
        seed_source(&db_path, "generic", "top-secret");
        let (listener, port) = bind_webhook_listener("127.0.0.1", 0).unwrap();
        let _server = spawn_webhook_server(&db_path, listener).unwrap();

        let body = br#"{"event":"issue.assigned","id":42}"#;
        let now = chrono::Utc::now().timestamp().max(0) as u64;
        let headers = delivery_headers(b"top-secret", "msg_1", now, body);
        assert_eq!(post(port, "/webhooks/generic", &headers, body), 202);

        // exactly the same delivery again: verified, but the id is a replay
        assert_eq!(post(port, "/webhooks/generic", &headers, body), 409);

        // it landed once
        let db = crate::db::Database::open(&db_path).unwrap();
        let stored = db.list_webhook_deliveries(10).unwrap();
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].id, "msg_1");
        assert!(stored[0].body.contains("issue.assigned"));
    }

    #[test]
    fn refuses_non_loopback_binds_and_incomplete_requests() {
        assert!(bind_webhook_listener("0.0.0.0", 0).is_err());
        assert!(bind_webhook_listener("::", 0).is_err());
        let listener = TcpListener::bind(("0.0.0.0", 0)).unwrap();
        let (_dir, path) = temp_db();
        assert!(spawn_webhook_server(&path, listener).is_err());

        let (listener, port) = bind_webhook_listener("127.0.0.1", 0).unwrap();
        let _server = spawn_webhook_server(&path, listener).unwrap();
        for request in [
            format!(
                "POST /webhooks/demo HTTP/1.1\r\nContent-Length: {}\r\n\r\n",
                MAX_BODY_BYTES + 1
            ),
            "POST /webhooks/demo HTTP/1.1\r\nContent-Length: 4\r\n\r\n{}".into(),
            format!(
                "GET /healthz HTTP/1.1\r\nHost: {}\r\n\r\n",
                "a".repeat(MAX_HEADER_BYTES as usize)
            ),
        ] {
            let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
            stream.set_read_timeout(Some(IO_TIMEOUT)).unwrap();
            let _ = stream.write_all(request.as_bytes());
            let _ = stream.shutdown(std::net::Shutdown::Write);
            let mut line = String::new();
            BufReader::new(stream).read_line(&mut line).unwrap();
            assert!(line.starts_with("HTTP/1.1 400"), "{line:?}");
        }
    }

    #[test]
    fn expect_continue_is_sent_for_valid_lengths_before_reading_the_body() {
        let (_dir, path) = temp_db();
        seed_source(&path, "demo", "test-key");
        let (listener, port) = bind_webhook_listener("127.0.0.1", 0).unwrap();
        let _server = spawn_webhook_server(&path, listener).unwrap();
        let body = b"{}";
        let now = chrono::Utc::now().timestamp() as u64;
        for (len, expected) in [(body.len() as u64, "100"), (MAX_BODY_BYTES + 1, "400")] {
            let mut reader = BufReader::new(TcpStream::connect(("127.0.0.1", port)).unwrap());
            reader.get_ref().set_read_timeout(Some(IO_TIMEOUT)).unwrap();
            let stream = reader.get_mut();
            write!(
                stream,
                "POST /webhooks/demo HTTP/1.1\r\nContent-Length: {len}\r\nExpect: 100-continue\r\n"
            )
            .unwrap();
            for (k, v) in delivery_headers(b"test-key", "continued", now, body) {
                write!(stream, "{k}: {v}\r\n").unwrap();
            }
            write!(stream, "\r\n").unwrap();
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert!(
                line.starts_with(&format!("HTTP/1.1 {expected} ")),
                "{line:?}"
            );
            if expected == "100" {
                line.clear();
                reader.read_line(&mut line).unwrap();
                assert_eq!(line, "\r\n");
                reader.get_mut().write_all(body).unwrap();
                line.clear();
                reader.read_line(&mut line).unwrap();
                assert!(line.starts_with("HTTP/1.1 202 "), "{line:?}");
            }
        }
    }

    #[test]
    fn an_idle_header_gets_a_shorter_deadline_than_the_body() {
        let (_dir, path) = temp_db();
        let (listener, port) = bind_webhook_listener("127.0.0.1", 0).unwrap();
        let _server = spawn_webhook_server(&path, listener).unwrap();
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream
            .set_read_timeout(Some(HEADER_TIMEOUT + Duration::from_secs(2)))
            .unwrap();
        stream.write_all(b"GET /healthz HTTP/1.1\r\n").unwrap();
        let mut line = String::new();
        BufReader::new(stream).read_line(&mut line).unwrap();
        assert!(line.starts_with("HTTP/1.1 400 "), "{line:?}");
    }

    #[test]
    fn test_bad_signature_is_401_not_a_silent_accept() {
        let (_dir, db_path) = temp_db();
        seed_source(&db_path, "generic", "right-secret");
        let (listener, port) = bind_webhook_listener("127.0.0.1", 0).unwrap();
        let _server = spawn_webhook_server(&db_path, listener).unwrap();

        let body = b"{}";
        let now = chrono::Utc::now().timestamp().max(0) as u64;
        // signed with the wrong secret, delivered to the real source
        let headers = delivery_headers(b"attacker-secret", "msg_9", now, body);
        assert_eq!(post(port, "/webhooks/generic", &headers, body), 401);

        // an unsigned delivery is a 400, never accepted
        let unsigned = vec![("webhook-id".to_string(), "msg_10".to_string())];
        assert_eq!(post(port, "/webhooks/generic", &unsigned, body), 400);

        // nothing was stored
        let db = crate::db::Database::open(&db_path).unwrap();
        assert!(db.list_webhook_deliveries(10).unwrap().is_empty());
    }

    #[test]
    fn test_unknown_source_is_404_and_stale_is_410() {
        let (_dir, db_path) = temp_db();
        seed_source(&db_path, "generic", "s");
        let (listener, port) = bind_webhook_listener("127.0.0.1", 0).unwrap();
        let _server = spawn_webhook_server(&db_path, listener).unwrap();

        let body = b"{}";
        let now = chrono::Utc::now().timestamp().max(0) as u64;
        let headers = delivery_headers(b"s", "msg_1", now, body);
        assert_eq!(post(port, "/webhooks/does-not-exist", &headers, body), 404);

        let stale = delivery_headers(b"s", "msg_2", now - 4000, body);
        assert_eq!(post(port, "/webhooks/generic", &stale, body), 410);
    }

    fn slack_test_db() -> crate::db::Database {
        let db = crate::db::Database::open_in_memory().unwrap();
        db.save_slack_settings(&crate::adapters::slack_store::SlackSettings {
            enabled: true,
            signing_secret: "fixture-secret".into(),
            bot_user_id: "U_BOT".into(),
            allowed_channels: vec!["C123".into()],
            channel_messages: true,
            ..Default::default()
        })
        .unwrap();
        db
    }

    fn slack_event_request(body: &[u8]) -> Request {
        let timestamp = chrono::Utc::now().timestamp();
        let signature = hex::encode(crate::ingest::hmac_sha256(
            b"fixture-secret",
            format!("v0:{timestamp}:{}", std::str::from_utf8(body).unwrap()).as_bytes(),
        ));
        Request {
            method: "POST".into(),
            path: "/slack/events".into(),
            headers: vec![
                ("x-slack-signature".into(), format!("v0={signature}")),
                ("x-slack-request-timestamp".into(), timestamp.to_string()),
            ],
            body: body.to_vec(),
        }
    }

    #[test]
    fn test_slack_url_verification_returns_a_signed_json_challenge() {
        let db = slack_test_db();
        let body = br#"{"type":"url_verification","challenge":"escaped \"value\""}"#;
        let response = route(&db, &slack_event_request(body), None);
        assert_eq!(response.status, 200);
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&response.body).unwrap(),
            serde_json::json!({ "challenge": "escaped \"value\"" })
        );
        assert!(db.list_webhook_deliveries(10).unwrap().is_empty());
    }

    const SLACK_MESSAGE_WITH_MENTION: &[u8] = br#"{"event_id":"message-1","event":{"type":"message","channel":"C123","text":"<@U_BOT> review this","ts":"1700000000.000002","thread_ts":"1700000000.000001"}}"#;
    const SLACK_APP_MENTION: &[u8] = br#"{"event_id":"mention-1","event":{"type":"app_mention","channel":"C123","text":"<@U_BOT> review this","ts":"1700000000.000002","thread_ts":"1700000000.000001"}}"#;

    #[test]
    fn test_slack_accepts_mentions_delivered_as_channel_messages_only() {
        let db = slack_test_db();
        let response = route(&db, &slack_event_request(SLACK_MESSAGE_WITH_MENTION), None);
        assert_eq!(response.status, 200);
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&response.body).unwrap()["instruction"],
            "review this"
        );
        let stored = db.list_webhook_deliveries(10).unwrap();
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].id, "message-1");
    }

    #[test]
    fn test_slack_records_the_first_event_per_message_regardless_of_event_type() {
        for (first, second, first_id) in [
            (SLACK_MESSAGE_WITH_MENTION, SLACK_APP_MENTION, "message-1"),
            (SLACK_APP_MENTION, SLACK_MESSAGE_WITH_MENTION, "mention-1"),
        ] {
            let db = slack_test_db();
            assert_eq!(route(&db, &slack_event_request(first), None).status, 200);
            let duplicate = route(&db, &slack_event_request(second), None);
            assert_eq!(duplicate.status, 200);
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(&duplicate.body).unwrap()["duplicate"],
                true
            );
            let stored = db.list_webhook_deliveries(10).unwrap();
            assert_eq!(stored.len(), 1);
            assert_eq!(stored[0].id, first_id);

            let another_reply = br#"{"event_id":"message-2","event":{"type":"message","channel":"C123","text":"also check CI","ts":"1700000000.000003","thread_ts":"1700000000.000001"}}"#;
            assert_eq!(route(&db, &slack_event_request(another_reply), None).status, 200);
            assert_eq!(db.list_webhook_deliveries(10).unwrap().len(), 2);
        }
    }

    #[test]
    fn test_enabled_but_incomplete_connectors_stay_off() {
        let db = crate::db::Database::open_in_memory().unwrap();
        db.save_telegram_settings(&crate::adapters::telegram_store::TelegramSettings {
            enabled: true,
            allowed_chats: vec![123],
            ..Default::default()
        })
        .unwrap();
        let request = Request {
            method: "POST".into(),
            path: "/telegram/updates".into(),
            headers: vec![(crate::adapters::telegram::SECRET_HEADER.into(), String::new())],
            body: br#"{"update_id":1,"message":{"chat":{"id":123},"text":"/start go"}}"#.to_vec(),
        };
        assert_eq!(route(&db, &request, None).status, 404);
        assert!(db.list_webhook_deliveries(10).unwrap().is_empty());
    }

    #[test]
    fn test_a_signed_github_assignment_becomes_a_job_and_a_replay_is_dropped() {
        let (dir, db_path) = temp_db();
        {
            let db = crate::db::Database::open(&db_path).unwrap();
            db.save_github_settings(&crate::adapters::github_store::GitHubSettings {
                webhook_secret: "top-secret".into(),
                token: String::new(),
                bot_login: "cogmint[bot]".into(),
                allowed_repos: vec!["octocat/hello-world".into()],
                command: "/cogmint".into(),
                issue_assigned: true,
                issue_command: true,
                pull_request_review: true,
                enabled: true,
                ..Default::default()
            })
            .unwrap();
        }
        let (listener, port) = bind_webhook_listener("127.0.0.1", 0).unwrap();
        let _server = spawn_webhook_server(&db_path, listener).unwrap();

        let body = br#"{"action":"assigned","issue":{"number":42,"title":"Flaky test","body":"!push CI flakes nightly.","user":{"login":"octocat"}},"repository":{"full_name":"octocat/hello-world"},"assignee":{"login":"cogmint[bot]"},"sender":{"login":"octocat"}}"#;
        let signature = format!(
            "sha256={}",
            hex::encode(crate::ingest::hmac_sha256(b"top-secret", body))
        );
        let headers = vec![
            ("x-github-event".to_string(), "issues".to_string()),
            ("x-github-delivery".to_string(), "abc-123".to_string()),
            ("x-hub-signature-256".to_string(), signature),
        ];
        assert_eq!(post(port, "/github/events-extra", &headers, body), 404);
        let (status, response) = post_response(port, "/github/events", &headers, body);
        assert_eq!(status, 200);
        let response: serde_json::Value = serde_json::from_str(&response).unwrap();
        assert_eq!(response["instruction"], "# Flaky test\n\n!push CI flakes nightly.");
        assert!(!crate::jobs::grants_push(response["instruction"].as_str().unwrap()));
        // the redelivery lands as a no-op, still a 200
        assert_eq!(post(port, "/github/events", &headers, body), 200);
        let mut redelivery = headers.clone();
        redelivery[1].1 = "abc-124".into();
        let (status, response) = post_response(port, "/github/events", &redelivery, body);
        assert_eq!(status, 200);
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&response).unwrap()["duplicate"],
            true
        );
        let db = crate::db::Database::open(&db_path).unwrap();
        let stored = db.list_webhook_deliveries(10).unwrap();
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].source, "github");
        assert_eq!(
            db.verified_github_body(&stored[0].id).unwrap().as_deref(),
            Some(std::str::from_utf8(body).unwrap())
        );
        assert_eq!(stored[0].id, "abc-123");
        assert!(stored[0].body.contains("Flaky test"));
        assert_eq!(db.latest_connector_delivery("github").unwrap().unwrap().id, "abc-123");

        // a wrong signature is a 401, and a repo nobody allowlisted is a signed no-op
        let bad = vec![
            ("x-github-event".to_string(), "issues".to_string()),
            ("x-github-delivery".to_string(), "zzz".to_string()),
            ("x-hub-signature-256".to_string(), "sha256=00".to_string()),
        ];
        assert_eq!(post(port, "/github/events", &bad, body), 401);
        let other = br#"{"action":"assigned","issue":{"number":1,"title":"t"},"repository":{"full_name":"evil/repo"},"assignee":{"login":"cogmint[bot]"}}"#;
        let other_sig = format!(
            "sha256={}",
            hex::encode(crate::ingest::hmac_sha256(b"top-secret", other))
        );
        let other_headers = vec![
            ("x-github-event".to_string(), "issues".to_string()),
            ("x-github-delivery".to_string(), "ddd".to_string()),
            ("x-hub-signature-256".to_string(), other_sig),
        ];
        assert_eq!(post(port, "/github/events", &other_headers, other), 200);
        assert_eq!(db.list_webhook_deliveries(10).unwrap().len(), 1);
        drop(dir);
    }

    #[test]
    fn signed_github_failures_plan_once_for_the_enabled_template_and_selected_repo() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("webhooks.db");
        let workspace = dir.path().join("repo");
        std::fs::create_dir(&workspace).unwrap();
        let db = crate::db::Database::open(&path).unwrap();
        crate::recurring::tests::configure(&db, &workspace, "ci-failures", 1_800_000_000_000);
        let make_request = |repo: &str, id: &str, secret: &[u8]| {
            let body = serde_json::json!({
                "action": "completed",
                "workflow_run": { "id": 42, "conclusion": "failure" },
                "repository": { "full_name": repo },
            }).to_string().into_bytes();
            let signature = hex::encode(crate::ingest::hmac_sha256(secret, &body));
            Request {
                method: "POST".into(),
                path: "/github/events".into(),
                headers: vec![
                    ("x-github-event".into(), "workflow_run".into()),
                    ("x-github-delivery".into(), id.into()),
                    ("x-hub-signature-256".into(), format!("sha256={signature}")),
                ],
                body,
            }
        };
        let signed = |repo, id| make_request(repo, id, b"test-signing-key");
        assert_eq!(route(&db, &make_request("octocat/hello-world", "bad", b"wrong"), None).status, 401);
        assert_eq!(route(&db, &signed("octocat/other", "other"), None).status, 200);
        assert_eq!(route(&db, &signed("not/allowed", "outside"), None).status, 200);
        assert!(db.list_jobs().unwrap().is_empty());
        assert!(db.list_webhook_deliveries(10).unwrap().is_empty());

        let request = signed("OCTOCAT/hello-world", "trigger");
        std::fs::remove_dir(&workspace).unwrap();
        let response = route(&db, &request, None);
        assert_eq!(response.status, 500);
        assert!(response.body.contains("source workspace is unavailable"));
        assert!(db.list_jobs().unwrap().is_empty());
        assert!(db.list_webhook_deliveries(10).unwrap().is_empty());

        std::fs::create_dir(&workspace).unwrap();
        let response = route(&db, &request, None);
        assert_eq!(response.status, 200);
        assert_eq!(response.body, "{\"ok\":true}");
        assert!(route(&db, &request, None).body.contains("\"duplicate\":true"));
        let jobs = db.list_jobs().unwrap();
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].intent.source, "recurring:ci-failures");
        assert_eq!(jobs[0].intent.capability, crate::jobs::Capability::Read);
        assert!(jobs[0].plan.tasks[0].prompt.contains("\"workflow_run_id\":42"));
        assert_eq!(db.list_webhook_deliveries(10).unwrap().len(), 1);
        assert!(db.latest_connector_delivery("github").unwrap().is_none());
        db.delete_job(&jobs[0].id).unwrap();
        std::fs::remove_dir(&workspace).unwrap();
        assert!(route(&db, &request, None).body.contains("\"duplicate\":true"));
        let changed_id = signed("OCTOCAT/hello-world", "changed-id");
        assert!(route(&db, &changed_id, None).body.contains("\"duplicate\":true"));
        assert!(db.list_jobs().unwrap().is_empty());
        drop(db);

        let db = crate::db::Database::open(&path).unwrap();
        assert!(db.latest_connector_delivery("github").unwrap().is_none());
    }

    #[test]
    fn verified_chat_template_requests_plan_once_for_the_selected_destination() {
        use ring::signature::{Ed25519KeyPair, KeyPair};
        let dir = tempfile::tempdir().unwrap();
        let db = slack_test_db();
        let now = 1_800_000_000_000;
        crate::recurring::tests::configure(&db, dir.path(), "ci-failures", now);
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new()).unwrap();
        let key = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
        db.save_discord_settings(&crate::adapters::discord_store::DiscordSettings {
            enabled: true,
            public_key: hex::encode(key.public_key().as_ref()),
            allowed_channels: vec!["123".into(), "456".into()],
            ..Default::default()
        }).unwrap();
        db.save_telegram_settings(&crate::adapters::telegram_store::TelegramSettings {
            enabled: true,
            bot_token: "fixture".into(),
            secret_token: "a".repeat(32),
            allowed_chats: vec![-123, -456],
        }).unwrap();
        let mut slack = db.get_slack_settings().unwrap();
        slack.allowed_channels.push("C456".into());
        db.save_slack_settings(&slack).unwrap();

        let instruction = "template ci-failures Fixture report";
        let make_slack = |channel: &str, kind: &str, id: &str| {
            slack_event_request(serde_json::json!({
                "event_id": id,
                "event": {
                    "type": kind, "channel": channel, "text": format!("<@U_BOT> {instruction}"),
                    "ts": "1700000000.000002", "user": "U1"
                }
            }).to_string().as_bytes())
        };
        let make_telegram = |chat: i64| Request {
            method: "POST".into(), path: "/telegram/updates".into(),
            headers: vec![("x-telegram-bot-api-secret-token".into(), "a".repeat(32))],
            body: serde_json::json!({
                "update_id": 7, "message": {"chat": {"id": chat}, "text": instruction}
            }).to_string().into_bytes(),
        };
        let make_discord = |channel: &str| {
            let body = serde_json::json!({
                "id": "7", "type": 2, "channel_id": channel, "token": "fixture-token",
                "member": {"user": {"id": "U1"}},
                "data": {"name": "cogmint", "options": [{"name": "instruction", "type": 3, "value": instruction}]}
            }).to_string().into_bytes();
            let timestamp = chrono::Utc::now().timestamp().to_string();
            let signature = key.sign(&crate::adapters::discord::signed_message(&timestamp, &body));
            Request {
                method: "POST".into(), path: "/discord/interactions".into(),
                headers: vec![
                    ("x-signature-ed25519".into(), hex::encode(signature.as_ref())),
                    ("x-signature-timestamp".into(), timestamp),
                ],
                body,
            }
        };
        for (connector, destination, request, other, replay) in [
            ("slack", "C123", make_slack("C123", "app_mention", "7"), make_slack("C456", "app_mention", "8"), make_slack("C123", "message", "9")),
            ("telegram", "-123", make_telegram(-123), make_telegram(-456), make_telegram(-123)),
            ("discord", "123", make_discord("123"), make_discord("456"), make_discord("123")),
        ] {
            crate::recurring::tests::configure_chat_template(&db, connector, destination, now);
            let count = db.list_jobs().unwrap().len();
            let unauthorized = Request {
                method: request.method.clone(), path: request.path.clone(),
                headers: request.headers.iter().map(|(name, value)| (
                    name.clone(),
                    match name.as_str() {
                        "x-slack-signature" => format!("v0={}", "00".repeat(32)),
                        "x-signature-ed25519" => "00".repeat(64),
                        "x-telegram-bot-api-secret-token" => "b".repeat(32),
                        _ => value.clone(),
                    },
                )).collect(),
                body: request.body.clone(),
            };
            assert_eq!(route(&db, &unauthorized, None).status, 401);
            assert_eq!(route(&db, &other, None).status, 200);
            assert_eq!(db.list_jobs().unwrap().len(), count);

            assert_eq!(route(&db, &request, None).status, 200);
            assert_eq!(route(&db, &replay, None).status, 200);
            let jobs = db.list_jobs().unwrap();
            assert_eq!(jobs.len(), count + 1);
            let job = jobs.iter().find(|job| job.intent.source == format!("recurring:{connector}:ci-failures")).unwrap();
            assert_eq!(job.intent.capability, Capability::Read);
            assert_eq!(job.status, crate::jobs::JobStatus::Planned);
            assert!(job.intent.reply_to.is_none());
            assert!(job.intent.text.contains("Fixture report"));
            assert!(!job.intent.text.contains("fixture-token"));
            assert!(db.latest_connector_delivery(connector).unwrap().is_none());
        }
        assert_eq!(db.list_webhook_deliveries(10).unwrap().len(), 3);
    }

    #[test]
    fn a_template_only_issue_delivery_remains_non_replyable_after_reopen() {
        let (dir, path) = temp_db();
        let db = crate::db::Database::open(&path).unwrap();
        crate::recurring::tests::configure(&db, dir.path(), "bug-investigation", 1_800_000_000_000);
        let body = br#"{"action":"labeled","issue":{"number":42},"label":{"name":"bug"},"repository":{"full_name":"octocat/hello-world"}}"#;
        let signature = hex::encode(crate::ingest::hmac_sha256(b"test-signing-key", body));
        let request = Request {
            method: "POST".into(),
            path: "/github/events".into(),
            headers: vec![
                ("x-github-event".into(), "issues".into()),
                ("x-github-delivery".into(), "template-issue".into()),
                ("x-hub-signature-256".into(), format!("sha256={signature}")),
            ],
            body: body.to_vec(),
        };
        assert_eq!(route(&db, &request, None).status, 200);
        assert_eq!(db.list_jobs().unwrap().len(), 1);
        drop(db);

        let db = crate::db::Database::open(&path).unwrap();
        let delivery = db.find_webhook_delivery("github", "template-issue").unwrap().unwrap();
        assert!(!delivery.connector);
        assert!(db.latest_connector_delivery("github").unwrap().is_none());
        assert!(db.verified_github_body("template-issue").unwrap().is_none());
        assert!(route(&db, &request, None).body.contains("\"duplicate\":true"));
    }

    #[test]
    fn test_a_signed_discord_interaction_is_answered_and_an_unsigned_ping_is_a_401() {
        let (dir, db_path) = temp_db();

        // One real Ed25519 key pair stands in for the app's: the public key is
        // what the Developer Portal shows, hex-encoded, and the private half
        // signs the way Discord does — `timestamp + body`.
        use ring::signature::{self, KeyPair};
        let rng = ring::rand::SystemRandom::new();
        let pkcs8 = signature::Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
        let key_pair = signature::Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
        let public_key = hex::encode(key_pair.public_key().as_ref());
        {
            let db = crate::db::Database::open(&db_path).unwrap();
            db.save_discord_settings(&crate::adapters::discord_store::DiscordSettings {
                public_key,
                allowed_channels: vec!["C123".into()],
                command: "cogmint".into(),
                slash_commands: true,
                message_components: true,
                enabled: true,
            })
            .unwrap();
        }

        let (listener, port) = bind_webhook_listener("127.0.0.1", 0).unwrap();
        let _server = spawn_webhook_server(&db_path, listener).unwrap();

        let sign = |body: &[u8]| -> (String, String) {
            let ts = chrono::Utc::now().timestamp().max(0).to_string();
            let sig = key_pair.sign(&crate::adapters::discord::signed_message(&ts, body));
            (ts, hex::encode(sig.as_ref()))
        };
        let headers = |body: &[u8]| -> Vec<(String, String)> {
            let (ts, signature) = sign(body);
            vec![
                ("x-signature-ed25519".to_string(), signature),
                ("x-signature-timestamp".to_string(), ts),
            ]
        };

        // the PING handshake, signed: Discord's endpoint validation
        let ping = br#"{"type":1,"application_id":"123"}"#;
        assert_eq!(post(port, "/discord/interactions", &headers(ping), ping), 200);

        // an unsigned PING never activates the endpoint
        let unsigned = vec![("x-signature-timestamp".to_string(), "1".to_string())];
        assert_eq!(post(port, "/discord/interactions", &unsigned, ping), 401);
        let wrong = vec![
            ("x-signature-ed25519".to_string(), hex::encode([0u8; 64])),
            ("x-signature-timestamp".to_string(), "1".to_string()),
        ];
        assert_eq!(post(port, "/discord/interactions", &wrong, ping), 401);

        // a signed slash command becomes a job
        let body = br#"{"id":"111","type":2,"channel_id":"C123","token":"tok","member":{"user":{"id":"U9"}},"data":{"name":"cogmint","options":[{"name":"instruction","type":3,"value":"review PR 123"}]}}"#;
        assert_eq!(post(port, "/discord/interactions", &headers(body), body), 200);
        let (_, callback) = post_response(port, "/discord/interactions", &headers(body), body);
        let callback: serde_json::Value = serde_json::from_str(&callback).unwrap();
        assert_eq!(callback["type"], 4);
        assert_eq!(callback["data"]["flags"], 64);
        // the same interaction id again is a replay: verified, but dropped
        assert_eq!(post(port, "/discord/interactions", &headers(body), body), 200);

        let db = crate::db::Database::open(&db_path).unwrap();
        let stored = db.list_webhook_deliveries(10).unwrap();
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].source, "discord");
        assert_eq!(stored[0].id, "111");

        // a signature over one body delivered with another is refused
        assert_eq!(post(port, "/discord/interactions", &headers(ping), body), 401);

        // with the source off, the route does not exist
        db.save_discord_settings(&crate::adapters::discord_store::DiscordSettings {
            enabled: false,
            ..crate::adapters::discord_store::DiscordSettings::default()
        })
        .unwrap();
        assert_eq!(post(port, "/discord/interactions", &headers(ping), ping), 404);
        drop(dir);
    }

    #[test]
    fn test_a_valid_signature_for_a_different_source_is_refused() {
        let (_dir, db_path) = temp_db();
        seed_source(&db_path, "generic", "secret-a");
        seed_source(&db_path, "linear", "secret-b");
        let (listener, port) = bind_webhook_listener("127.0.0.1", 0).unwrap();
        let _server = spawn_webhook_server(&db_path, listener).unwrap();

        let body = b"{}";
        let now = chrono::Utc::now().timestamp().max(0) as u64;
        // signed for linear, posted to generic: the per-source secret is the
        // boundary, not the URL
        let headers = delivery_headers(b"secret-b", "msg_1", now, body);
        assert_eq!(post(port, "/webhooks/generic", &headers, body), 401);
        assert_eq!(post(port, "/webhooks/linear", &headers, body), 202);
    }

    #[test]
    fn test_signer_round_trip_matches_the_verifier() {
        // The sender helper and the verifier agree byte for byte.
        let secret = b"round-trip";
        let body = b"{\"hello\":\"world\"}";
        let ts = chrono::Utc::now().timestamp().max(0) as u64;
        let sig = sign_delivery(secret, "msg_rt", ts, body);
        let headers = vec![
            ("webhook-id".into(), "msg_rt".into()),
            ("webhook-timestamp".into(), ts.to_string()),
            ("webhook-signature".into(), sig),
        ];
        assert!(verify_webhook(&headers, secret, body, ts, 60).is_ok());
    }
}
