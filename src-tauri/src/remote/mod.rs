//! Local pairing and authorization. The opt-in bridge queues requests without
//! dispatching actions to a PTY.

use ring::{
    digest,
    rand::{SecureRandom, SystemRandom},
    signature::{Ed25519KeyPair, KeyPair},
};
use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};
use subtle::ConstantTimeEq;

pub mod draft_bridge;

/// How long a pairing code stays valid (the QR on screen).
pub const PAIRING_TTL_SECS: u64 = 120;

#[derive(Debug, thiserror::Error)]
pub enum RemoteError {
    #[error("pairing code is wrong")]
    BadCode,
    #[error("pairing code expired")]
    Expired,
    #[error("device token is wrong")]
    BadToken,
    #[error("device is revoked")]
    Revoked,
    #[error("device may not {0}")]
    NotAllowed(&'static str),
    #[error("could not generate pairing credentials")]
    EntropyUnavailable,
}

/// What a paired device is allowed to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceScope {
    /// List panes and read output.
    Observer,
    /// Also send prompts and close panes.
    Control,
}

impl DeviceScope {
    pub fn label(&self) -> &'static str {
        match self {
            DeviceScope::Observer => "observer",
            DeviceScope::Control => "control",
        }
    }
}

/// A short-lived code shown as a QR on the desktop; the phone trades it for a
/// device token. The code itself is never stored — only its hash, exactly like
/// the token.
#[derive(Clone)]
pub struct PairingOffer {
    pub code: String,
    pub code_hash: String,
    pub expires_at_ms: i64,
    /// The scope the pairing will grant.
    pub scope: DeviceScope,
}

impl PairingOffer {
    /// A fresh pairing offer. The code is random enough to resist guessing in
    /// its short life and short enough to type on a phone if the QR fails.
    pub fn new(now_ms: i64, scope: DeviceScope) -> Result<Self, RemoteError> {
        let code = pairing_code()?;
        let code_hash = hash_secret(code.as_bytes());
        Ok(Self {
            code,
            code_hash,
            expires_at_ms: now_ms.saturating_add((PAIRING_TTL_SECS as i64) * 1000),
            scope,
        })
    }

    pub fn is_expired(&self, now_ms: i64) -> bool {
        now_ms >= self.expires_at_ms
    }

    /// Redeem a code: the comparison is constant-time, and an expired offer
    /// fails *before* the code is compared so an old code cannot be probed.
    pub fn redeem(&self, presented: &str, now_ms: i64) -> Result<DeviceScope, RemoteError> {
        if self.is_expired(now_ms) {
            return Err(RemoteError::Expired);
        }
        if !constant_time_eq(hash_of(presented).as_bytes(), self.code_hash.as_bytes()) {
            return Err(RemoteError::BadCode);
        }
        Ok(self.scope)
    }
}

/// A paired device. The token is stored only as a hash, so a stolen database
/// does not hand out remote control.
#[derive(Clone, PartialEq, Eq)]
pub struct Device {
    pub id: String,
    pub label: String,
    pub scope: DeviceScope,
    pub token_hash: String,
    pub created_at: i64,
    pub last_seen_at: Option<i64>,
    pub revoked: bool,
}

impl Device {
    /// Check a presented token and return the scope it may act with.
    pub fn authenticate(&mut self, token: &str, now_ms: i64) -> Result<DeviceScope, RemoteError> {
        if self.revoked {
            return Err(RemoteError::Revoked);
        }
        // Compare hashes, never the plaintext against the stored hash: the stored
        // value is hex(sha256(token)), so the presented token is hashed first.
        if !constant_time_eq(
            hash_secret(token.as_bytes()).as_bytes(),
            self.token_hash.as_bytes(),
        ) {
            return Err(RemoteError::BadToken);
        }
        self.last_seen_at = Some(now_ms);
        Ok(self.scope)
    }

