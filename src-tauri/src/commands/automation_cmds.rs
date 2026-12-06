use crate::automations::{
    next_run_at, should_run, Automation, AutomationSchedule, MissedRunPolicy,
};
use crate::db::Database;
use crate::error::{AppError, AppResult};
use serde::{Deserialize, Serialize};
use std::path::Path;
use tauri::State;
use uuid::Uuid;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveAutomationRequest {
    pub id: Option<String>,
    pub name: String,
    pub prompt: String,
    pub harness_id: String,
    pub schedule: String,
    pub minute_of_day: Option<u32>,
    pub workspace_mode: Option<String>,
    pub workspace_id: Option<String>,
    pub base_branch: Option<String>,
    pub precheck: Option<String>,
    pub missed_run_policy: Option<String>,
    pub missed_run_grace_minutes: Option<u32>,
    pub enabled: Option<bool>,
}

#[tauri::command]
pub fn save_automation(
    db: State<'_, Database>,
    req: SaveAutomationRequest,
) -> AppResult<Automation> {
    save(&db, req, chrono::Utc::now().timestamp_millis())
}

fn save(db: &Database, req: SaveAutomationRequest, now: i64) -> AppResult<Automation> {
    let schedule = match req.schedule.as_str() {
        "hourly" => AutomationSchedule::Hourly,
        "daily" => AutomationSchedule::Daily,
        "weekdays" => AutomationSchedule::Weekdays,
        "weekly" => AutomationSchedule::Weekly,
        _ => {
            return Err(AppError::InvalidInput(
                "Unsupported automation schedule".into(),
            ))
        }
    };
    let minute = req.minute_of_day.unwrap_or(120).min(1439);
    let existing = db
        .list_automations()?
        .into_iter()
        .find(|a| Some(&a.id) == req.id.as_ref());
    let workspace = db
        .list_workspaces()?
        .into_iter()
        .find(|w| Some(&w.id) == req.workspace_id.as_ref())
        .ok_or_else(|| AppError::InvalidInput("Select a registered source workspace".into()))?;
    let workspace_mode = req.workspace_mode.unwrap_or_else(|| "existing".into());
    if req.enabled.unwrap_or(true) && !eligible_harness_ids(db)?.contains(&req.harness_id) {
        return Err(AppError::InvalidInput(
            "Automations require a built-in agent with its original command and arguments".into(),
        ));
    }
    if workspace_mode != "existing" && (workspace_mode != "new_per_run" || !workspace.is_git_repo) {
        return Err(AppError::InvalidInput(
            "Fresh worktrees require a Git workspace".into(),
        ));
    }
    if req.prompt.trim().is_empty()
        || req
            .prompt
            .chars()
            .any(|ch| ch.is_control() && !matches!(ch, '\r' | '\n' | '\t'))
    {
        return Err(AppError::InvalidInput(
            "Enter a prompt without terminal control characters".into(),
        ));
    }
    let next_run_at = next_run_at(&schedule, minute, now)
        .ok_or_else(|| AppError::InvalidInput("Could not schedule the next occurrence".into()))?;

    let automation = Automation {
        id: req
            .id
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| Uuid::new_v4().to_string()),
        name: req.name.trim().to_string(),
        prompt: req.prompt,
        harness_id: req.harness_id,
        schedule,
        minute_of_day: minute,
        workspace_mode,
        workspace_id: Some(workspace.id),
        base_branch: req.base_branch,
        precheck: req
            .precheck
            .or_else(|| existing.as_ref().and_then(|a| a.precheck.clone())),
        missed_run_policy: match req.missed_run_policy.as_deref() {
            Some("skip") => MissedRunPolicy::Skip,
            _ => MissedRunPolicy::RunOnceWithinGrace,
        },
        missed_run_grace_minutes: req.missed_run_grace_minutes.unwrap_or(60),
        enabled: req.enabled.unwrap_or(true),
        next_run_at,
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

fn eligible_harness_ids(db: &Database) -> AppResult<Vec<String>> {
    let overrides = db.list_custom_harnesses()?;
    Ok(crate::harness::builtin_harnesses()
        .into_iter()
        .filter(|h| {
            overrides.iter().all(|custom| {
                custom.id != h.id
                    || (custom.command == h.command && custom.default_args == h.default_args)
            })
        })
        .map(|h| h.id)
        .collect())
}

#[tauri::command]
pub fn list_automation_harnesses(db: State<'_, Database>) -> AppResult<Vec<String>> {
    eligible_harness_ids(&db)
}

#[tauri::command]
pub fn delete_automation(db: State<'_, Database>, id: String) -> AppResult<()> {
    db.delete_automation(&id)
}

#[tauri::command]
pub fn claim_due_automations(db: State<'_, Database>) -> AppResult<DueAutomations> {
    let now = chrono::Utc::now().timestamp_millis();
    let mut result = claim(&db, now)?;
    match crate::recurring::plan_due(&db, now) {
        Ok(skipped) => result.skipped.extend(skipped),
        Err(_) => result.skipped.push("Could not plan due recurring templates.".into()),
    }
    Ok(result)
}

#[derive(Default, Serialize)]
pub struct DueAutomations {
    ready: Vec<Automation>,
    skipped: Vec<String>,
}

fn claim(db: &Database, now: i64) -> AppResult<DueAutomations> {
    let harnesses = eligible_harness_ids(db)?;
    let workspaces = db.list_workspaces()?;
    let mut result = DueAutomations::default();
    for automation in db.list_automations()? {
        if !automation.enabled || automation.next_run_at > now {
            continue;
        }
        let Some(next) = next_run_at(&automation.schedule, automation.minute_of_day, now) else {
            continue;
        };
        let due = should_run(&automation, now);
        let reason = if !harnesses.contains(&automation.harness_id) {
            Some("requires a built-in agent with its original command and arguments")
        } else {
            match workspaces.iter().find(|ws| {
                automation.workspace_id.as_deref() == Some(ws.id.as_str())
                    && Path::new(&ws.path).is_dir()
            }) {
                None => Some("source workspace is unavailable"),
                Some(ws) if !ws.trusted => Some(
                    "workspace is in Restricted Mode. Trust this workspace to allow scheduled automations",
                ),
                Some(_) => None,
            }
        };
        let run = due && reason.is_none();
        if db.advance_automation(&automation, next, run.then_some(now))? && due {
            if let Some(reason) = reason {
                result
                    .skipped
                    .push(format!("{}: {reason}.", automation.name));
            } else {
                result.ready.push(automation);
            }
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn request(schedule: &str) -> SaveAutomationRequest {
        serde_json::from_value(json!({
            "name": "Triage", "prompt": "Summarize changes", "harnessId": "claude",
            "schedule": schedule, "workspaceId": "ws", "precheck": "echo stored only",
        }))
        .unwrap()
    }

    #[test]
    fn save_requires_a_registered_workspace_and_supported_schedule() {
        let db = Database::open_in_memory().unwrap();
        assert!(save(&db, request("daily"), 0)
            .unwrap_err()
            .to_string()
            .contains("registered source workspace"));
        assert!(save(&db, request("FREQ=DAILY"), 0)
            .unwrap_err()
            .to_string()
            .contains("Unsupported automation schedule"));
    }

    #[test]
    fn claim_advances_both_deliverable_and_skipped_occurrences_without_backfill() {
        let db = Database::open_in_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        register_workspace(&db, dir.path());
        let now =
            next_run_at(&AutomationSchedule::Hourly, 0, 1_700_000_000_000).unwrap() + 15 * 60_000;
        for (id, grace) in [("within", 20), ("outside", 5)] {
            db.upsert_automation(&Automation {
                id: id.into(),
                name: id.into(),
                prompt: "Summarize changes".into(),
                harness_id: "claude".into(),
                schedule: AutomationSchedule::Hourly,
                minute_of_day: 0,
                workspace_mode: "existing".into(),
                workspace_id: Some("ws".into()),
                base_branch: None,
                precheck: Some("echo stored only".into()),
                missed_run_policy: MissedRunPolicy::RunOnceWithinGrace,
                missed_run_grace_minutes: grace,
                enabled: true,
                next_run_at: now - 2 * 3_600_000,
                last_run_at: None,
                created_at: 0,
                updated_at: 0,
            })
            .unwrap();
        }
        let claimed = claim(&db, now).unwrap().ready;
        assert_eq!(claimed.len(), 1);
        assert_eq!(claimed[0].id, "within");
        assert_eq!(claimed[0].precheck.as_deref(), Some("echo stored only"));
        assert!(claim(&db, now).unwrap().ready.is_empty());
        for automation in db.list_automations().unwrap() {
            assert!(automation.next_run_at > now);
            assert_eq!(
                automation.last_run_at,
                (automation.id == "within").then_some(now)
            );
        }
    }

    #[test]
    fn restricted_automations_are_skipped_and_do_not_backfill_after_grant() {
        let db = Database::open_in_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        crate::trust::register_test_workspace(&db, "ws", dir.path());
        let automation = save(&db, request("daily"), 1_700_000_000_000).unwrap();
        let now = automation.next_run_at;
        let due = claim(&db, now).unwrap();
        assert!(due.ready.is_empty());
        assert_eq!(due.skipped.len(), 1);
        assert!(due.skipped[0].contains("workspace is in Restricted Mode"));
        let saved = db.list_automations().unwrap().pop().unwrap();
        assert!(saved.next_run_at > now);
        assert_eq!(saved.last_run_at, None);
        db.trust_path(dir.path()).unwrap();
        assert!(claim(&db, now).unwrap().ready.is_empty());
    }

    fn register_workspace(db: &Database, dir: &Path) {
        let path = dir.to_string_lossy().into_owned();
        db.upsert_project(&crate::db::ProjectRecord {
            id: "project".into(),
            name: "Project".into(),
            root_path: path.clone(),
            is_git_repo: false,
            created_at: 0,
        })
        .unwrap();
        db.upsert_workspace(&crate::db::WorkspaceRecord {
            id: "ws".into(),
            project_id: "project".into(),
            name: "Workspace".into(),
            path,
            branch: None,
            is_git_repo: false,
            is_worktree: false,
            shell_profile: None,
            trusted: false,
        })
        .unwrap();
        db.trust_path(dir).unwrap();
    }

    #[test]
    fn claim_reports_unavailable_workspace_and_subsequently_edited_harness() {
        let db = Database::open_in_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        register_workspace(&db, dir.path());
        let automation = save(&db, request("daily"), 1_700_000_000_000).unwrap();
        let mut edited = save(&db, request("daily"), 1_700_000_000_000).unwrap();
        edited.harness_id = "codex".into();
        db.upsert_automation(&edited).unwrap();
        db.upsert_custom_harness(&crate::db::CustomHarnessRecord {
            id: "codex".into(),
            name: "Edited Codex".into(),
            command: "custom".into(),
            default_args: Vec::new(),
            accent_color: String::new(),
            enabled: true,
            icon_id: None,
        })
        .unwrap();
        assert!(!eligible_harness_ids(&db)
            .unwrap()
            .contains(&edited.harness_id));
        dir.close().unwrap();
        let result = claim(&db, automation.next_run_at).unwrap();
        assert!(result.ready.is_empty());
        assert_eq!(result.skipped.len(), 2);
        assert!(result
            .skipped
            .iter()
            .any(|s| s.contains("original command")));
        assert!(result
            .skipped
            .iter()
            .any(|s| s.contains("source workspace is unavailable")));
        assert!(claim(&db, automation.next_run_at)
            .unwrap()
            .skipped
            .is_empty());
    }
}
