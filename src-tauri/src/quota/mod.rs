//! Subscription quota tracking — **metered locally, never scraped**.
//!
//! Inherited from the ecosystem research (`/data/opensource/related/research/
//! 2026-12-remote-plugins-quota-previews.md`): Claude Code's `/usage` computes
//! cost locally from token counts at list price, and every provider's reset
//! period is *different* — Claude has both a 5-hour and a weekly window,
//! Copilot resets monthly, Cursor/Grok pools weekly. A single "monthly bar"
//! would be wrong for all of them, so the period is a first-class enum.
//!
//! What this module owns is the **window math** and the **status shape**; the
//! numbers come from `query_usage_records` + `PricingCatalog::compute_cost`,
//! i.e. from tokens your own agents already spent. The *limit* is user-declared
//! (you configure "Max: 5h window = $X"), because reading a provider's meter
//! would mean scraping a dashboard we do not control — and every figure here is
//! an estimate at your configured rates, labelled as one.

use serde::{Deserialize, Serialize};

/// How often a plan's allowance resets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind", content = "value")]
pub enum QuotaPeriod {
    /// A 5-hour window, anchored at `anchor_ms` (Claude's session window).
    FiveHour,
    /// A 7-day window, anchored at `anchor_ms` (Claude's weekly window).
    Weekly,
    /// Calendar months, UTC.
    Monthly,
    /// A billing period that restarts on `day` of the month (1..=31).
    BillingPeriod { day: u32 },
    /// A trailing `days` window ending now.
    RollingDays { days: u32 },
}

impl QuotaPeriod {
    pub fn label(&self) -> String {
        match self {
            QuotaPeriod::FiveHour => "5-hour window".into(),
            QuotaPeriod::Weekly => "weekly window".into(),
            QuotaPeriod::Monthly => "calendar month".into(),
            QuotaPeriod::BillingPeriod { day } => format!("billing period (day {day})"),
            QuotaPeriod::RollingDays { days } => format!("last {days} days"),
        }
    }
}

/// One configured allowance.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaPlan {
    pub id: String,
    /// "Claude Max", "Codex subscription", … purely a label.
    pub account: String,
    pub harness_id: String,
    pub period: QuotaPeriod,
    /// The user-declared allowance in USD for one window.
    pub limit_usd: f64,
    /// Anchor for the anchored windows (creation time by default).
    pub anchor_ms: i64,
    pub enabled: bool,
    pub created_at: i64,
}

/// The half-open window a status is measured over: `start <= t < end`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaWindow {
    pub start_ms: i64,
    pub end_ms: i64,
}

impl QuotaWindow {
    pub fn contains(&self, t_ms: i64) -> bool {
        t_ms >= self.start_ms && t_ms < self.end_ms
    }
}

const HOUR: i64 = 3_600_000;
const DAY: i64 = 86_400_000;

/// Start of the UTC calendar month containing `now_ms`.
pub fn month_start(now_ms: i64) -> i64 {
    let days = now_ms.div_euclid(DAY);
    // 1970-01-01 was a Thursday; the epoch-day offset makes this exact.
    let (year, month) = month_of_year(days);
    days_from_civil(year, month, 1) * DAY
}

/// (year, month 1..=12) of the UTC month containing `now_ms`.
pub fn month_of_year(days_since_epoch: i64) -> (i64, u32) {
    // Howard Hinnant's civil-from-days, inverted for the month boundary.
    let mut y = 1970 + days_since_epoch.div_euclid(365) - 1;
    loop {
        let year_start = days_from_civil(y, 1, 1);
        let next_start = days_from_civil(y + 1, 1, 1);
        if days_since_epoch >= year_start && days_since_epoch < next_start {
            let mut month = 1u32;
            loop {
                let m_start = days_from_civil(y, month, 1);
                let m_next = days_from_civil(y, month + 1, 1);
                if days_since_epoch >= m_start && days_since_epoch < m_next {
                    return (y, month);
                }
                month += 1;
            }
        }
        y += 1;
    }
}

/// Days since 1970-01-01 for a civil date (Hinnant's algorithm).
pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) as i64 + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn billing_start(year: i64, month: u32, day: u32) -> i64 {
    let first = days_from_civil(year, month, 1);
    let next = if month == 12 {
        days_from_civil(year + 1, 1, 1)
    } else {
        days_from_civil(year, month + 1, 1)
    };
    (first + i64::from(day.max(1)).min(next - first) - 1) * DAY
}

