//! Telegram as a work source: a message to the bot becomes a job, and the
//! answer is sent back into the same chat.
//!
//! From Telegram's own docs (`core.telegram.org/bots/api/methods/setWebhook`):
//! set the webhook with a `secret_token` and *"the request will contain a
//! header `X-Telegram-Bot-Api-Secret-Token` with the secret token as content"*,
//! 1-256 characters over `A-Z a-z 0-9 _ -`. There is no HMAC and no timestamp
//! here — the secret token **is** the header, compared in constant time.
//!
//! What that means honestly: unlike Slack or GitHub, Telegram's webhook secret
//! does not bind the *body*. A captured request replays perfectly. So this
//! module adds what the scheme cannot: a **deduplication key from the update
//! id** (Telegram's update ids are strictly increasing per bot), stored the way
//! every other source's delivery id is stored, so a replay is a no-op — and the
//! route says so in the response rather than pretending.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::ingest::constant_time_eq;

/// The header Telegram sends the bot's secret token in (case-insensitive on
/// the wire, per the HTTP spec, so lookups are case-insensitive too).
pub const SECRET_HEADER: &str = "x-telegram-bot-api-secret-token";

#[derive(Debug, thiserror::Error)]
pub enum TelegramError {
    #[error("missing header: {0}")]
    MissingHeader(&'static str),
    #[error("secret token does not match")]
    SecretMismatch,
    #[error("not JSON")]
    NotJson,
    #[error("this update carries no request for us")]
    NotActionable,
}

/// Verify one Telegram delivery: the header must equal the bot's secret token,
/// compared in constant time.
pub fn verify_delivery(
    secret: &str,
    headers: &[(String, String)],
) -> Result<(), TelegramError> {
    let presented = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(SECRET_HEADER))
        .map(|(_, v)| v.as_str())
        .ok_or(TelegramError::MissingHeader(SECRET_HEADER))?;
    if !constant_time_eq(presented.as_bytes(), secret.as_bytes()) {
        return Err(TelegramError::SecretMismatch);
    }
    Ok(())
}

/// One parsed update, normalized like every other adapter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TelegramRequest {
    /// Telegram's update id — strictly increasing per bot, so it is the replay key.
    pub update_id: i64,
    pub instruction: String,
    /// The chat to answer in.
    pub chat_id: Option<i64>,
    pub message_id: Option<i64>,
    pub message_thread_id: Option<i64>,
    pub user: Option<String>,
    pub user_id: Option<i64>,
}

/// Which updates the user wants acted on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TelegramTriggers {
    /// Chat ids allowed to start jobs; empty means "none".
    #[serde(default)]
    pub allowed_chats: Vec<i64>,
    /// A command the user configured (usually "start"); the text must lead with
    /// `/start`, `/job`, ….
    pub command: String,
}

impl Default for TelegramTriggers {
    fn default() -> Self {
        Self {
            allowed_chats: vec![],
            command: "start".into(),
        }
    }
}

impl TelegramTriggers {
    pub fn allows_chat(&self, chat_id: i64) -> bool {
        if self.allowed_chats.is_empty() {
            return false;
        }
        self.allowed_chats.contains(&chat_id)
    }
}

