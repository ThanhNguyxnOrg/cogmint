//! Scheduled automations: prompts that run on a clock, on a schedule presets
//! grid (hourly/daily/weekdays/weekly/custom RRULE), each optionally in a fresh
//! worktree per run.
//!
//! Inherited from Orca's automations (`src/shared/automations/automation-definition.ts`):
//! schedule presets + `missedRunPolicy` + `workspaceMode: existing | new_per_run`
//! + a `precheck` command. Cogmint already owns everything an automation needs —
//! spawn, worktrees, the prompt queue, the firewall — so this is the scheduler
//! on top, not a new subsystem.

use serde::{Deserialize, Serialize};

/// How often an automation runs. `Rrule` carries a raw RRULE string.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind", content = "value")]
pub enum AutomationSchedule {
    Hourly,
    Daily,
    Weekdays,
    Weekly,
    Custom(String),
}

impl AutomationSchedule {
    pub fn label(&self) -> &'static str {
        match self {
            AutomationSchedule::Hourly => "Every hour",
            AutomationSchedule::Daily => "Every day",
            AutomationSchedule::Weekdays => "Weekdays",
            AutomationSchedule::Weekly => "Every week",
            AutomationSchedule::Custom(_) => "Custom",
        }
    }
}

/// What to do when the app was closed past a scheduled run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MissedRunPolicy {
    /// Run once, immediately, if still inside the grace window.
    RunOnceWithinGrace,
    /// Skip; wait for the next scheduled time.
    Skip,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Automation {
    pub id: String,
    pub name: String,
    /// The prompt sent to the harness.
    pub prompt: String,
    pub harness_id: String,
    pub schedule: AutomationSchedule,
    /// Minute of day for daily/weekly presets (0..1439).
    pub minute_of_day: u32,
    pub workspace_mode: String,
    pub workspace_id: Option<String>,
    pub base_branch: Option<String>,
    /// Optional shell command that must exit 0 before the prompt runs.
    pub precheck: Option<String>,
    pub missed_run_policy: MissedRunPolicy,
    pub missed_run_grace_minutes: u32,
    pub enabled: bool,
    pub next_run_at: i64,
    pub last_run_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Is this automation due at `now_ms`? (Pure, so the scheduler and tests share it.)
pub fn is_due(a: &Automation, now_ms: i64) -> bool {
    a.enabled && now_ms >= a.next_run_at
}

/// Minutes late for a missed run (0 when on time).
pub fn minutes_late(a: &Automation, now_ms: i64) -> i64 {
    if now_ms <= a.next_run_at {
        return 0;
    }
    (now_ms - a.next_run_at) / 60_000
}

/// Should a missed run still fire, given its policy and grace?
pub fn should_run_missed(a: &Automation, now_ms: i64) -> bool {
    match a.missed_run_policy {
        MissedRunPolicy::Skip => false,
        MissedRunPolicy::RunOnceWithinGrace => {
            minutes_late(a, now_ms) <= a.missed_run_grace_minutes as i64
        }
    }
}

/// The next run strictly after `now_ms`, for the schedule presets. Custom RRULE
/// is not computed here — the caller keeps `next_run_at` for those.
pub fn next_run_at(schedule: &AutomationSchedule, minute_of_day: u32, now_ms: i64) -> i64 {
    const MIN: i64 = 60_000;
    const HOUR: i64 = 60 * MIN;
    const DAY: i64 = 24 * HOUR;
    let tz_offset = 0i64; // caller passes local-clock ms; keep it simple and honest
    let now = now_ms + tz_offset;
    let minute_of_day = minute_of_day.min(1439) as i64;
    let start_of_day = now - (now % DAY);
    let target_today = start_of_day + minute_of_day * MIN;

    match schedule {
        AutomationSchedule::Hourly => {
            let cur = now % HOUR;
            now + (HOUR - cur)
        }
        AutomationSchedule::Daily => {
            if target_today > now {
                target_today
            } else {
                target_today + DAY
            }
        }
        AutomationSchedule::Weekdays => {
            // days since Thursday epoch: 0=Thu. Weekday = Sat/Sun are 5,6.
            let dow = ((now / DAY) % 7 + 4) % 7; // 0=Mon..6=Sun
            let mut candidate = if target_today > now { target_today } else { target_today + DAY };
            for _ in 0..8 {
                let d = ((candidate / DAY) % 7 + 4) % 7;
                if d < 5 {
                    return candidate;
                }
                candidate += DAY;
            }
            candidate
        }
        AutomationSchedule::Weekly => {
            let dow = ((now / DAY) % 7 + 4) % 7;
            let days_ahead = (7 - dow) % 7;
            let candidate = if target_today > now { target_today } else { target_today + DAY };
            candidate + days_ahead * DAY
        }
        AutomationSchedule::Custom(_) => now + DAY, // caller recomputes from RRULE
    }
}

/// Which automations should fire now, honoring the missed-run policy.
pub fn due_automations<'a>(items: &'a [Automation], now_ms: i64) -> Vec<&'a Automation> {
    items
        .iter()
        .filter(|a| is_due(a, now_ms))
        .filter(|a| minutes_late(a, now_ms) == 0 || should_run_missed(a, now_ms))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = 86_400_000;
    const HOUR: i64 = 3_600_000;

    fn base(now: i64) -> Automation {
        Automation {
            id: "a1".into(),
            name: "Nightly deps".into(),
            prompt: "bump deps".into(),
            harness_id: "claude".into(),
            schedule: AutomationSchedule::Daily,
            minute_of_day: 120, // 02:00
            workspace_mode: "new_per_run".into(),
            workspace_id: None,
            base_branch: Some("main".into()),
            precheck: Some("git status --porcelain".into()),
            missed_run_policy: MissedRunPolicy::RunOnceWithinGrace,
            missed_run_grace_minutes: 60,
            enabled: true,
            next_run_at: now,
            last_run_at: None,
            created_at: now,
            updated_at: now,
        }
    }

    #[test]
    fn test_daily_next_run_is_today_or_tomorrow() {
        // Fixed construction: t is "start-of-day + 10h" in a synthetic day grid,
        // so the expected values are exact regardless of the real calendar.
        let t = 10 * HOUR;
        let next = next_run_at(&AutomationSchedule::Daily, 120, t);
        assert_eq!(next, 26 * HOUR); // 02:00 the next day (today's 02:00 passed)
        let t2 = 1 * HOUR;
        assert_eq!(next_run_at(&AutomationSchedule::Daily, 120, t2), 2 * HOUR);
    }

    #[test]
    fn test_hourly_advances_one_hour() {
        let t = 10 * HOUR + 5 * 60_000;
        assert_eq!(next_run_at(&AutomationSchedule::Hourly, 0, t), 11 * HOUR);
    }

    #[test]
    fn test_weekdays_skip_the_weekend() {
        // Friday 10:00 (day index 4) -> next weekday occurrence of 02:00 is Monday
        let friday = 4 * DAY + 10 * HOUR;
        let next = next_run_at(&AutomationSchedule::Weekdays, 120, friday);
        let dow = ((next / DAY) % 7 + 4) % 7;
        assert!(dow < 5, "landed on a weekend: dow={dow}");
        assert!(next > friday);
    }

    #[test]
    fn test_due_and_missed_policy() {
        let now = 10 * HOUR;
        let mut a = base(now);
        // on time: due
        assert!(is_due(&a, now));
        assert_eq!(due_automations(&[a.clone()], now).len(), 1);

        // 30 minutes late, grace 60: still runs
        a.next_run_at = now - 30 * 60_000;
        assert!(should_run_missed(&a, now));
        assert_eq!(due_automations(&[a.clone()], now).len(), 1);

        // 90 minutes late: outside grace, skipped
        a.next_run_at = now - 90 * 60_000;
        assert!(!should_run_missed(&a, now));
        assert_eq!(due_automations(&[a.clone()], now).len(), 0);

        // Skip policy never fires a missed run
        a.missed_run_policy = MissedRunPolicy::Skip;
        a.next_run_at = now - 5 * 60_000;
        assert!(!should_run_missed(&a, now));

        // disabled never fires
        a.enabled = false;
        a.missed_run_policy = MissedRunPolicy::RunOnceWithinGrace;
        a.next_run_at = now;
        assert!(due_automations(&[a.clone()], now).is_empty());
    }

    #[test]
    fn test_minute_of_day_is_clamped() {
        let t = 0;
        let next = next_run_at(&AutomationSchedule::Daily, 9999, t);
        assert_eq!(next, 1439 * 60_000);
    }
}