//! Jobs: a verified inbound delivery (or an automation) becomes a **plan** of
//! tasks, split by capability before anything is spawned.
//!
//! Inherited from the ecosystem research (`/data/opensource/related/research/
//! 2026-12-bots-and-coordinators.md`), which says the cheap safety win is to
//! give reviewers no worktree and no write tools, give every writer its own
//! worktree and branch, and let exactly one integrator own the merge. That is
//! what `build_plan` encodes.
//!
//! The core here is pure: no PTY, no database, no HTTP — so the governance
//! (what may run where, how often, and in what order) is testable without
//! spawning anything.

use serde::{Deserialize, Serialize};
use std::time::Instant;

pub(crate) mod coordinator;
mod process;
mod completion;
mod store;
pub(crate) use completion::connector_delivery;
pub use completion::{complete_job, resend_job_reply};
pub use store::{JobRecord, JobReplyStatus, PaneLink};

/// What a job is allowed to touch. The gate is applied to the *intent*, not
/// the model: a read-only request can never produce a writer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    /// Review only: never a worktree, never a write.
    Read,
    /// May create a worktree and edit inside it.
    Worktree,
    /// May push/open a PR. Only from an explicit keyword in the text.
    Push,
}

impl Capability {
    pub fn label(&self) -> &'static str {
        match self {
            Capability::Read => "read",
            Capability::Worktree => "worktree",
            Capability::Push => "push",
        }
    }
}

/// One normalized inbound request. Every adapter (webhook, automation, chat)
/// produces this same shape, so the rest of the pipeline never learns which
/// channel a job came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Intent {
    /// Which channel produced it ("webhook:sentry", "automation:nightly"…).
    pub source: String,
    /// The adapter's unique delivery id — the replay key.
    pub delivery_id: String,
    /// Who asked (slack user id, installation, "local").
    pub actor: String,
    /// Where to reply (slack thread ts, PR url…), opaque to the core.
    pub reply_to: Option<String>,
    /// The request text, verbatim.
    pub text: String,
    /// Repository root the job runs against.
    pub repo_path: String,
    pub capability: Capability,
}

/// One task in a plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanTask {
    pub id: String,
    pub role: TaskRole,
    pub prompt: String,
    /// Worktree path for writers (None for reviewers — they run in the repo).
    pub worktree_path: Option<String>,
    pub branch: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskRole {
    /// Runs in the main checkout with no write tools.
    Reviewer,
    /// Runs in its own worktree on its own branch.
    Writer,
    /// The single owner that rebases, tests and produces the patch/PR.
    Integrator,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobPlan {
    pub tasks: Vec<PlanTask>,
    /// True only when Push was requested AND granted by keyword.
    pub may_push: bool,
}

/// The explicit keyword that grants Push. Anything else stays Worktree:
/// a message that merely *mentions* pushing must not push.
pub const PUSH_KEYWORD: &str = "!push";

/// Does the text grant Push? The keyword must start the text (after trimming)
/// so an accidental "should we !push?" cannot open a real push.
pub fn grants_push(text: &str) -> bool {
    text.trim_start()
        .strip_prefix(PUSH_KEYWORD)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
}

/// Strip the keyword from the prompt (it is a command, not a task).
pub fn strip_push_keyword(text: &str) -> String {
    if grants_push(text) {
        text.trim_start()[PUSH_KEYWORD.len()..]
            .trim_start()
            .to_string()
    } else {
        text.to_string()
    }
}

/// Build the plan for one intent. Deterministic: same intent, same plan, so a
/// retry never silently does something different.
///
/// The split is fixed and small:
/// - one **Reviewer** first (Read capability: repo checkout, no worktree, and
///   the harness prompt is prefixed with a read-only instruction),
/// - `writers` **Writer** tasks, each with its own worktree and branch,
/// - exactly one **Integrator**, always last, that owns the merge.
pub fn build_plan(intent: &Intent, writers: usize, job_id: &str) -> JobPlan {
    let may_push = matches!(intent.capability, Capability::Push) && grants_push(&intent.text);
    let prompt = strip_push_keyword(&intent.text);
    let handoff = if intent.capability == Capability::Read {
        "Send your findings to the integrator for the final report."
    } else {
        "Report findings, then hand the plan to the writers."
    };
    let reviewer_prompt = format!(
        "READ-ONLY REVIEW. Do not edit files, do not run write commands. \
         {handoff}\n\n{prompt}"
    );

    let mut tasks = Vec::new();
    tasks.push(PlanTask {
        id: format!("{job_id}-review"),
        role: TaskRole::Reviewer,
        prompt: reviewer_prompt,
        worktree_path: None,
        branch: None,
    });

    let n = if intent.capability == Capability::Read {
        0
    } else {
        writers.clamp(1, 8)
    };
    for i in 0..n {
        let branch = format!("agent/{job_id}/{i}");
        tasks.push(PlanTask {
            id: format!("{job_id}-write-{i}"),
            role: TaskRole::Writer,
            prompt: prompt.clone(),
            worktree_path: Some(worktree_path_for(&intent.repo_path, job_id, i)),
            branch: Some(branch),
        });
    }

    tasks.push(PlanTask {
        id: format!("{job_id}-integrate"),
        role: TaskRole::Integrator,
        prompt: format!(
            "You are the ONLY integrator for this job. {}\n\nOriginal request:\n{prompt}",
            if n == 0 {
                "Summarize the review without changing files."
            } else if may_push {
                "Integrate the writer branches, run the tests, produce one patch, and open the PR."
            } else {
                "Integrate the writer branches, run the tests, and prepare one patch without pushing."
            }
        ),
        worktree_path: None,
        branch: None,
    });

    JobPlan { tasks, may_push }
}

/// Where a writer's worktree lives: a sibling directory per job, so parallel
/// jobs never collide and `git worktree list` stays readable.
pub fn worktree_path_for(repo_path: &str, job_id: &str, writer: usize) -> String {
    let base = std::path::Path::new(repo_path);
    let name = base
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "repo".into());
    base.parent()
        .unwrap_or(std::path::Path::new("."))
        .join(format!("{name}-{job_id}-{writer}"))
        .to_string_lossy()
        .to_string()
}

