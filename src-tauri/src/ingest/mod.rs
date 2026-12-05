//! Verified inbound webhooks: an HTTP delivery cannot create an intent unless
//! its signature checks out and it is not a replay.
//!
//! Inherited from the ecosystem research (`/data/opensource/related/research/
//! 2026-12-bots-and-coordinators.md`):
//!
//! - **Standard Webhooks** (`webhook-id`, `webhook-timestamp`,
//!   `webhook-signature`, signed content `"{id}.{timestamp}.{body}"`) as the one
//!   signing scheme, so Slack-style and Svix-style senders look identical to us.
//! - **Svix's verification shape**: HMAC over `id + timestamp + body`, key
//!   rotation via multiple accepted signatures, and a tolerance window.
//! - **Slack's timestamp rule**: a ±5-minute window by default
//!   (`x-slack-signature` uses the same tolerance).
//!
pub mod server;
pub mod store;

use base64::Engine;
use ring::hmac;
use subtle::ConstantTimeEq;
use thiserror::Error;

/// Default clock-skew tolerance: 5 minutes, matching Slack and Svix defaults.
pub const DEFAULT_TOLERANCE_SECS: u64 = 300;

#[derive(Debug, Error)]
pub enum IngestError {
    #[error("missing required header: {0}")]
    MissingHeader(&'static str),
    #[error("{0} header is not a unix timestamp")]
    BadTimestamp(&'static str),
    #[error("timestamp is {age}s in the future")]
    InFuture { age: u64 },
    #[error("timestamp is {age}s past the {tolerance}s tolerance")]
    TooOld { age: u64, tolerance: u64 },
    #[error("delivery carries no usable signature")]
    NoSignatures,
    #[error("signature does not match the secret")]
    SignatureMismatch,
    #[error("invalid delivery id")]
    BadId,
    #[error("duplicate {0} header")]
    DuplicateHeader(&'static str),
}

pub fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    let tag = hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, key), msg);
    let mut mac = [0; 32];
    mac.copy_from_slice(tag.as_ref());
    mac
}

pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    bool::from(a.ct_eq(b))
}

pub fn decode_secret(value: &str) -> Option<Vec<u8>> {
    if let Some(encoded) = value.strip_prefix("whsec_") {
        let key = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .ok()?;
        return (!key.is_empty()).then_some(key);
    }
    (!value.trim().is_empty()).then(|| value.as_bytes().to_vec())
}

/// The three Standard Webhooks headers, parsed case-insensitively.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebhookHeaders {
    /// `webhook-id` — unique per delivery, the replay key.
    pub id: String,
    /// `webhook-timestamp` — unix seconds.
    pub timestamp: u64,
    /// `webhook-signature` — space-separated `v1,<sig>` entries.
    pub signatures: Vec<String>,
}

/// Case-insensitive header lookup (HTTP/1.1 and the webview both vary).
fn required_header<'a>(
    headers: &'a [(String, String)],
    name: &'static str,
) -> Result<&'a str, IngestError> {
    let mut values = headers.iter().filter(|(k, _)| k.eq_ignore_ascii_case(name));
    let (_, value) = values.next().ok_or(IngestError::MissingHeader(name))?;
    if values.next().is_some() {
        return Err(IngestError::DuplicateHeader(name));
    }
    Ok(value)
}

pub fn parse_webhook_headers(headers: &[(String, String)]) -> Result<WebhookHeaders, IngestError> {
    let id = required_header(headers, "webhook-id")?.trim().to_string();
    if id.is_empty() || id.len() > 255 || !id.bytes().all(|b| b.is_ascii_graphic() && b != b'.') {
        return Err(IngestError::BadId);
    }
    let timestamp = required_header(headers, "webhook-timestamp")?
        .trim()
        .parse::<u64>()
        .map_err(|_| IngestError::BadTimestamp("webhook-timestamp"))?;
    // "v1,<base64> v1,<hex> …" — several keys rotate, any match is enough.
    let signatures: Vec<String> = required_header(headers, "webhook-signature")?
        .split_whitespace()
        .map(|s| s.to_string())
        .collect();
    if signatures.is_empty() || signatures.len() > 16 {
        return Err(IngestError::NoSignatures);
    }
    Ok(WebhookHeaders {
        id,
        timestamp,
        signatures,
    })
}

