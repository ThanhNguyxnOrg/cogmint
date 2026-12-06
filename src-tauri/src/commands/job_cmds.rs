use crate::adapters::github_app::{CheckTarget, GitHubApp};
use crate::adapters::github_store::GitHubSettings;
use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::jobs::{Capability, Intent, JobRecord, JobStatus, RateLimit};
use std::sync::Mutex;
use tauri::{AppHandle, Manager, State};

pub fn job_plan_limit() -> Mutex<RateLimit> {
    Mutex::new(RateLimit::new(10, 1.0))
}

fn claim_plan_slot(limit: &Mutex<RateLimit>) -> AppResult<()> {
    if !limit
        .lock()
        .map_err(|_| AppError::InvalidInput("job planner unavailable".into()))?
        .allow_now()
    {
        return Err(AppError::InvalidInput(
            "Too many plans; try again shortly".into(),
        ));
    }
    Ok(())
}

#[tauri::command]
pub fn plan_job_from_delivery(
    db: State<'_, Database>,
    limit: State<'_, Mutex<RateLimit>>,
    source: String,
    delivery_id: String,
    workspace_id: String,
    capability: Capability,
    writers: Option<usize>,
) -> AppResult<JobRecord> {
    plan_delivery(
        &db,
        &limit,
        &source,
        &delivery_id,
        &workspace_id,
        capability,
        writers,
    )
}

