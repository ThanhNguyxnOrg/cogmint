//! The runner: a reviewed plan becomes real panes.
//!
//! Composition is pure and separate from the side effects, so *what* gets
//! spawned is testable without spawning anything:
//!
//! - a **Reviewer** runs in the repo checkout itself — no worktree is created,
//!   because a reviewer that cannot write needs nowhere to write,
//! - each **Writer** gets a real git worktree on its own branch, and runs there,
//! - the **Integrator** runs in the repo checkout and owns the merge.
//!
//! The prompt is written to the pane's PTY right after spawn (the same path the
//! MCP backend uses), so a harness with no "initial prompt" flag still receives
//! its task.

use serde::{Deserialize, Serialize};

use crate::db::Database;
use crate::error::AppResult;
use crate::git::worktree::{create_worktree, CreateWorktreeRequest};
use crate::jobs::{JobRecord, JobStatus, PaneLink, PlanTask, TaskRole};
use crate::pty::{PtyManager, SpawnPtyRequest};

/// One pane launch, fully composed but not yet spawned.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskLaunch {
    pub task_id: String,
    pub role: TaskRole,
    pub pane_id: String,
    pub cwd: String,
    pub prompt: String,
    /// Set for writers: the worktree that was (or will be) created.
    pub worktree_path: Option<String>,
    pub branch: Option<String>,
}

/// Compose the launch for one plan task: where the pane starts and what it is
/// told. The harness's own args are the caller's business (`execute_job` takes
/// them straight from the registry) — the runner never invents flags.
pub fn plan_launch(task: &PlanTask, repo_path: &str) -> TaskLaunch {
    let (cwd, worktree_path) = match task.role {
        TaskRole::Writer => (
            task.worktree_path.clone().unwrap_or_else(|| repo_path.to_string()),
            task.worktree_path.clone(),
        ),
        // Reviewers and the integrator never get a worktree.
        TaskRole::Reviewer | TaskRole::Integrator => (repo_path.to_string(), None),
    };
    TaskLaunch {
        task_id: task.id.clone(),
        role: task.role,
        pane_id: format!("job-{}", task.id),
        cwd,
        prompt: task.prompt.clone(),
        worktree_path,
        branch: task.branch.clone(),
    }
}

/// Execute a plan: create the writers' worktrees, spawn every task, write each
/// prompt, and record the pane links. Returns the links it created.
///
/// A failure part-way through leaves the job in `Failed` with whatever panes
/// already ran still linked — never a silent half-state.
pub fn execute_job(
    db: &Database,
    pty: &PtyManager,
    job: &JobRecord,
    program: &str,
    custom_args: &[String],
) -> AppResult<Vec<PaneLink>> {
    let mut links: Vec<PaneLink> = Vec::new();

    for task in &job.plan.tasks {
        let launch = plan_launch(task, &job.intent.repo_path);

        // Writers get a real worktree on their own branch before they start.
        if let Some(branch) = task.branch.clone() {
            if let Some(wt) = task.worktree_path.clone() {
                let req = CreateWorktreeRequest {
                    repo_root: job.intent.repo_path.clone(),
                    branch,
                    base_ref: None,
                    target_dir: Some(wt),
                };
                if let Err((e, report)) = create_worktree(&req) {
                    fail_job(db, job, &links, &format!("worktree: {} ({})", e, report.message))?;
                    return Ok(links);
                }
            }
        }

        let request = SpawnPtyRequest {
            pane_id: launch.pane_id.clone(),
            cwd: launch.cwd.clone(),
            // A job pane is a real interactive pane, not an app-open
            // automation: it keeps the approval firewall and the UI's
            // attention tracking.
            automation: false,
            cols: 120,
            rows: 40,
            harness_id: None,
            program: Some(program.to_string()),
            args: custom_args.to_vec(),
            resume_arg_index: None,
            skip_approval_policy: false,
            env: Default::default(),
            shell_profile: None,
            strip_env: Vec::new(),
            permission_mode: None,
        };
        if let Err(e) = pty.spawn(request, false, None, |_| {}) {
            fail_job(db, job, &links, &format!("spawn {}: {e}", launch.task_id))?;
            return Ok(links);
        }

        // The prompt goes to the PTY immediately — the pane buffers input until
        // the harness reads it, the same channel the MCP backend writes to.
        if let Err(e) = pty.write(&launch.pane_id, launch.prompt.as_bytes()) {
            fail_job(db, job, &links, &format!("prompt {}: {e}", launch.task_id))?;
            return Ok(links);
        }

        links.push(PaneLink {
            task_id: launch.task_id,
            pane_id: launch.pane_id,
        });
    }

    let mut running = job.clone();
    running.status = JobStatus::Running;
    running.panes = links.clone();
    running.updated_at = chrono::Utc::now().timestamp_millis();
    db.upsert_job(&running)?;
    Ok(links)
}

