//! Slack as an inbound source: a mention or a slash command becomes a job, and
//! the result is posted back into the same thread.
//!
//! Everything about the wire format here comes from Slack's own docs
//! (`api.slack.com/authentication/verifying-requests-from-slack`):
//!
//! - `X-Slack-Signature` is `v0=` + the **hex** HMAC-SHA256 of
//!   `v0:{timestamp}:{raw body}`, keyed with the app's **Signing Secret**,
//!   compared in constant time.
//! - `X-Slack-Request-Timestamp` bounds replay to ±5 minutes.
//! - Events API setup must answer the `url_verification` challenge by echoing
//!   its `challenge` value, or Slack never activates the endpoint.
//! - Slash commands arrive `application/x-www-form-urlencoded`; events arrive
//!   as JSON — both are handled, and neither is parsed before verification.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::ingest::{constant_time_eq, hmac_sha256};

pub const SIGNATURE_HEADER: &str = "x-slack-signature";
pub const TIMESTAMP_HEADER: &str = "x-slack-request-timestamp";
/// Slack's documented replay window.
pub const TOLERANCE_SECS: u64 = 300;

#[derive(Debug, thiserror::Error)]
pub enum SlackError {
    #[error("missing header: {0}")]
    MissingHeader(&'static str),
    #[error("signature is not v0=<hex>")]
    BadSignatureFormat,
    #[error("signature does not match the signing secret")]
    SignatureMismatch,
    #[error("timestamp is not a unix timestamp")]
    BadTimestamp,
    #[error("timestamp is outside the 5-minute window")]
    OutOfWindow { age: i128 },
    #[error("not JSON")]
    NotJson,
    #[error("this event carries no request for us")]
    NotActionable,
}

/// The always-verified handshake: Slack sends it once when the Request URL is
/// saved, and the endpoint must echo `challenge` verbatim or the URL is never
/// activated.
pub fn challenge_reply(body: &[u8]) -> Option<String> {
    let payload: Value = serde_json::from_slice(body).ok()?;
    let is_challenge = payload.get("type").and_then(|t| t.as_str()) == Some("url_verification");
    if !is_challenge {
        return None;
    }
    payload.get("challenge").and_then(|c| c.as_str()).map(String::from)
}

/// Verify one Slack delivery and return the raw body for the parser. The body
/// must be the exact bytes received — re-serializing JSON would break the
/// signature, exactly as with GitHub and Standard Webhooks.
pub fn verify_delivery(
    secret: &[u8],
    headers: &[(String, String)],
    body: &[u8],
    now_secs: u64,
) -> Result<Vec<u8>, SlackError> {
    let signature = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(SIGNATURE_HEADER))
        .map(|(_, v)| v.as_str())
        .ok_or(SlackError::MissingHeader(SIGNATURE_HEADER))?;
    let hex_part = signature
        .strip_prefix("v0=")
        .ok_or(SlackError::BadSignatureFormat)?;
    let provided = hex::decode(hex_part).map_err(|_| SlackError::BadSignatureFormat)?;

    let timestamp = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(TIMESTAMP_HEADER))
        .map(|(_, v)| v.as_str())
        .ok_or(SlackError::MissingHeader(TIMESTAMP_HEADER))?
        .trim();
    let ts = timestamp
        .parse::<u64>()
        .map_err(|_| SlackError::BadTimestamp)?;
    if now_secs.abs_diff(ts) > TOLERANCE_SECS {
        return Err(SlackError::OutOfWindow {
            age: i128::from(now_secs) - i128::from(ts),
        });
    }

    // v0:{timestamp}:{body}, exactly as Slack documents it.
    let mut basestring = Vec::with_capacity(body.len() + 20);
    basestring.extend_from_slice(b"v0:");
    basestring.extend_from_slice(timestamp.as_bytes());
    basestring.push(b':');
    basestring.extend_from_slice(body);
    let expected = hmac_sha256(secret, &basestring);
    if !constant_time_eq(&provided, &expected) {
        return Err(SlackError::SignatureMismatch);
    }
    Ok(body.to_vec())
}

