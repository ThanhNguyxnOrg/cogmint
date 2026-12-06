//! The reply path: cogmint accepts work from Slack, Telegram, GitHub and Discord, and
//! this is the half that answers back in the thread the request came from.
//!
//! Every wire fact below comes from the provider's own documentation, with the
//! URL it was read from. Nothing here is guessed:
//!
//! - **Slack — `chat.postMessage`** (`https://docs.slack.dev/reference/methods/chat.postMessage`):
//!   `POST https://slack.com/api/chat.postMessage` with a JSON body (Slack has
//!   accepted `application/json` on write methods since October 2017).
//!   Documented arguments we send: `channel` (required), `text`, `thread_ts`
//!   (*"Provide another message's `ts` value to make this message a reply"*),
//!   and `unfurl_links` (boolean; *"Pass false to prevent app links from
//!   unfurling"* — a job summary is not worth unfurling). The response carries
//!   `ok`, which Slack says callers **must** check.
//! - **Slack — auth** (`https://docs.slack.dev/authentication/installing-with-oauth/`,
//!   "Using tokens"): *"The best way to communicate your access tokens — also
//!   known as bearer tokens — to Slack is by presenting them in a request's
//!   `Authorization` HTTP header where the full value, including `Bearer`, is
//!   case-sensitive. This approach is required when using `application/json`
//!   with a write method."* So the header is `Authorization: Bearer xoxb-…`,
//!   and the token is the app's **bot** token (`token_type: "bot"` in
//!   `oauth.v2.access`), which needs the `chat:write` scope.
//! - **Telegram — `sendMessage`** (`https://core.telegram.org/bots/api/methods/sendmessage.md`):
//!   `POST https://api.telegram.org/bot<token>/sendMessage` (the request form is
//!   documented at `https://core.telegram.org/bots/api#making-requests`).
//!   Documented parameters we send: `chat_id` (integer), `text` (required,
//!   1-4096 characters). The token is **in the URL**, so there is no
//!   `Authorization` header to render for this provider.
//!   - On the reply target: the parameter this module sends as `reply_parameters`
//!     (type `ReplyParameters`, `https://core.telegram.org/bots/api/types/replyparameters.md`,
//!     field `message_id`). **`reply_to_message_id` is not used here**: the Bot
//!     API 7.0 "Replies 2.0" changelog entry
//!     (`https://core.telegram.org/bots/api-changelog`) says the class
//!     `ReplyParameters` *"replaced parameters `reply_to_message_id` and
//!     `allow_sending_without_reply` in the methods … `sendMessage` … with the
//!     field `reply_parameters`"*, and the current `sendMessage` table lists no
//!     `reply_to_message_id`. When the incoming message has a topic ID,
//!     `message_thread_id` keeps the reply inside that topic.
//!   - Telegram's response *"always has a Boolean field `ok`"*, so a 200 with
//!     `ok: false` is a failure and is reported as one.
//! - **GitHub — create an issue comment**
//!   (`https://docs.github.com/en/rest/issues/comments`, "Create an issue
//!   comment"): `POST /repos/{owner}/{repo}/issues/{issue_number}/comments`
//!   against `https://api.github.com`, with the JSON body parameter `body`
//!   (the comment's contents) and — per the same page's *"About issue and pull
//!   request comments"* note — the standard headers
//!   `Authorization: Bearer <YOUR-TOKEN>` and `Accept: application/vnd.github+json`.
//!   Success is **201 Created**; no `ok` field exists, so the status is the check.
//! - Slack slash commands use their signed `response_url`, available for 30
//!   minutes (`https://docs.slack.dev/interactivity/handling-user-interaction/`).
//! - Discord acknowledges interactions on intake, then uses Create Followup
//!   Message with the interaction token, valid for 15 minutes
//!   (`https://docs.discord.com/developers/interactions/receiving-and-responding`).
//!
//! Both Slack's and Telegram's token-bearing requests are made with a timeout,
//! the way `usage::pricing::refresh_pricing_file` builds its client: one more
//! dependency-free HTTP shape, consistent with the rest of the crate.

use serde_json::json;

use crate::adapters::github::GitHubRequest;
use crate::adapters::github_app::GitHubApp;
use crate::adapters::slack::SlackRequest;
use crate::adapters::telegram::TelegramRequest;
use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::ingest::store::WebhookDelivery;

/// Slack's `chat.postMessage` endpoint.
pub const SLACK_POST_MESSAGE_URL: &str = "https://slack.com/api/chat.postMessage";
/// Telegram's Bot API root; the bot token is addressed inside it.
pub const TELEGRAM_API_ROOT: &str = "https://api.telegram.org";
/// GitHub's REST root.
pub const GITHUB_API_ROOT: &str = "https://api.github.com";

/// Slack's own advice: *"For best results, limit the `text` field to 4,000
/// characters."* (`chat.postMessage` docs).
pub const SLACK_TEXT_LIMIT: usize = 4_000;
/// Telegram's documented limit for `sendMessage`'s `text`: *"1-4096 characters"*.
pub const TELEGRAM_TEXT_LIMIT: usize = 4_096;

/// Where a result belongs: the thread the request came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReplyTarget {
    /// A Slack channel plus the message `ts` that makes the post a reply.
    Slack {
        channel: String,
        thread_ts: Option<String>,
    },
    SlackCommand {
        response_url: reqwest::Url,
    },
    /// A Telegram chat plus the message to answer.
    Telegram {
        chat_id: i64,
        message_id: Option<i64>,
        message_thread_id: Option<i64>,
    },
    /// A GitHub repository (owner/name) and the issue (or pull request) number.
    GitHub {
        repo: String,
        issue_number: u64,
    },
    Discord { application_id: String, interaction_token: String },
}

impl ReplyTarget {
    /// Slash commands only reply to their private callback, never to the channel.
    pub fn from_slack_request(request: &SlackRequest, body: &[u8]) -> Option<Self> {
        if request.kind == "slash_command" {
            let response_url = crate::adapters::slack::response_url(body)
                .and_then(|url| reqwest::Url::parse(&url).ok())
                .filter(|url| {
                    url.scheme() == "https"
                        && matches!(url.host_str(), Some("hooks.slack.com" | "hooks.slack-gov.com"))
                        && url.port().is_none()
                        && url.username().is_empty()
                        && url.password().is_none()
                        && url.path().starts_with("/commands/")
                })?;
            return Some(Self::SlackCommand { response_url });
        }
        let channel = trimmed(request.channel.as_deref())?;
        let thread_ts = trimmed(request.thread_ts.as_deref())?;
        Some(Self::Slack {
            channel,
            thread_ts: Some(thread_ts),
        })
    }

