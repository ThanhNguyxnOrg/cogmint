//! Discord as an inbound source: a slash command or a message component becomes
//! a job, and the answer is the interaction response itself — the same HTTP
//! request, answered inline, which is how Discord's own examples do it.
//!
//! Every fact below is read from Discord's own docs, with the URL it came from:
//!
//! - **Two headers carry the verification**: `X-Signature-Ed25519` (a signature)
//!   and `X-Signature-Timestamp` (a timestamp), and *"you **must** validate the
//!   request each time"*. <https://discord.com/developers/docs/interactions/overview>
//! - **What is signed is `timestamp + body`** — the timestamp header's text
//!   concatenated with the raw request body, nothing else. Their three code
//!   examples all show exactly that (`Buffer.from(timestamp + body)`,
//!   `f'{timestamp}{body}'.encode()`, `(timestamp + body).getBytes(UTF_8)`);
//!   the same page also says the response body must be raw bytes, not a
//!   re-serialized one. <https://discord.com/developers/docs/interactions/overview>
//! - **Ed25519, pure (not Ed25519ph), against the app's PUBLIC key**: both the
//!   signature and the key are hex in the examples, and *"Your public key can be
//!   found on your application in the Developer Portal"*. A failed validation
//!   *"should respond with a 401"* — which is what the route does. The same page
//!   warns Discord *"will also perform automated, routine security checks …
//!   including purposefully sending you invalid signatures"*, so a 401 must be
//!   loud and a 200 must mean verified.
//!   <https://discord.com/developers/docs/interactions/overview>
//! - **The PING handshake is `{"type":1}`**: when the Interactions Endpoint URL
//!   is saved, Discord sends a `PING` payload with `type: 1`, and the endpoint
//!   *"is expected to acknowledge the request by returning a `200` response with
//!   a `PONG` payload (which has the same `type: 1`)"*. A valid `Content-Type`
//!   is also required — the listener always answers `application/json`, so that
//!   is already true. <https://discord.com/developers/docs/interactions/overview>
//! - **Interaction types**: `PING` 1, `APPLICATION_COMMAND` 2,
//!   `MESSAGE_COMPONENT` 3, `APPLICATION_COMMAND_AUTOCOMPLETE` 4,
//!   `MODAL_SUBMIT` 5. The interaction object carries `id`, `application_id`,
//!   `type`, `data`, `guild_id`, `channel_id`, `member`, `user`, `token`,
//!   `version` and — for components — `message`, *"the message they were
//!   attached to"*. `member` is sent in a guild and `user` in a DM, and
//!   `member.user` is that member's user object.
//!   <https://discord.com/developers/docs/interactions/receiving-and-responding>
//!   (member: <https://discord.com/developers/docs/resources/guild>)
//! - **`data` for an `APPLICATION_COMMAND`**: `id`, `name`, `type`, `options`
//!   (each `name` + `type` + `value`). **`data` for a `MESSAGE_COMPONENT`**:
//!   `custom_id`, `component_type`, and `values` (*"always present for select
//!   menu components"*). So a select-menu choice is the instruction and a bare
//!   button — which has no `values` — is not one.
//!   <https://discord.com/developers/docs/interactions/receiving-and-responding>
//! - **The reply is an inline interaction response**: *"If you receive
//!   interactions over HTTP, your server can also respond to the received `POST`
//!   request … with a `200` status code … as well as specifying a `type` and
//!   `data`"*, `CHANNEL_MESSAGE_WITH_SOURCE` being type 4 and its callback data
//!   carrying `content`. Their example is literally
//!   `{"type": 4, "data": {"content": "…"}}`. Answering inline also stays inside
//!   the documented *"initial response within 3 seconds"* rule on the same page.
//!   <https://discord.com/developers/docs/interactions/receiving-and-responding>
//! - **`message.author` is a user object** and a **user object has `bot?`** (a
//!   boolean — *"whether the user belongs to an OAuth2 application"*). That is
//!   the signal for ignoring the bot's own messages, the same rule Slack's
//!   adapter applies to its own replies. <https://discord.com/developers/docs/resources/user>
//!   <https://discord.com/developers/docs/resources/message>
//!
//! ## The Ed25519 boundary
//!
//! The crypto is one injected function, `Ed25519Verify`, so this module's
//! parsing is tested without a real key and the signature check stays exactly
//! one call the host chooses. The host's implementation is
//! [`verify_ed25519`], which uses **`ring` 0.17 — already a dependency of this
//! crate (see `Cargo.toml`)**, so no new dependency is added here:
//! `ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, key)`
//! then `.verify(message, signature)` (per
//! <https://docs.rs/ring/0.17.8/ring/signature/>; `new` does *"No validation of
//! `bytes` … until `verify()` is called"*, so a malformed key is a `false`, not
//! a panic).
//!
//! What is deliberately **not** done: Discord's docs define no replay window for
//! `X-Signature-Timestamp` (unlike Slack's documented ±5 minutes), so none is
//! invented here. Replay protection is the interaction id, snowflake-unique per
//! delivery, stored the way every other source's delivery id is stored.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The Ed25519 verifier the security boundary uses: `(public_key, message,
/// signature) -> bool`. Injected, so the adapter is testable without a real key
/// and the crypto stays one swappable call.
pub type Ed25519Verify = fn(&[u8], &[u8], &[u8]) -> bool;