    /// May this scope perform this action? The default is the weaker answer.
    pub fn may(&self, action: &Action) -> Result<(), RemoteError> {
        if self.revoked {
            return Err(RemoteError::Revoked);
        }
        match action {
            Action::ListPanes | Action::ReadOutput { .. } => Ok(()),
            Action::SendPrompt { .. }
            | Action::AnswerInput { .. }
            | Action::Resize { .. }
            | Action::ClosePane { .. } => {
                if self.scope == DeviceScope::Control {
                    Ok(())
                } else {
                    Err(RemoteError::NotAllowed(
                        "send prompts; this device is observer-only",
                    ))
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReplyKey {
    Y,
    N,
    Enter,
    Esc,
    CtrlC,
}

impl ReplyKey {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Y => "Y",
            Self::N => "N",
            Self::Enter => "Enter",
            Self::Esc => "Esc",
            Self::CtrlC => "Ctrl+C",
        }
    }

    pub fn bytes(self) -> &'static [u8] {
        match self {
            Self::Y => b"y",
            Self::N => b"n",
            Self::Enter => b"\r",
            Self::Esc => b"\x1b",
            Self::CtrlC => b"\x03",
        }
    }
}

/// Actions modeled for remote clients. Terminal keys do not invoke app approvals.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum Action {
    ListPanes,
    ReadOutput {
        pane_id: String,
        since: u64,
    },
    SendPrompt {
        pane_id: String,
        text: String,
    },
    AnswerInput {
        pane_id: String,
        key: ReplyKey,
    },
    Resize {
        pane_id: String,
        cols: u16,
        rows: u16,
    },
    ClosePane {
        pane_id: String,
    },
}

impl Action {
    /// Which pane it touches, for audit and rate limiting.
    pub fn pane_id(&self) -> Option<&str> {
        match self {
            Action::ReadOutput { pane_id, .. }
            | Action::SendPrompt { pane_id, .. }
            | Action::AnswerInput { pane_id, .. }
            | Action::Resize { pane_id, .. }
            | Action::ClosePane { pane_id, .. } => Some(pane_id),
            Action::ListPanes => None,
        }
    }

    pub fn is_write(&self) -> bool {
        !matches!(self, Action::ListPanes | Action::ReadOutput { .. })
    }
}

/// One request from a device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteRequest {
    /// Device-supplied, echoed in the response, never trusted for anything else.
    pub request_id: String,
    pub action: Action,
}

/// One response. `error` is a stable code the phone can render, never a panic.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteResponse {
    pub request_id: String,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl RemoteResponse {
    pub fn ok(request_id: &str, payload: serde_json::Value) -> Self {
        Self {
            request_id: request_id.to_string(),
            ok: true,
            payload: Some(payload),
            error: None,
        }
    }

    pub fn err(request_id: &str, code: &str) -> Self {
        Self {
            request_id: request_id.to_string(),
            ok: false,
            payload: None,
            error: Some(code.to_string()),
        }
    }
}

/// A frame pushed to a subscribed device. Output is capped per frame so a
/// runaway pane cannot flood a phone connection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamFrame {
    pub pane_id: String,
    /// "output" | "attention" | "closed".
    pub kind: String,
    /// Truncated to FRAME_TEXT_CAP by the transport.
    pub text: String,
}

pub const FRAME_TEXT_CAP: usize = 8 * 1024;

/// Truncate on a UTF-8 boundary — never cut a multi-byte character in half.
pub fn cap_frame_text(text: &str) -> String {
    if text.len() <= FRAME_TEXT_CAP {
        return text.to_string();
    }
    let mut end = FRAME_TEXT_CAP;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_string()
}

/// Stable error codes, so a client can branch without parsing prose.
pub fn error_code(e: &RemoteError) -> &'static str {
    match e {
        RemoteError::BadCode => "bad_code",
        RemoteError::Expired => "code_expired",
        RemoteError::BadToken => "bad_token",
        RemoteError::Revoked => "revoked",
        RemoteError::NotAllowed(_) => "not_allowed",
        RemoteError::EntropyUnavailable => "entropy_unavailable",
    }
}

// ------------------------------ primitives --------------------------------

/// The stored form of any secret: hex(sha256). Public so the store can look a
/// pairing code up without ever storing the code itself.
pub fn hash_of(secret: &str) -> String {
    hash_secret(secret.as_bytes())
}

fn hash_secret(bytes: &[u8]) -> String {
    hex::encode(digest::digest(&digest::SHA256, bytes))
}

/// Constant-time comparison, so a wrong token leaks no timing signal.
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    bool::from(a.ct_eq(b))
}

fn random_bytes<const N: usize>() -> Result<[u8; N], RemoteError> {
    let mut bytes = [0; N];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| RemoteError::EntropyUnavailable)?;
    Ok(bytes)
}

/// An 8-character code drawn uniformly from an unambiguous alphabet.
pub fn pairing_code() -> Result<String, RemoteError> {
    const ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    Ok(random_bytes::<8>()?
        .into_iter()
        .map(|b| ALPHABET[usize::from(b) % ALPHABET.len()] as char)
        .collect())
}