/// A job's lifecycle. Only these transitions are legal, and the executor
/// refuses anything else.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    Planned,
    Running,
    Review,
    Integrated,
    Failed,
    Cancelled,
}

impl JobStatus {
    pub fn next(self) -> Option<Self> {
        match self {
            JobStatus::Planned => Some(JobStatus::Running),
            JobStatus::Running => Some(JobStatus::Review),
            JobStatus::Review => Some(JobStatus::Integrated),
            _ => None,
        }
    }

    pub fn can_transition_to(self, to: JobStatus) -> bool {
        if to == self {
            return false;
        }
        if to == JobStatus::Failed || to == JobStatus::Cancelled {
            // a terminal state can be declared from anywhere that is not terminal
            return !matches!(
                self,
                JobStatus::Failed | JobStatus::Cancelled | JobStatus::Integrated
            );
        }
        self.next() == Some(to)
    }

    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            JobStatus::Integrated | JobStatus::Failed | JobStatus::Cancelled
        )
    }

    pub fn label(self) -> &'static str {
        match self {
            JobStatus::Planned => "planned",
            JobStatus::Running => "running",
            JobStatus::Review => "review",
            JobStatus::Integrated => "integrated",
            JobStatus::Failed => "failed",
            JobStatus::Cancelled => "cancelled",
        }
    }
}

/// A per-actor token bucket: one noisy channel cannot flood the machine with
/// jobs. Capacity refills continuously at `per_sec`.
#[derive(Debug, Clone, Copy)]
pub struct RateLimit {
    capacity: u32,
    per_sec: f64,
    tokens: f64,
    last: Instant,
}

impl RateLimit {
    pub fn new(capacity: u32, per_sec: f64) -> Self {
        Self {
            capacity,
            per_sec,
            tokens: capacity as f64,
            last: Instant::now(),
        }
    }

    pub fn allow_now(&mut self) -> bool {
        let now = Instant::now();
        let elapsed = now.duration_since(self.last).as_secs_f64();
        self.last = now;
        self.allow(elapsed)
    }

