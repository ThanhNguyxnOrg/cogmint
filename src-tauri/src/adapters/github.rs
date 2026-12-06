//! GitHub as a work source: an issue assigned to the bot (or a `/cogmint`
//! comment) becomes a job, and the answer is posted back into that thread.
//!
//! From GitHub's own docs (`docs.github.com/en/webhooks/using-webhooks/
//! validating-webhook-deliveries`):
//!
//! - `X-Hub-Signature-256` is `sha256=` + the **hex** HMAC-SHA256 of the raw
//!   body, keyed with the webhook secret. The older `X-Hub-Signature` (SHA-1)
//!   is legacy-only and **accepted for nothing here**.
//! - `X-GitHub-Event` names the event, `X-GitHub-Delivery` is the globally
//!   unique id — the replay key.
//! - The body must be the raw bytes: re-serializing JSON breaks the signature.
//!
//! The example GitHub publishes for testing is encoded as a test vector below:
//! secret `It's a Secret to Everybody` over `Hello, World!` yields
//! `757107ea0eb2509fc211221cce984b8a37570b6d7586c22c46f4379c8b043e17`.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The header carrying the signature.
pub const SIGNATURE_HEADER: &str = "x-hub-signature-256";
pub const EVENT_HEADER: &str = "x-github-event";
pub const DELIVERY_HEADER: &str = "x-github-delivery";
/// The legacy header: named so we can refuse it explicitly, never accept it.
pub const LEGACY_SIGNATURE_HEADER: &str = "x-hub-signature";

#[derive(Debug, thiserror::Error)]
pub enum GitHubError {
    #[error("missing header: {0}")]
    MissingHeader(&'static str),
    #[error("signature is not sha256=<hex>")]
    BadSignatureFormat,
    #[error("signature does not match the secret")]
    SignatureMismatch,
    #[error("this event carries no request for us")]
    NotActionable,
    #[error("no actionable assignment in this delivery")]
    NotAssignable,
    #[error("repo {0} is not in the allowed list")]
    RepoNotAllowed(String),
}

/// One normalized GitHub request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitHubRequest {
    pub delivery_id: String,
    pub event: String,
    pub action: Option<String>,
    pub repo: Option<String>,
    pub issue_number: Option<u64>,
    pub issue_title: Option<String>,
    pub instruction: String,
    /// "read" (review) or "worktree" (do the work).
    pub capability: String,
    /// Where a result should be posted back (the issue's html_url, or the
    /// repository plus issue number the caller can build it from).
    pub reply_to: Option<String>,
    pub sender: Option<String>,
    pub review_revisions: Option<ReviewRevisions>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewRevisions {
    pub base: String,
    pub head: String,
}

/// Which events the user wants acted on, plus the login the bot acts for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitHubTriggers {
    /// An issue is assigned to `bot_login`.
    pub issue_assigned: bool,
    /// A comment body leads with `command`.
    pub issue_command: bool,
    /// A pull request is opened or updated: review, read-only.
    pub pull_request_review: bool,
    pub command: String,
    /// The login that starts a job when an issue is assigned to it.
    pub bot_login: String,
    /// Repos (owner/name) this source may act on; empty means "none".
    #[serde(default)]
    pub allowed_repos: Vec<String>,
}

impl Default for GitHubTriggers {
    fn default() -> Self {
        Self {
            issue_assigned: true,
            issue_command: true,
            pull_request_review: true,
            command: "/cogmint".into(),
            bot_login: "cogmint[bot]".into(),
            allowed_repos: vec![],
        }
    }
}

impl GitHubTriggers {
    pub fn allows_repo(&self, full_name: &str) -> bool {
        self.allowed_repos
            .iter()
            .any(|r| r.trim().eq_ignore_ascii_case(full_name.trim()))
    }
}