/// The exact bytes Standard Webhooks signs: `"{id}.{timestamp}.{body}"`.
pub fn signed_content(id: &str, timestamp: u64, body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(id.len() + 32 + body.len());
    out.extend_from_slice(id.as_bytes());
    out.push(b'.');
    out.extend_from_slice(timestamp.to_string().as_bytes());
    out.push(b'.');
    out.extend_from_slice(body);
    out
}

/// One signature entry `v1,<encoded>` → raw MAC bytes, or None when it is not
/// something we can compare. Base64 (Svix/Standard Webhooks) and hex (Slack's
/// older tooling) are both accepted; anything else is not a signature.
///
/// The encodings are disambiguated by decoded length, not by guessing: a
/// 32-byte MAC is 64 hex chars or ~44 base64 chars, and a hex string that also
/// parses as base64 (the alphabet overlap) is only trusted when it decodes to
/// exactly one MAC's worth of bytes.
pub fn decode_signature(entry: &str) -> Option<Vec<u8>> {
    let encoded = entry.strip_prefix("v1,")?;
    if encoded.is_empty() {
        return None;
    }
    if let Ok(bytes) = hex::decode(encoded) {
        if bytes.len() == 32 {
            return Some(bytes);
        }
    }
    base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .ok()
}

/// A delivery that passed verification: its id is the replay key, its body is
/// the exact bytes that were signed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedDelivery {
    pub id: String,
    pub timestamp: u64,
    pub body: Vec<u8>,
}

/// Verify one inbound delivery.
///
/// Order matters and is deliberate: timestamp first (a stale delivery is
/// rejected before we spend a MAC on it), then the signature. The body is used
/// exactly as received — re-serializing JSON would break the signature.
pub fn verify_webhook(
    headers: &[(String, String)],
    secret: &[u8],
    body: &[u8],
    now_secs: u64,
    tolerance_secs: u64,
) -> Result<VerifiedDelivery, IngestError> {
    let parsed = parse_webhook_headers(headers)?;

    let tolerance_secs = tolerance_secs.min(DEFAULT_TOLERANCE_SECS);
    let age = now_secs.saturating_sub(parsed.timestamp);
    if age > tolerance_secs {
        return Err(IngestError::TooOld {
            age,
            tolerance: tolerance_secs,
        });
    }
    let future = parsed.timestamp.saturating_sub(now_secs);
    if future > tolerance_secs {
        return Err(IngestError::InFuture { age: future });
    }

    let expected = hmac_sha256(secret, &signed_content(&parsed.id, parsed.timestamp, body));
    let matched = parsed.signatures.iter().any(|entry| {
        decode_signature(entry)
            .map(|provided| constant_time_eq(&provided, &expected))
            .unwrap_or(false)
    });
    if !matched {
        return Err(IngestError::SignatureMismatch);
    }

    Ok(VerifiedDelivery {
        id: parsed.id,
        timestamp: parsed.timestamp,
        body: body.to_vec(),
    })
}

/// Sign a delivery the way a sender would — used by tests and by the
/// "send a test webhook" action so the round trip is real, not mocked.
pub fn sign_delivery(secret: &[u8], id: &str, timestamp: u64, body: &[u8]) -> String {
    let mac = hmac_sha256(secret, &signed_content(id, timestamp, body));
    format!(
        "v1,{}",
        base64::engine::general_purpose::STANDARD.encode(mac)
    )
}