    /// The chat a Telegram update came from.
    pub fn from_telegram_request(request: &TelegramRequest) -> Option<Self> {
        Some(Self::Telegram {
            chat_id: request.chat_id?,
            message_id: request.message_id,
            message_thread_id: request.message_thread_id,
        })
    }

    /// The issue a GitHub delivery came from. `repo` must be `owner/name` and
    /// the number must be present — a push event has neither, so it has no
    /// thread to answer in.
    pub fn from_github_request(request: &GitHubRequest) -> Option<Self> {
        let repo = repo_parts(request.repo.as_deref())?;
        let issue_number = request.issue_number?;
        Some(Self::GitHub {
            repo,
            issue_number,
        })
    }

    /// The source name this target belongs to, as the intake ledger stores it.
    pub fn source(&self) -> &'static str {
        match self {
            Self::Slack { .. } | Self::SlackCommand { .. } => "slack",
            Self::Telegram { .. } => "telegram",
            Self::GitHub { .. } => "github",
            Self::Discord { .. } => "discord",
        }
    }

    fn uses_reply_token(&self) -> bool {
        !matches!(self, Self::SlackCommand { .. } | Self::Discord { .. })
    }
}

/// One rendered HTTP request: the URL, the `Authorization` value (absent for
/// Telegram, whose token is in the URL) and the JSON body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedReply {
    pub url: String,
    pub authorization: Option<String>,
    pub json_body: String,
}

