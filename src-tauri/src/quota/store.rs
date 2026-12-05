//! Persistence for quota plans. The *usage* side needs no storage: it is read
//! straight from `usage_records` with the user's pricing catalog, so the
//! numbers are always "what my own agents actually spent, at my own rates".

use serde::{Deserialize, Serialize};

use crate::db::Database;
use crate::error::AppResult;
use crate::quota::QuotaPlan;

/// A plan joined with where it stands right now — the UI's one row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaRow {
    pub plan: QuotaPlan,
    pub used_usd: f64,
    pub projected_usd: f64,
    pub resets_at_ms: Option<i64>,
    /// 0.. — over 1.0 means past the declared allowance.
    pub fraction: f64,
    pub over_pace: bool,
    /// Which model the spend came from, for the honest "at your configured
    /// rates" disclosure.
    pub priced_records: u64,
    pub unpriced_records: u64,
}

impl Database {
    pub fn upsert_quota_plan(&self, plan: &QuotaPlan) -> AppResult<()> {
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO quota_plans (id, account, harness_id, period_json, limit_usd, anchor_ms, enabled, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(id) DO UPDATE SET
               account = excluded.account,
               harness_id = excluded.harness_id,
               period_json = excluded.period_json,
               limit_usd = excluded.limit_usd,
               anchor_ms = excluded.anchor_ms,
               enabled = excluded.enabled",
            rusqlite::params![
                plan.id,
                plan.account,
                plan.harness_id,
                serde_json::to_string(&plan.period).unwrap_or_else(|_| "\"monthly\"".into()),
                plan.limit_usd,
                plan.anchor_ms,
                plan.enabled as i32,
                plan.created_at,
            ],
        )?;
        Ok(())
    }

    pub fn list_quota_plans(&self) -> AppResult<Vec<QuotaPlan>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, account, harness_id, period_json, limit_usd, anchor_ms, enabled, created_at
             FROM quota_plans ORDER BY created_at ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            let period_json: String = row.get(3)?;
            Ok(QuotaPlan {
                id: row.get(0)?,
                account: row.get(1)?,
                harness_id: row.get(2)?,
                period: serde_json::from_str(&period_json)
                    .unwrap_or(crate::quota::QuotaPeriod::Monthly),
                limit_usd: row.get::<_, f64>(4)?.max(0.0),
                anchor_ms: row.get(5)?,
                enabled: row.get::<_, i64>(6)? != 0,
                created_at: row.get(7)?,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn delete_quota_plan(&self, id: &str) -> AppResult<()> {
        let conn = self.lock_conn()?;
        conn.execute(
            "DELETE FROM quota_plans WHERE id = ?1",
            rusqlite::params![id],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::quota::QuotaPeriod;

    fn plan(id: &str) -> QuotaPlan {
        QuotaPlan {
            id: id.into(),
            account: "Claude Max".into(),
            harness_id: "claude".into(),
            period: QuotaPeriod::FiveHour,
            limit_usd: 42.0,
            anchor_ms: 1_796_472_000_000,
            enabled: true,
            created_at: 1_796_472_000_000,
        }
    }

    #[test]
    fn test_plan_round_trip_and_rotation() {
        let db = Database::open_in_memory().unwrap();
        db.upsert_quota_plan(&plan("p1")).unwrap();
        assert_eq!(db.list_quota_plans().unwrap().len(), 1);

        // rotating the secret-ish limit updates in place, no duplicate
        let mut updated = plan("p1");
        updated.limit_usd = 99.0;
        updated.period = QuotaPeriod::Weekly;
        db.upsert_quota_plan(&updated).unwrap();
        let all = db.list_quota_plans().unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].limit_usd, 99.0);
        assert_eq!(all[0].period, QuotaPeriod::Weekly);

        db.delete_quota_plan("p1").unwrap();
        assert!(db.list_quota_plans().unwrap().is_empty());
    }

    #[test]
    fn test_period_json_round_trips_every_variant() {
        let db = Database::open_in_memory().unwrap();
        for (i, period) in [
            QuotaPeriod::FiveHour,
            QuotaPeriod::Weekly,
            QuotaPeriod::Monthly,
            QuotaPeriod::BillingPeriod { day: 15 },
            QuotaPeriod::RollingDays { days: 30 },
        ]
        .into_iter()
        .enumerate()
        {
            let mut p = plan(&format!("p{i}"));
            p.period = period;
            db.upsert_quota_plan(&p).unwrap();
            let back = db.list_quota_plans().unwrap();
            let stored = back.iter().find(|x| x.id == p.id).unwrap();
            assert_eq!(stored.period, period);
        }
        assert_eq!(db.list_quota_plans().unwrap().len(), 5);
    }
}
