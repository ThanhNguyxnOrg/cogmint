use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use ring::signature::{Ed25519KeyPair, KeyPair, UnparsedPublicKey, ED25519};
use serde::{de::DeserializeOwned, Deserialize, Serialize};

use super::{now_ms, pairing_key, random_bytes, DeviceScope, ReplyKey};
use crate::db::Database;

const DEFAULT_PORT: u16 = 7809;
const MAX_PACKET: u64 = 128 * 1024;
const MAX_DRAFT_BYTES: usize = 16 * 1024;
const MAX_DRAFTS: usize = 32;
const MAX_CONNECTIONS: usize = 8;
const IO_TIMEOUT: Duration = Duration::from_secs(2);

fn address(port: u16) -> SocketAddr {
    SocketAddr::from((Ipv4Addr::LOCALHOST, port))
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct DraftRequest {
    public_key: String,
    signature: String,
    action: DraftAction,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum DraftAction {
    SendPrompt { pane_id: String, text: String },
    ReplyKey { pane_id: String, key: ReplyKey },
}

impl DraftAction {
    fn validate(&self) -> Result<(), String> {
        let (pane_id, valid_input) = match self {
            Self::SendPrompt { pane_id, text } => (
                pane_id,
                !text.trim().is_empty() && text.len() <= MAX_DRAFT_BYTES,
            ),
            Self::ReplyKey { pane_id, .. } => (pane_id, true),
        };
        if pane_id.trim().is_empty() || pane_id.len() > 256 || !valid_input {
            return Err("invalid_draft".into());
        }
        Ok(())
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Draft {
    id: String,
    pane_id: String,
    device_label: String,
    text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    reply_key: Option<ReplyKey>,
}

type Queue = Arc<Mutex<Vec<Draft>>>;
type Reply = Result<String, String>;

#[derive(Clone, Default)]
pub struct DraftQueue(Queue);

impl DraftQueue {
    pub(crate) fn enqueue_phone(&self, db: &Database, token: &str, action: DraftAction) -> Reply {
        let key = pairing_key(token).ok_or_else(|| "not_paired".to_owned())?;
        let challenge = random_bytes::<32>().map_err(|_| "unavailable".to_owned())?;
        let signed =
            signed_request(&key, &challenge, action).map_err(|_| "invalid_request".to_owned())?;
        enqueue(db, &self.0, &challenge, signed)
    }
}

pub struct DraftBridge {
    db_path: PathBuf,
    queue: DraftQueue,
    server: Mutex<Option<Server>>,
}

impl DraftBridge {
    pub fn new(db_path: PathBuf) -> Self {
        Self {
            db_path,
            queue: DraftQueue::default(),
            server: Mutex::new(None),
        }
    }

    pub fn set_enabled(&self, enabled: bool) -> io::Result<()> {
        let mut server = self
            .server
            .lock()
            .map_err(|_| io::Error::other("bridge state unavailable"))?;
        match (enabled, server.is_some()) {
            (true, false) => {
                let db = Database::open(&self.db_path).map_err(io::Error::other)?;
                *server = Some(Server::start(db, Arc::clone(&self.queue.0), DEFAULT_PORT)?);
            }
            (false, true) => drop(server.take()),
            _ => {}
        }
        Ok(())
    }

    pub fn is_enabled(&self) -> bool {
        self.server.lock().is_ok_and(|server| server.is_some())
    }

    pub fn list(&self) -> Vec<Draft> {
        self.queue
            .0
            .lock()
            .map(|queue| queue.clone())
            .unwrap_or_default()
    }

    pub fn dismiss(&self, id: &str) {
        if let Ok(mut queue) = self.queue.0.lock() {
            queue.retain(|draft| draft.id != id);
        }
    }

    pub fn queue(&self) -> DraftQueue {
        self.queue.clone()
    }

    pub(crate) fn reply(&self, id: &str) -> Option<(String, ReplyKey)> {
        let queue = self.queue.0.lock().ok()?;
        let draft = queue.iter().find(|draft| draft.id == id)?;
        Some((draft.pane_id.clone(), draft.reply_key?))
    }
}

struct Server {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    #[cfg(test)]
    address: SocketAddr,
}

impl Server {
    fn start(db: Database, queue: Queue, port: u16) -> io::Result<Self> {
        let listener = TcpListener::bind(address(port))?;
        listener.set_nonblocking(true)?;
        #[cfg(test)]
        let address = listener.local_addr()?;
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = Arc::clone(&stop);
        let thread = thread::Builder::new()
            .name("mcp-draft-bridge".into())
            .spawn(move || {
                thread::scope(|scope| {
                    let mut workers: Vec<thread::ScopedJoinHandle<'_, ()>> = Vec::new();
                    while !stopping.load(Ordering::Relaxed) {
                        let mut i = 0;
                        while i < workers.len() {
                            if workers[i].is_finished() {
                                let _ = workers.swap_remove(i).join();
                            } else {
                                i += 1;
                            }
                        }
                        match listener.accept() {
                            Ok((stream, _)) if workers.len() < MAX_CONNECTIONS => {
                                if stream.set_nonblocking(false).is_ok() {
                                    let (db, queue) = (&db, &queue);
                                    if let Ok(worker) =
                                        thread::Builder::new().spawn_scoped(scope, move || {
                                            handle_connection(db, queue, stream);
                                        })
                                    {
                                        workers.push(worker);
                                    }
                                }
                            }
                            Ok(_) => {}
                            Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                                thread::sleep(Duration::from_millis(25));
                            }
                            Err(_) => break,
                        }
                    }
                    for worker in workers {
                        let _ = worker.join();
                    }
                })
            })?;
        Ok(Self {
            stop,
            thread: Some(thread),
            #[cfg(test)]
            address,
        })
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn handle_connection(db: &Database, queue: &Queue, mut stream: TcpStream) {
    let Ok(challenge) = random_bytes::<32>() else {
        return;
    };
    if write_packet(&mut stream, &challenge).is_err() {
        return;
    }
    let reply = read_packet(&stream).map_or_else(
        |_| Err("invalid_request".into()),
        |request: DraftRequest| match request.action {
            DraftAction::SendPrompt { .. } => enqueue(db, queue, &challenge, request),
            DraftAction::ReplyKey { .. } => Err("invalid_request".into()),
        },
    );
    let _ = write_packet(&mut stream, &reply);
}

fn signing_message(challenge: &[u8; 32], action: &DraftAction) -> io::Result<Vec<u8>> {
    serde_json::to_vec(&("cogmint-mcp-draft-v1", challenge, action)).map_err(io::Error::other)
}

fn enqueue(db: &Database, queue: &Queue, challenge: &[u8; 32], request: DraftRequest) -> Reply {
    let mut public_key = [0; 32];
    let mut signature = [0; 64];
    hex::decode_to_slice(&request.public_key, &mut public_key)
        .map_err(|_| "not_paired".to_owned())?;
    hex::decode_to_slice(&request.signature, &mut signature)
        .map_err(|_| "not_paired".to_owned())?;
    let message =
        signing_message(challenge, &request.action).map_err(|_| "invalid_request".to_owned())?;
    UnparsedPublicKey::new(&ED25519, public_key)
        .verify(&message, &signature)
        .map_err(|_| "not_paired".to_owned())?;
    let device = db
        .find_device(&format!("dev-{}", hex::encode(public_key)))
        .map_err(|_| "unavailable".to_owned())?
        .ok_or_else(|| "not_paired".to_owned())?;
    let now = now_ms();
    if device.revoked || device.scope != DeviceScope::Control {
        return Err("not_allowed".into());
    }
    request.action.validate()?;
    let (pane_id, text, reply_key) = match request.action {
        DraftAction::SendPrompt { pane_id, text } => (pane_id, text, None),
        DraftAction::ReplyKey { pane_id, key } => (pane_id, key.label().into(), Some(key)),
    };
    let mut queue = queue.lock().map_err(|_| "unavailable".to_owned())?;
    if queue.len() >= MAX_DRAFTS {
        return Err("queue_full".into());
    }
    let id = uuid::Uuid::new_v4().to_string();
    queue.push(Draft {
        id: id.clone(),
        pane_id,
        text,
        device_label: device.label,
        reply_key,
    });
    let _ = db.touch_device(&device.id, now);
    Ok(id)
}

fn read_packet<T: DeserializeOwned>(stream: &TcpStream) -> io::Result<T> {
    struct DeadlineReader<'a>(&'a TcpStream, Instant);
    impl Read for DeadlineReader<'_> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let remaining = self.1.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(io::Error::from(io::ErrorKind::TimedOut));
            }
            self.0.set_read_timeout(Some(remaining))?;
            self.0.read(buf)
        }
    }
    let mut reader =
        BufReader::new(DeadlineReader(stream, Instant::now() + IO_TIMEOUT)).take(MAX_PACKET + 1);
    let mut packet = Vec::new();
    reader.read_until(b'\n', &mut packet)?;
    if packet.len() as u64 > MAX_PACKET || !packet.ends_with(b"\n") {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "incomplete or oversized bridge packet",
        ));
    }
    serde_json::from_slice(&packet).map_err(io::Error::other)
}