/// Render the HTTP request for one reply, with no network involved.
///
/// `token` is a parameter because it is part of the request, not just the
/// header: Telegram addresses the bot by putting it in the URL, and Slack and
/// GitHub both key their `Authorization: Bearer …` on it.
pub fn render_reply(
    target: &ReplyTarget,
    text: &str,
    token: &str,
) -> Result<RenderedReply, ReplyError> {
    let token = token.trim();
    if target.uses_reply_token() && token.is_empty() {
        return Err(ReplyError::MissingToken(target.source()));
    }
    let text = text.trim();
    if text.is_empty() {
        return Err(ReplyError::EmptySummary);
    }
    match target {
        ReplyTarget::SlackCommand { response_url } => Ok(RenderedReply {
            url: response_url.to_string(),
            authorization: None,
            json_body: json!({
                "response_type": "ephemeral",
                "text": clamp(text, SLACK_TEXT_LIMIT),
                "unfurl_links": false,
            }).to_string(),
        }),
        ReplyTarget::Slack { channel, thread_ts } => {
            let mut body = json!({
                "channel": channel,
                "text": clamp(text, SLACK_TEXT_LIMIT),
                "mrkdwn": false,
                // A job summary is not worth unfurling links into the channel.
                "unfurl_links": false
            });
            if let Some(ts) = thread_ts {
                body["thread_ts"] = json!(ts);
            }
            Ok(RenderedReply {
                url: SLACK_POST_MESSAGE_URL.to_string(),
                authorization: Some(format!("Bearer {token}")),
                json_body: body.to_string(),
            })
        }
        ReplyTarget::Telegram { chat_id, message_id, message_thread_id } => {
            let mut body = json!({
                "chat_id": chat_id,
                "text": clamp(text, TELEGRAM_TEXT_LIMIT)
            });
            if let Some(id) = message_thread_id {
                body["message_thread_id"] = json!(id);
            }
            if let Some(id) = message_id {
                body["reply_parameters"] = json!({
                    "message_id": id,
                    "allow_sending_without_reply": false
                });
            }
            Ok(RenderedReply {
                url: format!("{TELEGRAM_API_ROOT}/bot{token}/sendMessage"),
                authorization: None,
                json_body: body.to_string(),
            })
        }
        ReplyTarget::GitHub { repo, issue_number } => {
            let repo = repo_parts(Some(repo)).ok_or(ReplyError::NoTarget(target.source()))?;
            Ok(RenderedReply {
                url: format!("{GITHUB_API_ROOT}/repos/{repo}/issues/{issue_number}/comments"),
                authorization: Some(format!("Bearer {token}")),
                json_body: json!({ "body": text }).to_string(),
            })
        }
        ReplyTarget::Discord { application_id, interaction_token } => Ok(RenderedReply {
            url: format!("https://discord.com/api/v10/webhooks/{application_id}/{interaction_token}?wait=true"),
            authorization: None,
            json_body: json!({
                "content": clamp(text, 2_000),
                "flags": 64,
                "allowed_mentions": { "parse": [] }
            }).to_string(),
        }),
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ReplyError {
    #[error("{0} has no reply token configured — add one in the connector's settings")]
    MissingToken(&'static str),
    #[error("this request has nowhere to reply to ({0})")]
    NoTarget(&'static str),
    #[error("no summary to send")]
    EmptySummary,
    #[error("the {0} reply window expired; send a new request to test replies")]
    Expired(&'static str),
    #[error("could not build an HTTP client: {0}")]
    HttpClient(String),
    #[error("the {0} reply could not be sent: {1}")]
    Transport(&'static str, String),
    #[error("{0} refused the reply ({1}): {2}")]
    Refused(&'static str, u16, String),
    #[error("{0} did not confirm delivery ({1}): {2}")]
    Unconfirmed(&'static str, u16, &'static str),
    #[error("no reply path for source {0}")]
    UnsupportedSource(String),
}

/// The client every reply uses: same shape as the pricing refresh, so the app
/// has one HTTP timeout policy rather than two.
pub fn reply_client() -> Result<reqwest::Client, ReplyError> {
    reqwest::Client::builder()
        .user_agent(concat!("Cogmint/", env!("CARGO_PKG_VERSION")))
        .timeout(std::time::Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| ReplyError::HttpClient(e.to_string()))
}

/// Post one reply, then check the answer honestly: a 200 with `ok: false` is
/// a refusal (both Slack and Telegram document an `ok` field; GitHub has none,
/// so its status is the check).
///
/// This takes a `reqwest::Client` rather than the blocking client: the blocking
/// client has no awaitable API, so an `async fn` holding one would block a
/// runtime worker thread for the whole request.
pub async fn send_reply(
    client: &reqwest::Client,
    target: &ReplyTarget,
    text: &str,
    token: &str,
) -> Result<(), ReplyError> {
    let rendered = render_reply(target, text, token)?;
    send_rendered_reply(client, target, rendered).await
}

async fn send_rendered_reply(
    client: &reqwest::Client,
    target: &ReplyTarget,
    rendered: RenderedReply,
) -> Result<(), ReplyError> {
    let provider = target.source();
    let mut request = client.post(&rendered.url);
    if let Some(authorization) = &rendered.authorization {
        request = request.header("Authorization", authorization);
    }
    let response = request
        .header("Content-Type", "application/json")
        .header("Accept", "application/vnd.github+json")
        .body(rendered.json_body)
        .send()
        .await
        .map_err(|e| ReplyError::Transport(provider, e.without_url().to_string()))?;

    let status = response.status();
    let expects_ok = matches!(target, ReplyTarget::Slack { .. } | ReplyTarget::Telegram { .. });
    let slack_message = matches!(target, ReplyTarget::Slack { .. });
    let body = if (status.is_success() && expects_ok) || (slack_message && status.is_client_error()) {
        response.text().await
            .map_err(|e| ReplyError::Transport(provider, e.without_url().to_string()))?
    } else {
        String::new()
    };
    check_reply_response(provider, status, expects_ok, &body)
}

fn check_reply_response(
    provider: &'static str,
    status: reqwest::StatusCode,
    expects_ok: bool,
    body: &str,
) -> Result<(), ReplyError> {
    let slack_message = provider == "slack" && expects_ok;
    let client_rejection = status.is_client_error() && !matches!(status.as_u16(), 408 | 499);
    if !(status.is_success() || slack_message && client_rejection) {
        return if client_rejection {
            Err(ReplyError::Refused(provider, status.as_u16(), "request rejected".into()))
        } else {
            Err(ReplyError::Unconfirmed(provider, status.as_u16(), "unexpected HTTP status"))
        };
    }
    if !expects_ok {
        return Ok(());
    }
    // Slack: "Callers should always check the value of the ok parameter".
    // Telegram: the response "always has a Boolean field ok".
    if let Ok(payload) = serde_json::from_str::<serde_json::Value>(body) {
        if status.is_success() && payload.get("ok").and_then(|v| v.as_bool()) == Some(true) {
            return Ok(());
        }
        if payload.get("ok").and_then(|v| v.as_bool()) == Some(false) {
            let reason = payload
                .get("error")
                .or_else(|| payload.get("description"))
                .and_then(|v| v.as_str())
                .unwrap_or("no reason given");
            if slack_message && !slack_definitely_rejected(reason) {
                return Err(ReplyError::Unconfirmed(
                    provider, status.as_u16(), "Slack did not rule out that it posted the message",
                ));
            }
            return Err(ReplyError::Refused(provider, status.as_u16(), reason.into()));
        }
    }
    if slack_message && status == reqwest::StatusCode::TOO_MANY_REQUESTS {
        return Err(ReplyError::Refused(provider, status.as_u16(), "rate limited".into()));
    }
    Err(ReplyError::Unconfirmed(provider, status.as_u16(), "missing ok confirmation"))
}

fn slack_definitely_rejected(reason: &str) -> bool {
    // chat.postMessage documents errors that may follow a partial success. Only
    // allow resend for documented authentication, validation, limit or policy failures.
    matches!(reason,
        "access_denied" | "accesslimited" | "account_inactive" | "app_access_restricted"
        | "attachment_payload_limit_exceeded" | "cannot_reply_to_message" | "channel_not_found" | "ekm_access_denied"
        | "enterprise_is_restricted" | "invalid_arg_name" | "invalid_arguments" | "invalid_auth"
        | "invalid_blocks" | "invalid_blocks_format" | "invalid_charset" | "invalid_post_type"
        | "is_archived" | "message_limit_exceeded" | "missing_argument" | "missing_post_type"
        | "missing_scope" | "msg_blocks_too_long" | "no_permission" | "no_text"
        | "not_allowed_token_type" | "not_authed" | "not_in_channel" | "rate_limited"
        | "ratelimited" | "restricted_action" | "restricted_action_non_threadable_channel"
        | "restricted_action_read_only_channel" | "restricted_action_thread_locked"
        | "restricted_action_thread_only_channel" | "team_access_not_granted"
        | "token_expired" | "token_revoked" | "too_many_attachments" | "too_many_contact_cards"
        | "two_factor_setup_required"
    )
}

/// The reply tokens, one per connector, exactly as the settings stores keep them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConnectorTokens {
    /// The Slack app's **bot** token (`xoxb-…`, the `chat:write` scope).
    pub slack_bot_token: String,
    /// The Telegram bot token (`123456:ABC-DEF…`).
    pub telegram_bot_token: String,
    /// A GitHub personal access token with `issues: write` on the repo.
    pub github_token: String,
}

impl ConnectorTokens {
    /// The token this target is posted with.
    pub fn token_for(&self, target: &ReplyTarget) -> &str {
        match target {
            ReplyTarget::Slack { .. } => &self.slack_bot_token,
            ReplyTarget::Telegram { .. } => &self.telegram_bot_token,
            ReplyTarget::GitHub { .. } => &self.github_token,
            ReplyTarget::SlackCommand { .. } | ReplyTarget::Discord { .. } => "",
        }
    }
}

/// Load the reply tokens from the settings stores. An empty token simply means
/// "no replies on that connector yet" — the caller decides what that costs.
pub fn load_connector_tokens(db: &Database) -> AppResult<ConnectorTokens> {
    Ok(ConnectorTokens {
        slack_bot_token: db.get_slack_settings()?.bot_token,
        telegram_bot_token: db.get_telegram_settings()?.bot_token,
        github_token: db.get_github_settings()?.token,
    })
}

pub(crate) async fn credentials_for_reply(
    db: &Database,
    app: &super::github_app::GitHubApp,
    delivery: &WebhookDelivery,
    target: &ReplyTarget,
) -> AppResult<ConnectorTokens> {
    let mut tokens = load_connector_tokens(db)?;
    if matches!(target, ReplyTarget::GitHub { .. }) {
        let settings = db.get_github_settings()?;
        tokens.github_token = if settings.app_id.is_empty() {
            settings.token
        } else {
            let id = db.verified_github_body(&delivery.id)?
                .as_deref()
                .and_then(super::github_app::installation_id)
                .ok_or_else(|| AppError::InvalidInput(
                    "Send a verified GitHub App delivery before replying".into(),
                ))?;
            app.installation_token(&settings, id).await?
        };
    }
    Ok(tokens)
}

/// Post a result back into the thread it came from: pick the connector's token,
/// then send. One call for the whole reply path.
pub async fn post_result(
    settings: &ConnectorTokens,
    target: &ReplyTarget,
    summary: &str,
) -> Result<(), ReplyError> {
    send_reply(&reply_client()?, target, summary, settings.token_for(target)).await
}

pub(crate) fn target_for_verified_delivery(
    db: &Database,
    delivery: &WebhookDelivery,
    now: u64,
) -> Result<ReplyTarget, ReplyError> {
    if !delivery.connector {
        return Err(ReplyError::UnsupportedSource(delivery.source.clone()));
    }
    let target = target_from_delivery(db, &delivery.source, &delivery.body)?;
    let lifetime = match &target {
        ReplyTarget::Discord { .. } => 15 * 60,
        ReplyTarget::SlackCommand { .. } => 30 * 60,
        _ => return Ok(target),
    };
    if now.saturating_sub(delivery.timestamp) >= lifetime {
        return Err(ReplyError::Expired(target.source()));
    }
    Ok(target)
}

pub(crate) fn display_delivery_body(delivery: &WebhookDelivery) -> String {
    if !delivery.connector {
        return delivery.body.clone();
    }
    match delivery.source.as_str() {
        "discord" => {
            if let Ok(mut payload) = serde_json::from_str::<serde_json::Value>(&delivery.body) {
                if let Some(obj) = payload.as_object_mut() {
                    obj.remove("token");
                }
                return payload.to_string();
            }
        }
        "slack" if !delivery.body.starts_with('{') => {
            return delivery.body.split('&')
                .filter(|part| !part.split_once('=').is_some_and(|(key, _)| {
                    crate::adapters::slack::percent_decode(key) == "response_url"
                }))
                .collect::<Vec<_>>().join("&");
        }
        _ => {}
    }
    delivery.body.clone()
}

pub(crate) async fn post_delivery_result(
    db: &Database,
    app: &GitHubApp,
    delivery_id: &str,
    target: &ReplyTarget,
    summary: &str,
) -> AppResult<()> {
    let external = |err: ReplyError| AppError::External(err.to_string());
    let delivery = db.find_webhook_delivery(target.source(), delivery_id)?
        .ok_or_else(|| AppError::InvalidInput("Verified connector delivery not found".into()))?;
    if matches!(target, ReplyTarget::SlackCommand { .. })
        && chrono::Utc::now().timestamp().max(0) as u64 >= delivery.timestamp.saturating_add(30 * 60)
    {
        return Err(external(ReplyError::Expired(target.source())));
    }
    let tokens = credentials_for_reply(db, app, &delivery, target).await?;
    post_result(&tokens, target, summary).await.map_err(external)
}

/// The thread a stored delivery came from, parsed by its own adapter (the body
/// was verified before it was stored, so re-parsing is safe).
///
/// GitHub's payload is read for the two fields a reply needs —
/// `repository.full_name` and `issue`/`pull_request.number` — because the event
/// name (`X-GitHub-Event`) is not part of the stored record, and the reply does
/// not depend on it.
pub fn target_from_delivery(db: &Database, source: &str, body: &str) -> Result<ReplyTarget, ReplyError> {
    match source {
        "slack" => {
            let triggers = db
                .get_slack_settings()
                .map_err(|e| ReplyError::UnsupportedSource(e.to_string()))?
                .triggers();
            let body = body.as_bytes();
            let request = crate::adapters::slack::parse_event(body, &triggers)
                .or_else(|_| crate::adapters::slack::parse_slash_command(body, &triggers))
                .map_err(|_| ReplyError::NoTarget("slack"))?;
            ReplyTarget::from_slack_request(&request, body).ok_or(ReplyError::NoTarget("slack"))
        }
        "telegram" => {
            let triggers = db
                .get_telegram_settings()
                .map_err(|e| ReplyError::UnsupportedSource(e.to_string()))?
                .triggers();
            let request = crate::adapters::telegram::parse_update(body.as_bytes(), &triggers)
                .map_err(|_| ReplyError::NoTarget("telegram"))?;
            ReplyTarget::from_telegram_request(&request).ok_or(ReplyError::NoTarget("telegram"))
        }
        "github" => {
            let payload: serde_json::Value = serde_json::from_str(body)
                .map_err(|_| ReplyError::NoTarget("github"))?;
            let repo = repo_parts(payload.pointer("/repository/full_name").and_then(|v| v.as_str()));
            let triggers = db
                .get_github_settings()
                .map_err(|e| ReplyError::UnsupportedSource(e.to_string()))?
                .triggers();
            let issue_number = payload
                .pointer("/issue/number")
                .or_else(|| payload.pointer("/pull_request/number"))
                .and_then(|v| v.as_u64());
            match (repo, issue_number) {
                (Some(repo), Some(issue_number)) if triggers.allows_repo(&repo) => {
                    Ok(ReplyTarget::GitHub { repo, issue_number })
                }
                _ => Err(ReplyError::NoTarget("github")),
            }
        }
        "discord" => {
            let triggers = db.get_discord_settings()
                .map_err(|e| ReplyError::UnsupportedSource(e.to_string()))?.triggers();
            let request = crate::adapters::discord::parse_interaction(body.as_bytes(), &triggers)
                .map_err(|_| ReplyError::NoTarget("discord"))?;
            let payload: serde_json::Value = serde_json::from_str(body)
                .map_err(|_| ReplyError::NoTarget("discord"))?;
            let application_id = payload.get("application_id").and_then(|v| v.as_str())
                .filter(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
                .ok_or(ReplyError::NoTarget("discord"))?;
            let interaction_token = request.token.filter(|token| {
                !token.is_empty() && token.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
            }).ok_or(ReplyError::NoTarget("discord"))?;
            Ok(ReplyTarget::Discord { application_id: application_id.into(), interaction_token })
        }
        other => Err(ReplyError::UnsupportedSource(other.to_string())),
    }
}

/// `owner/name` validated into the shape the GitHub URL needs.
pub(super) fn repo_parts(repo: Option<&str>) -> Option<String> {
    let repo = repo?.trim();
    let (owner, name) = repo.split_once('/')?;
    let valid = !owner.is_empty()
        && owner.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        && !matches!(name, "" | "." | "..")
        && name.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'));
    valid.then(|| repo.to_string())
}

/// A trimmed, non-empty string field, else `None`.
fn trimmed(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(String::from)
}

/// Clamp a body to a provider's documented limit, on a character boundary, and
/// mark that it was cut rather than silently dropping the end.
fn clamp(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    let mut out: String = text.chars().take(limit.saturating_sub(1)).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn github_app_reply_credentials_do_not_fall_back_to_pat() {
        use crate::adapters::github_app::GitHubApp;
        use crate::adapters::github_store::GitHubSettings;

        let db = Database::open_in_memory().unwrap();
        let app = GitHubApp::default();
        let mut settings = GitHubSettings { token: "test-pat".into(), ..Default::default() };
        db.save_github_settings(&settings).unwrap();
        db.record_connector_delivery("github-delivery", "github", 1, r#"{"installation":{"id":42}}"#)
            .unwrap();
        let delivery = db.latest_connector_delivery("github").unwrap().unwrap();
        let target = ReplyTarget::GitHub { repo: "octocat/hello-world".into(), issue_number: 1 };
        let tokens = credentials_for_reply(&db, &app, &delivery, &target).await.unwrap();
        assert_eq!(tokens.token_for(&target), "test-pat");

        settings.app_id = "42".into();
        db.save_github_settings(&settings).unwrap();
        assert!(matches!(
            credentials_for_reply(&db, &app, &delivery, &target).await,
            Err(AppError::InvalidInput(_))
        ));
    }

    #[test]
    fn slack_limits_and_validation_errors_are_definitive_rejections() {
        for reason in [
            "message_limit_exceeded",
            "attachment_payload_limit_exceeded",
            "invalid_blocks",
            "invalid_blocks_format",
            "msg_blocks_too_long",
            "too_many_attachments",
            "too_many_contact_cards",
            "ratelimited",
            "restricted_action",
            "not_in_channel",
            "channel_not_found",
        ] {
            let body = json!({"ok": false, "error": reason}).to_string();
            assert!(matches!(
                check_reply_response("slack", reqwest::StatusCode::OK, true, &body),
                Err(ReplyError::Refused("slack", 200, returned_reason)) if returned_reason == reason
            ), "{reason}");
        }
    }

    #[test]
    fn only_definitive_provider_rejections_are_retryable() {
        use reqwest::StatusCode;
        assert!(matches!(
            check_reply_response("slack", StatusCode::OK, true, r#"{"ok":false,"error":"invalid_auth"}"#),
            Err(ReplyError::Refused("slack", 200, reason)) if reason == "invalid_auth"
        ));
        assert!(matches!(
            check_reply_response("telegram", StatusCode::UNAUTHORIZED, true, ""),
            Err(ReplyError::Refused("telegram", 401, _))
        ));
        assert!(matches!(
            check_reply_response("github", StatusCode::FORBIDDEN, false, ""),
            Err(ReplyError::Refused("github", 403, _))
        ));
        assert!(matches!(
            check_reply_response("github", StatusCode::GATEWAY_TIMEOUT, false, ""),
            Err(ReplyError::Unconfirmed("github", 504, _))
        ));
        assert!(matches!(
            check_reply_response("github", StatusCode::REQUEST_TIMEOUT, false, ""),
            Err(ReplyError::Unconfirmed("github", 408, _))
        ));
        assert!(matches!(
            check_reply_response("slack", StatusCode::OK, true, "{}"),
            Err(ReplyError::Unconfirmed("slack", 200, _))
        ));
        for reason in ["internal_error", "fatal_error", "draft_already_sent", "future_error"] {
            let body = json!({"ok": false, "error": reason}).to_string();
            for status in [StatusCode::OK, StatusCode::BAD_REQUEST] {
                assert!(matches!(
                    check_reply_response("slack", status, true, &body),
                    Err(ReplyError::Unconfirmed("slack", _, _))
                ));
            }
        }
        assert!(matches!(
            check_reply_response("slack", StatusCode::TOO_MANY_REQUESTS, true, ""),
            Err(ReplyError::Refused("slack", 429, _))
        ));
    }

    fn slack_target() -> ReplyTarget {
        ReplyTarget::Slack {
            channel: "C012ABCDEF".into(),
            thread_ts: Some("1700000000.000100".into()),
        }
    }

    // ------------------------------- rendering -------------------------------

    #[test]
    fn test_a_slack_reply_posts_into_the_thread() {
        let rendered = render_reply(&slack_target(), "Started the job in worktree w1.", "xoxb-token")
            .unwrap();
        assert_eq!(rendered.url, "https://slack.com/api/chat.postMessage");
        assert_eq!(rendered.authorization.as_deref(), Some("Bearer xoxb-token"));
        let body: serde_json::Value = serde_json::from_str(&rendered.json_body).unwrap();
        assert_eq!(body["channel"], "C012ABCDEF");
        assert_eq!(body["text"], "Started the job in worktree w1.");
        // the reply lands in the request's own thread, and unfurls nothing
        assert_eq!(body["thread_ts"], "1700000000.000100");
        assert_eq!(body["unfurl_links"], false);
    }

    #[test]
    fn test_a_slack_root_message_carries_no_thread_ts() {
        let target = ReplyTarget::Slack {
            channel: "C1".into(),
            thread_ts: None,
        };
        let rendered = render_reply(&target, "hello", "xoxb-token").unwrap();
        assert!(!rendered.json_body.contains("thread_ts"));
    }

    #[test]
    fn test_a_telegram_reply_replies_to_the_message_by_token_url() {
        let target = ReplyTarget::Telegram {
            chat_id: 123_456_789,
            message_id: Some(5),
            message_thread_id: Some(42),
        };
        let rendered = render_reply(&target, "Done: 3 files changed.", "123456:ABC-DEF").unwrap();
        assert_eq!(
            rendered.url,
            "https://api.telegram.org/bot123456:ABC-DEF/sendMessage"
        );
        // the token is the address, so there is no Authorization header
        assert_eq!(rendered.authorization, None);
        let body: serde_json::Value = serde_json::from_str(&rendered.json_body).unwrap();
        assert_eq!(body["chat_id"], 123_456_789);
        assert_eq!(body["text"], "Done: 3 files changed.");
        // ReplyParameters replaced reply_to_message_id in Bot API 7.0
        assert_eq!(body["reply_parameters"]["message_id"], 5);
        assert_eq!(body["message_thread_id"], 42);
        assert_eq!(body["reply_parameters"]["allow_sending_without_reply"], false);
        assert!(!rendered.json_body.contains("reply_to_message_id"));
    }

    #[test]
    fn test_a_telegram_chat_message_without_a_message_has_no_reply_parameters() {
        let target = ReplyTarget::Telegram {
            chat_id: 1,
            message_id: None,
            message_thread_id: None,
        };
        let rendered = render_reply(&target, "hi", "t").unwrap();
        assert!(!rendered.json_body.contains("reply_parameters"));
    }

    #[test]
    fn test_a_github_reply_comments_on_the_issue() {
        let target = ReplyTarget::GitHub {
            repo: "octocat/hello-world".into(),
            issue_number: 42,
        };
        let rendered = render_reply(&target, "Fixed in the worktree below.", "ghp_token").unwrap();
        assert_eq!(
            rendered.url,
            "https://api.github.com/repos/octocat/hello-world/issues/42/comments"
        );
        assert_eq!(rendered.authorization.as_deref(), Some("Bearer ghp_token"));
        let body: serde_json::Value = serde_json::from_str(&rendered.json_body).unwrap();
        assert_eq!(body["body"], "Fixed in the worktree below.");
    }

    #[test]
    fn test_a_body_is_clamped_to_each_providers_documented_limit() {
        let long = "x".repeat(SLACK_TEXT_LIMIT + 500);
        let slack = render_reply(&slack_target(), &long, "xoxb").unwrap();
        let text = serde_json::from_str::<serde_json::Value>(&slack.json_body).unwrap()["text"]
            .as_str()
            .unwrap()
            .to_string();
        assert_eq!(text.chars().count(), SLACK_TEXT_LIMIT);
        assert!(text.ends_with('…'));

        let telegram = render_reply(
            &ReplyTarget::Telegram { chat_id: 1, message_id: None, message_thread_id: None },
            &long,
            "t",
        )
        .unwrap();
        let text = serde_json::from_str::<serde_json::Value>(&telegram.json_body).unwrap()["text"]
            .as_str()
            .unwrap()
            .to_string();
        assert_eq!(text.chars().count(), TELEGRAM_TEXT_LIMIT);

        // a short body is never padded
        let short = render_reply(&slack_target(), "ok", "xoxb").unwrap();
        assert!(short.json_body.contains("\"text\":\"ok\""));
    }

    #[test]
    fn test_rendering_refuses_what_cannot_be_sent() {
        // no token
        assert!(matches!(
            render_reply(&slack_target(), "hi", "  "),
            Err(ReplyError::MissingToken("slack"))
        ));
        // nothing to say
        assert!(matches!(
            render_reply(&slack_target(), "   ", "xoxb"),
            Err(ReplyError::EmptySummary)
        ));
        // a repo that is not owner/name
        let bad = ReplyTarget::GitHub { repo: "not-a-repo".into(), issue_number: 1 };
        assert!(matches!(
            render_reply(&bad, "hi", "ghp"),
            Err(ReplyError::NoTarget("github"))
        ));
    }

    // ---------------------------- target mapping -----------------------------

    #[test]
    fn test_each_request_type_maps_to_its_thread() {
        let slack_request = SlackRequest {
            event_id: "Ev1".into(),
            kind: "app_mention".into(),
            instruction: "bump the dependency".into(),
            channel: Some("C123".into()),
            message_ts: Some("1700000000.000100".into()),
            thread_ts: Some("1700000000.000100".into()),
            user: Some("U9".into()),
            team: Some("T1".into()),
        };
        assert_eq!(
            ReplyTarget::from_slack_request(&slack_request, b""),
            Some(slack_target_like("C123", Some("1700000000.000100")))
        );

        let telegram_request = TelegramRequest {
            update_id: 9,
            instruction: "fix the flaky test".into(),
            chat_id: Some(123_456_789),
            message_id: Some(5),
            message_thread_id: None,
            user: Some("thanh".into()),
            user_id: Some(42),
        };
        assert_eq!(
            ReplyTarget::from_telegram_request(&telegram_request),
            Some(ReplyTarget::Telegram {
                chat_id: 123_456_789,
                message_id: Some(5),
                message_thread_id: None,
            })
        );

        let github_request = GitHubRequest {
            delivery_id: "d1".into(),
            event: "issues".into(),
            action: Some("assigned".into()),
            repo: Some("octocat/hello-world".into()),
            issue_number: Some(42),
            issue_title: Some("Flaky test".into()),
            instruction: "# Flaky test".into(),
            capability: "worktree".into(),
            reply_to: Some("https://github.com/o/r/issues/42".into()),
            sender: Some("octocat".into()),
            review_revisions: None,
        };
        assert_eq!(
            ReplyTarget::from_github_request(&github_request),
            Some(ReplyTarget::GitHub {
                repo: "octocat/hello-world".into(),
                issue_number: 42
            })
        );
    }

    fn slack_target_like(channel: &str, thread_ts: Option<&str>) -> ReplyTarget {
        ReplyTarget::Slack {
            channel: channel.into(),
            thread_ts: thread_ts.map(String::from),
        }
    }

    #[test]
    fn test_slash_command_job_reply_never_posts_to_the_channel() {
        let command = "command=%2Fcogmint&text=review&channel_id=C123&user_id=U9&trigger_id=1";
        let request = crate::adapters::slack::parse_slash_command(
            command.as_bytes(),
            &crate::adapters::slack_store::SlackSettings {
                allowed_channels: vec!["C123".into()],
                ..Default::default()
            }
            .triggers(),
        )
        .unwrap();
        let untrusted = format!("{command}&response_url=https%3A%2F%2Fhooks.slack.com.example.org%2Fcommands%2Ftest");
        let callback = format!("{command}&response_url=https%3A%2F%2Fhooks.slack.com%2Fcommands%2Ftest");
        let target = ReplyTarget::from_slack_request(&request, callback.as_bytes()).unwrap();
        let reply = render_reply(&target, "Done", "").unwrap();
        assert_eq!(reply.url, "https://hooks.slack.com/commands/test");
        assert_eq!(reply.authorization, None);
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&reply.json_body).unwrap()["response_type"],
            "ephemeral"
        );
        assert_eq!(ReplyTarget::from_slack_request(&request, command.as_bytes()), None);
        assert_eq!(ReplyTarget::from_slack_request(&request, untrusted.as_bytes()), None);
    }

    #[test]
    fn test_a_request_with_no_thread_has_no_target() {
        // Slack without a channel id, Telegram without a chat id
        let no_channel = SlackRequest {
            event_id: "E".into(),
            kind: "app_mention".into(),
            instruction: "hi".into(),
            channel: None,
            message_ts: None,
            thread_ts: None,
            user: None,
            team: None,
        };
        assert_eq!(ReplyTarget::from_slack_request(&no_channel, b""), None);
        let no_chat = TelegramRequest {
            update_id: 1,
            instruction: "hi".into(),
            chat_id: None,
            message_id: None,
            message_thread_id: None,
            user: None,
            user_id: None,
        };
        assert_eq!(ReplyTarget::from_telegram_request(&no_chat), None);

        // GitHub without an issue number — a push event, say
        let push = GitHubRequest {
            delivery_id: "d".into(),
            event: "push".into(),
            action: None,
            repo: Some("octocat/hello-world".into()),
            issue_number: None,
            issue_title: None,
            instruction: String::new(),
            capability: "read".into(),
            reply_to: None,
            sender: None,
            review_revisions: None,
        };
        assert_eq!(ReplyTarget::from_github_request(&push), None);
    }

    // ------------------------------- the ledger ------------------------------

    /// The token is chosen before anything leaves the machine: a connector with
    /// no token answers with an error, never a headerless request.
    #[tokio::test]
    async fn test_post_result_refuses_to_post_without_a_token() {
        let target = slack_target();
        let error = post_result(&ConnectorTokens::default(), &target, "hi")
            .await
            .unwrap_err();
        assert!(matches!(error, ReplyError::MissingToken("slack")));

        let tokens = ConnectorTokens {
            slack_bot_token: "xoxb-token".into(),
            ..Default::default()
        };
        // with a token the render succeeds, so the only thing that can stop a
        // send from here is the network itself (no test needs one).
        let rendered = render_reply(&target, "hi", tokens.token_for(&target)).unwrap();
        assert_eq!(rendered.authorization.as_deref(), Some("Bearer xoxb-token"));
    }

    #[tokio::test]
    async fn github_app_result_requires_a_verified_installation_delivery() {
        let db = Database::open_in_memory().unwrap();
        db.save_github_settings(&crate::adapters::github_store::GitHubSettings {
            app_id: "42".into(),
            ..Default::default()
        }).unwrap();
        db.record_webhook_delivery("delivery", "github", 1, r#"{"installation":{"id":123}}"#)
            .unwrap();
        let target = ReplyTarget::GitHub { repo: "owner/repo".into(), issue_number: 1 };
        let error = post_delivery_result(&db, &GitHubApp::default(), "delivery", &target, "Done")
            .await.unwrap_err();
        assert!(error.to_string().contains("Send a verified GitHub App delivery before replying"));
    }

    #[test]
    fn test_tokens_load_from_the_settings_stores() {
        use crate::adapters::github_store::GitHubSettings;
        use crate::adapters::slack_store::SlackSettings;
        use crate::adapters::telegram_store::TelegramSettings;

        let db = Database::open_in_memory().unwrap();
        // nothing stored yet: honest empties, not a panic
        assert_eq!(load_connector_tokens(&db).unwrap(), ConnectorTokens::default());

        db.save_slack_settings(&SlackSettings {
            bot_token: "xoxb-17653672481-19874698323".into(),
            ..Default::default()
        })
        .unwrap();
        db.save_telegram_settings(&TelegramSettings {
            bot_token: "123456:ABC-DEF".into(),
            ..Default::default()
        })
        .unwrap();
        db.save_github_settings(&GitHubSettings {
            token: "ghp_reply".into(),
            ..Default::default()
        })
        .unwrap();

        let tokens = load_connector_tokens(&db).unwrap();
        assert_eq!(tokens.slack_bot_token, "xoxb-17653672481-19874698323");
        assert_eq!(tokens.telegram_bot_token, "123456:ABC-DEF");
        assert_eq!(tokens.github_token, "ghp_reply");
        // each target picks its own connector's token
        assert_eq!(tokens.token_for(&slack_target()), "xoxb-17653672481-19874698323");
        assert_eq!(
            tokens.token_for(&ReplyTarget::Telegram {
                chat_id: 1,
                message_id: None,
                message_thread_id: None,
            }),
            "123456:ABC-DEF"
        );
        assert_eq!(
            tokens.token_for(&ReplyTarget::GitHub {
                repo: "o/r".into(),
                issue_number: 1
            }),
            "ghp_reply"
        );
    }

    #[test]
    fn test_a_stored_delivery_maps_to_the_thread_it_came_from() {
        use crate::adapters::github_store::GitHubSettings;
        use crate::adapters::slack_store::SlackSettings;
        use crate::adapters::telegram_store::TelegramSettings;

        let db = Database::open_in_memory().unwrap();
        let triggers = SlackSettings {
            allowed_channels: vec!["C123".into()],
            bot_user_id: "U_BOT".into(),
            ..Default::default()
        };
        db.save_slack_settings(&triggers).unwrap();
        let slack_body = br#"{"event_id":"Ev1","event":{"type":"app_mention","channel":"C123","user":"U9","text":"<@U_BOT> bump the deprecated dependency","ts":"1700000001.000100"}}"#;
        assert!(db
            .record_webhook_delivery("Ev1", "slack", 1_700_000_001, std::str::from_utf8(slack_body).unwrap())
            .unwrap());
        assert_eq!(
            target_from_delivery(&db, "slack", std::str::from_utf8(slack_body).unwrap()).unwrap(),
            slack_target_like("C123", Some("1700000001.000100"))
        );

        // Without a callback, a slash command must not post into the channel.
        let slash = "command=%2Fcogmint&text=go&channel_id=C123&trigger_id=1";
        assert!(matches!(
            target_from_delivery(&db, "slack", slash),
            Err(ReplyError::NoTarget("slack"))
        ));

        let untrusted = format!("{slash}&response_url=https%3A%2F%2Fhooks.slack.com.example.org%2Fcommands%2Ftest");
        assert!(matches!(
            target_from_delivery(&db, "slack", &untrusted),
            Err(ReplyError::NoTarget("slack"))
        ));

        let callback = format!("{slash}&response_url=https%3A%2F%2Fhooks.slack.com%2Fcommands%2Ftest");
        let target = target_from_delivery(&db, "slack", &callback).unwrap();
        let reply = render_reply(&target, "Done", "").unwrap();
        assert_eq!(reply.url, "https://hooks.slack.com/commands/test");
        assert_eq!(reply.authorization, None);
        assert_eq!(serde_json::from_str::<serde_json::Value>(&reply.json_body).unwrap(),
            json!({ "response_type": "ephemeral", "text": "Done", "unfurl_links": false }));

        // Telegram
        db.save_telegram_settings(&TelegramSettings {
            allowed_chats: vec![123_456_789],
            ..Default::default()
        })
        .unwrap();
        let update = br#"{"update_id":987,"message":{"message_id":5,"chat":{"id":123456789},"from":{"username":"thanh"},"text":"/start fix the flaky test"}}"#;
        assert_eq!(
            target_from_delivery(&db, "telegram", std::str::from_utf8(update).unwrap()).unwrap(),
            ReplyTarget::Telegram {
                chat_id: 123_456_789,
                message_id: Some(5),
                message_thread_id: None,
            }
        );

        // GitHub: the event name is not stored, only the payload's issue
        let issue = br#"{"action":"assigned","issue":{"number":42,"title":"Flaky test"},"repository":{"full_name":"octocat/hello-world"}}"#;
        assert!(matches!(
            target_from_delivery(&db, "github", std::str::from_utf8(issue).unwrap()),
            Err(ReplyError::NoTarget("github"))
        ));
        db.save_github_settings(&GitHubSettings {
            allowed_repos: vec!["octocat/hello-world".into()],
            ..Default::default()
        })
        .unwrap();
        assert_eq!(
            target_from_delivery(&db, "github", std::str::from_utf8(issue).unwrap()).unwrap(),
            ReplyTarget::GitHub {
                repo: "octocat/hello-world".into(),
                issue_number: 42
            }
        );
        // a payload with neither an issue nor a pull request has no thread
        let push = r#"{"repository":{"full_name":"octocat/hello-world"}}"#;
        assert!(matches!(
            target_from_delivery(&db, "github", push),
            Err(ReplyError::NoTarget("github"))
        ));
        // a source we have no reply path for is named, not guessed at
        assert!(matches!(
            target_from_delivery(&db, "generic", "{}"),
            Err(ReplyError::UnsupportedSource(s)) if s == "generic"
        ));
    }

    #[test]
    fn discord_followup_uses_only_the_verified_interaction_and_expires() {
        use crate::adapters::discord_store::DiscordSettings;
        let db = Database::open_in_memory().unwrap();
        db.save_discord_settings(&DiscordSettings {
            allowed_channels: vec!["1234".into()],
            ..Default::default()
        }).unwrap();
        let body = r#"{"id":"111","application_id":"222","type":2,"channel_id":"1234","token":"fake-token","member":{"user":{"id":"44","bot":false}},"data":{"name":"cogmint","options":[{"name":"instruction","type":3,"value":"review this"}]}}"#;
        db.record_webhook_delivery("generic", "discord", 100, body).unwrap();
        assert!(db.latest_connector_delivery("discord").unwrap().is_none());
        db.record_connector_delivery("111", "discord", 100, body).unwrap();
        let delivery = db.latest_connector_delivery("discord").unwrap().unwrap();
        assert!(!display_delivery_body(&delivery).contains("fake-token"));
        let target = target_for_verified_delivery(&db, &delivery, 999).unwrap();
        let rendered = render_reply(&target, "done", "").unwrap();
        assert_eq!(rendered.url, "https://discord.com/api/v10/webhooks/222/fake-token?wait=true");
        assert!(rendered.authorization.is_none());
        assert_eq!(serde_json::from_str::<serde_json::Value>(&rendered.json_body).unwrap(),
            json!({ "content": "done", "flags": 64, "allowed_mentions": { "parse": [] } }));
        assert!(matches!(target_for_verified_delivery(&db, &delivery, 1000), Err(ReplyError::Expired("discord"))));
    }

    #[tokio::test]
    async fn discord_followup_round_trips_over_http() {
        use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
        use tokio::net::TcpListener;

        let target = ReplyTarget::Discord {
            application_id: "222".into(),
            interaction_token: "fake-token".into(),
        };
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let mut rendered = render_reply(&target, "Review done", "").unwrap();
        let path = rendered.url.strip_prefix("https://discord.com").unwrap();
        rendered.url = format!("http://{}{path}", listener.local_addr().unwrap());
        let receiver = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut stream = BufReader::new(stream);
            let mut line = String::new();
            stream.read_line(&mut line).await.unwrap();
            assert_eq!(
                line.trim_end(),
                "POST /api/v10/webhooks/222/fake-token?wait=true HTTP/1.1"
            );
            let mut content_length = None;
            let mut content_type = None;
            loop {
                line.clear();
                assert_ne!(stream.read_line(&mut line).await.unwrap(), 0);
                if line == "\r\n" {
                    break;
                }
                let (name, value) = line.trim_end().split_once(':').unwrap();
                assert!(!name.eq_ignore_ascii_case("authorization"));
                if name.eq_ignore_ascii_case("content-length") {
                    content_length = Some(value.trim().parse::<usize>().unwrap());
                }
                if name.eq_ignore_ascii_case("content-type") {
                    content_type = Some(value.trim().to_owned());
                }
            }
            assert_eq!(content_type.as_deref(), Some("application/json"));
            let mut body = vec![0; content_length.unwrap()];
            stream.read_exact(&mut body).await.unwrap();
            assert_eq!(
                serde_json::from_slice::<serde_json::Value>(&body).unwrap(),
                json!({ "content": "Review done", "flags": 64, "allowed_mentions": { "parse": [] } })
            );
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 12\r\nConnection: close\r\n\r\n{\"id\":\"333\"}")
                .await
                .unwrap();
        });

        let result = send_rendered_reply(&reply_client().unwrap(), &target, rendered).await;
        tokio::time::timeout(std::time::Duration::from_secs(5), receiver)
            .await
            .unwrap()
            .unwrap();
        result.unwrap();
    }
}