/// Verify one GitHub delivery and return the raw body for the parser.
pub fn verify_delivery(
    secret: &[u8],
    headers: &[(String, String)],
    body: &[u8],
) -> Result<Vec<u8>, GitHubError> {
    let signature = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(SIGNATURE_HEADER))
        .map(|(_, v)| v.as_str())
        .ok_or(GitHubError::MissingHeader(SIGNATURE_HEADER))?;
    // GitHub docs: the hash signature always starts with `sha256=`.
    let hex_part = signature
        .strip_prefix("sha256=")
        .ok_or(GitHubError::BadSignatureFormat)?;
    let provided = hex::decode(hex_part).map_err(|_| GitHubError::BadSignatureFormat)?;

    let expected = crate::ingest::hmac_sha256(secret, body);
    if !crate::ingest::constant_time_eq(&provided, &expected) {
        return Err(GitHubError::SignatureMismatch);
    }
    headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(DELIVERY_HEADER))
        .filter(|(_, v)| !v.trim().is_empty())
        .ok_or(GitHubError::MissingHeader(DELIVERY_HEADER))?;
    Ok(body.to_vec())
}

/// The GitHub-published test vector, so the scheme is verified against GitHub's
/// own numbers rather than our own implementation's.
pub fn github_test_vector() -> (&'static [u8], &'static [u8], &'static str) {
    (
        b"It's a Secret to Everybody",
        b"Hello, World!",
        "757107ea0eb2509fc211221cce984b8a37570b6d7586c22c46f4379c8b043e17",
    )
}

/// Parse a verified body into a request, honoring the user's triggers.
pub fn parse_action(
    body: &[u8],
    event: &str,
    delivery_id: &str,
    triggers: &GitHubTriggers,
) -> Result<GitHubRequest, GitHubError> {
    let payload: Value = serde_json::from_slice(body).map_err(|_| GitHubError::NotActionable)?;
    let action = payload.get("action").and_then(|a| a.as_str()).map(String::from);
    let repo = payload
        .pointer("/repository/full_name")
        .and_then(|v| v.as_str())
        .ok_or(GitHubError::NotActionable)?;
    if !triggers.allows_repo(repo) {
        return Err(GitHubError::RepoNotAllowed(repo.to_string()));
    }

    let sender = payload
        .pointer("/sender/login")
        .and_then(|v| v.as_str())
        .map(String::from);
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
        .unwrap_or("");
    let issue_url = payload
        .pointer("/issue/html_url")
        .or_else(|| payload.pointer("/pull_request/html_url"))
        .and_then(|v| v.as_str())
        .map(String::from);

    let (instruction, capability) = match (event, action.as_deref()) {
        // "assign this issue to the bot" — the same shape Copilot's coding
        // agent and Orca's bug-investigation template use.
        ("issues", Some("assigned")) if triggers.issue_assigned => {
            let assignee = payload
                .pointer("/assignee/login")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if !assignee.eq_ignore_ascii_case(&triggers.bot_login) {
                return Err(GitHubError::NotAssignable);
            }
            (
                format!(
                    "# {}\n\n{}",
                    issue_title.clone().unwrap_or_else(|| format!("Issue #{issue_number:?}")),
                    issue_body
                ),
                "worktree".to_string(),
            )
        }
        // "/cogmint <instruction>" as a comment — steer from the issue thread.
        ("issue_comment", Some("created")) if triggers.issue_command => {
            if sender.as_deref().is_some_and(|login| login.eq_ignore_ascii_case(&triggers.bot_login)) {
                return Err(GitHubError::NotActionable);
            }
            let comment = payload
                .pointer("/comment/body")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let stripped = strip_command(comment, &triggers.command)
                .ok_or(GitHubError::NotActionable)?;
            (stripped, "worktree".to_string())
        }
        // A pull request opened or updated — review only, when the user wants it.
        ("pull_request", Some("opened" | "synchronize")) if triggers.pull_request_review => (
            format!(
                "Review {url} ({title}).\n\n{body}\n\nReport correctness risks first, then style. Do not edit anything; the proposal is your output.",
                url = issue_url.clone().unwrap_or_default(),
                title = issue_title.clone().unwrap_or_default(),
                body = issue_body
            ),
            "read".to_string(),
        ),
        _ => return Err(GitHubError::NotActionable),
    };

    let review_revisions = if event == "pull_request" {
        let sha = |pointer| {
            payload.pointer(pointer).and_then(Value::as_str)
                .filter(|sha| sha.len() == 40 && sha.bytes().all(|byte| byte.is_ascii_hexdigit()))
                .map(str::to_owned)
                .ok_or(GitHubError::NotActionable)
        };
        Some(ReviewRevisions {
            base: sha("/pull_request/base/sha")?,
            head: sha("/pull_request/head/sha")?,
        })
    } else {
        None
    };

    Ok(GitHubRequest {
        delivery_id: delivery_id.to_string(),
        event: event.to_string(),
        action,
        repo: Some(repo.to_string()),
        issue_number,
        issue_title,
        instruction,
        capability,
        reply_to: issue_url,
        sender,
        review_revisions,
    })
}