/// Discord's signature header (case-insensitive on the wire, per the HTTP spec,
/// so the lookup is too).
pub const SIGNATURE_HEADER: &str = "x-signature-ed25519";
/// Discord's timestamp header — part of the signed message, not a policy knob.
pub const TIMESTAMP_HEADER: &str = "x-signature-timestamp";

/// Interaction types, as Discord numbers them.
pub const PING: i64 = 1;
pub const APPLICATION_COMMAND: i64 = 2;
pub const MESSAGE_COMPONENT: i64 = 3;

/// Response types this adapter answers with.
pub const PONG: i64 = 1;
pub const CHANNEL_MESSAGE_WITH_SOURCE: i64 = 4;

#[derive(Debug, thiserror::Error)]
pub enum DiscordError {
    #[error("missing header: {0}")]
    MissingHeader(&'static str),
    #[error("signature is not hex")]
    BadSignatureFormat,
    #[error("public key is not hex")]
    BadPublicKey,
    #[error("signature does not match the app's public key")]
    SignatureMismatch,
    #[error("not JSON")]
    NotJson,
    #[error("this interaction carries no request for us")]
    NotActionable,
}

/// The app's public key, hex as the Developer Portal shows it, into bytes.
pub fn parse_public_key(hex: &str) -> Result<Vec<u8>, DiscordError> {
    let key = hex::decode(hex.trim()).map_err(|_| DiscordError::BadPublicKey)?;
    if key.len() != 32 {
        return Err(DiscordError::BadPublicKey);
    }
    Ok(key)
}

/// The exact bytes Discord signs: the timestamp header then the raw body. Kept
/// public so a host-side test can build a delivery without guessing.
pub fn signed_message(timestamp: &str, body: &[u8]) -> Vec<u8> {
    let mut message = Vec::with_capacity(timestamp.len() + body.len());
    message.extend_from_slice(timestamp.as_bytes());
    message.extend_from_slice(body);
    message
}

/// Verify one interaction delivery and return the raw body for the parser. The
/// body must be the exact bytes received — re-serializing JSON would change the
/// signed message and break the signature, exactly as with Slack and Standard
/// Webhooks. A bad signature is a `SignatureMismatch`, which the route answers
/// with a 401 as Discord's docs require.
pub fn verify_delivery(
    verify: Ed25519Verify,
    public_key: &[u8],
    headers: &[(String, String)],
    body: &[u8],
) -> Result<Vec<u8>, DiscordError> {
    let signature_hex = header(headers, SIGNATURE_HEADER)
        .ok_or(DiscordError::MissingHeader(SIGNATURE_HEADER))?;
    let signature = hex::decode(signature_hex.trim())
        .map_err(|_| DiscordError::BadSignatureFormat)?;
    let timestamp = header(headers, TIMESTAMP_HEADER)
        .ok_or(DiscordError::MissingHeader(TIMESTAMP_HEADER))?;
    if !verify(public_key, &signed_message(timestamp, body), &signature) {
        return Err(DiscordError::SignatureMismatch);
    }
    Ok(body.to_vec())
}

/// Case-insensitive header lookup (HTTP/1.1 senders vary the case).
fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

/// The Ed25519 verifier the host injects, built on the `ring` crate that is
/// already a dependency of this app. Pure Ed25519 over the raw 32-byte public
/// key, which is what Discord's hex-encoded key decodes to.
pub fn verify_ed25519(public_key: &[u8], message: &[u8], signature: &[u8]) -> bool {
    use ring::signature::{self, UnparsedPublicKey};
    let key = UnparsedPublicKey::new(&signature::ED25519, public_key);
    key.verify(message, signature).is_ok()
}

/// The body a PING must be answered with: `{"type":1}`, a PONG. Returned only
/// for `type: 1`, so no other interaction can be answered as a handshake — and
/// the route answers it only after the signature verified, so an unsigned
/// request cannot activate the endpoint the way Slack's cannot.
pub fn ping_reply(body: &[u8]) -> Option<&'static str> {
    let payload: Value = serde_json::from_slice(body).ok()?;
    (payload.get("type").and_then(Value::as_i64) == Some(PING)).then_some(PONG_BODY)
}

