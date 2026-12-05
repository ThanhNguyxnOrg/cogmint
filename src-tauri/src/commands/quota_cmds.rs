use super::usage_cmds::pricing_cache_path;
use crate::db::Database;
use crate::db::StoredUsageRecord;
use crate::error::{AppError, AppResult};
use crate::quota::store::QuotaRow;
use crate::quota::{
    current_window, is_over_pace, status_for, used_fraction, QuotaPeriod, QuotaPlan,
};
use crate::usage::pricing::PricingCatalog;
use tauri::{AppHandle, State};

/// Configure (or edit) one allowance. The limit is what YOU declare — this
/// never reads a provider's dashboard.
#[tauri::command]
pub fn save_quota_plan(db: State<'_, Database>, plan: QuotaPlan) -> AppResult<QuotaPlan> {
    if plan.account.trim().is_empty() {
        return Err(AppError::InvalidInput("account label required".into()));
    }
    if !plan.limit_usd.is_finite() || plan.limit_usd <= 0.0 {
        return Err(AppError::InvalidInput(
            "limit_usd must be a positive number".into(),
        ));
    }
    if !matches!(plan.harness_id.as_str(), "claude" | "codex" | "opencode") {
        return Err(AppError::InvalidInput("Select a metered harness".into()));
    }
    if matches!(plan.period, QuotaPeriod::BillingPeriod { day } if !(1..=31).contains(&day))
        || matches!(plan.period, QuotaPeriod::RollingDays { days } if !(1..=90).contains(&days))
    {
        return Err(AppError::InvalidInput(
            "Billing day must be 1–31 and rolling period 1–90 days".into(),
        ));
    }
    db.upsert_quota_plan(&plan)?;
    Ok(plan)
}

#[tauri::command]
pub fn delete_quota_plan(db: State<'_, Database>, id: String) -> AppResult<()> {
    db.delete_quota_plan(&id)
}

/// Every plan joined with its live numbers: measured spend inside the current
/// window, the pace projection to the reset, and the countdown.
#[tauri::command]
pub fn quota_status(app: AppHandle, db: State<'_, Database>) -> AppResult<Vec<QuotaRow>> {
    let plans = db.list_quota_plans()?;
    if plans.is_empty() {
        return Ok(vec![]);
    }
    let overrides = db.list_pricing_overrides()?;
    let catalog = PricingCatalog::load_with_cache(&pricing_cache_path(&app), overrides);
    let now = chrono::Utc::now().timestamp_millis();

    // One read of the ledger, sliced per plan window.
    let earliest = plans
        .iter()
        .map(|p| current_window(p, now).start_ms)
        .min()
        .unwrap_or(now - 90 * 86_400_000);
    let records = db.query_usage_records(earliest)?;

    Ok(rows_for_usage(plans, &records, &catalog, now))
}

fn rows_for_usage(
    plans: Vec<QuotaPlan>,
    records: &[StoredUsageRecord],
    catalog: &PricingCatalog,
    now: i64,
) -> Vec<QuotaRow> {
    plans
        .into_iter()
        .map(|plan| {
            let window = current_window(&plan, now);
            let (used, priced, unpriced) = records
                .iter()
                .filter(|r| {
                    r.harness_id == plan.harness_id
                        && r.timestamp_ms <= now
                        && window.contains(r.timestamp_ms)
                })
                .fold(
                    (0.0f64, 0u64, 0u64),
                    |(sum, priced, unpriced), r| match catalog.resolve(&r.model_id) {
                        Some(_) => (sum + catalog.compute_cost(r), priced + 1, unpriced),
                        None => (sum, priced, unpriced + 1),
                    },
                );
            let status = status_for(&plan, used, now);
            QuotaRow {
                fraction: used_fraction(&status),
                over_pace: is_over_pace(&status),
                used_usd: status.used_usd,
                projected_usd: status.projected_usd,
                resets_at_ms: status.resets_at_ms,
                priced_records: priced,
                unpriced_records: unpriced,
                plan,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quota_counts_only_matching_harness_and_nonfuture_usage() {
        let plan = QuotaPlan {
            id: "p".into(),
            account: "Test".into(),
            harness_id: "claude".into(),
            period: QuotaPeriod::FiveHour,
            limit_usd: 10.0,
            anchor_ms: 0,
            enabled: true,
            created_at: 0,
        };
        let record = |harness: &str, model: &str, timestamp| StoredUsageRecord {
            harness_id: harness.into(),
            model_id: model.into(),
            timestamp_ms: timestamp,
            input_tokens: 1_000_000,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            output_tokens: 0,
            session_id: String::new(),
            message_id: String::new(),
            project_path: None,
        };
        let priced = record("claude", "claude-sonnet-4", 1);
        let catalog = PricingCatalog::bundled();
        let cost = catalog.compute_cost(&priced);
        assert!(cost > 0.0);
        let rows = rows_for_usage(
            vec![plan],
            &[
                priced,
                record("codex", "claude-sonnet-4", 1),
                record("claude", "unknown", 1),
                record("claude", "claude-sonnet-4", 3),
                record("claude", "claude-sonnet-4", -1),
            ],
            &catalog,
            2,
        );
        assert_eq!(rows[0].used_usd, cost);
        assert_eq!(rows[0].priced_records, 1);
        assert_eq!(rows[0].unpriced_records, 1);
    }
}