/// The window this plan is currently in, at `now_ms`.
pub fn current_window(plan: &QuotaPlan, now_ms: i64) -> QuotaWindow {
    match plan.period {
        QuotaPeriod::FiveHour => {
            let span = 5 * HOUR;
            let elapsed =
                (now_ms.rem_euclid(span) - plan.anchor_ms.rem_euclid(span)).rem_euclid(span);
            QuotaWindow {
                start_ms: now_ms - elapsed,
                end_ms: now_ms - elapsed + span,
            }
        }
        QuotaPeriod::Weekly => {
            let span = 7 * DAY;
            let elapsed =
                (now_ms.rem_euclid(span) - plan.anchor_ms.rem_euclid(span)).rem_euclid(span);
            QuotaWindow {
                start_ms: now_ms - elapsed,
                end_ms: now_ms - elapsed + span,
            }
        }
        QuotaPeriod::Monthly => {
            let start = month_start(now_ms);
            let (y, m) = month_of_year(start.div_euclid(DAY));
            let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
            QuotaWindow {
                start_ms: start,
                end_ms: days_from_civil(ny, nm, 1) * DAY,
            }
        }
        QuotaPeriod::BillingPeriod { day } => {
            let (y, m) = month_of_year(now_ms.div_euclid(DAY));
            let this_start = billing_start(y, m, day);
            let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
            let next_start = billing_start(ny, nm, day);
            if now_ms >= this_start {
                QuotaWindow {
                    start_ms: this_start,
                    end_ms: next_start,
                }
            } else {
                // before this month's anchor day: the period started last month
                let (py, pm) = if m == 1 { (y - 1, 12) } else { (y, m - 1) };
                QuotaWindow {
                    start_ms: billing_start(py, pm, day),
                    end_ms: this_start,
                }
            }
        }
        QuotaPeriod::RollingDays { days } => {
            let span = days.clamp(1, 90) as i64 * DAY;
            QuotaWindow {
                start_ms: now_ms - span,
                end_ms: now_ms,
            }
        }
    }
}

/// Where a plan's quota stands right now. `used_usd` is the local ledger's sum
/// over the window; `projected_usd` is the linear pace to the window's end.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaStatus {
    pub window: QuotaWindow,
    pub used_usd: f64,
    pub limit_usd: f64,
    pub projected_usd: f64,
    pub resets_at_ms: Option<i64>,
}

/// Build the status from a measured `used_usd` at `now_ms`.
pub fn status_for(plan: &QuotaPlan, used_usd: f64, now_ms: i64) -> QuotaStatus {
    let window = current_window(plan, now_ms);
    let span = (window.end_ms - window.start_ms).max(1) as f64;
    let elapsed = (now_ms - window.start_ms).clamp(0, window.end_ms - window.start_ms) as f64;
    let projected = used_usd * span / elapsed.max(1.0);
    QuotaStatus {
        window,
        used_usd,
        limit_usd: plan.limit_usd,
        projected_usd: projected,
        resets_at_ms: (!matches!(plan.period, QuotaPeriod::RollingDays { .. }))
            .then_some(window.end_ms),
    }
}

/// Fraction of the allowance consumed (0..); >1.0 means over the declared limit.
pub fn used_fraction(status: &QuotaStatus) -> f64 {
    if status.limit_usd <= 0.0 {
        return 0.0;
    }
    status.used_usd / status.limit_usd
}