    fn allow(&mut self, elapsed: f64) -> bool {
        self.tokens = (self.tokens + elapsed * self.per_sec).min(self.capacity as f64);
        if self.tokens >= 1.0 {
            self.tokens -= 1.0;
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn intent(cap: Capability, text: &str) -> Intent {
        Intent {
            source: "webhook:sentry".into(),
            delivery_id: "msg_1".into(),
            actor: "U123".into(),
            reply_to: Some("thread-1".into()),
            text: text.into(),
            repo_path: "/home/dev/repo".into(),
            capability: cap,
        }
    }

    #[test]
    fn test_reviewer_never_gets_a_worktree() {
        let plan = build_plan(&intent(Capability::Read, "triage this alert"), 3, "job1");
        let reviewers: Vec<_> = plan
            .tasks
            .iter()
            .filter(|t| t.role == TaskRole::Reviewer)
            .collect();
        assert_eq!(reviewers.len(), 1);
        assert!(reviewers[0].worktree_path.is_none());
        assert!(reviewers[0].branch.is_none());
        assert!(reviewers[0].prompt.contains("READ-ONLY REVIEW"));
        assert!(reviewers[0].prompt.contains("to the integrator"));
        assert!(!reviewers[0].prompt.contains("to the writers"));
        assert_eq!(plan.tasks.len(), 2);
        assert!(plan.tasks[1].prompt.contains("without changing files"));
    }

    #[test]
    fn test_each_writer_gets_its_own_worktree_and_branch() {
        let plan = build_plan(
            &intent(Capability::Worktree, "fix the flaky test"),
            3,
            "job7",
        );
        let writers: Vec<_> = plan
            .tasks
            .iter()
            .filter(|t| t.role == TaskRole::Writer)
            .collect();
        assert_eq!(writers.len(), 3);
        let paths: Vec<&str> = writers
            .iter()
            .map(|w| w.worktree_path.as_deref().unwrap())
            .collect();
        assert_eq!(
            paths.len(),
            paths.iter().collect::<std::collections::HashSet<_>>().len()
        );
        let branches: Vec<&str> = writers
            .iter()
            .map(|w| w.branch.as_deref().unwrap())
            .collect();
        assert_eq!(
            branches,
            vec!["agent/job7/0", "agent/job7/1", "agent/job7/2"]
        );
        for w in &writers {
            assert!(!w.prompt.contains("READ-ONLY"));
        }
    }

    #[test]
    fn test_exactly_one_integrator_comes_last() {
        let plan = build_plan(&intent(Capability::Worktree, "refactor"), 2, "j");
        let integrators: Vec<_> = plan
            .tasks
            .iter()
            .filter(|t| t.role == TaskRole::Integrator)
            .collect();
        assert_eq!(integrators.len(), 1);
        assert_eq!(plan.tasks.last().unwrap().role, TaskRole::Integrator);
        assert!(integrators[0].prompt.contains("ONLY integrator"));
    }

    #[test]
    fn test_push_requires_both_capability_and_keyword() {
        // capability without keyword: not granted
        let plan = build_plan(&intent(Capability::Push, "ship it"), 1, "j1");
        assert!(!plan.may_push);
        // keyword without capability: not granted
        let plan = build_plan(&intent(Capability::Worktree, "!push ship it"), 1, "j2");
        assert!(!plan.may_push);
        // both: granted, and the prompt keeps the request without the keyword
        let plan = build_plan(&intent(Capability::Push, "!push ship it"), 1, "j3");
        assert!(plan.may_push);
        let integrator = plan
            .tasks
            .iter()
            .find(|t| t.role == TaskRole::Integrator)
            .unwrap();
        assert!(integrator.prompt.contains("open the PR"));
        assert!(!integrator.prompt.contains("!push"));
        assert_eq!(strip_push_keyword("!push ship it"), "ship it");
        assert_eq!(strip_push_keyword("  !push  ship it"), "ship it");
    }

    #[test]
    fn test_push_keyword_must_lead() {
        // a question that merely mentions the keyword must not push
        assert!(!grants_push("should we !push this?"));
        assert!(!grants_push("no keyword here"));
        assert!(grants_push("!push now"));
        assert!(!grants_push("!push-not-really"));
        assert_eq!(strip_push_keyword("!push?"), "!push?");
    }

    #[test]
    fn test_writer_count_is_clamped() {
        assert_eq!(
            build_plan(&intent(Capability::Worktree, "x"), 0, "j")
                .tasks
                .len(),
            3
        ); // 1 writer
        assert_eq!(
            build_plan(&intent(Capability::Worktree, "x"), 99, "j")
                .tasks
                .len(),
            10
        ); // 8 writers
    }

    #[test]
    fn test_plan_is_deterministic() {
        let a = build_plan(&intent(Capability::Worktree, "same task"), 2, "det");
        let b = build_plan(&intent(Capability::Worktree, "same task"), 2, "det");
        assert_eq!(a, b);
    }

    #[test]
    fn test_worktree_paths_are_per_job_and_sibling_to_the_repo() {
        use std::path::Path;

        let p = worktree_path_for("/home/dev/repo", "job1", 0);
        assert_eq!(Path::new(&p), Path::new("/home/dev/repo-job1-0"));
        assert_ne!(p, worktree_path_for("/home/dev/repo", "job1", 1));
    }

    #[test]
    fn test_job_status_transitions() {
        use JobStatus::*;
        assert!(Planned.can_transition_to(Running));
        assert!(Running.can_transition_to(Review));
        assert!(Review.can_transition_to(Integrated));
        // skipping a step is refused
        assert!(!Planned.can_transition_to(Integrated));
        // self-transition is refused
        assert!(!Running.can_transition_to(Running));
        // failure is always available until terminal
        assert!(Running.can_transition_to(Failed));
        assert!(Review.can_transition_to(Cancelled));
        assert!(!Integrated.can_transition_to(Failed));
        assert!(!Failed.can_transition_to(Running));
        assert!(Integrated.is_terminal());
        assert!(!Running.is_terminal());
    }

    #[test]
    fn test_rate_limit_bursts_then_throttles() {
        let mut rl = RateLimit::new(3, 0.0); // no refill: strictly a burst budget
        assert!(rl.allow(0.0));
        assert!(rl.allow(0.0));
        assert!(rl.allow(0.0));
        assert!(!rl.allow(0.0), "burst capacity exhausted");

        let mut rl = RateLimit::new(2, 1.0);
        assert!(rl.allow(0.0));
        assert!(rl.allow(0.0));
        assert!(!rl.allow(0.0));
        assert!(rl.allow(1.0), "one token should have refilled after 1s");
        assert!(!rl.allow(0.0));

        // refill is capped at capacity (a huge gap is not an infinite budget)
        let mut rl = RateLimit::new(2, 1.0);
        assert!(rl.allow(0.0));
        assert!(rl.allow(999.0));
        assert!(rl.allow(0.0)); // capacity, not 999 tokens
        assert!(!rl.allow(0.0));
    }
}