/// One parsed Slack event, normalized the way every adapter here is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SlackRequest {
    pub event_id: String,
    /// "app_mention" | "message" | "slash_command".
    pub kind: String,
    pub instruction: String,
    pub channel: Option<String>,
    /// The thread to answer in — a message's `thread_ts`, else its `ts`.
    pub thread_ts: Option<String>,
    pub user: Option<String>,
    pub team: Option<String>,
}

/// Which events the user wants acted on, plus the bot's own user id (so a reply
/// from the bot does not start another job).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SlackTriggers {
    /// A message that mentions the bot.
    pub mentions: bool,
    /// A message in a watched channel without a mention.
    pub channel_messages: bool,
    /// "/cogmint …" slash commands.
    pub slash_commands: bool,
    /// The bot's `<@U…>` id: replies from it are ignored.
    pub bot_user_id: String,
    /// Channels allowed to start jobs; empty means "none".
    #[serde(default)]
    pub allowed_channels: Vec<String>,
    /// The slash command name (usually "cogmint").
    pub command: String,
}

impl Default for SlackTriggers {
    fn default() -> Self {
        Self {
            mentions: true,
            channel_messages: false,
            slash_commands: true,
            bot_user_id: String::new(),
            allowed_channels: vec![],
            command: "cogmint".into(),
        }
    }
}

impl SlackTriggers {
    pub fn allows_channel(&self, channel: &str) -> bool {
        if self.allowed_channels.is_empty() {
            return false;
        }
        self.allowed_channels.iter().any(|c| c == channel)
    }
}

/// Strip `<@U123>`, `#channel` and stray whitespace from the instruction text.
pub fn clean_text(text: &str, bot_user_id: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for token in text.split_inclusive(char::is_whitespace) {
        if !bot_user_id.is_empty() && token.trim() == format!("<@{bot_user_id}>") {
            continue;
        }
        out.push_str(token);
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Parse a verified JSON events body into a request. Returns `NotActionable`
/// for anything the user has not asked for — including the bot's own messages,
/// which is what keeps a reply from starting another job.
pub fn parse_event(
    body: &[u8],
    triggers: &SlackTriggers,
) -> Result<SlackRequest, SlackError> {
    let payload: Value = serde_json::from_slice(body).map_err(|_| SlackError::NotJson)?;
    let event_id = payload
        .get("event_id")
        .and_then(|v| v.as_str())
        .filter(|id| !id.trim().is_empty())
        .ok_or(SlackError::NotActionable)?
        .to_string();
    let event = payload.get("event").ok_or(SlackError::NotActionable)?;
    let kind = event.get("type").and_then(|t| t.as_str()).unwrap_or("");

    // Never act on our own replies (or any bot's).
    if event.get("bot_id").is_some() || event.get("subtype").and_then(|s| s.as_str()) == Some("bot_message") {
        return Err(SlackError::NotActionable);
    }
    if !triggers.bot_user_id.is_empty()
        && event
            .get("user")
            .and_then(|u| u.as_str())
            .map(|u| u == triggers.bot_user_id)
            .unwrap_or(false)
    {
        return Err(SlackError::NotActionable);
    }

    let channel = event.get("channel").and_then(|c| c.as_str()).map(String::from);
    if !channel.as_deref().is_some_and(|ch| triggers.allows_channel(ch)) {
        return Err(SlackError::NotActionable);
    }

    let text = event.get("text").and_then(|t| t.as_str()).unwrap_or("");
    let is_direct_message = matches!(
        event.get("channel_type").and_then(Value::as_str),
        Some("im" | "mpim")
    );
    if kind == "message"
        && triggers.mentions
        && !is_direct_message
        && !triggers.bot_user_id.is_empty()
        && text.contains(&format!("<@{}>", triggers.bot_user_id))
    {
        return Err(SlackError::NotActionable);
    }
    let instruction = clean_text(text, &triggers.bot_user_id);

    match kind {
        "app_mention" if triggers.mentions => {
            if instruction.is_empty() {
                return Err(SlackError::NotActionable);
            }
        }
        "message" if triggers.channel_messages => {
            if instruction.is_empty() {
                return Err(SlackError::NotActionable);
            }
        }
        _ => return Err(SlackError::NotActionable),
    }

    let thread_ts = event
        .get("thread_ts")
        .or_else(|| event.get("ts"))
        .and_then(|t| t.as_str())
        .map(String::from);
    Ok(SlackRequest {
        event_id,
        kind: kind.to_string(),
        instruction,
        channel,
        thread_ts,
        user: event.get("user").and_then(|u| u.as_str()).map(String::from),
        team: payload.get("team_id").and_then(|t| t.as_str()).map(String::from),
    })
}

/// Parse a `application/x-www-form-urlencoded` slash-command body. Slack sends
/// these, not JSON — a small decoder beats pretending otherwise.
pub fn parse_urlencoded(body: &[u8]) -> Vec<(String, String)> {
    let text = String::from_utf8_lossy(body);
    text.split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            (percent_decode(k), percent_decode(v))
        })
        .collect()
}

