use crate::db::{ApprovalEventRecord, ApprovalPolicyRecord, Database};
use crate::error::AppResult;
use crate::harness::policy::NativePolicy;
use serde::Serialize;
use tauri::State;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalPolicyView {
    harness_id: String,
    policy: NativePolicy,
    updated_at: i64,
}

impl ApprovalPolicyView {
    fn from_record(record: ApprovalPolicyRecord) -> Option<Self> {
        Some(Self {
            policy: NativePolicy::from_record(&record)?,
            harness_id: record.harness_id,
            updated_at: record.updated_at,
        })
    }
}

#[tauri::command]
pub(crate) fn save_approval_policy(
    db: State<'_, Database>,
    request: NativePolicy,
) -> AppResult<ApprovalPolicyView> {
    let record = request.into_record(chrono::Utc::now().timestamp_millis())?;
    let policy = NativePolicy::from_record(&record)
        .ok_or_else(|| crate::error::AppError::InvalidInput("Invalid native policy.".into()))?;
    db.upsert_approval_policy(&record)?;
    Ok(ApprovalPolicyView {
        policy,
        harness_id: record.harness_id,
        updated_at: record.updated_at,
    })
}

#[tauri::command]
pub fn load_approval_policies(db: State<'_, Database>) -> AppResult<Vec<ApprovalPolicyView>> {
    Ok(db
        .list_approval_policies()?
        .into_iter()
        .filter_map(ApprovalPolicyView::from_record)
        .collect())
}

#[tauri::command]
pub fn list_approval_events(
    db: State<'_, Database>,
    limit: Option<i64>,
) -> AppResult<Vec<ApprovalEventRecord>> {
    db.list_approval_events(limit.unwrap_or(100))
}
