use crate::db::{ApprovalEventRecord, ApprovalPolicyRecord, Database};
use crate::error::{AppError, AppResult};
use crate::harness::policy;
use serde::{Deserialize, Serialize};
use tauri::State;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalPolicyView {
    harness_id: String,
    enabled: bool,
    updated_at: i64,
}

impl From<ApprovalPolicyRecord> for ApprovalPolicyView {
    fn from(record: ApprovalPolicyRecord) -> Self {
        Self {
            enabled: policy::is_enabled(&record),
            harness_id: record.harness_id,
            updated_at: record.updated_at,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveApprovalPolicyRequest {
    harness_id: String,
    enabled: bool,
}

#[tauri::command]
pub fn save_approval_policy(
    db: State<'_, Database>,
    request: SaveApprovalPolicyRequest,
) -> AppResult<ApprovalPolicyView> {
    if !policy::supports(&request.harness_id) {
        return Err(AppError::InvalidInput("No native policy is configured for this harness.".into()));
    }
    let record = ApprovalPolicyRecord {
        harness_id: request.harness_id,
        enabled: request.enabled,
        rules_json: policy::NATIVE_POLICY_VERSION.into(),
        updated_at: chrono::Utc::now().timestamp_millis(),
    };
    db.upsert_approval_policy(&record)?;
    Ok(record.into())
}

#[tauri::command]
pub fn load_approval_policies(db: State<'_, Database>) -> AppResult<Vec<ApprovalPolicyView>> {
    Ok(db.list_approval_policies()?.into_iter().map(Into::into).collect())
}

#[tauri::command]
pub fn list_approval_events(
    db: State<'_, Database>,
    limit: Option<i64>,
) -> AppResult<Vec<ApprovalEventRecord>> {
    db.list_approval_events(limit.unwrap_or(100))
}