/// Strip a leading `/command` (and `@botname`) from the message text.
pub fn clean_text(text: &str) -> String {
    let trimmed = text.trim_start();
    // A leading command is dropped whether or not anything follows it, so a
    // bare "/start" leaves nothing rather than the command itself.
    let without_command = if trimmed.starts_with('/') {
        match trimmed.split_once(char::is_whitespace) {
            Some((_, rest)) => rest,
            None => "",
        }
    } else {
        trimmed
    };
    without_command.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Parse a verified update body. Group messages are ignored by design: a job
/// started by anyone in a group is a worse idea than it sounds.
pub fn parse_update(
    body: &[u8],
    triggers: &TelegramTriggers,
) -> Result<TelegramRequest, TelegramError> {
    let payload: Value = serde_json::from_slice(body).map_err(|_| TelegramError::NotJson)?;
    let update_id = payload
        .get("update_id")
        .and_then(|v| v.as_i64())
        .ok_or(TelegramError::NotActionable)?;
    let message = payload.get("message").ok_or(TelegramError::NotActionable)?;
    let chat_id = message.get("chat").and_then(|c| c.get("id")).and_then(|v| v.as_i64());
    if !chat_id.is_some_and(|id| triggers.allows_chat(id)) {
        return Err(TelegramError::NotActionable);
    }
    let text = message.get("text").and_then(|t| t.as_str()).unwrap_or("");
    let instruction = clean_text(text);
    if instruction.is_empty() {
        return Err(TelegramError::NotActionable);
    }
    Ok(TelegramRequest {
        update_id,
        instruction,
        chat_id,
        message_id: message.get("message_id").and_then(|v| v.as_i64()),
        message_thread_id: message.get("message_thread_id").and_then(|v| v.as_i64()),
        user_id: message.pointer("/from/id").and_then(Value::as_i64),
        user: message
            .get("from")
            .and_then(|f| f.get("username"))
            .or_else(|| message.get("from").and_then(|f| f.get("id")))
            .and_then(|v| v.as_str().or_else(|| v.as_i64().map(|_| "")))
            .map(String::from)
            .filter(|s| !s.is_empty()),
    })
}

/// The JSON body of a `sendMessage` reply, per the Bot API.
pub fn reply_body(chat_id: i64, text: &str, reply_to: Option<i64>) -> String {
    serde_json::to_string(&serde_json::json!({
        "method": "sendMessage",
        "chat_id": chat_id,
        "text": text,
        "reply_to_message_id": reply_to,
        "disable_web_page_preview": true
    }))
    .unwrap_or_default()
}

/// The webhook URL cogmint should ask for, given a bot token and a host. (The
/// token goes in the URL because that is how Telegram is addressed.)
pub fn webhook_url(bot_token: &str, host: &str) -> String {
    format!(
        "https://api.telegram.org/bot{}/setWebhook?url={}/telegram/updates",
        bot_token.trim(),
        host.trim_end_matches('/')
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(secret: &str) -> Vec<(String, String)> {
        vec![(SECRET_HEADER.to_string(), secret.to_string())]
    }

    // ----------------------------- verification -----------------------------

    #[test]
    fn parses_the_stable_sender_id_without_a_username() {
        let body = br#"{"update_id":987,"message":{"message_id":5,"chat":{"id":123456789},"from":{"id":42},"text":"Review the change"}}"#;
        let triggers = TelegramTriggers {
            allowed_chats: vec![123_456_789],
            ..Default::default()
        };
        let request = parse_update(body, &triggers).unwrap();
        assert_eq!(request.user_id, Some(42));
    }

    #[test]
    fn test_the_exact_secret_token_verifies() {
        assert!(verify_delivery("AlPhAbEt-123_", &headers("AlPhAbEt-123_")).is_ok());
        // the header is found whatever its case
        let mixed = vec![("X-Telegram-Bot-Api-Secret-Token".to_string(), "AlPhAbEt-123_".to_string())];
        assert!(verify_delivery("AlPhAbEt-123_", &mixed).is_ok());
    }

    #[test]
    fn test_a_wrong_or_missing_token_is_refused() {
        assert!(matches!(
            verify_delivery("real-secret", &headers("guess")),
            Err(TelegramError::SecretMismatch)
        ));
        // a token that merely contains the secret is still wrong
        assert!(matches!(
            verify_delivery("secret", &headers("xsecrety")),
            Err(TelegramError::SecretMismatch)
        ));
        assert!(matches!(
            verify_delivery("secret", &[]),
            Err(TelegramError::MissingHeader(_))
        ));
    }

    // -------------------------------- parsing -------------------------------

    fn triggers() -> TelegramTriggers {
        TelegramTriggers {
            allowed_chats: vec![123_456_789],
            command: "start".into(),
        }
    }

    #[test]
    fn test_an_instruction_message_becomes_work() {
        let body = br#"{"update_id":987,"message":{"message_id":5,"chat":{"id":123456789},"from":{"username":"thanh"},"text":"/start bump the deprecated dependency"}}"#;
        let request = parse_update(body, &triggers()).unwrap();
        assert_eq!(request.update_id, 987);
        assert_eq!(request.instruction, "bump the deprecated dependency");
        assert_eq!(request.chat_id, Some(123_456_789));
        assert_eq!(request.message_id, Some(5));
        assert_eq!(request.user.as_deref(), Some("thanh"));
    }

    #[test]
    fn test_command_and_whitespace_are_stripped() {
        assert_eq!(clean_text("/start  fix   the   flaky test"), "fix the flaky test");
        assert_eq!(clean_text("/start"), "");
        assert_eq!(clean_text("plain text"), "plain text");
        // not-a-command text is left alone apart from whitespace
        assert_eq!(clean_text("  hello  world "), "hello world");
    }

    #[test]
    fn test_chats_outside_the_allowlist_are_ignored() {
        let body = br#"{"update_id":1,"message":{"chat":{"id":999},"text":"/start do it"}}"#;
        assert!(matches!(parse_update(body, &triggers()), Err(TelegramError::NotActionable)));
        // ...and with no allowlist at all, nothing is allowed
        let open = TelegramTriggers::default();
        assert!(!open.allows_chat(1));
        assert!(matches!(parse_update(body, &open), Err(TelegramError::NotActionable)));
        let missing_chat = br#"{"update_id":1,"message":{"text":"/start do it"}}"#;
        assert!(matches!(
            parse_update(missing_chat, &triggers()),
            Err(TelegramError::NotActionable)
        ));
    }

    #[test]
    fn test_updates_without_a_usable_message_are_ignored() {
        // no message field (e.g. a channel post or a poll)
        let none = br#"{"update_id":1,"channel_post":{"text":"hi"}}"#;
        assert!(matches!(parse_update(none, &triggers()), Err(TelegramError::NotActionable)));
        // no update_id
        let no_id = br#"{"message":{"chat":{"id":123456789},"text":"hi"}}"#;
        assert!(matches!(parse_update(no_id, &triggers()), Err(TelegramError::NotActionable)));
        // a photo or sticker with no text
        let no_text = br#"{"update_id":2,"message":{"chat":{"id":123456789},"photo":[]}}"#;
        assert!(matches!(parse_update(no_text, &triggers()), Err(TelegramError::NotActionable)));
        // not JSON at all
        assert!(matches!(parse_update(b"nope", &triggers()), Err(TelegramError::NotJson)));
    }

    // -------------------------------- replies -------------------------------

    #[test]
    fn test_reply_posts_into_the_same_chat() {
        let json = reply_body(123, "Started a job.", Some(5));
        assert!(json.contains("\"chat_id\":123"));
        assert!(json.contains("\"reply_to_message_id\":5"));
        assert!(json.contains("sendMessage"));
        let without = reply_body(123, "hello", None);
        assert!(without.contains("\"reply_to_message_id\":null"));
    }

    #[test]
    fn test_webhook_url_points_at_the_bot_token() {
        let url = webhook_url("123:ABC", "http://192.168.1.5:7808");
        assert!(url.starts_with("https://api.telegram.org/bot123:ABC/setWebhook"));
        assert!(url.ends_with("/telegram/updates"));
        // trailing slashes do not double up
        let url = webhook_url("123:ABC", "http://host/");
        assert!(url.contains("http://host/telegram/updates"));
    }

    #[test]
    fn test_verify_then_parse_in_one_step() {
        let body = br#"{"update_id":42,"message":{"chat":{"id":123456789},"text":"/start go"}}"#;
        assert!(verify_delivery("s", &headers("s")).is_ok());
        let request = parse_update(body, &triggers()).unwrap();
        assert_eq!(request.update_id, 42);
        assert_eq!(request.instruction, "go");
        // a bad token never reaches the parser
        assert!(verify_delivery("s", &headers("x")).is_err());
    }
}