fn write_packet(stream: &mut TcpStream, packet: &impl Serialize) -> io::Result<()> {
    stream.set_write_timeout(Some(IO_TIMEOUT))?;
    let mut body = serde_json::to_vec(packet).map_err(io::Error::other)?;
    if body.len() as u64 >= MAX_PACKET {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "oversized bridge packet",
        ));
    }
    body.push(b'\n');
    stream.write_all(&body)
}

pub(crate) fn submit(key: &Ed25519KeyPair, action: DraftAction) -> Reply {
    action.validate()?;
    exchange(address(DEFAULT_PORT), key, action)
        .unwrap_or_else(|_| Err("bridge_unavailable".into()))
}

fn exchange(address: SocketAddr, key: &Ed25519KeyPair, action: DraftAction) -> io::Result<Reply> {
    let mut stream = TcpStream::connect_timeout(&address, IO_TIMEOUT)?;
    let challenge = read_packet::<[u8; 32]>(&stream)?;
    write_packet(&mut stream, &signed_request(key, &challenge, action)?)?;
    read_packet(&stream)
}

fn signed_request(
    key: &Ed25519KeyPair,
    challenge: &[u8; 32],
    action: DraftAction,
) -> io::Result<DraftRequest> {
    let signature = key.sign(&signing_message(challenge, &action)?);
    Ok(DraftRequest {
        public_key: hex::encode(key.public_key()),
        signature: hex::encode(signature),
        action,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::{hash_of, pairing_key, PairingOffer};
    use serde_json::json;

    #[test]
    fn invalid_drafts_are_rejected_before_contacting_the_listener() {
        let key = pairing_key(&"a".repeat(64)).unwrap();
        let action = DraftAction::SendPrompt {
            pane_id: "pane-1".into(),
            text: "x".repeat(MAX_PACKET as usize),
        };
        assert_eq!(submit(&key, action), Err("invalid_draft".into()));
    }

    #[test]
    fn bridge_is_off_by_default_and_uses_only_loopback() {
        let bridge = DraftBridge::new(PathBuf::new());
        assert!(!bridge.is_enabled());
        assert_eq!(
            address(DEFAULT_PORT),
            SocketAddr::from(([127, 0, 0, 1], 7809))
        );
        assert_ne!(DEFAULT_PORT, crate::ingest::server::DEFAULT_WEBHOOK_PORT);
        let server = Server::start(
            Database::open_in_memory().unwrap(),
            Arc::clone(&bridge.queue.0),
            0,
        )
        .unwrap();
        assert!(server.address.ip().is_loopback());
    }

    #[test]
    fn only_paired_control_devices_can_enqueue_a_draft() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("cogmint.db");
        let db = Database::open(&db_path).unwrap();
        let queue = Queue::default();
        let server = Server::start(Database::open(&db_path).unwrap(), queue.clone(), 0).unwrap();
        let send = |token: &str| {
            exchange(
                server.address,
                &pairing_key(token).unwrap(),
                DraftAction::SendPrompt {
                    pane_id: "pane-1".into(),
                    text: "Review this diff".into(),
                },
            )
            .unwrap()
        };
        assert_eq!(send(&"a".repeat(64)), Err("not_paired".into()));
        let pair = |scope| {
            let offer = PairingOffer::new(now_ms(), scope).unwrap();
            db.replace_pairing(&offer).unwrap();
            let pair = db
                .redeem_pairing(&offer.code, "Local client", now_ms())
                .unwrap()
                .unwrap();
            assert!(db
                .redeem_pairing(&offer.code, "Replay", now_ms())
                .unwrap()
                .is_none());
            pair
        };
        let (_, observer) = pair(DeviceScope::Observer);
        assert_eq!(send(&observer), Err("not_allowed".into()));
        assert!(queue.lock().unwrap().is_empty());

        let (device, token) = pair(DeviceScope::Control);
        let mut pending = TcpStream::connect(server.address).unwrap();
        let pending_challenge: [u8; 32] = read_packet(&pending).unwrap();
        let id = send(&token).unwrap();
        let late = signed_request(
            &pairing_key(&observer).unwrap(),
            &pending_challenge,
            DraftAction::SendPrompt {
                pane_id: "pane-1".into(),
                text: "Observer draft".into(),
            },
        )
        .unwrap();
        write_packet(&mut pending, &late).unwrap();
        assert_eq!(
            read_packet::<Reply>(&pending).unwrap(),
            Err("not_allowed".into())
        );
        assert_eq!(
            db.find_device(&device.id).unwrap().unwrap().token_hash,
            hash_of(&token)
        );
        let mut stream = TcpStream::connect(server.address).unwrap();
        let challenge: [u8; 32] = read_packet(&stream).unwrap();
        let request = signed_request(
            &pairing_key(&token).unwrap(),
            &challenge,
            DraftAction::SendPrompt {
                pane_id: "pane-1".into(),
                text: "Review this diff".into(),
            },
        )
        .unwrap();
        assert!(!serde_json::to_string(&request).unwrap().contains(&token));
        let mut unsupported = serde_json::to_value(&request).unwrap();
        unsupported["action"] =
            json!({ "kind": "answer_prompt", "pane_id": "pane-1", "choice": "yes" });
        write_packet(&mut stream, &unsupported).unwrap();
        assert_eq!(
            read_packet::<Reply>(&stream).unwrap(),
            Err("invalid_request".into())
        );

        let mut reply_stream = TcpStream::connect(server.address).unwrap();
        let reply_challenge: [u8; 32] = read_packet(&reply_stream).unwrap();
        let reply = signed_request(
            &pairing_key(&token).unwrap(),
            &reply_challenge,
            DraftAction::ReplyKey {
                pane_id: "pane-1".into(),
                key: ReplyKey::Enter,
            },
        )
        .unwrap();
        write_packet(&mut reply_stream, &reply).unwrap();
        assert_eq!(
            read_packet::<Reply>(&reply_stream).unwrap(),
            Err("invalid_request".into())
        );

        let mut next = TcpStream::connect(server.address).unwrap();
        let fresh: [u8; 32] = read_packet(&next).unwrap();
        assert_ne!(fresh, challenge);
        write_packet(&mut next, &request).unwrap();
        assert_eq!(
            read_packet::<Reply>(&next).unwrap(),
            Err("not_paired".into())
        );
        db.revoke_device(&device.id).unwrap();
        assert_eq!(send(&token), Err("not_allowed".into()));
        let queue = queue.lock().unwrap();
        assert_eq!(queue.len(), 1);
        assert_eq!(queue[0].id, id);
        assert_eq!(queue[0].text, "Review this diff");
    }
}
