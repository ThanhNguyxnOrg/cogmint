use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::jobs::{
    build_plan, Capability, Intent, JobRecord, JobStatus, PaneLink, PlanTask,
};
use crate::pty::PtyManager;
use tauri::State;
use uuid::Uuid;

/// Turn an intent into a stored, reviewable plan. Nothing is spawned here —
/// the plan exists so a human can look before the runner touches a machine.
#[tauri::command]
pub fn create_job(db: State<'_, Database>, intent: Intent, writers: Option<u32>) -> AppResult<JobRecord> {
    let intent = normalize_intent(intent)?;
    let now = chrono::Utc::now().timestamp_millis();
    let id = format!("job-{}", Uuid::new_v4());
    let plan = build_plan(&intent, writers.unwrap_or(2) as usize, &id);
    let job = JobRecord {
        id,
        intent,
        plan,
        status: JobStatus::Planned,
        created_at: now,
        updated_at: now,
        panes: vec![],
    };
    db.upsert_job(&job)?;
    Ok(job)
}

/// The bridge from intake to jobs: a *verified, stored* delivery becomes a
/// plan. An id that was never verified cannot pass through here.
#[tauri::command]
pub fn plan_job_from_delivery(
    db: State<'_, Database>,
    delivery_id: String,
    repo_path: String,
    capability: String,
    writers: Option<u32>,
) -> AppResult<JobRecord> {
    let Some(delivery) = db.delivery_for_job(&delivery_id)? else {
        return Err(AppError::InvalidInput(format!(
            "no verified delivery with id {delivery_id}"
        )));
    };
    if repo_path.trim().is_empty() {
        return Err(AppError::InvalidInput("repo_path required".into()));
    }
    let intent = Intent {
        source: format!("webhook:{}", delivery.source),
        delivery_id: delivery.id.clone(),
        actor: delivery.source.clone(),
        reply_to: None,
        text: delivery.body.clone(),
        repo_path,
        capability: parse_capability(&capability)?,
    };
    let now = chrono::Utc::now().timestamp_millis();
    let id = format!("job-{}", Uuid::new_v4());
    let plan = build_plan(&intent, writers.unwrap_or(2) as usize, &id);
    let job = JobRecord {
        id,
        intent,
        plan,
        status: JobStatus::Planned,
        created_at: now,
        updated_at: now,
        panes: vec![],
    };
    db.upsert_job(&job)?;
    Ok(job)
}

#[tauri::command]
pub fn list_jobs(db: State<'_, Database>) -> AppResult<Vec<JobRecord>> {
    db.list_jobs()
}

#[tauri::command]
pub fn get_job(db: State<'_, Database>, id: String) -> AppResult<Option<JobRecord>> {
    db.find_job(&id)
}

/// Move a job along its lifecycle. Illegal jumps are refused here rather than
/// silently recorded wrong.
#[tauri::command]
pub fn set_job_status(db: State<'_, Database>, id: String, status: JobStatus) -> AppResult<JobRecord> {
    let Some(mut job) = db.find_job(&id)? else {
        return Err(AppError::InvalidInput(format!("no job with id {id}")));
    };
    if !job.status.can_transition_to(status) {
        return Err(AppError::InvalidInput(format!(
            "{} -> {} is not a legal job transition",
            job.status.label(),
            status.label()
        )));
    }
    job.status = status;
    job.updated_at = chrono::Utc::now().timestamp_millis();
    db.upsert_job(&job)?;
    Ok(job)
}

/// Attach a spawned pane to a plan task (the executor's bookkeeping).
#[tauri::command]
pub fn link_job_pane(
    db: State<'_, Database>,
    id: String,
    task_id: String,
    pane_id: String,
) -> AppResult<JobRecord> {
    let Some(mut job) = db.find_job(&id)? else {
        return Err(AppError::InvalidInput(format!("no job with id {id}")));
    };
    if !job.plan.tasks.iter().any(|t: &PlanTask| t.id == task_id) {
        return Err(AppError::InvalidInput(format!(
            "task {task_id} is not part of job {id}"
        )));
    }
    job.panes.retain(|p: &PaneLink| p.task_id != task_id);
    job.panes.push(PaneLink { task_id, pane_id });
    job.updated_at = chrono::Utc::now().timestamp_millis();
    db.upsert_job(&job)?;
    Ok(job)
}

#[tauri::command]
pub fn delete_job(db: State<'_, Database>, id: String) -> AppResult<()> {
    db.delete_job(&id)
}

/// One plan task, ready to render.
#[tauri::command]
pub fn job_tasks(db: State<'_, Database>, id: String) -> AppResult<Vec<PlanTask>> {
    Ok(db.find_job(&id)?.map(|j| j.plan.tasks).unwrap_or_default())
}

fn parse_capability(v: &str) -> AppResult<Capability> {
    match v {
        "read" => Ok(Capability::Read),
        "worktree" => Ok(Capability::Worktree),
        "push" => Ok(Capability::Push),
        other => Err(AppError::InvalidInput(format!(
            "capability must be read|worktree|push, got {other}"
        ))),
    }
}

fn normalize_intent(intent: Intent) -> AppResult<Intent> {
    let mut intent = intent;
    intent.text = intent.text.trim().to_string();
    intent.repo_path = intent.repo_path.trim().to_string();
    if intent.text.is_empty() {
        return Err(AppError::InvalidInput("intent text required".into()));
    }
    if intent.repo_path.is_empty() {
        return Err(AppError::InvalidInput("intent repo_path required".into()));
    }
    Ok(intent)
}

/// Execute a plan for real: create the writers' worktrees, spawn every task,
/// and deliver each prompt. Returns the pane links it created.
#[tauri::command]
pub fn execute_job(
    db: State<'_, Database>,
    pty: State<'_, PtyManager>,
    id: String,
    program: String,
    custom_args: Option<Vec<String>>,
) -> AppResult<Vec<crate::jobs::PaneLink>> {
    let Some(job) = db.find_job(&id)? else {
        return Err(AppError::InvalidInput(format!("no job with id {id}")));
    };
    if job.status.is_terminal() {
        return Err(AppError::InvalidInput(format!(
            "job {id} is already {}",
            job.status.label()
        )));
    }
    let args = custom_args.unwrap_or_default();
    crate::jobs::runner::execute_job(&db, &pty, &job, &program, &args)
}