fn plan_delivery(
    db: &Database,
    limit: &Mutex<RateLimit>,
    source: &str,
    delivery_id: &str,
    workspace_id: &str,
    capability: Capability,
    writers: Option<usize>,
) -> AppResult<JobRecord> {
    let delivery = db
        .find_webhook_delivery(source, delivery_id)?
        .ok_or_else(|| AppError::InvalidInput("Verified delivery not found".into()))?;
    let workspace = db
        .list_workspaces()?
        .into_iter()
        .find(|ws| {
            ws.id == workspace_id && ws.is_git_repo && std::path::Path::new(&ws.path).is_dir()
        })
        .ok_or_else(|| AppError::InvalidInput("Choose an available Git workspace".into()))?;
    let text = crate::adapters::reply::display_delivery_body(&delivery);
    let reply_to = delivery.connector.then(|| delivery.source.clone());
    let job = JobRecord::planned(
        Intent {
            source: format!("webhook:{}", delivery.source),
            delivery_id: delivery.id,
            actor: delivery.source,
            reply_to,
            text,
            repo_path: workspace.path,
            capability,
        },
        writers.unwrap_or(2),
    )?;
    claim_plan_slot(limit)?;
    db.upsert_job(&job)?;
    Ok(job)
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JobView {
    #[serde(flatten)]
    job: JobRecord,
    can_reply: bool,
}

#[tauri::command]
pub fn list_jobs(db: State<'_, Database>) -> AppResult<Vec<JobView>> {
    db.list_jobs()?
        .into_iter()
        .map(|job| {
            let can_reply = job.headless.is_none()
                && crate::jobs::connector_delivery(&db, &job)?.is_some();
            Ok(JobView { job, can_reply })
        })
        .collect()
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JobStatusResult {
    reply_sent: bool,
    check_warning: Option<String>,
}

#[tauri::command]
pub async fn set_job_status(
    db: State<'_, Database>,
    app: State<'_, GitHubApp>,
    handle: AppHandle,
    id: String,
    status: JobStatus,
    summary: Option<String>,
) -> AppResult<JobStatusResult> {
    if db.is_headless_job(&id)? {
        if status == JobStatus::Cancelled && handle.try_state::<crate::ingest::server::WebhookServer>()
            .is_some_and(|server| server.coordinator.cancel(&id))
        {
            return Ok(JobStatusResult { reply_sent: false, check_warning: None });
        }
        return Err(AppError::InvalidInput("Headless job status is managed by the coordinator".into()));
    }
    let delivery = if status == JobStatus::Running || status.is_terminal() {
        db.github_job_delivery(&id)?
    } else {
        None
    };
    let _checks = if delivery.is_some() {
        Some(app.checks.lock().await)
    } else {
        None
    };
    let was_integrated = delivery.is_some()
        && status == JobStatus::Integrated
        && db.find_job(&id)?.is_some_and(|job| job.status == status);
    let reply = if status == JobStatus::Integrated {
        crate::jobs::complete_job(&db, &app, &id, summary.as_deref()).await
    } else {
        db.transition_job(&id, status, chrono::Utc::now().timestamp_millis())?;
        Ok(false)
    };
    let mut check_warning = None;
    if let Some(delivery) = delivery {
        if reply.is_ok()
            || (!was_integrated && db.find_job(&id)?.is_some_and(|job| job.status == status))
        {
            if let Err(err) = report_check(&db, &app, &id, status, &delivery).await {
                check_warning = Some(format!(
                    "Job status saved. GitHub check not reported: {err}"
                ));
            }
        }
    }
    match (reply, check_warning) {
        (Ok(reply_sent), check_warning) => Ok(JobStatusResult {
            reply_sent,
            check_warning,
        }),
        (Err(err), Some(warning)) => Err(AppError::External(format!("{err}. {warning}"))),
        (Err(err), None) => Err(err),
    }
}

#[tauri::command]
pub async fn resend_job_reply(
    db: State<'_, Database>,
    app: State<'_, GitHubApp>,
    id: String,
) -> AppResult<bool> {
    crate::jobs::resend_job_reply(&db, &app, &id).await
}

async fn report_check(
    db: &Database,
    app: &GitHubApp,
    job_id: &str,
    status: JobStatus,
    delivery_id: &str,
) -> AppResult<()> {
    let settings = db.get_github_settings()?;
    if settings.app_id.is_empty() {
        return Ok(());
    }
    let Some(target) = db
        .verified_github_body(delivery_id)?
        .and_then(|body| CheckTarget::from_delivery(&body, &settings))
    else {
        return Ok(());
    };
    if status == JobStatus::Running {
        let run_id = target.start(app, &settings, job_id).await?;
        db.save_github_check(job_id, &settings.app_id, run_id)?;
    } else if let Some((app_id, run_id)) = db.github_check(job_id)? {
        if app_id != settings.app_id {
            return Err(AppError::InvalidInput(
                "The GitHub App changed after the check started".into(),
            ));
        }
        target.complete(app, &settings, run_id, status).await?;
    }
    Ok(())
}

#[tauri::command]
pub async fn delete_job(db: State<'_, Database>, handle: AppHandle, id: String) -> AppResult<()> {
    if handle.try_state::<crate::ingest::server::WebhookServer>()
        .is_some_and(|server| server.coordinator.is_active(&id))
    {
        return Err(AppError::InvalidInput("Cannot delete an active headless job".into()));
    }
    let app = handle.state::<GitHubApp>();
    let delivery = db.github_job_delivery(&id).ok().flatten();
    let _checks = if delivery.is_some() {
        Some(app.checks.lock().await)
    } else {
        None
    };
    delete_job_with_check(
        &db,
        &id,
        delivery.as_deref(),
        |target, settings, run_id, status| {
            let handle = handle.clone();
            tauri::async_runtime::spawn(async move {
                let app = handle.state::<GitHubApp>();
                let _ = target.complete(&app, &settings, run_id, status).await;
            });
        },
    )
}

fn delete_job_with_check(
    db: &Database,
    id: &str,
    delivery_id: Option<&str>,
    schedule: impl FnOnce(CheckTarget, GitHubSettings, u64, JobStatus),
) -> AppResult<()> {
    if let Some(delivery_id) = delivery_id {
        if let Ok(Some((target, settings, run_id))) = cancellation_target(db, id, delivery_id) {
            schedule(target, settings, run_id, JobStatus::Cancelled);
        }
    }
    db.delete_job(id)
}

fn cancellation_target(
    db: &Database,
    job_id: &str,
    delivery_id: &str,
) -> AppResult<Option<(CheckTarget, GitHubSettings, u64)>> {
    if !db.job_has_active_check(job_id)? {
        return Ok(None);
    }
    let Some((app_id, run_id)) = db.github_check(job_id)? else {
        return Ok(None);
    };
    let settings = db.get_github_settings()?;
    if settings.app_id.is_empty() || settings.app_id != app_id {
        return Ok(None);
    }
    Ok(db
        .verified_github_body(delivery_id)?
        .and_then(|body| CheckTarget::from_delivery(&body, &settings))
        .map(|target| (target, settings, run_id)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jobs::build_plan;

    #[test]
    fn deleting_a_job_schedules_cancellation_only_for_active_github_checks() {
        let db = Database::open_in_memory().unwrap();
        db.save_github_settings(&GitHubSettings {
            app_id: "42".into(),
            allowed_repos: vec!["octocat/hello-world".into()],
            ..Default::default()
        })
        .unwrap();
        let body = serde_json::json!({
            "installation": { "id": 2 },
            "repository": { "full_name": "octocat/hello-world" },
            "pull_request": { "head": { "sha": "a".repeat(40) } },
        });
        db.lock_conn().unwrap().execute(
            "INSERT INTO webhook_deliveries (id, source, timestamp, body, received_at, body_digest)
             VALUES ('delivery', 'github', 0, ?1, 0, X'01')",
            [body.to_string()],
        ).unwrap();
        let intent = Intent {
            source: "webhook:github".into(),
            delivery_id: "delivery".into(),
            actor: "github".into(),
            reply_to: None,
            text: "review this".into(),
            repo_path: "/repo".into(),
            capability: Capability::Read,
        };
        for (status, expected) in [
            (JobStatus::Running, true),
            (JobStatus::Review, true),
            (JobStatus::Integrated, false),
        ] {
            let id = "job";
            db.upsert_job(&JobRecord {
                id: id.into(),
                intent: intent.clone(),
                plan: build_plan(&intent, 0, id),
                status,
                reply_status: None,
                reply_summary: None,
                created_at: 0,
                updated_at: 0,
                panes: vec![],
                headless: None,
            })
            .unwrap();
            db.save_github_check(id, "42", 123).unwrap();
            let mut scheduled = false;
            delete_job_with_check(&db, id, Some("delivery"), |_, settings, run_id, status| {
                assert_eq!(settings.app_id, "42");
                assert_eq!(run_id, 123);
                assert_eq!(status, JobStatus::Cancelled);
                assert!(db.github_check(id).unwrap().is_some());
                scheduled = true;
            })
            .unwrap();
            assert_eq!(scheduled, expected);
            assert!(db.list_jobs().unwrap().is_empty());
            assert!(db.github_check(id).unwrap().is_none());
        }
    }

    #[test]
    fn plans_require_the_exact_stored_delivery_and_available_workspace() {
        use crate::db::journal::{ProjectRecord, WorkspaceRecord};
        let db = Database::open_in_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().to_str().unwrap().to_string();
        db.upsert_project(&ProjectRecord {
            id: "project".into(),
            name: "Project".into(),
            root_path: path.clone(),
            is_git_repo: true,
            created_at: 0,
        })
        .unwrap();
        db.upsert_workspace(&WorkspaceRecord {
            id: "workspace".into(),
            project_id: "project".into(),
            name: "Workspace".into(),
            path,
            branch: None,
            is_git_repo: true,
            is_worktree: false,
            shell_profile: None,
            trusted: false,
        })
        .unwrap();
        db.record_webhook_delivery("same-id", "source-a", 1, "review this")
            .unwrap();
        db.record_webhook_delivery("same-id", "source-b", 1, "!push fix this")
            .unwrap();
        let limit = Mutex::new(RateLimit::new(1, 0.0));
        let plan = |source, workspace| {
            plan_delivery(
                &db,
                &limit,
                source,
                "same-id",
                workspace,
                Capability::Push,
                Some(3),
            )
        };
        assert!(plan("unknown", "workspace").is_err());
        assert!(plan("source-b", "unknown").is_err());
        assert!(db.list_jobs().unwrap().is_empty());
        let job = plan("source-b", "workspace").unwrap();
        assert_eq!(job.intent.source, "webhook:source-b");
        assert!(job.plan.may_push);
        assert_eq!(job.plan.tasks.len(), 5);
        assert!(plan("source-a", "workspace").is_err());
        assert_eq!(db.list_jobs().unwrap().len(), 1);
    }
}
