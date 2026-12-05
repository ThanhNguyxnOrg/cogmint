use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::quota::{
    current_window, is_over_pace, status_for, used_fraction, QuotaPeriod, QuotaPlan,
};
use crate::quota::store::QuotaRow;
use crate::usage::pricing::PricingCatalog;
use tauri::{AppHandle, Manager, State};
use uuid::Uuid;

/// Configure (or edit) one allowance. The limit is what YOU declare — this
/// never reads a provider's dashboard.
#[tauri::command]
pub fn save_quota_plan(db: State<'_, Database>, plan: QuotaPlan) -> AppResult<QuotaPlan> {
    if plan.account.trim().is_empty() {
        return Err(AppError::InvalidInput("account label required".into()));
    }
    if !plan.limit_usd.is_finite() || plan.limit_usd <= 0.0 {
        return Err(AppError::InvalidInput("limit_usd must be a positive number".into()));
    }
    db.upsert_quota_plan(&plan)?;
    Ok(plan)
}

#[tauri::command]
pub fn list_quota_plans(db: State<'_, Database>) -> AppResult<Vec<QuotaPlan>> {
    db.list_quota_plans()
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

    let rows = plans
        .into_iter()
        .map(|plan| {
            let window = current_window(&plan, now);
            let (used, priced, unpriced) = records
                .iter()
                .filter(|r| window.contains(r.timestamp_ms))
                .fold((0.0f64, 0u64, 0u64), |(sum, priced, unpriced), r| {
                    match catalog.resolve(&r.model_id) {
                        Some(_) => (sum + catalog.compute_cost(r), priced + 1, unpriced),
                        None => (sum, priced, unpriced + 1),
                    }
                });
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
        .collect();
    Ok(rows)
}

/// The same cache path the usage commands use — the price list is shared state.
fn pricing_cache_path(app: &AppHandle) -> std::path::PathBuf {
    app.path()
        .app_cache_dir()
        .map(|d| d.join("pricing.json"))
        .unwrap_or_else(|_| std::path::PathBuf::from("pricing.json"))
}

/// Period parsing for the UI's select.
#[tauri::command]
pub fn quota_periods() -> Vec<String> {
    vec![
        "five_hour".into(),
        "weekly".into(),
        "monthly".into(),
        "billing_period".into(),
        "rolling_days".into(),
    ]
}

/// Parse the UI's period JSON into the core enum (the select posts a string).
pub fn parse_period(value: &serde_json::Value) -> AppResult<QuotaPeriod> {
    match value {
        serde_json::Value::String(s) => match s.as_str() {
            "five_hour" => Ok(QuotaPeriod::FiveHour),
            "weekly" => Ok(QuotaPeriod::Weekly),
            "monthly" => Ok(QuotaPeriod::Monthly),
            "billing_period" => Ok(QuotaPeriod::BillingPeriod { day: 1 }),
            "rolling_days" => Ok(QuotaPeriod::RollingDays { days: 30 }),
            other => Err(AppError::InvalidInput(format!("unknown period: {other}"))),
        },
        serde_json::Value::Object(o) => {
            if let Some(d) = o.get("billing_period").and_then(|d| d.as_u64()) {
                return Ok(QuotaPeriod::BillingPeriod { day: d as u32 });
            }
            if let Some(d) = o.get("rolling_days").and_then(|d| d.as_u64()) {
                return Ok(QuotaPeriod::RollingDays { days: d as u32 });
            }
            Ok(QuotaPeriod::Monthly)
        }
        _ => Ok(QuotaPeriod::Monthly),
    }
}

/// New plan id for the UI's create button.
#[tauri::command]
pub fn new_quota_plan_id() -> String {
    format!("quota-{}", Uuid::new_v4())
}
