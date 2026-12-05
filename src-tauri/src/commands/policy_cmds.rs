use crate::db::{ApprovalEventRecord, ApprovalPolicyRecord, Database};
use crate::error::AppResult;
use crate::harness::policy::{self, ApprovalPolicy};
use crate::pty::PtyManager;
use serde::{Deserialize, Serialize};
use tauri::State;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalPolicyView {
    pub harness_id: String,
    pub enabled: bool,
    pub rules: Vec<policy::ApprovalRule>,
    pub updated_at: i64,
}

fn to_view(harness_id: &str, rec: Option<&ApprovalPolicyRecord>) -> ApprovalPolicyView {
    match rec {
        Some(r) => ApprovalPolicyView {
            harness_id: r.harness_id.clone(),
            enabled: r.enabled,
            rules: serde_json::from_str(&r.rules_json).unwrap_or_else(|_| policy::default_rules()),
            updated_at: r.updated_at,
        },
        None => ApprovalPolicyView {
            harness_id: harness_id.to_string(),
            enabled: false,
            rules: policy::default_rules(),
            updated_at: 0,
        },
    }
}

/// Read one harness policy (defaults when none stored yet).
#[tauri::command]
pub fn get_approval_policy(
    db: State<'_, Database>,
    harness_id: String,
) -> AppResult<ApprovalPolicyView> {
    Ok(to_view(&harness_id, db.get_approval_policy(&harness_id)?.as_ref()))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveApprovalPolicyRequest {
    pub harness_id: String,
    pub enabled: bool,
    pub rules: Vec<policy::ApprovalRule>,
}

/// Save one harness policy and push it to the live PTY manager.
#[tauri::command]
pub fn save_approval_policy(
    db: State<'_, Database>,
    pty: State<'_, PtyManager>,
    request: SaveApprovalPolicyRequest,
) -> AppResult<ApprovalPolicyView> {
    let now_ms = chrono::Utc::now().timestamp_millis();
    let rules_json = serde_json::to_string(&request.rules).unwrap_or_else(|_| "[]".into());
    let rec = ApprovalPolicyRecord {
        harness_id: request.harness_id.clone(),
        enabled: request.enabled,
        rules_json,
        updated_at: now_ms,
    };
    db.upsert_approval_policy(&rec)?;

    let policy = ApprovalPolicy {
        harness_id: request.harness_id.clone(),
        enabled: request.enabled,
        rules: request.rules,
        updated_at: now_ms,
    };
    pty.set_approval_policy(policy);

    Ok(to_view(&request.harness_id, Some(&rec)))
}

/// Load every stored policy into the running PTY manager (call on boot).
#[tauri::command]
pub fn load_approval_policies(
    db: State<'_, Database>,
    pty: State<'_, PtyManager>,
) -> AppResult<Vec<ApprovalPolicyView>> {
    let records = db.list_approval_policies()?;
    let mut views = Vec::with_capacity(records.len());
    for rec in records {
        let policy = ApprovalPolicy {
            harness_id: rec.harness_id.clone(),
            enabled: rec.enabled,
            rules: serde_json::from_str(&rec.rules_json).unwrap_or_else(|_| policy::default_rules()),
            updated_at: rec.updated_at,
        };
        pty.set_approval_policy(policy);
        views.push(to_view(&rec.harness_id, Some(&rec)));
    }
    Ok(views)
}

/// Audit log of auto-answered (or surfaced) approvals.
#[tauri::command]
pub fn list_approval_events(
    db: State<'_, Database>,
    limit: Option<i64>,
) -> AppResult<Vec<ApprovalEventRecord>> {
    db.list_approval_events(limit.unwrap_or(100))
}

#[tauri::command]
pub fn record_approval_event(
    db: State<'_, Database>,
    event: ApprovalEventRecord,
) -> AppResult<()> {
    db.record_approval_event(&event)
}