const PONG_BODY: &str = "{\"type\":1}";

/// One parsed interaction, normalized like every other adapter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscordRequest {
    /// Discord's interaction id — a snowflake, unique per delivery, so it is the
    /// replay key (the same role Slack's event id plays).
    pub interaction_id: String,
    /// "slash_command" | "message_component".
    pub kind: String,
    pub instruction: String,
    pub channel: Option<String>,
    pub user: Option<String>,
    /// The interaction token: where an answer goes, per Discord's callback docs.
    pub token: Option<String>,
}

/// Which interactions the user wants acted on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscordTriggers {
    /// `/cogmint …` slash commands.
    pub slash_commands: bool,
    /// A select-menu choice on a message component.
    pub message_components: bool,
    /// Channels allowed to start jobs; empty means "none".
    #[serde(default)]
    pub allowed_channels: Vec<String>,
    /// The slash command name (usually "cogmint").
    pub command: String,
}

impl Default for DiscordTriggers {
    fn default() -> Self {
        Self {
            slash_commands: true,
            message_components: true,
            allowed_channels: vec![],
            command: "cogmint".into(),
        }
    }
}

impl DiscordTriggers {
    pub fn allows_channel(&self, channel: &str) -> bool {
        if self.allowed_channels.is_empty() {
            return false;
        }
        self.allowed_channels.iter().any(|c| c == channel)
    }
}

/// Parse a verified interaction body into a request. Returns `NotActionable`
/// for anything the user has not asked for — a PING, a kind that is switched
/// off, a channel nobody allowlisted, a command by another name, an interaction
/// with nothing to say, and the bot's own messages, which is what keeps a reply
/// from starting another job.
pub fn parse_interaction(
    body: &[u8],
    triggers: &DiscordTriggers,
) -> Result<DiscordRequest, DiscordError> {
    let payload: Value = serde_json::from_slice(body).map_err(|_| DiscordError::NotJson)?;
    let interaction_id = payload
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.trim().is_empty())
        .ok_or(DiscordError::NotActionable)?
        .to_string();
    let interaction_type = payload
        .get("type")
        .and_then(Value::as_i64)
        .ok_or(DiscordError::NotActionable)?;
    // The PING is the endpoint's handshake; the route answers it, it is not work.
    if interaction_type == PING {
        return Err(DiscordError::NotActionable);
    }
    // The bot never feeds itself, as with Slack's own replies: a bot user
    // invoking us, or a component on a message a bot authored.
    if invoked_by_bot(&payload) || attached_to_bot_message(&payload) {
        return Err(DiscordError::NotActionable);
    }

    let channel = payload
        .get("channel_id")
        .and_then(Value::as_str)
        .map(String::from);
    if !channel.as_deref().is_some_and(|ch| triggers.allows_channel(ch)) {
        return Err(DiscordError::NotActionable);
    }

    // `data` is present on every application command and message component
    // interaction, and only those.
    let data = payload.get("data").ok_or(DiscordError::NotActionable)?;
    let (kind, instruction) = match interaction_type {
        APPLICATION_COMMAND if triggers.slash_commands => {
            let name = data.get("name").and_then(Value::as_str).unwrap_or("");
            if !name.eq_ignore_ascii_case(&triggers.command) {
                return Err(DiscordError::NotActionable);
            }
            ("slash_command", option_values(data))
        }
        MESSAGE_COMPONENT if triggers.message_components => {
            // `values` is documented as always present for select menus; a bare
            // button has only a custom_id, and no instruction to give.
            ("message_component", component_values(data))
        }
        _ => return Err(DiscordError::NotActionable),
    };
    if instruction.is_empty() {
        return Err(DiscordError::NotActionable);
    }

    Ok(DiscordRequest {
        interaction_id,
        kind: kind.into(),
        instruction,
        channel,
        user: invoking_user_id(&payload),
        token: payload
            .get("token")
            .and_then(Value::as_str)
            .map(String::from),
    })
}