/// Strip the leading command (`/cogmint …`) from a comment body. The command
/// must lead, after trimming, so a mention inside prose is not a job.
pub fn strip_command(comment: &str, command: &str) -> Option<String> {
    let trimmed = comment.trim_start();
    let rest = trimmed.strip_prefix(command)?;
    // The command must END at its boundary:  is a different command,
    // not  with an argument.
    if !rest.is_empty() && !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let rest = rest.trim();
    if rest.is_empty() {
        return None;
    }
    Some(rest.to_string())
}

/// Verify-then-parse in one step, with the delivery id from the headers.
pub fn handle_delivery(
    secret: &[u8],
    headers: &[(String, String)],
    body: &[u8],
    triggers: &GitHubTriggers,
) -> Result<Result<GitHubRequest, GitHubError>, GitHubError> {
    let verified = verified_delivery(secret, headers, body)?;
    Ok(parse_action(&verified.body, verified.event, verified.id, triggers))
}

pub(crate) struct VerifiedDelivery<'a> {
    pub event: &'a str,
    pub id: &'a str,
    pub body: Vec<u8>,
}

pub(crate) fn verified_delivery<'a>(
    secret: &[u8],
    headers: &'a [(String, String)],
    body: &[u8],
) -> Result<VerifiedDelivery<'a>, GitHubError> {
    let body = verify_delivery(secret, headers, body)?;
    let event = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(EVENT_HEADER))
        .map(|(_, v)| v.as_str())
        .ok_or(GitHubError::MissingHeader(EVENT_HEADER))?;
    let delivery = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(DELIVERY_HEADER))
        .map(|(_, v)| v.as_str())
        .ok_or(GitHubError::MissingHeader(DELIVERY_HEADER))?;
    Ok(VerifiedDelivery { event, id: delivery, body })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(delivery: &str, event: &str, signature: &str) -> Vec<(String, String)> {
        vec![
            (SIGNATURE_HEADER.to_string(), signature.to_string()),
            (EVENT_HEADER.to_string(), event.to_string()),
            (DELIVERY_HEADER.to_string(), delivery.to_string()),
        ]
    }

    fn sign(secret: &[u8], body: &[u8]) -> String {
        format!(
            "sha256={}",
            hex::encode(crate::ingest::hmac_sha256(secret, body))
        )
    }

    // ------------------------- GitHub's own vector --------------------------

    #[test]
    fn test_githubs_published_test_vector_verifies() {
        let (secret, body, expected) = github_test_vector();
        // our HMAC over GitHub's example matches the signature they publish
        assert_eq!(hex::encode(crate::ingest::hmac_sha256(secret, body)), expected);
        // ...and the verifier agrees, through the header
        let sig = sign(secret, body);
        let verified = verify_delivery(secret, &headers("d1", "ping", &sig), body).unwrap();
        assert_eq!(verified, body);
    }

    #[test]
    fn test_wrong_secret_tampering_and_legacy_are_refused() {
        let (secret, body, _) = github_test_vector();
        let sig = sign(secret, body);
        assert!(matches!(
            verify_delivery(b"other", &headers("d", "ping", &sig), body),
            Err(GitHubError::SignatureMismatch)
        ));
        // the same signature over a different body fails
        assert!(verify_delivery(secret, &headers("d", "ping", &sig), b"tampered").is_err());
        // a missing signature header is not a signature
        let none = vec![(DELIVERY_HEADER.to_string(), "d".to_string())];
        assert!(matches!(
            verify_delivery(secret, &none, body),
            Err(GitHubError::MissingHeader(_))
        ));
        // a non-hex or wrongly-prefixed value is a format error
        assert!(matches!(
            verify_delivery(secret, &headers("d", "ping", "nope"), body),
            Err(GitHubError::BadSignatureFormat)
        ));
        // the legacy SHA-1 header alone is never enough
        let legacy = vec![
            (LEGACY_SIGNATURE_HEADER.to_string(), "sha1=abcdef".to_string()),
            (DELIVERY_HEADER.to_string(), "d".to_string()),
        ];
        assert!(verify_delivery(secret, &legacy, body).is_err());
    }

    // -------------------------------- parsing -------------------------------

    fn triggers() -> GitHubTriggers {
        GitHubTriggers {
            allowed_repos: vec!["octocat/hello-world".into()],
            ..Default::default()
        }
    }

    #[test]
    fn test_issue_assigned_to_the_bot_becomes_a_job() {
        let body = br#"{"action":"assigned","issue":{"number":42,"title":"Flaky test","body":"CI flakes nightly.","html_url":"https://github.com/o/r/issues/42"},"repository":{"full_name":"octocat/hello-world"},"assignee":{"login":"cogmint[bot]"},"sender":{"login":"octocat"}}"#;
        let request = parse_action(body, "issues", "delivery-1", &triggers()).unwrap();
        assert_eq!(request.delivery_id, "delivery-1");
        assert_eq!(request.issue_number, Some(42));
        assert_eq!(request.repo.as_deref(), Some("octocat/hello-world"));
        assert_eq!(request.capability, "worktree");
        assert!(request.instruction.contains("# Flaky test"));
        assert!(request.instruction.contains("CI flakes nightly."));
        assert_eq!(
            request.reply_to.as_deref(),
            Some("https://github.com/o/r/issues/42")
        );
    }

    #[test]
    fn test_assigned_to_someone_else_is_not_our_job() {
        let body = br#"{"action":"assigned","issue":{"number":1,"title":"t"},"repository":{"full_name":"octocat/hello-world"},"assignee":{"login":"someone-else"}}"#;
        assert!(matches!(
            parse_action(body, "issues", "d", &triggers()),
            Err(GitHubError::NotAssignable)
        ));
        // case-insensitive match on the bot login
        let upper = br#"{"action":"assigned","issue":{"number":1,"title":"t"},"repository":{"full_name":"octocat/hello-world"},"assignee":{"login":"COGMINT[BOT]"}}"#;
        assert!(parse_action(upper, "issues", "d", &triggers()).is_ok());
    }

    #[test]
    fn test_a_command_comment_must_lead() {
        let base = |text: &str| {
            format!(
                r#"{{"action":"created","issue":{{"number":7,"title":"t"}},"repository":{{"full_name":"octocat/hello-world"}},"comment":{{"body":{}}}}}"#,
                serde_json::Value::from(text)
            )
        };
        let request = parse_action(base("/cogmint bump the deprecated dependency").as_bytes(), "issue_comment", "d", &triggers()).unwrap();
        assert_eq!(request.instruction, "bump the deprecated dependency");
        // a mention in prose is not a command
        assert!(matches!(
            parse_action(base("do we want /cogmint to do this?").as_bytes(), "issue_comment", "d", &triggers()),
            Err(GitHubError::NotActionable)
        ));
        // a command with nothing after it is not a job
        assert!(matches!(
            parse_action(base("/cogmint").as_bytes(), "issue_comment", "d", &triggers()),
            Err(GitHubError::NotActionable)
        ));
    }

    #[test]
    fn test_a_pull_request_is_review_only() {
        let body = br#"{"action":"opened","pull_request":{"number":12,"title":"Add cache","body":"Adds a cache layer.","html_url":"https://github.com/o/r/pull/12","base":{"sha":"1111111111111111111111111111111111111111"},"head":{"sha":"2222222222222222222222222222222222222222"}},"repository":{"full_name":"octocat/hello-world"}}"#;
        let request = parse_action(body, "pull_request", "d", &triggers()).unwrap();
        assert_eq!(request.capability, "read");
        assert!(request.instruction.contains("Do not edit"));
        assert_eq!(request.issue_number, Some(12));
        assert_eq!(request.review_revisions.unwrap().head, "2222222222222222222222222222222222222222");
        let invalid = String::from_utf8_lossy(body).replace("2222222222222222222222222222222222222222", "--force");
        assert!(matches!(parse_action(invalid.as_bytes(), "pull_request", "d", &triggers()), Err(GitHubError::NotActionable)));
    }

    #[test]
    fn test_issue_commands_require_an_allowed_repo_and_ignore_the_bot() {
        let no_repo = br#"{"action":"created","comment":{"body":"/cogmint check CI"}}"#;
        let bot_reply = br#"{"action":"created","repository":{"full_name":"octocat/hello-world"},"sender":{"login":"Cogmint[bot]"},"comment":{"body":"/cogmint check CI"}}"#;
        for body in [no_repo.as_slice(), bot_reply.as_slice()] {
            assert!(matches!(
                parse_action(body, "issue_comment", "d", &triggers()),
                Err(GitHubError::NotActionable)
            ));
        }
    }

    #[test]
    fn test_unlisted_repos_and_disabled_events_are_refused() {
        let evil = br#"{"action":"opened","issue":{"number":1,"title":"t"},"repository":{"full_name":"evil/repo"}}"#;
        assert!(matches!(
            parse_action(evil, "issues", "d", &triggers()),
            Err(GitHubError::RepoNotAllowed(r)) if r == "evil/repo"
        ));
        // an event type with no handler at all is reported, never silently dropped
        let push = br#"{"repository":{"full_name":"octocat/hello-world"}}"#;
        assert!(matches!(
            parse_action(push, "push", "d", &triggers()),
            Err(GitHubError::NotActionable)
        ));
        // a repo the user did allow, but an event they did not enable
        let mut off = triggers();
        off.issue_assigned = false;
        let assigned = br#"{"action":"assigned","issue":{"number":1,"title":"t"},"repository":{"full_name":"octocat/hello-world"},"assignee":{"login":"cogmint[bot]"}}"#;
        assert!(matches!(
            parse_action(assigned, "issues", "d", &off),
            Err(GitHubError::NotActionable)
        ));
        // ...and a review the user did not enable
        let mut no_review = triggers();
        no_review.pull_request_review = false;
        let pr = br#"{"action":"opened","pull_request":{"number":3,"title":"t"},"repository":{"full_name":"octocat/hello-world"}}"#;
        assert!(matches!(
            parse_action(pr, "pull_request", "d", &no_review),
            Err(GitHubError::NotActionable)
        ));
    }

    #[test]
    fn test_verify_then_parse_in_one_step() {
        let body = br#"{"action":"assigned","issue":{"number":42,"title":"Flaky test","body":"CI flakes nightly."},"repository":{"full_name":"octocat/hello-world"},"assignee":{"login":"cogmint[bot]"}}"#;
        let sig = sign(b"top-secret", body);
        let parsed = handle_delivery(
            b"top-secret",
            &headers("abc-123", "issues", &sig),
            body,
            &triggers(),
        )
        .unwrap()
        .unwrap();
        assert_eq!(parsed.delivery_id, "abc-123");
        assert_eq!(parsed.issue_number, Some(42));

        // a delivery whose signature is wrong never reaches the parser
        let bad = vec![
            (SIGNATURE_HEADER.to_string(), "sha256=00".to_string()),
            (EVENT_HEADER.to_string(), "issues".to_string()),
            (DELIVERY_HEADER.to_string(), "abc-123".to_string()),
        ];
        assert!(matches!(
            handle_delivery(b"top-secret", &bad, body, &triggers()),
            Err(GitHubError::SignatureMismatch)
        ));
    }

    #[test]
    fn test_strip_command_requires_the_command_to_lead() {
        assert_eq!(strip_command("/cogmint go", "/cogmint").as_deref(), Some("go"));
        assert_eq!(strip_command("  /cogmint  go ", "/cogmint").as_deref(), Some("go"));
        assert!(strip_command("no keyword", "/cogmint").is_none());
        assert!(strip_command("/cogmint", "/cogmint").is_none());
        assert!(strip_command("/cogmintx go", "/cogmint").is_none());
    }
}