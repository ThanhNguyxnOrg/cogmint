//! Job persistence: the normalized intent, its plan, and where every task
//! stands. Jobs are created from a verified delivery (or an automation) and
//! only executed by the runner in a separate step — the plan is reviewable
//! before anything is spawned.

use serde::{Deserialize, Serialize};

use crate::db::Database;
use crate::error::AppResult;
use crate::jobs::{Capability, Intent, JobPlan, JobStatus, PlanTask, TaskRole};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobRecord {
    pub id: String,
    pub intent: Intent,
    pub plan: JobPlan,
    pub status: JobStatus,
    pub created_at: i64,
    pub updated_at: i64,
    /// Set when the executor attached a pane to a task.
    pub panes: Vec<PaneLink>,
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
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO jobs (id, intent_json, plan_json, status, panes_json, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)
             ON CONFLICT(id) DO UPDATE SET
               intent_json = excluded.intent_json,
               plan_json = excluded.plan_json,
               status = excluded.status,
               panes_json = excluded.panes_json,
               updated_at = excluded.updated_at",
            rusqlite::params![
                job.id,
                serde_json::to_string(&job.intent).unwrap_or_else(|_| "{}".into()),
                serde_json::to_string(&job.plan).unwrap_or_else(|_| "{}".into()),
                // store the full JSON string: the read side parses it back with
                // from_str, so trimming the quotes here would make every status
                // fall back to Planned.
                serde_json::to_string(&job.status).unwrap_or_else(|_| "\"planned\"".into()),
                serde_json::to_string(&job.panes).unwrap_or_else(|_| "[]".into()),
                job.updated_at,
            ],
        )?;
        Ok(())
    }

    pub fn list_jobs(&self) -> AppResult<Vec<JobRecord>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, intent_json, plan_json, status, panes_json, created_at, updated_at
             FROM jobs ORDER BY created_at DESC",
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
                status: serde_json::from_str(&status_json).unwrap_or(JobStatus::Planned),
                panes: serde_json::from_str(&panes_json).unwrap_or_default(),
                created_at: row.get(5)?,
                updated_at: row.get(6)?,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn find_job(&self, id: &str) -> AppResult<Option<JobRecord>> {
        Ok(self.list_jobs()?.into_iter().find(|j| j.id == id))
    }

    pub fn delete_job(&self, id: &str) -> AppResult<()> {
        let conn = self.lock_conn()?;
        conn.execute("DELETE FROM jobs WHERE id = ?1", rusqlite::params![id])?;
        Ok(())
    }

    /// A verified delivery, ready to become a job. None when the id was never
    /// stored (so an unverified POST cannot be turned into a job).
    pub fn delivery_for_job(
        &self,
        delivery_id: &str,
    ) -> AppResult<Option<crate::ingest::store::WebhookDelivery>> {
        Ok(self
            .list_webhook_deliveries(500)?
            .into_iter()
            .find(|d| d.id == delivery_id))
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
        JobRecord {
            id: id.into(),
            // the plan borrows the intent, so it is built before the move
            plan: build_plan(&intent, 2, id),
            intent,
            status: JobStatus::Planned,
            created_at: 1_000,
            updated_at: 1_000,
            panes: vec![],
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
    fn test_delivery_for_job_finds_only_stored_ones() {
        let db = Database::open_in_memory().unwrap();
        assert!(db.delivery_for_job("nope").unwrap().is_none());
        db.record_webhook_delivery("msg_1", "generic", 1_700_000_000, "{\"a\":1}")
            .unwrap();
        let found = db.delivery_for_job("msg_1").unwrap().unwrap();
        assert_eq!(found.source, "generic");
    }
}