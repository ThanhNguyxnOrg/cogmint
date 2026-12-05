//! Job persistence: the normalized intent, its plan, and where every task
//! stands. Jobs are created from a verified delivery (or an automation) and
//! only executed by the runner in a separate step — the plan is reviewable
//! before anything is spawned.

use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};

use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::jobs::coordinator::HeadlessRun;
use crate::jobs::{
    build_plan, strip_push_keyword, Capability, Intent, JobPlan, JobStatus, PlanTask, TaskRole,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobRecord {
    pub id: String,
    pub intent: Intent,
    pub plan: JobPlan,
    pub status: JobStatus,
    pub reply_status: Option<JobReplyStatus>,
    pub reply_summary: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
    /// Set when the executor attached a pane to a task.
    pub panes: Vec<PaneLink>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headless: Option<HeadlessRun>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobReplyStatus {
    Expired,
    Sent,
    Rejected,
    Unconfirmed,
}

impl JobReplyStatus {
    fn label(self) -> &'static str {
        match self {
            Self::Expired => "expired",
            Self::Sent => "sent",
            Self::Rejected => "rejected",
            Self::Unconfirmed => "unconfirmed",
        }
    }

    fn from_label(label: &str) -> Option<Self> {
        match label {
            "expired" => Some(Self::Expired),
            "sent" => Some(Self::Sent),
            "rejected" => Some(Self::Rejected),
            "unconfirmed" => Some(Self::Unconfirmed),
            _ => None,
        }
    }
}

impl JobRecord {
    pub(crate) fn planned(mut intent: Intent, writers: usize) -> AppResult<Self> {
        intent.text = intent.text.trim().to_string();
        if strip_push_keyword(&intent.text).is_empty() {
            return Err(AppError::InvalidInput("intent text required".into()));
        }
        let id = format!("job-{}", uuid::Uuid::new_v4());
        let now = chrono::Utc::now().timestamp_millis();
        Ok(Self {
            plan: build_plan(&intent, writers, &id),
            id,
            intent,
            status: JobStatus::Planned,
            reply_status: None,
            reply_summary: None,
            created_at: now,
            updated_at: now,
            panes: vec![],
            headless: None,
        })
    }
    pub(crate) fn persist(&self, conn: &rusqlite::Connection) -> AppResult<()> {
        conn.execute(
            "INSERT INTO jobs (id, intent_json, plan_json, status, panes_json, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(id) DO UPDATE SET
               intent_json = excluded.intent_json,
               plan_json = excluded.plan_json,
               status = excluded.status,
               panes_json = excluded.panes_json,
               updated_at = excluded.updated_at",
            rusqlite::params![
                self.id,
                serde_json::to_string(&self.intent).unwrap_or_else(|_| "{}".into()),
                serde_json::to_string(&self.plan).unwrap_or_else(|_| "{}".into()),
                self.status.label(),
                serde_json::to_string(&self.panes).unwrap_or_else(|_| "[]".into()),
                self.created_at, self.updated_at,
            ],
        )?;
        if let Some(run) = &self.headless {
            conn.execute(
                "INSERT INTO headless_job_runs (job_id, run_json) VALUES (?1, ?2)
                 ON CONFLICT(job_id) DO UPDATE SET run_json = excluded.run_json",
                rusqlite::params![
                    self.id,
                    serde_json::to_string(run).map_err(|err| AppError::External(err.to_string()))?,
                ],
            )?;
        }
        Ok(())
    }
}

/// Which pane (if any) is running a task. The executor fills these in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PaneLink {
    pub task_id: String,
    pub pane_id: String,
}

