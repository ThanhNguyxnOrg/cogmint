//! Local-clock scheduling for desktop automations.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutomationSchedule {
    Hourly,
    Daily,
    Weekdays,
    Weekly,
    Custom(String),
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
    /// Reserved for compatibility; never executed.
    pub precheck: Option<String>,
    pub missed_run_policy: MissedRunPolicy,
    pub missed_run_grace_minutes: u32,
    pub enabled: bool,
    pub next_run_at: i64,
    pub last_run_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

pub const POLL_WINDOW_MS: i64 = 30_000;

pub fn should_run(a: &Automation, now_ms: i64) -> bool {
    let latest = occurrence(&chrono::Local, &a.schedule, a.minute_of_day, now_ms, false)
        .unwrap_or(a.next_run_at)
        .max(a.next_run_at);
    let late = now_ms.saturating_sub(latest);
    a.enabled
        && now_ms >= a.next_run_at
        && (late <= POLL_WINDOW_MS
            || (a.missed_run_policy == MissedRunPolicy::RunOnceWithinGrace
                && late <= i64::from(a.missed_run_grace_minutes) * 60_000))
}

pub fn next_run_at(schedule: &AutomationSchedule, minute_of_day: u32, now_ms: i64) -> Option<i64> {
    next_in_timezone(&chrono::Local, schedule, minute_of_day, now_ms)
}

fn next_in_timezone<T: chrono::TimeZone>(
    tz: &T,
    schedule: &AutomationSchedule,
    minute_of_day: u32,
    now_ms: i64,
) -> Option<i64> {
    occurrence(tz, schedule, minute_of_day, now_ms, true)
}

fn occurrence<T: chrono::TimeZone>(
    tz: &T,
    schedule: &AutomationSchedule,
    minute_of_day: u32,
    now_ms: i64,
    forward: bool,
) -> Option<i64> {
    use chrono::{Datelike, Timelike, Weekday};
    let now = tz.timestamp_millis_opt(now_ms).single()?;
    if matches!(schedule, AutomationSchedule::Custom(_)) {
        return None;
    }
    if matches!(schedule, AutomationSchedule::Hourly) {
        let mut next =
            now_ms - i64::from(now.second()) * 1000 - i64::from(now.nanosecond() / 1_000_000);
        if forward {
            next += 60_000;
        }
        loop {
            if tz.timestamp_millis_opt(next).single()?.minute() == 0 {
                return Some(next);
            }
            next += if forward { 60_000 } else { -60_000 };
        }
    }
    let minute = minute_of_day.min(1439);
    let mut day = now.date_naive();
    loop {
        let eligible = match schedule {
            AutomationSchedule::Weekly => day.weekday() == Weekday::Mon,
            AutomationSchedule::Weekdays => day.weekday().number_from_monday() <= 5,
            _ => true,
        };
        if eligible {
            let local = day.and_hms_opt(minute / 60, minute % 60, 0)?;
            // Skip nonexistent local times; for repeated times choose the first.
            if let Some(date) = tz.from_local_datetime(&local).earliest() {
                if (date.timestamp_millis() > now_ms) == forward {
                    return Some(date.timestamp_millis());
                }
            }
        }
        day = if forward {
            day.succ_opt()?
        } else {
            day.pred_opt()?
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let tz = chrono::FixedOffset::east_opt(3600).unwrap();
        let t = 10 * HOUR;
        assert_eq!(
            next_in_timezone(&tz, &AutomationSchedule::Daily, 120, t),
            Some(25 * HOUR)
        );
        assert_eq!(
            next_in_timezone(&tz, &AutomationSchedule::Daily, 120, 0),
            Some(HOUR)
        );
    }

    #[test]
    fn test_hourly_advances_one_hour() {
        let tz = chrono::FixedOffset::east_opt(1800).unwrap();
        assert_eq!(
            next_in_timezone(&tz, &AutomationSchedule::Hourly, 0, 10 * HOUR),
            Some(10 * HOUR + 1_800_000)
        );
    }

    #[test]
    fn test_weekdays_skip_the_weekend() {
        let friday = 34 * HOUR;
        let monday = 98 * HOUR;
        assert_eq!(
            next_in_timezone(&chrono::Utc, &AutomationSchedule::Weekdays, 120, friday),
            Some(monday)
        );
        assert_eq!(
            next_in_timezone(&chrono::Utc, &AutomationSchedule::Weekly, 120, friday),
            Some(monday)
        );
        assert_eq!(
            next_in_timezone(&chrono::Utc, &AutomationSchedule::Weekly, 120, monday),
            Some(monday + 7 * 24 * HOUR)
        );
    }

    #[test]
    fn test_due_and_missed_policy() {
        let now = 10 * HOUR;
        let mut a = base(now);
        // on time: due
        assert!(should_run(&a, now));

        // 30 minutes late, grace 60: still runs
        a.next_run_at = now - 30 * 60_000;
        assert!(should_run(&a, now));

        // 90 minutes late: outside grace, skipped
        a.next_run_at = now - 90 * 60_000;
        assert!(!should_run(&a, now));

        // Skip policy never fires a missed run
        a.missed_run_policy = MissedRunPolicy::Skip;
        a.next_run_at = now - 5 * 60_000;
        assert!(!should_run(&a, now));
        assert!(should_run(&a, a.next_run_at + POLL_WINDOW_MS));

        // disabled never fires
        a.enabled = false;
        a.missed_run_policy = MissedRunPolicy::RunOnceWithinGrace;
        a.next_run_at = now;
        assert!(!should_run(&a, now));
    }

    #[test]
    fn test_minute_of_day_is_clamped() {
        let t = 0;
        let next = next_in_timezone(&chrono::Utc, &AutomationSchedule::Daily, 9999, t);
        assert_eq!(next, Some(1439 * 60_000));
        assert_eq!(
            next_in_timezone(
                &chrono::Utc,
                &AutomationSchedule::Custom("FREQ=DAILY".into()),
                0,
                t
            ),
            None
        );
    }
}