/// Record the failure and keep the panes that already exist linked.
fn fail_job(db: &Database, job: &JobRecord, links: &[PaneLink], why: &str) -> AppResult<()> {
    eprintln!("cogmint: job {} failed: {why}", job.id);
    let mut failed = job.clone();
    failed.status = JobStatus::Failed;
    failed.panes = links.to_vec();
    failed.updated_at = chrono::Utc::now().timestamp_millis();
    db.upsert_job(&failed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jobs::build_plan;

    fn task(role: TaskRole, worktree: Option<&str>, branch: Option<&str>) -> PlanTask {
        PlanTask {
            id: "job1-w0".into(),
            role,
            prompt: "do the thing".into(),
            worktree_path: worktree.map(String::from),
            branch: branch.map(String::from),
        }
    }

    #[test]
    fn test_reviewer_launches_in_the_repo_with_no_worktree() {
        let launch = plan_launch(&task(TaskRole::Reviewer, None, None), "/repo");
        assert_eq!(launch.cwd, "/repo");
        assert!(launch.worktree_path.is_none());
        assert_eq!(launch.pane_id, "job-job1-w0");
        assert_eq!(launch.prompt, "do the thing");
    }

    #[test]
    fn test_writer_launches_inside_its_own_worktree() {
        let wt = "/repo-job1-0";
        let launch = plan_launch(
            &task(TaskRole::Writer, Some(wt), Some("agent/job1/0")),
            "/repo",
        );
        assert_eq!(launch.cwd, wt);
        assert_eq!(launch.worktree_path, Some(wt.to_string()));
        assert_eq!(launch.branch, Some("agent/job1/0".into()));
    }

    #[test]
    fn test_integrator_runs_in_the_repo_not_a_worktree() {
        let launch = plan_launch(&task(TaskRole::Integrator, None, None), "/repo");
        assert_eq!(launch.cwd, "/repo");
        assert!(launch.worktree_path.is_none());
    }

    #[test]
    fn test_plan_and_launch_agree_per_role() {
        // Every task of a real plan launches where its role says it must.
        let intent = crate::jobs::Intent {
            source: "webhook:sentry".into(),
            delivery_id: "d".into(),
            actor: "U".into(),
            reply_to: None,
            text: "fix the alert".into(),
            repo_path: "/repo".into(),
            capability: crate::jobs::Capability::Worktree,
        };
        let plan = build_plan(&intent, 2, "job9");
        let by_role = |role: TaskRole| {
            plan.tasks
                .iter()
                .filter(|t| t.role == role)
                .map(|t| plan_launch(t, "/repo").cwd)
                .collect::<Vec<_>>()
        };
        assert_eq!(by_role(TaskRole::Reviewer), vec!["/repo".to_string()]);
        assert_eq!(by_role(TaskRole::Integrator), vec!["/repo".to_string()]);
        let writers = by_role(TaskRole::Writer);
        assert_eq!(writers, vec!["/repo-job9-0".to_string(), "/repo-job9-1".to_string()]);
    }

    #[test]
    fn test_a_writer_without_a_worktree_path_falls_back_to_the_repo() {
        // A malformed plan must not spawn a writer in a random directory.
        let launch = plan_launch(&task(TaskRole::Writer, None, Some("agent/x")), "/repo");
        assert_eq!(launch.cwd, "/repo");
    }

    /// A real git repo in a temp dir — the same pattern the worktree tests use.
    fn init_temp_repo() -> tempfile::TempDir {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path();
        let git = |args: &[&str]| {
            std::process::Command::new("git")
                .args(args)
                .current_dir(p)
                .output()
                .unwrap()
        };
        git(&["init", "-q"]);
        git(&["config", "user.email", "test@example.com"]);
        git(&["config", "user.name", "Test"]);
        std::fs::write(p.join("README.md"), "# Test\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "init"]);
        tmp
    }

    fn job_for(repo: &str, writers: usize) -> JobRecord {
        let intent = crate::jobs::Intent {
            source: "webhook:sentry".into(),
            delivery_id: "msg_1".into(),
            actor: "U1".into(),
            reply_to: None,
            text: "fix the flaky test".into(),
            repo_path: repo.to_string(),
            capability: crate::jobs::Capability::Worktree,
        };
        let id = "job-e2e";
        JobRecord {
            id: id.into(),
            plan: build_plan(&intent, writers, id),
            intent,
            status: JobStatus::Planned,
            created_at: 1_000,
            updated_at: 1_000,
            panes: vec![],
        }
    }

    #[test]
    fn test_execute_job_spawns_every_task_and_links_the_panes() {
        let repo = init_temp_repo();
        let db = Database::open_in_memory().unwrap();
        db.upsert_job(&job_for(&repo.path().to_string_lossy(), 2)).unwrap();
        let job = db.find_job("job-e2e").unwrap().unwrap();
        let pty = PtyManager::new();

        let links = execute_job(&db, &pty, &job, "git", &[]).unwrap();
        assert_eq!(links.len(), 4, "reviewer + 2 writers + integrator");

        // the writers' worktrees were really created, on their own branches
        let worktrees = crate::git::worktree::list_worktrees(repo.path()).unwrap();
        assert_eq!(worktrees.len(), 3, "repo + 2 writer worktrees");

        let after = db.find_job("job-e2e").unwrap().unwrap();
        assert_eq!(after.status, JobStatus::Running);
        assert_eq!(after.panes.len(), 4);
        assert!(after.panes.iter().all(|p| p.pane_id.starts_with("job-job-e2e")));
    }

    #[test]
    fn test_execute_job_marks_failure_and_keeps_what_ran() {
        // A repo path that is not a git repo: the reviewer starts first (it
        // needs no worktree) and the first writer's worktree then fails. The job
        // is Failed and keeps whatever link already existed.
        let db = Database::open_in_memory().unwrap();
        let job = job_for("/definitely/not/a/repo", 1);
        db.upsert_job(&job).unwrap();
        let job = db.find_job("job-e2e").unwrap().unwrap();
        let pty = PtyManager::new();

        let links = execute_job(&db, &pty, &job, "git", &[]).unwrap();
        assert_eq!(links.len(), after_panes(&db), "links and stored panes must agree");
        let after = db.find_job("job-e2e").unwrap().unwrap();
        assert_eq!(after.status, JobStatus::Failed);
        assert_eq!(after.plan.tasks.len(), 3, "the plan survives a failed run");
    }

    fn after_panes(db: &Database) -> usize {
        db.find_job("job-e2e").unwrap().map(|j| j.panes.len()).unwrap_or(0)
    }
}