impl Database {
    /// Store a job and its plan. Same id → same job updated in place.
    pub fn upsert_job(&self, job: &JobRecord) -> AppResult<()> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;
        job.persist(&tx)?;
        tx.commit()?;
        Ok(())
    }

    pub fn list_jobs(&self) -> AppResult<Vec<JobRecord>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, intent_json, plan_json, status, panes_json, created_at, updated_at, reply_status, reply_summary, run_json
             FROM jobs LEFT JOIN headless_job_runs ON headless_job_runs.job_id = jobs.id
             ORDER BY created_at DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            let intent_json: String = row.get(1)?;
            let plan_json: String = row.get(2)?;
            let status_json: String = row.get(3)?;
            let panes_json: String = row.get(4)?;
            Ok(JobRecord {
                id: row.get(0)?,
                intent: serde_json::from_str(&intent_json).unwrap_or_else(|_| fallback_intent()),
                plan: serde_json::from_str(&plan_json).unwrap_or_else(|_| fallback_plan()),
                status: serde_json::from_value(serde_json::Value::String(status_json))
                    .unwrap_or(JobStatus::Failed),
                reply_status: row.get::<_, Option<String>>(7)?.as_deref().and_then(JobReplyStatus::from_label),
                reply_summary: row.get(8)?,
                panes: serde_json::from_str(&panes_json).unwrap_or_default(),
                created_at: row.get(5)?,
                updated_at: row.get(6)?,
                headless: row.get::<_, Option<String>>(9)?
                    .and_then(|json| serde_json::from_str(&json).ok()),
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub(crate) fn find_job(&self, id: &str) -> AppResult<Option<JobRecord>> {
        Ok(self.list_jobs()?.into_iter().find(|j| j.id == id))
    }

    pub fn delete_job(&self, id: &str) -> AppResult<()> {
        let conn = self.lock_conn()?;
        conn.execute("DELETE FROM jobs WHERE id = ?1", rusqlite::params![id])?;
        Ok(())
    }

    pub(crate) fn is_headless_job(&self, id: &str) -> AppResult<bool> {
        Ok(self.lock_conn()?.query_row(
            "SELECT EXISTS(SELECT 1 FROM headless_job_runs WHERE job_id = ?1)",
            [id],
            |row| row.get(0),
        )?)
    }

    pub(crate) fn job_has_active_check(&self, id: &str) -> AppResult<bool> {
        let conn = self.lock_conn()?;
        Ok(conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM jobs JOIN github_job_checks ON job_id = jobs.id
                           WHERE jobs.id = ?1 AND jobs.status IN ('running', 'review'))",
            [id],
            |row| row.get(0),
        )?)
    }

    pub(crate) fn github_job_delivery(&self, id: &str) -> AppResult<Option<String>> {
        let conn = self.lock_conn()?;
        let intent = conn
            .query_row("SELECT intent_json FROM jobs WHERE id = ?1", [id], |row| {
                row.get::<_, String>(0)
            })
            .optional()?;
        Ok(intent
            .and_then(|value| serde_json::from_str::<Intent>(&value).ok())
            .filter(|intent| intent.source == "webhook:github")
            .map(|intent| intent.delivery_id))
    }

    pub(crate) fn save_github_check(
        &self,
        job_id: &str,
        app_id: &str,
        check_id: u64,
    ) -> AppResult<()> {
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO github_job_checks (job_id, app_id, check_id) VALUES (?1, ?2, ?3)",
            rusqlite::params![job_id, app_id, check_id.to_string()],
        )?;
        Ok(())
    }

    pub(crate) fn github_check(&self, job_id: &str) -> AppResult<Option<(String, u64)>> {
        let conn = self.lock_conn()?;
        let run = conn
            .query_row(
                "SELECT app_id, check_id FROM github_job_checks WHERE job_id = ?1",
                [job_id],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
            )
            .optional()?;
        run.map(|(app_id, check_id)| {
            let check_id = check_id
                .parse()
                .map_err(|_| AppError::InvalidInput("Invalid stored GitHub check run ID".into()))?;
            Ok((app_id, check_id))
        })
        .transpose()
    }

    pub fn transition_job(&self, id: &str, to: JobStatus, updated_at: i64) -> AppResult<()> {
        self.transition_job_with_reply(id, to, updated_at, None, None)
    }

    pub(super) fn transition_job_with_reply(
        &self,
        id: &str,
        to: JobStatus,
        updated_at: i64,
        reply_status: Option<JobReplyStatus>,
        reply_summary: Option<&str>,
    ) -> AppResult<()> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let status = tx
            .query_row("SELECT status FROM jobs WHERE id = ?1", [id], |row| {
                row.get::<_, String>(0)
            })
            .optional()?
            .ok_or_else(|| AppError::InvalidInput("Job not found".into()))?;
        let from: JobStatus = serde_json::from_value(serde_json::Value::String(status))
            .map_err(|_| AppError::InvalidInput("Unrecognized job status".into()))?;
        if !from.can_transition_to(to) {
            return Err(AppError::InvalidInput(format!(
                "{} -> {} is not a legal job transition",
                from.label(),
                to.label()
            )));
        }
        tx.execute(
            "UPDATE jobs SET status = ?1, updated_at = ?2, reply_status = ?3, reply_summary = ?4 WHERE id = ?5",
            rusqlite::params![to.label(), updated_at, reply_status.map(JobReplyStatus::label), reply_summary, id],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub(super) fn update_job_reply(
        &self,
        id: &str,
        from: JobReplyStatus,
        to: JobReplyStatus,
    ) -> AppResult<()> {
        let updated = self.lock_conn()?.execute(
            "UPDATE jobs SET reply_status = ?1, updated_at = ?2
             WHERE id = ?3 AND status = 'integrated' AND reply_status = ?4",
            rusqlite::params![to.label(), chrono::Utc::now().timestamp_millis(), id, from.label()],
        )?;
        if updated != 1 {
            return Err(AppError::InvalidInput("Job reply is no longer in the expected state".into()));
        }
        Ok(())
    }
}

