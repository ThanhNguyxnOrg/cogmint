//! GitHub as an inbound channel: verified deliveries become jobs.
//!
//! Two ways in, because they are genuinely different trade-offs and the choice
//! belongs to the user:
//!
//! 1. **Repository/org webhook + secret** (this module) — a few clicks, no app
//!    registration, replies with a personal/classic token the user already has.
//!    This is what we ship first.
//! 2. **GitHub App** — per-installation least-privilege tokens and Checks API
//!    reporting; a later layer that reuses the same event mapping.
//!
//! Everything about the wire format here comes from GitHub's own docs:
//! `X-Hub-Signature-256` is `sha256=` + the **hex** HMAC-SHA256 of the raw body
//! with the webhook secret — verified against the example GitHub publishes
//! ("It's a Secret to Everybody" / "Hello, World!"), and `X-GitHub-Event` /
//! `X-GitHub-Delivery` name the event and supply the dedup key. The old
//! SHA-1 header is accepted for *nothing*: it is legacy-only and we do not
//! implement a weaker security option.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::ingest::{constant_time_eq, hmac_sha256};

/// The header carrying the signature (GitHub: `sha256=<hex hmac>`).
pub const SIGNATURE_HEADER: &str = "x-hub-signature-256";
/// The event name ("issues", "issue_comment", "pull_request"…).
pub const EVENT_HEADER: &str = "x-github-event";
/// The globally unique delivery id — the replay key.
pub const DELIVERY_HEADER: &str = "x-github-delivery";

#[derive(Debug, thiserror::Error)]
pub enum GitHubError {
    #[error("missing header: {0}")]
    MissingHeader(&'static str),
    #[error("signature is not sha256=<hex>")]
    BadSignatureFormat,
    #[error("signature does not match the secret")]
    SignatureMismatch,
    #[error("payload is not a JSON object")]
    NotJson,
    #[error("repo {0} is not in the allowed list")]
    RepoNotAllowed(String),
    #[error("event {0} is not one the user enabled")]
    EventDisabled(String),
    #[error("no actionable assignment in this delivery")]
    NotActionable,
}

/// Which inbound events the user has chosen to act on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitHubTriggers {
    /// An issue is assigned to the configured bot login.
    pub issue_assigned: bool,
    /// A comment starts with the configured command (e.g. `/cogmint`).
    pub issue_command: bool,
    /// The command prefix that must lead a comment body.
    pub command: String,
    /// The login the bot acts for (the assignee that starts a job).
    pub bot_login: String,
    /// Repos (owner/name) this channel may act on; empty means "none".
    #[serde(default)]
    pub allowed_repos: Vec<String>,
}

impl Default for GitHubTriggers {
    fn default() -> Self {
        Self {
            issue_assigned: true,
            issue_command: true,
            command: "/cogmint".into(),
            bot_login: "cogmint[bot]".into(),
            allowed_repos: vec![],
        }
    }
}

impl GitHubTriggers {
    pub fn allows_repo(&self, full_name: &str) -> bool {
        let wanted = full_name.trim().to_ascii_lowercase();
        self.allowed_repos
            .iter()
            .any(|r| r.trim().to_ascii_lowercase() == wanted)
    }
}

/// Verify one GitHub delivery. The body must be the exact bytes received —
/// re-serializing JSON would break the signature.
pub fn verify_delivery(
    secret: &[u8],
    headers: &[(String, String)],
    body: &[u8],
) -> Result<String, GitHubError> {
    let sig = crate::ingest::header(headers, SIGNATURE_HEADER).ok_or(GitHubError::MissingHeader(SIGNATURE_HEADER))?;
    let hex_part = sig
        .strip_prefix("sha256=")
        .ok_or(GitHubError::BadSignatureFormat)?;
    let provided = hex::decode(hex_part).map_err(|_| GitHubError::BadSignatureFormat)?;
    let expected = hmac_sha256(secret, body);
    if !constant_time_eq(&provided, &expected) {
        return Err(GitHubError::SignatureMismatch);
    }
    crate::ingest::header(headers, DELIVERY_HEADER)
        .map(|s| s.to_string())
        .ok_or(GitHubError::MissingHeader(DELIVERY_HEADER))
}

/// What we understood from one verified delivery.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitHubAction {
    /// The delivery id (dedup key).
    pub delivery_id: String,
    pub event: String,
    pub action: Option<String>,
    pub repo_full_name: Option<String>,
    /// Issue (or PR) number to reply on, when the event has one.
    pub issue_number: Option<u64>,
    pub issue_title: Option<String>,
    pub issue_body: Option<String>,
    pub sender: Option<String>,
    /// The instruction an agent should carry out.
    pub instruction: String,
    /// "worktree" when it may edit; "read" when it is a review-only request.
    pub capability: String,
}