/// Minimal percent-decoding for form values (`+` is a space, `%XX` is a byte).
pub fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
                match u8::from_str_radix(hex, 16) {
                    Ok(byte) => {
                        out.push(byte);
                        i += 3;
                    }
                    Err(_) => {
                        out.push(bytes[i]);
                        i += 1;
                    }
                }
            }
            other => {
                out.push(other);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).to_string()
}

/// A verified slash command, normalized the same way an event is.
pub fn parse_slash_command(
    body: &[u8],
    triggers: &SlackTriggers,
) -> Result<SlackRequest, SlackError> {
    if !triggers.slash_commands {
        return Err(SlackError::NotActionable);
    }
    let fields = parse_urlencoded(body);
    let get = |key: &str| {
        fields
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    };
    let command = get("command").trim_start_matches('/').to_string();
    if !command.eq_ignore_ascii_case(&triggers.command) {
        return Err(SlackError::NotActionable);
    }
    let instruction = get("text").trim().to_string();
    if instruction.is_empty() {
        return Err(SlackError::NotActionable);
    }
    let channel = {
        let c = get("channel_id");
        if c.is_empty() {
            None
        } else {
            Some(c)
        }
    };
    let event_id = get("trigger_id");
    if event_id.trim().is_empty()
        || !channel.as_deref().is_some_and(|ch| triggers.allows_channel(ch))
    {
        return Err(SlackError::NotActionable);
    }
    Ok(SlackRequest {
        event_id,
        kind: "slash_command".into(),
        instruction,
        channel,
        // Slack's response_url is where an answer goes; the parser keeps it in
        // thread_ts's place is wrong, so the caller reads response_url instead.
        thread_ts: None,
        user: {
            let u = get("user_id");
            if u.is_empty() {
                None
            } else {
                Some(u)
            }
        },
        team: {
            let t = get("team_id");
            if t.is_empty() {
                None
            } else {
                Some(t)
            }
        },
    })
}

/// The response_url a slash command should be answered on, when present.
pub fn response_url(body: &[u8]) -> Option<String> {
    parse_urlencoded(body)
        .into_iter()
        .find(|(k, _)| k == "response_url")
        .map(|(_, v)| v)
        .filter(|v| !v.is_empty())
}

/// The JSON body cogmint posts back into the thread. Plain text by design: the
/// useful part is which worktree, which branch, and what to do next.
pub fn reply_body(text: &str, thread_ts: Option<&str>) -> String {
    serde_json::to_string(&serde_json::json!({
        "text": text,
        "thread_ts": thread_ts,
        "unfurl_links": false
    }))
    .unwrap_or_default()
}

/// Verify-then-parse in one step for events, so a caller cannot forget order.
pub fn handle_event(
    secret: &[u8],
    headers: &[(String, String)],
    body: &[u8],
    now_secs: u64,
    triggers: &SlackTriggers,
) -> Result<Result<SlackRequest, SlackError>, SlackError> {
    let verified = verify_delivery(secret, headers, body, now_secs)?;
    Ok(parse_event(&verified, triggers))
}

