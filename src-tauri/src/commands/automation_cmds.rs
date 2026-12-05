use crate::automations::{
    next_run_at, Automation, AutomationSchedule, MissedRunPolicy,
};
use crate::db::Database;
use crate::error::AppResult;
use serde::Deserialize;
use tauri::State;
use uuid::Uuid;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveAutomationRequest {
    pub id: Option<String>,
    pub name: String,
    pub prompt: String,
    pub harness_id: String,
    /// "hourly" | "daily" | "weekdays" | "weekly" | {"custom": "<rrule>"}
    pub schedule: serde_json::Value,
    pub minute_of_day: Option<u32>,
    pub workspace_mode: Option<String>,
    pub workspace_id: Option<String>,
    pub base_branch: Option<String>,
    pub precheck: Option<String>,
    pub missed_run_policy: Option<String>,
    pub missed_run_grace_minutes: Option<u32>,
    pub enabled: Option<bool>,
}

fn parse_schedule(v: &serde_json::Value) -> AutomationSchedule {
    match v {
        serde_json::Value::String(s) => match s.as_str() {
            "hourly" => AutomationSchedule::Hourly,
            "weekdays" => AutomationSchedule::Weekdays,
            "weekly" => AutomationSchedule::Weekly,
            "daily" => AutomationSchedule::Daily,
            other => AutomationSchedule::Custom(other.to_string()),
        },
        serde_json::Value::Object(o) => {
            if let Some(c) = o.get("custom").and_then(|c| c.as_str()) {
                AutomationSchedule::Custom(c.to_string())
            } else {
                AutomationSchedule::Daily
            }
        }
        _ => AutomationSchedule::Daily,
    }
}

#[tauri::command]
pub fn save_automation(
    db: State<'_, Database>,
    req: SaveAutomationRequest,
) -> AppResult<Automation> {
    let now = chrono::Utc::now().timestamp_millis();
    let schedule = parse_schedule(&req.schedule);
    let minute = req.minute_of_day.unwrap_or(120).min(1439);
    let existing = req
        .id
        .as_ref()
        .and_then(|id| db.list_automations().ok().and_then(|l| l.into_iter().find(|a| &a.id == id)));

    let automation = Automation {
        id: req.id.filter(|s| !s.is_empty()).unwrap_or_else(|| Uuid::new_v4().to_string()),
        name: req.name.trim().to_string(),
        prompt: req.prompt,
        harness_id: req.harness_id,
        schedule,
        minute_of_day: minute,
        workspace_mode: req.workspace_mode.unwrap_or_else(|| "new_per_run".into()),
        workspace_id: req.workspace_id,
        base_branch: req.base_branch,
        precheck: req.precheck.filter(|s| !s.trim().is_empty()),
        missed_run_policy: match req.missed_run_policy.as_deref() {
            Some("skip") => MissedRunPolicy::Skip,
            _ => MissedRunPolicy::RunOnceWithinGrace,
        },
        missed_run_grace_minutes: req.missed_run_grace_minutes.unwrap_or(60),
        enabled: req.enabled.unwrap_or(true),
        next_run_at: next_run_at(&parse_schedule(&req.schedule), minute, now),
        last_run_at: existing.as_ref().and_then(|e| e.last_run_at),
        created_at: existing.as_ref().map(|e| e.created_at).unwrap_or(now),
        updated_at: now,
    };
    if automation.name.is_empty() {
        return Err(crate::error::AppError::InvalidInput("name required".into()));
    }
    db.upsert_automation(&automation)?;
    Ok(automation)
}

#[tauri::command]
pub fn list_automations(db: State<'_, Database>) -> AppResult<Vec<Automation>> {
    db.list_automations()
}

#[tauri::command]
pub fn delete_automation(db: State<'_, Database>, id: String) -> AppResult<()> {
    db.delete_automation(&id)
}

/// Automations whose time has come, honoring each one's missed-run policy.
/// Returns them so the caller can spawn the pane and advance `next_run_at`.
#[tauri::command]
pub fn due_automations(db: State<'_, Database>) -> AppResult<Vec<Automation>> {
    let now = chrono::Utc::now().timestamp_millis();
    Ok(crate::automations::due_automations(&db.list_automations()?, now)
        .into_iter()
        .cloned()
        .collect())
}

/// Mark an automation as just run and schedule its next occurrence.
#[tauri::command]
pub fn mark_automation_run(db: State<'_, Database>, id: String) -> AppResult<()> {
    let now = chrono::Utc::now().timestamp_millis();
    let Some(mut a) = db.list_automations()?.into_iter().find(|a| a.id == id) else {
        return Ok(());
    };
    a.last_run_at = Some(now);
    a.next_run_at = next_run_at(&a.schedule, a.minute_of_day, now);
    a.updated_at = now;
    db.upsert_automation(&a)
}