/// Parse a verified body into an action, honoring the user's triggers.
///
/// Returns `None`-shaped errors for deliveries the user has chosen not to act
/// on, and a *command* only when it leads the comment — a mention in the middle
/// of prose must not start a job.
pub fn parse_action(
    body: &[u8],
    event: &str,
    delivery_id: &str,
    triggers: &GitHubTriggers,
) -> Result<GitHubAction, GitHubError> {
    let payload: Value = serde_json::from_slice(body).map_err(|_| GitHubError::NotJson)?;
    let action = payload.get("action").and_then(|a| a.as_str()).map(String::from);
    let repo_full_name = payload
        .pointer("/repository/full_name")
        .and_then(|v| v.as_str())
        .map(String::from);
    let sender = payload
        .pointer("/sender/login")
        .and_then(|v| v.as_str())
        .map(String::from);

    if let Some(repo) = repo_full_name.as_deref() {
        if !triggers.allows_repo(repo) {
            return Err(GitHubError::RepoNotAllowed(repo.to_string()));
        }
    }

    let issue_number = payload
        .pointer("/issue/number")
        .or_else(|| payload.pointer("/pull_request/number"))
        .and_then(|v| v.as_u64());
    let issue_title = payload
        .pointer("/issue/title")
        .or_else(|| payload.pointer("/pull_request/title"))
        .and_then(|v| v.as_str())
        .map(String::from);
    let issue_body = payload
        .pointer("/issue/body")
        .or_else(|| payload.pointer("/pull_request/body"))
        .and_then(|v| v.as_str())
        .map(String::from);

    let (instruction, capability) = match (event, action.as_deref()) {
        // "assign this issue to the bot" — the Copilot-coding-agent pattern.
        ("issues", Some("assigned")) if triggers.issue_assigned => {
            let assignee = payload
                .pointer("/assignee/login")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if !assignee.eq_ignore_ascii_case(&triggers.bot_login) {
                return Err(GitHubError::NotActionable);
            }
            let body_text = issue_body.clone().unwrap_or_default();
            (
                format!(
                    "# {}\n\n{}",
                    issue_title.clone().unwrap_or_else(|| format!("Issue #{issue_number:?}")),
                    body_text
                ),
                "worktree".to_string(),
            )
        }
        // "/cogmint <instruction>" as a comment — the steer-from-chat pattern.
        ("issue_comment", Some("created")) if triggers.issue_command => {
            let comment = payload
                .pointer("/comment/body")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let stripped = strip_command(comment, &triggers.command)
                .ok_or(GitHubError::NotActionable)?;
            (stripped, "worktree".to_string())
        }
        // A PR opened or updated — review only, never a worktree.
        ("pull_request", Some("opened") | Some("synchronize")) => (
            format!(
                "Review this pull request. Report findings only; do not edit.\n\n# {}\n\n{}",
                issue_title.clone().unwrap_or_default(),
                issue_body.clone().unwrap_or_default()
            ),
            "read".to_string(),
        ),
        _ => return Err(GitHubError::EventDisabled(event.to_string())),
    };

    Ok(GitHubAction {
        delivery_id: delivery_id.to_string(),
        event: event.to_string(),
        action,
        repo_full_name,
        issue_number,
        issue_title,
        issue_body,
        sender,
        instruction,
        capability,
    })
}

/// Strip the leading command (`/cogmint …`) from a comment body. The command
/// must lead, after trimming, so a mention inside prose is not a job.
pub fn strip_command(comment: &str, command: &str) -> Option<String> {
    let trimmed = comment.trim_start();
    let rest = trimmed.strip_prefix(command)?;
    let rest = rest.trim();
    if rest.is_empty() {
        return None;
    }
    Some(rest.to_string())
}

/// The JSON body cogmint posts back to the thread when it accepts a job.
pub fn ack_comment(delivery_id: &str, capability: &str) -> String {
    serde_json::to_string(&serde_json::json!({
        "body": format!(
            "cogmint accepted this request (delivery `{delivery_id}`, {capability}). \
             A reviewer will report back in this thread."
        )
    }))
    .unwrap_or_default()
}