/// Verify-then-parse for a slash command (form-encoded body).
pub fn handle_slash_command(
    secret: &[u8],
    headers: &[(String, String)],
    body: &[u8],
    now_secs: u64,
    triggers: &SlackTriggers,
) -> Result<Result<SlackRequest, SlackError>, SlackError> {
    let verified = verify_delivery(secret, headers, body, now_secs)?;
    Ok(parse_slash_command(&verified, triggers))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(ts: u64, signature: &str) -> Vec<(String, String)> {
        vec![
            ("x-slack-signature".to_string(), signature.to_string()),
            ("x-slack-request-timestamp".to_string(), ts.to_string()),
        ]
    }

    fn sign(secret: &[u8], ts: u64, body: &[u8]) -> String {
        let mut basestring = Vec::new();
        basestring.extend_from_slice(b"v0:");
        basestring.extend_from_slice(ts.to_string().as_bytes());
        basestring.push(b':');
        basestring.extend_from_slice(body);
        format!("v0={}", hex::encode(hmac_sha256(secret, &basestring)))
    }

    const SECRET: &[u8] = b"8f742231b10e8888abcd99yyyzzz85a5";

    // ----------------------------- verification -----------------------------

    #[test]
    fn test_a_correctly_signed_delivery_verifies() {
        let body = br#"{"token":"x","event_id":"ev1","event":{"type":"app_mention","text":"hi"}}"#;
        let now = 1_700_000_000;
        let sig = sign(SECRET, now - 5, body);
        let verified = verify_delivery(SECRET, &headers(now - 5, &sig), body, now).unwrap();
        assert_eq!(verified, body);
    }

    #[test]
    fn test_wrong_secret_and_tampering_are_refused() {
        let body = br#"{"event_id":"ev1"}"#;
        let now = 1_700_000_000;
        let sig = sign(SECRET, now - 5, body);
        assert!(matches!(
            verify_delivery(b"other-secret", &headers(now - 5, &sig), body, now),
            Err(SlackError::SignatureMismatch)
        ));
        // the same signature over a different body fails
        assert!(verify_delivery(SECRET, &headers(now - 5, &sig), br#"{"event_id":"other"}"#, now).is_err());
        // a missing signature header is not a signature
        let none = vec![("x-slack-request-timestamp".to_string(), "1700000000".to_string())];
        assert!(matches!(
            verify_delivery(SECRET, &none, body, now),
            Err(SlackError::MissingHeader(_))
        ));
        // a non-hex or wrongly-prefixed value is a format error, not a mismatch
        assert!(matches!(
            verify_delivery(SECRET, &headers(now - 5, "nope"), body, now),
            Err(SlackError::BadSignatureFormat)
        ));
    }

    #[test]
    fn test_the_five_minute_window_is_symmetric() {
        let body = b"{}";
        let now = 1_700_000_000;
        // 4m59s old: fine. 5m01s: refused.
        let ok = sign(SECRET, now - 299, body);
        assert!(verify_delivery(SECRET, &headers(now - 299, &ok), body, now).is_ok());
        let stale = sign(SECRET, now - 301, body);
        assert!(matches!(
            verify_delivery(SECRET, &headers(now - 301, &stale), body, now),
            Err(SlackError::OutOfWindow { .. })
        ));
        // a future timestamp inside the window is fine, beyond it is not
        let future = sign(SECRET, now + 60, body);
        assert!(verify_delivery(SECRET, &headers(now + 60, &future), body, now).is_ok());
        let too_new = sign(SECRET, now + 301, body);
        assert!(verify_delivery(SECRET, &headers(now + 301, &too_new), body, now).is_err());
        assert!(matches!(
            verify_delivery(SECRET, &headers(1 << 63, &too_new), body, now),
            Err(SlackError::OutOfWindow { .. })
        ));
    }

    // ------------------------------- handshake ------------------------------

    #[test]
    fn test_the_url_verification_challenge_is_echoed() {
        let body = br#"{"token":"x","challenge":"3eZbrw1a","type":"url_verification"}"#;
        assert_eq!(challenge_reply(body).as_deref(), Some("3eZbrw1a"));
        // anything else is not a challenge
        assert!(challenge_reply(br#"{"type":"event_callback"}"#).is_none());
        assert!(challenge_reply(b"not json").is_none());
    }

    // -------------------------------- parsing -------------------------------

    fn triggers() -> SlackTriggers {
        SlackTriggers {
            allowed_channels: vec!["C123".into()],
            bot_user_id: "U_BOT".into(),
            ..Default::default()
        }
    }

    #[test]
    fn test_app_mention_becomes_an_instruction() {
        let body = br#"{"event_id":"Ev1","team_id":"T1","event":{"type":"app_mention","channel":"C123","user":"U9","text":"<@U_BOT> bump the deprecated dependency","ts":"1700000001.000100"}}"#;
        let request = parse_event(body, &triggers()).unwrap();
        assert_eq!(request.event_id, "Ev1");
        assert_eq!(request.instruction, "bump the deprecated dependency");
        assert_eq!(request.channel.as_deref(), Some("C123"));
        assert_eq!(request.thread_ts.as_deref(), Some("1700000001.000100"));
        assert_eq!(request.user.as_deref(), Some("U9"));
    }

    #[test]
    fn test_a_reply_in_a_thread_is_preferred_over_the_root_ts() {
        let body = br#"{"event_id":"E","event":{"type":"app_mention","channel":"C123","text":"ping","ts":"1700000002.1","thread_ts":"1700000000.1"}}"#;
        let request = parse_event(body, &triggers()).unwrap();
        assert_eq!(request.thread_ts.as_deref(), Some("1700000000.1"));
    }

    #[test]
    fn test_the_bots_own_messages_never_start_a_job() {
        // a message with bot_id, a bot_message subtype, and the bot as user
        let bodies: [&[u8]; 3] = [
            br#"{"event":{"type":"message","bot_id":"B1","channel":"C123","text":"done"}}"#,
            br#"{"event":{"type":"message","subtype":"bot_message","channel":"C123","text":"done"}}"#,
            br#"{"event":{"type":"app_mention","channel":"C123","user":"U_BOT","text":"again"}}"#,
        ];
        for body in bodies {
            assert!(
                matches!(parse_event(body, &triggers()), Err(SlackError::NotActionable)),
                "the bot must not feed itself: {}",
                String::from_utf8_lossy(body)
            );
        }
    }

    #[test]
    fn test_channel_mentions_are_handled_by_the_mention_subscription_once() {
        let mut both = triggers();
        both.channel_messages = true;
        let message = br#"{"event_id":"message-1","event":{"type":"message","channel":"C123","text":"<@U_BOT> review this","ts":"1700000000.1"}}"#;
        let mention = br#"{"event_id":"mention-1","event":{"type":"app_mention","channel":"C123","text":"<@U_BOT> review this","ts":"1700000000.1"}}"#;
        assert!(matches!(parse_event(message, &both), Err(SlackError::NotActionable)));
        assert_eq!(parse_event(mention, &both).unwrap().instruction, "review this");

        let dm = br#"{"event_id":"message-2","event":{"type":"message","channel":"C123","channel_type":"im","text":"<@U_BOT> review this"}}"#;
        assert!(parse_event(dm, &both).is_ok());
        both.mentions = false;
        assert!(parse_event(message, &both).is_ok());
    }

    #[test]
    fn test_events_the_user_did_not_enable_are_refused() {
        // a plain message while channel_messages is off
        let body = br#"{"event_id":"E1","event":{"type":"message","channel":"C123","user":"U9","text":"hello"}}"#;
        assert!(matches!(parse_event(body, &triggers()), Err(SlackError::NotActionable)));

        // ...and with it on, the same message works
        let mut on = triggers();
        on.channel_messages = true;
        let request = parse_event(body, &on).unwrap();
        assert_eq!(request.instruction, "hello");

        // a channel nobody allowlisted never gets through
        let other = br#"{"event":{"type":"app_mention","channel":"C_OTHER","text":"hi"}}"#;
        assert!(matches!(parse_event(other, &triggers()), Err(SlackError::NotActionable)));

        // an empty instruction is nothing to do
        let empty = br#"{"event":{"type":"app_mention","channel":"C123","text":"<@U_BOT>"}}"#;
        assert!(matches!(parse_event(empty, &triggers()), Err(SlackError::NotActionable)));
    }

    // ---------------------------- slash commands ----------------------------

    #[test]
    fn test_a_form_encoded_slash_command_parses() {
        let body = b"command=%2Fcogmint&text=review+PR+123&user_id=U9&channel_id=C123&team_id=T1&trigger_id=1337&response_url=https%3A%2F%2Fhooks.slack.com%2Fx";
        let request = parse_slash_command(body, &triggers()).unwrap();
        assert_eq!(request.kind, "slash_command");
        assert_eq!(request.instruction, "review PR 123");
        assert_eq!(request.user.as_deref(), Some("U9"));
        assert_eq!(request.channel.as_deref(), Some("C123"));
        assert_eq!(response_url(body).as_deref(), Some("https://hooks.slack.com/x"));
    }

    #[test]
    fn test_slash_command_guards() {
        let base = b"command=%2Fcogmint&text=go&channel_id=C123&trigger_id=1";
        // another command entirely
        let other = b"command=%2Fdeploy&text=go&channel_id=C123&trigger_id=2";
        assert!(matches!(parse_slash_command(other, &triggers()), Err(SlackError::NotActionable)));
        // no text
        let empty = b"command=%2Fcogmint&text=&channel_id=C123&trigger_id=3";
        assert!(matches!(parse_slash_command(empty, &triggers()), Err(SlackError::NotActionable)));
        // a channel that is not allowlisted
        let wrong = b"command=%2Fcogmint&text=go&channel_id=C_NO&trigger_id=4";
        assert!(matches!(parse_slash_command(wrong, &triggers()), Err(SlackError::NotActionable)));
        // the good one still parses
        assert!(parse_slash_command(base, &triggers()).is_ok());
        let off = SlackTriggers {
            slash_commands: false,
            ..triggers()
        };
        assert!(matches!(parse_slash_command(base, &off), Err(SlackError::NotActionable)));
        for invalid in [
            &b"command=%2Fcogmint&text=go&trigger_id=1"[..],
            &b"command=%2Fcogmint&text=go&channel_id=C123"[..],
        ] {
            assert!(matches!(parse_slash_command(invalid, &triggers()), Err(SlackError::NotActionable)));
        }
    }

    #[test]
    fn test_events_require_a_delivery_id_and_an_allowed_channel() {
        for body in [
            &br#"{"event":{"type":"app_mention","channel":"C123","text":"hi"}}"#[..],
            &br#"{"event_id":"E1","event":{"type":"app_mention","text":"hi"}}"#[..],
        ] {
            assert!(matches!(parse_event(body, &triggers()), Err(SlackError::NotActionable)));
        }
    }

    #[test]
    fn test_percent_decode_handles_plus_and_escapes() {
        assert_eq!(percent_decode("a+b"), "a b");
        assert_eq!(percent_decode("%2Fcogmint"), "/cogmint");
        assert_eq!(percent_decode("100%25"), "100%");
        assert_eq!(percent_decode("plain"), "plain");
    }

    // -------------------------------- replies -------------------------------

    #[test]
    fn test_reply_posts_into_the_thread() {
        let json = reply_body("Started job x in worktree y.", Some("1700000000.1"));
        assert!(json.contains("Started job x"));
        assert!(json.contains("1700000000.1"));
        let without = reply_body("hello", None);
        assert!(without.contains("hello"));
    }

    #[test]
    fn test_verify_then_parse_in_one_step() {
        let body = br#"{"event_id":"e1","event":{"type":"app_mention","channel":"C123","user":"U9","text":"hi"}}"#;
        let now = 1_700_000_000;
        let sig = sign(SECRET, now - 5, body);
        let parsed = handle_event(SECRET, &headers(now - 5, &sig), body, now, &triggers()).unwrap().unwrap();
        assert_eq!(parsed.instruction, "hi");

        // a bad signature never reaches the parser
        let bad = vec![
            ("x-slack-signature".to_string(), "v0=00".to_string()),
            ("x-slack-request-timestamp".to_string(), now.to_string()),
        ];
        assert!(matches!(
            handle_event(SECRET, &bad, body, now, &triggers()),
            Err(SlackError::SignatureMismatch)
        ));
    }
}