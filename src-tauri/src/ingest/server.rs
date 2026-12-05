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
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::thread::JoinHandle;
use std::time::Duration;

use super::{verify_webhook, IngestError};

/// Default intake port (chosen to avoid the common 3000/8000 collisions).
pub const DEFAULT_WEBHOOK_PORT: u16 = 7808;
/// Refuse to buffer more than this many header bytes.
const MAX_HEADER_BYTES: u64 = 64 * 1024;
/// Refuse to buffer more than this many body bytes.
const MAX_BODY_BYTES: u64 = 1024 * 1024;
/// A stuck peer must not hold a thread forever.
const IO_TIMEOUT: Duration = Duration::from_secs(15);

pub struct WebhookServer {
    pub port: u16,
    pub handle: JoinHandle<()>,
}

/// Bind the intake socket. Port 0 picks an ephemeral port (tests).
pub fn bind_webhook_listener(bind: &str, port: u16) -> std::io::Result<(TcpListener, u16)> {
    let listener = TcpListener::bind((bind, port))?;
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
    let db_path = db_path.to_path_buf();
    let port = listener.local_addr()?.port();
    let handle = std::thread::spawn(move || {
        for stream in listener.incoming() {
            match stream {
                Ok(stream) => {
                    let db_path = db_path.clone();
                    std::thread::spawn(move || {
                        if let Ok(db) = crate::db::Database::open(&db_path) {
                            let _ = handle_connection(&db, stream);
                        }
                    });
                }
                Err(_) => continue,
            }
        }
    });
    Ok(WebhookServer { port, handle })
}

struct Request {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

fn handle_connection(db: &crate::db::Database, mut stream: TcpStream) -> std::io::Result<()> {
    stream.set_read_timeout(Some(IO_TIMEOUT))?;
    let request = read_request(&mut stream)?;
    let response = route(db, &request);
    respond(stream, response)
}

fn read_request(stream: &mut TcpStream) -> std::io::Result<Request> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request_line = String::new();
    reader.read_line(&mut request_line)?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let path = parts.next().unwrap_or("").to_string();

    let mut headers: Vec<(String, String)> = Vec::new();
    let mut content_length: Option<u64> = None;
    let mut used = request_line.len() as u64;
    loop {
        let mut line = String::new();
        let n = reader.read_line(&mut line)? as u64;
        used += n;
        if used > MAX_HEADER_BYTES {
            return Err(std::io::Error::new(std::io::ErrorKind::Other, "headers too large"));
        }
        if line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                content_length = v.trim().parse::<u64>().ok();
            }
            headers.push((k.trim().to_string(), v.trim().to_string()));
        }
    }

    // Only a body with a length we can read in full (no chunked encoding here).
    let mut body = Vec::new();
    if method.eq_ignore_ascii_case("POST") {
        let len = content_length.ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::Other, "length required")
        })?;
        if len > MAX_BODY_BYTES {
            return Err(std::io::Error::new(std::io::ErrorKind::Other, "body too large"));
        }
        reader.take(len).read_to_end(&mut body)?;
    }

    Ok(Request { method, path, headers, body })
}

struct Response {
    status: u16,
    reason: &'static str,
    body: String,
}

fn route(db: &crate::db::Database, req: &Request) -> Response {
    if req.method.eq_ignore_ascii_case("GET") && req.path.starts_with("/healthz") {
        return Response { status: 200, reason: "OK", body: "ok".into() };
    }
    // An unknown route is a 404 whatever the verb; the verb only matters
    // once we know where it was aimed.
    let Some(source) = req.path.strip_prefix("/webhooks/") else {
        return Response { status: 404, reason: "Not Found", body: "unknown route".into() };
    };
    if !req.method.eq_ignore_ascii_case("POST") {
        return Response { status: 405, reason: "Method Not Allowed", body: "POST only".into() };
    }
    let source = source.split(['/', '?']).next().unwrap_or("");

    let Some(config) = db.find_webhook_source(source).ok().flatten() else {
        return Response { status: 404, reason: "Not Found", body: format!("no source named {source}") };
    };
    if !config.enabled {
        return Response { status: 404, reason: "Not Found", body: format!("source {source} is disabled") };
    }

    let now = chrono::Utc::now().timestamp().max(0) as u64;
    match verify_webhook(&req.headers, config.secret.as_bytes(), &req.body, now, config.tolerance_secs) {
        Ok(verified) => {
            let body_text = String::from_utf8_lossy(&verified.body).to_string();
            match db.record_webhook_delivery(&verified.id, source, verified.timestamp, &body_text) {
                Ok(true) => Response {
                    status: 202,
                    reason: "Accepted",
                    body: format!("{{\"ok\":true,\"id\":{}}}", serde_json::Value::from(verified.id)),
                },
                Ok(false) => Response {
                    status: 409,
                    reason: "Conflict",
                    body: format!("{{\"ok\":false,\"reason\":\"duplicate delivery\",\"id\":{}}}", serde_json::Value::from(verified.id)),
                },
                Err(e) => Response { status: 500, reason: "Internal Server Error", body: e.to_string() },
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
        IngestError::DuplicateDelivery(id) => Response {
            status: 409,
            reason: "Conflict",
            body: format!("{{\"ok\":false,\"reason\":\"duplicate delivery\",\"id\":{}}}", serde_json::Value::from(id.clone())),
        },
        other => Response {
            status: 400,
            reason: "Bad Request",
            body: format!("{{\"ok\":false,\"reason\":{}}}", serde_json::Value::from(other.to_string())),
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
        db.upsert_webhook_source(&crate::ingest::store::WebhookSource {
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
        use std::io::Write;
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let mut req = format!("POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: {}\r\n", body.len());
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
        status_line
            .split_whitespace()
            .nth(1)
            .and_then(|s| s.parse().ok())
            .unwrap_or_else(|| panic!("no status in: {status_line}"))
    }

    fn get(port: u16, path: &str) -> u16 {
        use std::io::Write;
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        stream
            .write_all(format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n").as_bytes())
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