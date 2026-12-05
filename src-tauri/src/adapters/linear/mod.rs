pub(crate) mod commands;
mod oauth;
mod store;

use crate::adapters::JobRequest;
use crate::db::Database;
use crate::jobs::Capability;
use serde_json::Value;

pub(crate) const EVENT_PATH: &str = "/linear/events";
const MAX_SKEW_MS: u64 = 60_000;

#[derive(Clone, Copy, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
enum AuthMode {
    App,
    ApiKey,
}

#[derive(Clone, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct Identity {
    mode: AuthMode,
    user_id: String,
    organization_id: String,
}

struct LinearDelivery {
    request: JobRequest,
    actor: String,
    event_key: String,
}

#[derive(Debug, PartialEq, Eq)]
enum LinearError {
    Unauthorized,
    InvalidPayload,
    Expired,
}

fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    let mut values = headers
        .iter()
        .filter(|(key, _)| key.eq_ignore_ascii_case(name));
    let (_, value) = values.next()?;
    values.next().is_none().then_some(value.as_str())
}

fn verify_delivery(
    headers: &[(String, String)],
    body: &[u8],
    secret: &str,
    now_ms: u64,
) -> Result<(uuid::Uuid, Value), LinearError> {
    let signature = header(headers, "Linear-Signature")
        .filter(|signature| signature.len() == 64)
        .and_then(|signature| hex::decode(signature).ok())
        .ok_or(LinearError::Unauthorized)?;
    let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, secret.as_bytes());
    ring::hmac::verify(&key, body, &signature).map_err(|_| LinearError::Unauthorized)?;
    let payload: Value = serde_json::from_slice(body).map_err(|_| LinearError::InvalidPayload)?;
    let timestamp = payload["webhookTimestamp"]
        .as_u64()
        .ok_or(LinearError::InvalidPayload)?;
    if timestamp.abs_diff(now_ms) > MAX_SKEW_MS {
        return Err(LinearError::Expired);
    }
    let delivery_id = header(headers, "Linear-Delivery")
        .and_then(|s| uuid::Uuid::parse_str(s).ok())
        .ok_or(LinearError::InvalidPayload)?;
    Ok((delivery_id, payload))
}

fn parse_assignment(
    id: uuid::Uuid,
    payload: &Value,
    identity: &Identity,
) -> Result<Option<LinearDelivery>, LinearError> {
    // Linear's Issue webhook schema includes both assigneeId and delegateId.
    // An app is delegated an issue, not made its human assignee.
    if payload["type"] != "Issue" || payload["organizationId"] != identity.organization_id {
        return Ok(None);
    }
    let field = match identity.mode {
        AuthMode::App => "delegateId",
        AuthMode::ApiKey => "assigneeId",
    };
    let issue = &payload["data"];
    if issue[field] != identity.user_id {
        return Ok(None);
    }
    let assigned = match payload["action"].as_str() {
        Some("create") => true,
        Some("update") => payload["updatedFrom"].get(field).is_some_and(|previous| {
            (previous.is_null() || previous.is_string()) && previous != &issue[field]
        }),
        _ => false,
    };
    if !assigned {
        return Ok(None);
    }
    let required = |name: &str| {
        issue[name]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .ok_or(LinearError::InvalidPayload)
    };
    let issue_id = required("id")?;
    let update_time = required("updatedAt")?;
    let title = format!("{}: {}", required("identifier")?, required("title")?);
    let description = issue["description"].as_str().unwrap_or("").trim();
    let instruction = if description.is_empty() {
        title.clone()
    } else {
        format!("{title}\n\n{description}")
    };
    let event = serde_json::json!([identity.organization_id, issue_id, update_time, field]);
    let event_key = hex::encode(ring::digest::digest(
        &ring::digest::SHA256,
        event.to_string().as_bytes(),
    ));
    let reply_to = payload["url"].as_str().map(str::to_owned);
    Ok(Some(LinearDelivery {
        event_key,
        actor: payload["actor"]["id"].as_str().unwrap_or("linear").into(),
        request: JobRequest {
            delivery_id: id.to_string(),
            instruction,
            repo_key: None,
            title: Some(title),
            capability: Capability::Worktree.label().into(),
            reply_to,
        },
    }))
}

#[cfg(test)]
mod tests;

pub(crate) fn handle_delivery(
    db: &Database,
    method: &str,
    headers: &[(String, String)],
    body: &[u8],
) -> (u16, &'static str, &'static str) {
    if !method.eq_ignore_ascii_case("POST") {
        return (405, "Method Not Allowed", r#"{"ok":false}"#);
    }
    let unavailable = (503, "Service Unavailable", r#"{"ok":false}"#);
    let Ok(settings) = store::load(db) else {
        return unavailable;
    };
    let Some(identity) = settings.identity.as_ref().filter(|_| settings.enabled) else {
        return (404, "Not Found", r#"{"ok":false}"#);
    };
    let now = chrono::Utc::now().timestamp_millis().max(0) as u64;
    let delivery = verify_delivery(headers, body, &settings.webhook_secret, now)
        .and_then(|(id, payload)| parse_assignment(id, &payload, identity));
    match delivery {
        Err(LinearError::Unauthorized) => (401, "Unauthorized", r#"{"ok":false}"#),
        Err(LinearError::InvalidPayload | LinearError::Expired) => {
            (400, "Bad Request", r#"{"ok":false}"#)
        }
        Ok(delivery) => {
            if let Some(delivery) = delivery {
                if store::plan_delivery(db, &settings, delivery).is_err() {
                    return unavailable;
                }
            }
            (200, "OK", r#"{"ok":true}"#)
        }
    }
}