/// Should the UI warn? Past the limit, or pacing past it before the reset.
pub fn is_over_pace(status: &QuotaStatus) -> bool {
    status.limit_usd > 0.0 && status.projected_usd > status.limit_usd
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(period: QuotaPeriod, anchor_ms: i64) -> QuotaPlan {
        QuotaPlan {
            id: "p".into(),
            account: "Claude Max".into(),
            harness_id: "claude".into(),
            period,
            limit_usd: 100.0,
            anchor_ms,
            enabled: true,
            created_at: anchor_ms,
        }
    }

    // 2026-12-05T12:00:00Z — a Saturday. Cross-checked against an
    // independent calendar implementation before landing.
    const NOW: i64 = 1_796_472_000_000;

    #[test]
    fn test_five_hour_windows_are_anchored_and_contiguous() {
        let p = plan(QuotaPeriod::FiveHour, NOW - 7 * HOUR);
        let w = current_window(&p, NOW);
        assert_eq!(w.start_ms, p.anchor_ms + 5 * HOUR);
        assert_eq!(w.end_ms, w.start_ms + 5 * HOUR);
        assert!(w.contains(NOW));
        // one millisecond before the end is still this window
        assert!(w.contains(w.end_ms - 1));
        assert!(!w.contains(w.end_ms));
        // the next window starts exactly there and is contiguous
        let next = current_window(&p, w.end_ms);
        assert_eq!(next.start_ms, w.end_ms);
    }

    #[test]
    fn test_weekly_window_rolls_every_seven_days() {
        let p = plan(QuotaPeriod::Weekly, NOW - 10 * DAY);
        let w = current_window(&p, NOW);
        assert_eq!(w.end_ms - w.start_ms, 7 * DAY);
        assert_eq!(w.start_ms, p.anchor_ms + 7 * DAY);
        // one second before the reset is still this window
        assert!(w.contains(w.end_ms - 1));
        assert!(!w.contains(w.end_ms));
    }

    #[test]
    fn test_monthly_window_is_the_calendar_month() {
        let p = plan(QuotaPeriod::Monthly, 0);
        let w = current_window(&p, NOW);
        // December 2026: 00:00Z on the 1st .. 00:00Z on Jan 1
        assert_eq!(w.start_ms, 1_796_083_200_000);
        assert_eq!(w.end_ms, 1_798_761_600_000);
        // mid-January moves the window
        let jan = 1_798_761_600_000 + 14 * DAY + 12 * HOUR;
        let jw = current_window(&p, jan);
        assert_eq!(jw.start_ms, 1_798_761_600_000);
        assert_eq!(jw.end_ms, 1_801_440_000_000);
        // a leap February is 29 days
        let feb = 1_832_976_000_000 + 9 * DAY;
        let fw = current_window(&p, feb);
        assert_eq!(fw.end_ms - fw.start_ms, 29 * DAY);
    }

    #[test]
    fn test_billing_period_restarts_on_the_anchor_day() {
        let p = plan(QuotaPeriod::BillingPeriod { day: 15 }, 0);
        let w = current_window(&p, NOW); // Dec 5 → period opened Nov 15
        assert_eq!(w.start_ms, 1_794_700_800_000);
        assert_eq!(w.end_ms, 1_797_292_800_000);
        // after the 15th we are in the December→January period
        let late = 1_797_292_800_000 + 5 * DAY;
        let w2 = current_window(&p, late);
        assert_eq!(w2.start_ms, 1_797_292_800_000);
        assert_eq!(w2.end_ms, 1_799_971_200_000);
        // February clamps a 31st without changing the adjacent months.
        let p31 = plan(QuotaPeriod::BillingPeriod { day: 31 }, 0);
        let wfeb = current_window(&p31, 1_801_440_000_000 + 9 * DAY);
        assert_eq!(wfeb.start_ms, days_from_civil(2027, 1, 31) * DAY);
        assert_eq!(wfeb.end_ms, days_from_civil(2027, 2, 28) * DAY);
        assert_eq!(
            current_window(&p31, days_from_civil(2028, 2, 29) * DAY).end_ms,
            days_from_civil(2028, 3, 31) * DAY
        );
    }

    #[test]
    fn test_rolling_days_ends_now() {
        let p = plan(QuotaPeriod::RollingDays { days: 7 }, 0);
        let w = current_window(&p, NOW);
        assert_eq!(w.end_ms, NOW);
        assert_eq!(w.start_ms, NOW - 7 * DAY);
        let status = status_for(&p, 12.0, NOW);
        assert_eq!(status.resets_at_ms, None);
        assert_eq!(status.projected_usd, status.used_usd);
    }

    #[test]
    fn test_window_contains_is_half_open() {
        let w = QuotaWindow {
            start_ms: 100,
            end_ms: 200,
        };
        assert!(w.contains(100));
        assert!(w.contains(199));
        assert!(!w.contains(200));
        assert!(!w.contains(99));
    }

    #[test]
    fn test_status_paces_spend_to_the_reset() {
        let p = plan(QuotaPeriod::FiveHour, NOW);
        let w = current_window(&p, NOW);
        assert_eq!(
            w.start_ms, NOW,
            "a fresh anchor means the window just started"
        );
        // half the window gone, $25 spent → $50 projected over the full window
        let mid = NOW + 2 * HOUR + 30 * 60_000;
        let s = status_for(&p, 25.0, mid);
        assert_eq!(s.resets_at_ms, Some(mid + 2 * HOUR + 30 * 60_000));
        assert!(
            (s.projected_usd - 50.0).abs() < 0.001,
            "half-window spend should project to twice the amount used"
        );
        assert!((used_fraction(&s) - 0.25).abs() < 0.001);
        assert!(!is_over_pace(&s));

        // pacing over the declared limit is flagged
        let fast = status_for(&p, 90.0, mid);
        assert!(is_over_pace(&fast));
        // already over is also flagged
        let done = status_for(&p, 120.0, mid);
        assert!(used_fraction(&done) > 1.0);
        assert!(is_over_pace(&done));
    }

    #[test]
    fn test_zero_limit_is_not_a_division_by_zero() {
        let mut p = plan(QuotaPeriod::Monthly, 0);
        p.limit_usd = 0.0;
        let s = status_for(&p, 5.0, NOW);
        assert_eq!(used_fraction(&s), 0.0);
        assert!(!is_over_pace(&s), "no limit declared, no warning");
    }

    #[test]
    fn test_month_math_matches_known_dates() {
        // 2026-12-01 is epoch day 20788 (verified against an independent calendar).
        assert_eq!(month_start(NOW).div_euclid(DAY), 20_788);
        assert_eq!(month_of_year(20_788), (2026, 12));
        assert_eq!(month_start(NOW), 1_796_083_200_000);
        // leap years: Feb 2028 has 29 days, Feb 2027 has 28
        assert_eq!(
            days_from_civil(2028, 3, 1) - days_from_civil(2028, 2, 1),
            29
        );
        assert_eq!(
            days_from_civil(2027, 3, 1) - days_from_civil(2027, 2, 1),
            28
        );
        assert_eq!(days_from_civil(2026, 12, 1), 20_788);
    }
}

pub mod store;