/// Verify-then-parse in one step, so a caller cannot forget the order.
pub fn handle_delivery(
    secret: &[u8],
    headers: &[(String, String)],
    body: &[u8],
    triggers: &GitHubTriggers,
) -> Result<GitHubAction, GitHubError> {
    let delivery_id = verify_delivery(secret, headers, body)?;
    let event = crate::ingest::header(headers, EVENT_HEADER)
        .ok_or(GitHubError::MissingHeader(EVENT_HEADER))?;
    parse_action(body, event, &delivery_id, triggers)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The exact example GitHub publishes for testing this implementation.
    /// https://docs.github.com/en/webhooks/using-webhooks/validating-webhook-deliveries
    #[test]
    fn test_githubs_own_test_vector_verifies() {
        let secret = b"It's a Secret to Everybody";
        let body = b"Hello, World!";
        let mac = hex::encode(hmac_sha256(secret, body));
        assert_eq!(
            mac,
            "757107ea0eb2509fc211221cce984b8a37570b6d7586c22c46f4379c8b043e17"
        );
        let headers = vec![
            ("x-hub-signature-256".to_string(), format!("sha256={mac}")),
            ("x-github-delivery".to_string(), "72d3162e-cc78-11e3-81ab-4c9367dc0958".to_string()),
        ];
        let id = verify_delivery(secret, &headers, body).unwrap();
        assert_eq!(id, "72d3162e-cc78-11e3-81ab-4c9367dc0958");
    }

    #[test]
    fn test_wrong_secret_and_tampering_are_refused() {
        let body = br#"{"action":"opened"}"#;
        let good = format!("sha256={}", hex::encode(hmac_sha256(b"right", body)));
        let headers = vec![
            ("X-Hub-Signature-256".to_string(), good),
            ("x-github-delivery".to_string(), "d1".to_string()),
        ];
        assert!(matches!(
            verify_delivery(b"wrong", &headers, body),
            Err(GitHubError::SignatureMismatch)
        ));
        // a tampered body fails with the same signature
        assert!(verify_delivery(b"right", &headers, br#"{"action":"opened","x":1}"#).is_err());
        // a missing header is not a signature
        let no_sig = vec![("x-github-delivery".to_string(), "d1".to_string())];
        assert!(matches!(
            verify_delivery(b"right", &no_sig, body),
            Err(GitHubError::MissingHeader(_))
        ));
        // the legacy SHA-1 header alone is never enough
        let legacy = vec![("x-hub-signature".to_string(), "sha1=abcdef".to_string())];
        assert!(matches!(
            verify_delivery(b"right", &legacy, body),
            Err(GitHubError::MissingHeader(_))
        ));
        // a non-hex or non-prefixed value is a format error, not a mismatch
        let junk = vec![
            ("x-hub-signature-256".to_string(), "deadbeef".to_string()),
            ("x-github-delivery".to_string(), "d".to_string()),
        ];
        assert!(matches!(
            verify_delivery(b"right", &junk, body),
            Err(GitHubError::BadSignatureFormat)
        ));
    }

    fn triggers() -> GitHubTriggers {
        GitHubTriggers {
            allowed_repos: vec!["octocat/hello-world".into()],
            ..Default::default()
        }
    }

    fn issue_assigned_body(assignee: &str) -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({
            "action": "assigned",
            "issue": {"number": 42, "title": "Flaky test", "body": "Tests are flaky on CI."},
            "repository": {"full_name": "octocat/Hello-World"},
            "assignee": {"login": assignee},
            "sender": {"login": "octocat"}
        }))
        .unwrap()
    }

    #[test]
    fn test_issue_assigned_to_the_bot_becomes_a_job() {
        let action = parse_action(
            &issue_assigned_body("cogmint[bot]"),
            "issues",
            "delivery-1",
            &triggers(),
        )
        .unwrap();
        assert_eq!(action.delivery_id, "delivery-1");
        assert_eq!(action.issue_number, Some(42));
        assert_eq!(action.repo_full_name.as_deref(), Some("octocat/Hello-World"));
        assert_eq!(action.capability, "worktree");
        assert!(action.instruction.starts_with("# Flaky test"));
        assert!(action.instruction.contains("Tests are flaky on CI."));
        assert_eq!(action.sender.as_deref(), Some("octocat"));
    }

    #[test]
    fn test_assigned_to_someone_else_is_not_our_job() {
        assert!(matches!(
            parse_action(&issue_assigned_body("someone-else"), "issues", "d", &triggers()),
            Err(GitHubError::NotActionable)
        ));
    }

    #[test]
    fn test_command_must_lead_the_comment() {
        let body = serde_json::to_vec(&serde_json::json!({
            "action": "created",
            "issue": {"number": 7, "title": "t"},
            "repository": {"full_name": "octocat/hello-world"},
            "comment": {"body": "/cogmint bump the deprecated dependency"},
            "sender": {"login": "octocat"}
        }))
        .unwrap();
        let action = parse_action(&body, "issue_comment", "d", &triggers()).unwrap();
        assert_eq!(action.instruction, "bump the deprecated dependency");
        assert_eq!(action.capability, "worktree");

        // a mention in prose is not a command
        let prose = serde_json::to_vec(&serde_json::json!({
            "action": "created",
            "issue": {"number": 7},
            "repository": {"full_name": "octocat/hello-world"},
            "comment": {"body": "do we want /cogmint to do this?"}
        }))
        .unwrap();
        assert!(matches!(
            parse_action(&prose, "issue_comment", "d", &triggers()),
            Err(GitHubError::NotActionable)
        ));

        // a command with nothing after it is not a job either
        let empty = serde_json::to_vec(&serde_json::json!({
            "action": "created",
            "issue": {"number": 7},
            "repository": {"full_name": "octocat/hello-world"},
            "comment": {"body": "/cogmint"}
        }))
        .unwrap();
        assert!(matches!(
            parse_action(&empty, "issue_comment", "d", &triggers()),
            Err(GitHubError::NotActionable)
        ));
    }

    #[test]
    fn test_pull_request_is_review_only() {
        let body = serde_json::to_vec(&serde_json::json!({
            "action": "opened",
            "pull_request": {"number": 12, "title": "Add cache", "body": "Adds a cache layer."},
            "repository": {"full_name": "octocat/hello-world"},
            "sender": {"login": "octocat"}
        }))
        .unwrap();
        let action = parse_action(&body, "pull_request", "d", &triggers()).unwrap();
        assert_eq!(action.capability, "read");
        assert!(action.instruction.contains("Report findings only; do not edit"));
    }

    #[test]
    fn test_unlisted_repo_and_disabled_events_are_refused() {
        let body = serde_json::to_vec(&serde_json::json!({
            "action": "opened",
            "issue": {"number": 1, "title": "t"},
            "repository": {"full_name": "evil/repo"}
        }))
        .unwrap();
        assert!(matches!(
            parse_action(&body, "issues", "d", &triggers()),
            Err(GitHubError::RepoNotAllowed(r)) if r == "evil/repo"
        ));

        // a repo the user did allow, but an event they did not enable
        let allowed = serde_json::to_vec(&serde_json::json!({
            "action": "created",
            "issue": {"number": 1, "title": "t"},
            "repository": {"full_name": "octocat/hello-world"}
        }))
        .unwrap();
        let mut t = triggers();
        t.issue_assigned = false;
        assert!(matches!(
            parse_action(&allowed, "issues", "d", &t),
            Err(GitHubError::NotActionable)
        ));
        // an event type with no handler at all is reported as disabled, not silently dropped
        let push = serde_json::to_vec(&serde_json::json!({
            "repository": {"full_name": "octocat/hello-world"}
        }))
        .unwrap();
        assert!(matches!(
            parse_action(&push, "push", "d", &triggers()),
            Err(GitHubError::EventDisabled(e)) if e == "push"
        ));
    }

    #[test]
    fn test_verify_then_parse_in_one_step() {
        let secret = b"top-secret";
        let body = issue_assigned_body("cogmint[bot]");
        let mac = hex::encode(hmac_sha256(secret, &body));
        let headers = vec![
            ("x-github-event".to_string(), "issues".to_string()),
            ("x-github-delivery".to_string(), "abc-123".to_string()),
            ("x-hub-signature-256".to_string(), format!("sha256={mac}")),
        ];
        let action = handle_delivery(secret, &headers, &body, &triggers()).unwrap();
        assert_eq!(action.delivery_id, "abc-123");
        assert_eq!(action.issue_number, Some(42));

        // a delivery whose signature is wrong never reaches the parser
        let bad = vec![
            ("x-github-event".to_string(), "issues".to_string()),
            ("x-github-delivery".to_string(), "abc-123".to_string()),
            ("x-hub-signature-256".to_string(), "sha256=00".to_string()),
        ];
        assert!(matches!(
            handle_delivery(secret, &bad, &body, &triggers()),
            Err(GitHubError::SignatureMismatch)
        ));
    }

    #[test]
    fn test_ack_comment_names_the_delivery_and_capability() {
        let json = ack_comment("d-1", "worktree");
        assert!(json.contains("d-1"));
        assert!(json.contains("worktree"));
    }
}