/// The headers a sender must produce for `body`, for tests and documentation.
pub fn delivery_headers(
    secret: &[u8],
    id: &str,
    timestamp: u64,
    body: &[u8],
) -> Vec<(String, String)> {
    vec![
        ("webhook-id".into(), id.into()),
        ("webhook-timestamp".into(), timestamp.to_string()),
        (
            "webhook-signature".into(),
            sign_delivery(secret, id, timestamp, body),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RFC 4231 HMAC-SHA-256 test vectors, each re-verified against an
    /// independent implementation (Python's `hmac`/`hashlib`) before landing.
    #[test]
    fn test_rfc4231_vectors() {
        // Test Case 1
        assert_eq!(
            hmac_sha256(&[0x0b; 20], b"Hi There"),
            hex::decode("b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7")
                .unwrap()
                .as_slice()
        );
        // Test Case 2
        assert_eq!(
            hmac_sha256(b"Jefe", b"what do ya want for nothing?"),
            hex::decode("5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843")
                .unwrap()
                .as_slice()
        );
        // Test Case 3
        assert_eq!(
            hmac_sha256(&[0xaa; 20], &[0xdd; 50]),
            hex::decode("773ea91e36800e46854db8ebd09181a72959098b3ef8c122d9635514ced565fe")
                .unwrap()
                .as_slice()
        );
        // Test Case 4 — key longer than the block, hashed first
        assert_eq!(
            hmac_sha256(
                &[0xaa; 131],
                b"Test Using Larger Than Block-Size Key - Hash Key First"
            ),
            hex::decode("60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54")
                .unwrap()
                .as_slice()
        );
        // Test Case 6 — long key AND long data
        assert_eq!(
            hmac_sha256(&[0xaa; 131], b"This is a test using a larger than block-size key and a larger than block-size data. The key needs to be hashed before being used by the HMAC algorithm."),
            hex::decode("9b09ffa71b942fcb27635fbcd5b0e944bfdc63644f0713938a7f51535c3a35e2")
                .unwrap()
                .as_slice()
        );
    }

    #[test]
    fn test_constant_time_eq() {
        assert!(constant_time_eq(b"same", b"same"));
        assert!(!constant_time_eq(b"same", b"different-length"));
        assert!(!constant_time_eq(b"same", b"tampered-but-same-length"));
        assert!(constant_time_eq(b"", b""));
        assert!(!constant_time_eq(b"", b"x"));
    }

    #[test]
    fn test_headers_parse_case_insensitively() {
        let headers = vec![
            ("Webhook-Id".to_string(), "delivery-1".to_string()),
            ("WEBHOOK-TIMESTAMP".to_string(), "1700000000".to_string()),
            (
                "webhook-signature".to_string(),
                "v1,AAAA v1,BBBB".to_string(),
            ),
        ];
        let parsed = parse_webhook_headers(&headers).unwrap();
        assert_eq!(parsed.id, "delivery-1");
        assert_eq!(parsed.timestamp, 1_700_000_000);
        assert_eq!(parsed.signatures, vec!["v1,AAAA", "v1,BBBB"]);
    }

    #[test]
    fn test_missing_and_malformed_headers_fail() {
        let body = b"{}";
        let good = delivery_headers(b"secret", "d1", 1_700_000_000, body);
        // drop each required header in turn
        for skip in ["webhook-id", "webhook-timestamp", "webhook-signature"] {
            let filtered: Vec<(String, String)> = good
                .iter()
                .filter(|(k, _)| !k.eq_ignore_ascii_case(skip))
                .cloned()
                .collect();
            assert!(
                verify_webhook(&filtered, b"secret", body, 1_700_000_000, 300).is_err(),
                "{skip} was optional"
            );
        }
        let mut bad_ts = good.clone();
        bad_ts[1].1 = "not-a-number".into();
        assert!(matches!(
            verify_webhook(&bad_ts, b"secret", body, 1_700_000_000, 300),
            Err(IngestError::BadTimestamp(_))
        ));
    }

    #[test]
    fn test_signed_content_format() {
        assert_eq!(
            signed_content("msg_1", 1_700_000_000, b"hi"),
            b"msg_1.1700000000.hi"
        );
    }

    #[test]
    fn test_verify_accepts_a_correctly_signed_delivery() {
        let secret = b"top-secret";
        let body = br#"{"event":"issue.assigned"}"#;
        let now = 1_700_000_100;
        let headers = delivery_headers(secret, "msg_123", 1_700_000_000, body);
        let verified = verify_webhook(&headers, secret, body, now, 300).unwrap();
        assert_eq!(verified.id, "msg_123");
        assert_eq!(verified.body, body);
    }

    #[test]
    fn test_verify_rejects_wrong_secret_and_tampering() {
        let body = br#"{"event":"issue.assigned"}"#;
        let headers = delivery_headers(b"right-secret", "msg_1", 1_700_000_000, body);
        assert!(matches!(
            verify_webhook(&headers, b"wrong-secret", body, 1_700_000_000, 300),
            Err(IngestError::SignatureMismatch)
        ));
        let tampered = br#"{"event":"issue.assigned","injected":true}"#;
        assert!(verify_webhook(&headers, b"right-secret", tampered, 1_700_000_000, 300).is_err());
        // the delivery id is part of the signed content: an attacker who
        // rewrites `webhook-id` while replaying a captured signature fails.
        let mut retitled = delivery_headers(b"right-secret", "msg_1", 1_700_000_000, body);
        retitled[0].1 = "msg_2".into();
        assert!(verify_webhook(&retitled, b"right-secret", body, 1_700_000_000, 300).is_err());
    }

    #[test]
    fn test_tolerance_window_is_symmetric_and_inclusive() {
        let secret = b"s";
        let body = b"{}";
        let now = 1_700_000_000;
        // exactly at the tolerance edge: accepted
        let h = delivery_headers(secret, "a", now - 300, body);
        assert!(verify_webhook(&h, secret, body, now, 300).is_ok());
        // one second past it: rejected
        let h = delivery_headers(secret, "b", now - 301, body);
        assert!(matches!(
            verify_webhook(&h, secret, body, now, 300),
            Err(IngestError::TooOld { .. })
        ));
        // future within tolerance: accepted, beyond: rejected
        let h = delivery_headers(secret, "c", now + 60, body);
        assert!(verify_webhook(&h, secret, body, now, 300).is_ok());
        let h = delivery_headers(secret, "d", now + 301, body);
        assert!(matches!(
            verify_webhook(&h, secret, body, now, 300),
            Err(IngestError::InFuture { .. })
        ));
    }

    #[test]
    fn test_multiple_signatures_allow_key_rotation() {
        let secret = b"rotating";
        let body = b"{}";
        let now = 1_700_000_000;
        let good = sign_delivery(secret, "msg", 1_700_000_000 - 1, body);
        // the old key's signature is garbage but present, exactly how rotation
        // looks in flight
        let stale = "v1,c3RhbGUtbWFjLWZyb20tdGhlLW9sZC1rZXk=";
        let headers = vec![
            ("webhook-id".into(), "msg".into()),
            ("webhook-timestamp".into(), (1_700_000_000 - 1).to_string()),
            ("webhook-signature".into(), format!("{stale} {good}")),
        ];
        assert!(verify_webhook(&headers, secret, body, now, 300).is_ok());
        // and when NONE of them match, it is a mismatch, not a parse error
        let mut headers = headers;
        headers[2].1 = format!("{stale} {stale}");
        assert!(matches!(
            verify_webhook(&headers, secret, body, now, 300),
            Err(IngestError::SignatureMismatch)
        ));
    }

    #[test]
    fn test_both_signature_encodings_are_accepted() {
        let secret = b"enc";
        let body = b"{}";
        let ts = 1_700_000_000;
        let mac = hmac_sha256(secret, &signed_content("m", ts, body));
        let as_base64 = format!(
            "v1,{}",
            base64::engine::general_purpose::STANDARD.encode(mac)
        );
        let as_hex = format!("v1,{}", hex::encode(mac));
        for sig in [as_base64, as_hex] {
            let headers = vec![
                ("webhook-id".into(), "m".into()),
                ("webhook-timestamp".into(), ts.to_string()),
                ("webhook-signature".into(), sig),
            ];
            assert!(verify_webhook(&headers, secret, body, ts, 300).is_ok());
        }
        // an unparseable signature is not a signature
        let headers = vec![
            ("webhook-id".into(), "m".into()),
            ("webhook-timestamp".into(), ts.to_string()),
            ("webhook-signature".into(), "v1,!!!not-encoding!!!".into()),
        ];
        assert!(matches!(
            verify_webhook(&headers, secret, body, ts, 300),
            Err(IngestError::SignatureMismatch)
        ));
    }

    #[test]
    fn rejects_duplicate_headers_and_unsupported_signature_versions() {
        let key = decode_secret("whsec_c2VjcmV0").unwrap();
        assert_eq!(key, b"secret");
        let now = 1_700_000_000;
        let mut headers = delivery_headers(&key, "delivery", now, b"{}");
        headers[2].1 = headers[2].1.replacen("v1,", "v2,", 1);
        assert!(matches!(
            verify_webhook(&headers, &key, b"{}", now, 300),
            Err(IngestError::SignatureMismatch)
        ));
        headers.push(("Webhook-Id".into(), "duplicate".into()));
        assert!(matches!(
            parse_webhook_headers(&headers),
            Err(IngestError::DuplicateHeader("webhook-id"))
        ));
        let far_future = delivery_headers(&key, "future", u64::MAX, b"{}");
        assert!(matches!(
            verify_webhook(&far_future, &key, b"{}", now, 300),
            Err(IngestError::InFuture { .. })
        ));
    }
}