/// A device token: long and random, shown once at pairing.
pub fn device_token() -> Result<String, RemoteError> {
    Ok(hex::encode(random_bytes::<32>()?))
}

pub(crate) fn pairing_key(token: &str) -> Option<Ed25519KeyPair> {
    let mut seed = [0; 32];
    hex::decode_to_slice(token, &mut seed).ok()?;
    Ed25519KeyPair::from_seed_unchecked(&seed).ok()
}

pub(crate) fn signing_device_id(public_key: &[u8]) -> String {
    format!("dev-{}", hex::encode(public_key))
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or_default()
}

/// Build a paired device from a redeemed offer: the token is hashed before it
/// is stored, and the caller shows the plaintext exactly once.
pub fn device_from_offer(
    scope: DeviceScope,
    label: &str,
    now: i64,
) -> Result<(Device, String), RemoteError> {
    let token = device_token()?;
    let key = pairing_key(&token).ok_or(RemoteError::EntropyUnavailable)?;
    let device = Device {
        id: signing_device_id(key.public_key().as_ref()),
        label: label.to_string(),
        scope,
        token_hash: hash_secret(token.as_bytes()),
        created_at: now,
        last_seen_at: None,
        revoked: false,
    };
    Ok((device, token))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> i64 {
        1_796_472_000_000
    }

    // ------------------------------- pairing -------------------------------

    #[test]
    fn test_pairing_code_verifies_and_expires() {
        let offer = PairingOffer::new(now(), DeviceScope::Observer).unwrap();
        assert_eq!(offer.code.len(), 8);
        // no ambiguous characters
        for c in offer.code.chars() {
            assert!(!matches!(c, 'O' | '0' | 'I' | '1'), "{c}");
        }
        assert_eq!(
            offer.redeem(&offer.code, now()).unwrap(),
            DeviceScope::Observer
        );
        assert!(matches!(
            offer.redeem("WRONGXX", now()),
            Err(RemoteError::BadCode)
        ));
        let later = now() + (PAIRING_TTL_SECS as i64 + 1) * 1000;
        assert!(matches!(
            offer.redeem(&offer.code, later),
            Err(RemoteError::Expired)
        ));
    }

    #[test]
    fn test_pairing_expiry_is_checked_before_the_code() {
        let offer = PairingOffer::new(now(), DeviceScope::Control).unwrap();
        let later = now() + (PAIRING_TTL_SECS as i64 + 5) * 1000;
        // even the CORRECT code fails once expired
        assert!(matches!(
            offer.redeem(&offer.code, later),
            Err(RemoteError::Expired)
        ));
    }

    #[test]
    fn test_two_offers_do_not_share_a_code() {
        let a = PairingOffer::new(now(), DeviceScope::Observer).unwrap();
        let b = PairingOffer::new(now(), DeviceScope::Observer).unwrap();
        assert!(a.code != b.code, "pairing codes must be unique");
    }

    // ------------------------------- devices -------------------------------

    #[test]
    fn test_device_token_is_stored_only_as_a_hash() {
        let (mut device, token) =
            device_from_offer(DeviceScope::Control, "My phone", now()).unwrap();
        assert!(!device.token_hash.is_empty());
        assert!(
            !device.token_hash.contains(&token),
            "the plaintext must not be stored"
        );
        // the right token authenticates; a near-miss does not
        assert_eq!(
            device.authenticate(&token, now()).unwrap(),
            DeviceScope::Control
        );
        let mut wrong = token.clone();
        wrong.push('x');
        assert!(matches!(
            device.authenticate(&wrong, now()),
            Err(RemoteError::BadToken)
        ));
        // a revoked device is refused before the token is even compared
        let mut revoked = device.clone();
        revoked.revoked = true;
        assert!(matches!(
            revoked.authenticate(&token, now()),
            Err(RemoteError::Revoked)
        ));
    }

    #[test]
    fn test_authorization_matrix() {
        let observer = Device {
            id: "d1".into(),
            label: "phone".into(),
            scope: DeviceScope::Observer,
            token_hash: "h".into(),
            created_at: 0,
            last_seen_at: None,
            revoked: false,
        };
        let control = Device {
            id: "d2".into(),
            label: "laptop".into(),
            scope: DeviceScope::Control,
            ..observer.clone()
        };
        // everyone may look
        assert!(observer.may(&Action::ListPanes).is_ok());
        assert!(observer
            .may(&Action::ReadOutput {
                pane_id: "p".into(),
                since: 0
            })
            .is_ok());
        assert!(control.may(&Action::ListPanes).is_ok());
        assert!(serde_json::from_value::<Action>(serde_json::json!({
            "kind": "answer_prompt", "pane_id": "p", "choice": "y"
        }))
        .is_err());
        // sending prompts is control-only
        assert!(matches!(
            observer.may(&Action::SendPrompt {
                pane_id: "p".into(),
                text: "go".into()
            }),
            Err(RemoteError::NotAllowed(_))
        ));
        assert!(control
            .may(&Action::SendPrompt {
                pane_id: "p".into(),
                text: "go".into()
            })
            .is_ok());
        assert!(observer
            .may(&Action::ClosePane {
                pane_id: "p".into()
            })
            .is_err());
        assert!(control
            .may(&Action::ClosePane {
                pane_id: "p".into()
            })
            .is_ok());
        assert!(observer
            .may(&Action::Resize {
                pane_id: "p".into(),
                cols: 80,
                rows: 24
            })
            .is_err());
        // a revoked device may do nothing
        let mut dead = observer.clone();
        dead.revoked = true;
        assert!(dead.may(&Action::ListPanes).is_err());
    }

    // -------------------------------- wire ---------------------------------

    #[test]
    fn test_request_and_response_round_trip() {
        let req = RemoteRequest {
            request_id: "r-1".into(),
            action: Action::SendPrompt {
                pane_id: "p1".into(),
                text: "run the tests".into(),
            },
        };
        let json = serde_json::to_string(&req).unwrap();
        assert!(json.contains("send_prompt"), "{json}");
        let back: RemoteRequest = serde_json::from_str(&json).unwrap();
        assert_eq!(back, req);
        assert!(back.action.is_write());
        assert_eq!(back.action.pane_id(), Some("p1"));

        let ok = RemoteResponse::ok("r-1", serde_json::json!({"panes": []}));
        let json = serde_json::to_string(&ok).unwrap();
        assert!(json.contains("\"ok\":true"));
        assert!(
            !json.contains("\"error\""),
            "an ok response carries no error"
        );
        let back: RemoteResponse = serde_json::from_str(&json).unwrap();
        assert_eq!(back, ok);

        let bad = RemoteResponse::err("r-1", "not_allowed");
        assert!(!bad.ok);
        assert_eq!(bad.error.as_deref(), Some("not_allowed"));
    }

    #[test]
    fn test_stream_frames_are_capped_on_a_char_boundary() {
        let short = "hello";
        assert_eq!(cap_frame_text(short), short);

        let long = "é".repeat(FRAME_TEXT_CAP + 10); // 2 bytes each, over the cap
        let capped = cap_frame_text(&long);
        assert!(capped.len() <= FRAME_TEXT_CAP);
        assert!(
            capped.is_char_boundary(capped.len()),
            "must not split a character"
        );
        // the valid prefix survives intact
        assert_eq!(capped.chars().count(), FRAME_TEXT_CAP / 2);
    }

    #[test]
    fn test_error_codes_are_stable() {
        assert_eq!(error_code(&RemoteError::Revoked), "revoked");
        assert_eq!(error_code(&RemoteError::Expired), "code_expired");
        assert_eq!(
            error_code(&RemoteError::NotAllowed("send prompts")),
            "not_allowed"
        );
    }

    #[test]
    fn test_device_from_offer_grants_the_offered_scope() {
        let offer = PairingOffer::new(now(), DeviceScope::Control).unwrap();
        let scope = offer.redeem(&offer.code, now()).unwrap();
        let (device, token) = device_from_offer(scope, "pixel", now()).unwrap();
        let mut device = device;
        assert_eq!(device.scope, DeviceScope::Control);
        assert!(device.id.starts_with("dev-"));
        assert_eq!(
            device.authenticate(&token, now()).unwrap(),
            DeviceScope::Control
        );
        // pairing again mints an independent device
        let (second, token2) = device_from_offer(scope, "pixel again", now()).unwrap();
        assert!(device.token_hash != second.token_hash);
        assert!(token != token2);
    }

    #[test]
    fn test_constant_time_eq() {
        assert!(constant_time_eq(b"same", b"same"));
        assert!(!constant_time_eq(b"same", b"different-length"));
        assert!(!constant_time_eq(b"same", b"tampered-but-same-length"));
        assert!(constant_time_eq(b"", b""));
    }
}

pub mod store;
pub mod transport;