/// A job whose stored JSON cannot be read still renders as an honest empty
/// plan rather than failing the whole list.
fn fallback_intent() -> Intent {
    Intent {
        source: "unknown".into(),
        delivery_id: String::new(),
        actor: String::new(),
        reply_to: None,
        text: String::new(),
        repo_path: String::new(),
        capability: Capability::Read,
    }
}

fn fallback_plan() -> JobPlan {
    JobPlan {
        tasks: vec![PlanTask {
            id: "unreadable".into(),
            role: TaskRole::Reviewer,
            prompt: "This job's stored plan could not be parsed.".into(),
            worktree_path: None,
            branch: None,
        }],
        may_push: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jobs::build_plan;

    #[test]
    fn github_check_is_linked_to_the_job_and_app() {
        let db = Database::open_in_memory().unwrap();
        let mut job = job("github-job");
        job.intent.source = "webhook:github".into();
        db.upsert_job(&job).unwrap();
        assert_eq!(
            db.github_job_delivery(&job.id).unwrap().as_deref(),
            Some("msg_1")
        );
        assert!(db.github_check(&job.id).unwrap().is_none());
        db.save_github_check(&job.id, "42", u64::MAX).unwrap();
        assert_eq!(
            db.github_check(&job.id).unwrap(),
            Some(("42".into(), u64::MAX))
        );
        db.delete_job(&job.id).unwrap();
        assert!(db.github_check(&job.id).unwrap().is_none());
    }

    fn job(id: &str) -> JobRecord {
        let intent = Intent {
            source: "webhook:sentry".into(),
            delivery_id: "msg_1".into(),
            actor: "U1".into(),
            reply_to: None,
            text: "alert on billing".into(),
            repo_path: "/tmp/repo".into(),
            capability: Capability::Worktree,
        };
        let plan = build_plan(&intent, 2, id);
        JobRecord {
            id: id.into(),
            intent,
            plan,
            status: JobStatus::Planned,
            reply_status: None,
            reply_summary: None,
            created_at: 1_000,
            updated_at: 1_000,
            panes: vec![],
            headless: None,
        }
    }

    #[test]
    fn test_job_round_trip_preserves_intent_plan_and_status() {
        let db = Database::open_in_memory().unwrap();
        db.upsert_job(&job("job1")).unwrap();
        let stored = db.find_job("job1").unwrap().unwrap();
        assert_eq!(stored.intent.delivery_id, "msg_1");
        assert_eq!(stored.plan.tasks.len(), 4); // review + 2 writers + integrate
        assert_eq!(stored.status, JobStatus::Planned);
        assert!(stored.panes.is_empty());

        // upsert updates in place
        let mut updated = stored.clone();
        updated.status = JobStatus::Running;
        updated.panes.push(PaneLink {
            task_id: "job1-review".into(),
            pane_id: "pane-9".into(),
        });
        db.upsert_job(&updated).unwrap();
        let after = db.find_job("job1").unwrap().unwrap();
        assert_eq!(after.status, JobStatus::Running);
        assert_eq!(after.panes.len(), 1);
        assert_eq!(after.panes[0].pane_id, "pane-9");
        assert_eq!(db.list_jobs().unwrap().len(), 1);
    }

    #[test]
    fn test_unreadable_stored_json_degrades_to_an_empty_plan() {
        let db = Database::open_in_memory().unwrap();
        {
            let conn = db.lock_conn().unwrap();
            conn.execute(
                "INSERT INTO jobs (id, intent_json, plan_json, status, panes_json, created_at, updated_at)
                 VALUES ('broken', '{not json', '{not json', 'planned', '[]', 1, 1)",
                rusqlite::params![],
            )
            .unwrap();
        }
        let stored = db.find_job("broken").unwrap().unwrap();
        assert_eq!(stored.plan.tasks.len(), 1);
        assert!(stored.plan.tasks[0].prompt.contains("could not be parsed"));
    }

    #[test]
    fn test_status_changes_are_validated_against_the_stored_status() {
        let db = Database::open_in_memory().unwrap();
        db.upsert_job(&job("job1")).unwrap();
        assert!(db
            .transition_job("missing", JobStatus::Running, 2_000)
            .is_err());
        assert!(db.transition_job("job1", JobStatus::Review, 2_000).is_err());
        db.transition_job("job1", JobStatus::Running, 2_000)
            .unwrap();
        assert!(db
            .transition_job("job1", JobStatus::Running, 3_000)
            .is_err());
        let stored = db.find_job("job1").unwrap().unwrap();
        assert_eq!(stored.created_at, 1_000);
        assert_eq!(stored.updated_at, 2_000);
        assert_eq!(stored.status, JobStatus::Running);
    }
}