/// The invoking user's id: `member.user.id` in a guild, `user.id` in a DM.
fn invoking_user_id(payload: &Value) -> Option<String> {
    invoking_user(payload)
        .and_then(|user| user.get("id"))
        .and_then(Value::as_str)
        .map(String::from)
}

/// The invoking user object, whichever of the two places Discord puts it.
fn invoking_user(payload: &Value) -> Option<&Value> {
    payload
        .get("member")
        .and_then(|m| m.get("user"))
        .or_else(|| payload.get("user"))
}

fn invoked_by_bot(payload: &Value) -> bool {
    invoking_user(payload)
        .and_then(|user| user.get("bot"))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

/// A message component arrives with the message it was attached to; a bot's own
/// message is not a request from a person.
fn attached_to_bot_message(payload: &Value) -> bool {
    payload
        .get("message")
        .and_then(|m| m.get("author"))
        .and_then(|a| a.get("bot"))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

/// The option values of a slash command, in order, one instruction.
fn option_values(data: &Value) -> String {
    let Some(options) = data.get("options").and_then(Value::as_array) else {
        return String::new();
    };
    join_values(options.iter().filter_map(|o| o.get("value")))
}

/// The selected values of a message component, one instruction.
fn component_values(data: &Value) -> String {
    let Some(values) = data.get("values").and_then(Value::as_array) else {
        return String::new();
    };
    join_values(values.iter())
}

fn join_values<'a>(values: impl Iterator<Item = &'a Value>) -> String {
    values
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// The inline interaction response: type 4, `CHANNEL_MESSAGE_WITH_SOURCE`, with
/// the answer in `data.content`. That is the body the route writes back onto
/// Discord's own POST.
pub fn reply_body(text: &str) -> String {
    serde_json::to_string(&serde_json::json!({
        "type": CHANNEL_MESSAGE_WITH_SOURCE,
        "data": { "content": text, "flags": 64 }
    }))
    .unwrap_or_default()
}

/// Verify-then-parse in one step, so a caller cannot forget the order. The
/// PING handshake is the caller's to answer, exactly as Slack's challenge is.
pub fn handle_interaction(
    verify: Ed25519Verify,
    public_key: &[u8],
    headers: &[(String, String)],
    body: &[u8],
    triggers: &DiscordTriggers,
) -> Result<Result<DiscordRequest, DiscordError>, DiscordError> {
    let verified = verify_delivery(verify, public_key, headers, body)?;
    Ok(parse_interaction(&verified, triggers))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(timestamp: &str, signature: &str) -> Vec<(String, String)> {
        vec![
            (SIGNATURE_HEADER.to_string(), signature.to_string()),
            (TIMESTAMP_HEADER.to_string(), timestamp.to_string()),
        ]
    }

    type RecordedSignature = (Vec<u8>, Vec<u8>, Vec<u8>);

    thread_local! {
        /// What the stub verifier was last handed, so the test can assert the
        /// exact bytes the adapter signed over.
        static RECORDED: std::cell::RefCell<Option<RecordedSignature>> =
            const { std::cell::RefCell::new(None) };
    }

    fn stub_true(public_key: &[u8], message: &[u8], signature: &[u8]) -> bool {
        RECORDED.with(|cell| {
            *cell.borrow_mut() =
                Some((public_key.to_vec(), message.to_vec(), signature.to_vec()));
        });
        true
    }

    fn stub_false(_public_key: &[u8], _message: &[u8], _signature: &[u8]) -> bool {
        false
    }

    fn recorded() -> RecordedSignature {
        RECORDED
            .with(|cell| cell.borrow().clone())
            .expect("the stub was never called")
    }

    const KEY: &[u8] = b"a-32-byte-public-key-aaaaaaaaaa";
    const SIG: &str = "a1b2c3";

    fn triggers() -> DiscordTriggers {
        DiscordTriggers {
            allowed_channels: vec!["C123".into()],
            command: "cogmint".into(),
            ..Default::default()
        }
    }

    // ----------------------------- verification -----------------------------

    #[test]
    fn test_a_correctly_signed_interaction_verifies() {
        let body = br#"{"id":"9","type":2,"token":"t","data":{"name":"cogmint"}}"#;
        let verified =
            verify_delivery(stub_true, KEY, &headers("1700000000", SIG), body).unwrap();
        assert_eq!(verified, body);
        // the verifier saw the app's key, the timestamp+body, and the signature
        assert_eq!(recorded().0, KEY);
        assert_eq!(recorded().2, hex::decode(SIG).unwrap());
    }

    #[test]
    fn test_the_signed_message_is_the_timestamp_then_the_raw_body() {
        let body = br#"{"type":2,"data":{"name":"cogmint"}}"#;
        verify_delivery(stub_true, KEY, &headers("1700000000", SIG), body).unwrap();
        let (_, message, _) = recorded();
        // exactly Discord's documented `timestamp + body`, nothing else
        let mut expected = b"1700000000".to_vec();
        expected.extend_from_slice(body);
        assert_eq!(message, expected);
        // and the helper the host can build a delivery with agrees
        assert_eq!(message, signed_message("1700000000", body));
    }

    #[test]
    fn test_a_bad_signature_or_missing_header_is_refused() {
        let body = b"{}";
        // the verifier said no
        assert!(matches!(
            verify_delivery(stub_false, KEY, &headers("1700000000", SIG), body),
            Err(DiscordError::SignatureMismatch)
        ));
        // a missing signature header is not a signature
        let no_sig = vec![(TIMESTAMP_HEADER.to_string(), "1700000000".to_string())];
        assert!(matches!(
            verify_delivery(stub_true, KEY, &no_sig, body),
            Err(DiscordError::MissingHeader(SIGNATURE_HEADER))
        ));
        // ...and a missing timestamp is not a signed message either
        let no_ts = vec![(SIGNATURE_HEADER.to_string(), SIG.to_string())];
        assert!(matches!(
            verify_delivery(stub_true, KEY, &no_ts, body),
            Err(DiscordError::MissingHeader(TIMESTAMP_HEADER))
        ));
        // a non-hex signature is a format error, not a mismatch
        assert!(matches!(
            verify_delivery(stub_true, KEY, &headers("1700000000", "not-hex!"), body),
            Err(DiscordError::BadSignatureFormat)
        ));
        // the header is found whatever its case
        let mixed = vec![
            ("X-Signature-Ed25519".to_string(), SIG.to_string()),
            ("X-SIGNATURE-TIMESTAMP".to_string(), "1700000000".to_string()),
        ];
        assert!(verify_delivery(stub_true, KEY, &mixed, body).is_ok());
    }

    #[test]
    fn test_the_public_key_is_hex_from_the_developer_portal() {
        let key = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        assert_eq!(parse_public_key(key).unwrap().len(), 32);
        // whatever case, and trimmed
        assert_eq!(parse_public_key(&key.to_uppercase()).unwrap(), parse_public_key(key).unwrap());
        // a non-hex key is a config error, not silently empty
        assert!(matches!(parse_public_key("not a key"), Err(DiscordError::BadPublicKey)));
        assert!(matches!(parse_public_key(""), Err(DiscordError::BadPublicKey)));
        assert!(matches!(parse_public_key("01"), Err(DiscordError::BadPublicKey)));
    }

    #[test]
    fn test_the_ring_verifier_verifies_a_real_signature() {
        // The host's verifier, on a real Ed25519 key pair: the same message
        // Discord documents, signed and checked without a stub in sight.
        use ring::signature::{self, KeyPair};
        let rng = ring::rand::SystemRandom::new();
        let pkcs8 = signature::Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
        let key_pair = signature::Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
        let public_key = key_pair.public_key().as_ref().to_vec();
        let body = br#"{"id":"1","type":2,"token":"t","data":{"name":"cogmint"}}"#;
        let message = signed_message("1700000000", body);
        let sig = key_pair.sign(&message);

        let headers = headers(
            "1700000000",
            &hex::encode(sig.as_ref()),
        );
        assert!(verify_delivery(verify_ed25519, &public_key, &headers, body).is_ok());

        // the same request, re-signed over a different body, is refused
        assert!(matches!(
            verify_delivery(verify_ed25519, &public_key, &headers, b"{}"),
            Err(DiscordError::SignatureMismatch)
        ));
        // a malformed key is a refusal, never a panic
        assert!(!verify_ed25519(b"short", &message, sig.as_ref()));
    }

    // ------------------------------- handshake -------------------------------

    #[test]
    fn test_the_ping_handshake_is_a_pong() {
        assert_eq!(ping_reply(br#"{"type":1}"#), Some("{\"type\":1}"));
        // Discord's PING carries an application_id too; it is still a PING
        assert_eq!(
            ping_reply(br#"{"application_id":"123","type":1,"token":"x"}"#),
            Some("{\"type\":1}")
        );
        // anything else is not a handshake
        assert_eq!(ping_reply(br#"{"type":2}"#), None);
        assert_eq!(ping_reply(b"not json"), None);
    }

    // -------------------------------- parsing -------------------------------

    #[test]
    fn test_a_slash_command_becomes_an_instruction() {
        let body = br#"{"id":"111","application_id":"222","type":2,"channel_id":"C123","token":"tok-1","member":{"user":{"id":"U9","bot":false}},"data":{"id":"333","name":"cogmint","type":1,"options":[{"name":"instruction","type":3,"value":"bump the deprecated dependency"}]}}"#;
        let request = parse_interaction(body, &triggers()).unwrap();
        assert_eq!(request.interaction_id, "111");
        assert_eq!(request.kind, "slash_command");
        assert_eq!(request.instruction, "bump the deprecated dependency");
        assert_eq!(request.channel.as_deref(), Some("C123"));
        assert_eq!(request.user.as_deref(), Some("U9"));
        assert_eq!(request.token.as_deref(), Some("tok-1"));
    }

    #[test]
    fn test_a_message_component_becomes_an_instruction() {
        let body = br#"{"id":"112","type":3,"channel_id":"C123","token":"tok-2","user":{"id":"U9"},"data":{"custom_id":"work","component_type":3,"values":["review","PR 123"]}}"#;
        let request = parse_interaction(body, &triggers()).unwrap();
        assert_eq!(request.kind, "message_component");
        assert_eq!(request.instruction, "review PR 123");
        // a DM interaction carries the invoking user, not a member
        assert_eq!(request.user.as_deref(), Some("U9"));
    }

    #[test]
    fn test_the_bots_own_messages_never_start_a_job() {
        let bodies: [&[u8]; 3] = [
            // a bot invoking the command (another app, or ourselves)
            br#"{"id":"1","type":2,"channel_id":"C123","member":{"user":{"id":"BOT","bot":true}},"data":{"name":"cogmint","options":[{"name":"instruction","value":"go"}]}}"#,
            // a component on a message the bot itself wrote
            br#"{"id":"2","type":3,"channel_id":"C123","user":{"id":"U9"},"message":{"author":{"id":"BOT","bot":true}},"data":{"custom_id":"work","values":["go"]}}"#,
            // the same in a DM, where the user is top-level
            br#"{"id":"3","type":2,"channel_id":"C123","user":{"id":"BOT","bot":true},"data":{"name":"cogmint","options":[{"name":"instruction","value":"go"}]}}"#,
        ];
        for body in bodies {
            assert!(
                matches!(parse_interaction(body, &triggers()), Err(DiscordError::NotActionable)),
                "the bot must not feed itself: {}",
                String::from_utf8_lossy(body)
            );
        }
    }

    #[test]
    fn test_interactions_the_user_did_not_enable_are_refused() {
        // a kind that is switched off
        let mut off = triggers();
        off.message_components = false;
        let component = br#"{"id":"1","type":3,"channel_id":"C123","data":{"custom_id":"work","values":["go"]}}"#;
        assert!(matches!(parse_interaction(component, &off), Err(DiscordError::NotActionable)));
        // ...and with it on, the same component works
        assert!(parse_interaction(component, &triggers()).is_ok());
        let no_delivery_id = br#"{"type":3,"channel_id":"C123","data":{"values":["go"]}}"#;
        let no_channel = br#"{"id":"1","type":3,"data":{"values":["go"]}}"#;
        for body in [no_delivery_id.as_slice(), no_channel.as_slice()] {
            assert!(matches!(
                parse_interaction(body, &triggers()),
                Err(DiscordError::NotActionable)
            ));
        }

        // a channel nobody allowlisted never gets through
        let other = br#"{"id":"2","type":2,"channel_id":"C_OTHER","data":{"name":"cogmint","options":[{"name":"instruction","value":"go"}]}}"#;
        assert!(matches!(parse_interaction(other, &triggers()), Err(DiscordError::NotActionable)));

        // a command by another name, or with no options at all
        let wrong_name = br#"{"id":"3","type":2,"channel_id":"C123","data":{"name":"deploy","options":[{"name":"instruction","value":"go"}]}}"#;
        assert!(matches!(parse_interaction(wrong_name, &triggers()), Err(DiscordError::NotActionable)));
        let no_options = br#"{"id":"4","type":2,"channel_id":"C123","data":{"name":"cogmint"}}"#;
        assert!(matches!(parse_interaction(no_options, &triggers()), Err(DiscordError::NotActionable)));

        // a bare button carries no `values`, so there is no instruction
        let button = br#"{"id":"5","type":3,"channel_id":"C123","data":{"custom_id":"approve","component_type":2}}"#;
        assert!(matches!(parse_interaction(button, &triggers()), Err(DiscordError::NotActionable)));

        // interaction types we do not act on
        for kind in [br#"{"id":"6","type":4,"channel_id":"C123"}"#.as_slice(), br#"{"id":"7","type":5,"channel_id":"C123"}"#.as_slice()] {
            assert!(matches!(parse_interaction(kind, &triggers()), Err(DiscordError::NotActionable)));
        }

        // the PING is a handshake, never work
        let ping = br#"{"id":"8","type":1,"channel_id":"C123"}"#;
        assert!(matches!(parse_interaction(ping, &triggers()), Err(DiscordError::NotActionable)));

        // no allowlist at all, nothing is allowed — the same rule as Slack
        let open = DiscordTriggers::default();
        assert!(!open.allows_channel("C123"));
        assert!(matches!(parse_interaction(component, &open), Err(DiscordError::NotActionable)));

        // and not JSON
        assert!(matches!(parse_interaction(b"nope", &triggers()), Err(DiscordError::NotJson)));
    }

    #[test]
    fn test_option_values_are_joined_in_order_and_trimmed() {
        let data: Value = serde_json::from_str(
            r#"{"options":[{"name":"a","value":" fix "},{"name":"b","value":"the flaky test"}]}"#,
        )
        .unwrap();
        assert_eq!(option_values(&data), "fix the flaky test");
        // an empty option is dropped rather than becoming a gap
        let data: Value = serde_json::from_str(r#"{"options":[{"name":"a","value":""}]}"#).unwrap();
        assert_eq!(option_values(&data), "");
        // a non-string option value (an integer, say) is skipped, not guessed at
        let data: Value = serde_json::from_str(r#"{"options":[{"name":"a","value":7}]}"#).unwrap();
        assert_eq!(option_values(&data), "");
    }

    // -------------------------------- replies -------------------------------

    #[test]
    fn test_the_reply_is_a_channel_message_with_source() {
        let json = reply_body("Started a job.");
        assert!(json.contains("\"type\":4"));
        assert!(json.contains("\"content\":\"Started a job.\""));
        // it is an inline interaction response, not a callback POST
        assert!(json.contains("\"data\""));
        let parsed: Value = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed["type"], serde_json::json!(CHANNEL_MESSAGE_WITH_SOURCE));
        assert_eq!(parsed["data"]["content"], serde_json::json!("Started a job."));
    }

    #[test]
    fn test_verify_then_parse_in_one_step() {
        let body = br#"{"id":"1","type":2,"channel_id":"C123","token":"t","data":{"name":"cogmint","options":[{"name":"instruction","value":"go"}]}}"#;
        let request = handle_interaction(stub_true, KEY, &headers("1700000000", SIG), body, &triggers())
            .unwrap()
            .unwrap();
        assert_eq!(request.instruction, "go");
        // a bad signature never reaches the parser
        assert!(matches!(
            handle_interaction(stub_false, KEY, &headers("1700000000", SIG), body, &triggers()),
            Err(DiscordError::SignatureMismatch)
        ));
    }

    #[test]
    fn test_default_triggers_are_conservative() {
        let triggers = DiscordTriggers::default();
        assert!(triggers.slash_commands);
        assert!(triggers.message_components);
        assert_eq!(triggers.command, "cogmint");
        assert!(triggers.allowed_channels.is_empty(), "no allowlist means nothing may act");
    }
}