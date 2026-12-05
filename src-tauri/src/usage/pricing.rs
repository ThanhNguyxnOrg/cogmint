use crate::db::{PricingOverrideRecord, StoredUsageRecord};
use crate::error::{AppError, AppResult};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;

const BUNDLED_PRICING_JSON: &str = include_str!("../../resources/pricing.json");

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ModelPrice {
    #[serde(alias = "model_id")]
    pub model_id: String,
    pub provider: String,
    #[serde(alias = "input_per_mtok")]
    pub input_per_mtok: f64,
    #[serde(alias = "output_per_mtok")]
    pub output_per_mtok: f64,
    #[serde(alias = "cache_read_per_mtok")]
    pub cache_read_per_mtok: f64,
    #[serde(alias = "cache_write_per_mtok")]
    pub cache_write_per_mtok: f64,
    /// Prompt context threshold above which tier rates apply.
    #[serde(default)]
    pub above_context_tokens: Option<u64>,
    #[serde(default)]
    pub input_above_per_mtok: Option<f64>,
    #[serde(default)]
    pub output_above_per_mtok: Option<f64>,
    #[serde(default)]
    pub cache_read_above_per_mtok: Option<f64>,
    #[serde(default)]
    pub cache_write_above_per_mtok: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PricingFile {
    pub updated_at: String,
    pub models: Vec<ModelPrice>,
}

#[derive(Debug, Clone)]
pub struct PricingCatalog {
    pub updated_at: String,
    prices: HashMap<String, ModelPrice>,
    overrides: HashMap<String, ModelPrice>,
}

impl PricingCatalog {
    pub fn bundled() -> Self {
        Self::from_file(Self::bundled_file())
    }

    fn bundled_file() -> PricingFile {
        serde_json::from_str(BUNDLED_PRICING_JSON).expect("bundled pricing.json must be valid JSON")
    }

    fn from_file(parsed: PricingFile) -> Self {
        let mut prices = HashMap::new();
        for m in parsed.models {
            prices.insert(m.model_id.to_lowercase(), m);
        }
        Self {
            updated_at: parsed.updated_at,
            prices,
            overrides: HashMap::new(),
        }
    }

    pub fn load_with_cache(cache_path: &Path, overrides: Vec<PricingOverrideRecord>) -> Self {
        let mut bundled = Self::bundled_file();
        let bundled_timestamp = pricing_timestamp(&bundled.updated_at);
        let cached = std::fs::read_to_string(cache_path)
            .ok()
            .and_then(|raw| serde_json::from_str::<PricingFile>(&raw).ok())
            .filter(|cached| {
                !cached.models.is_empty()
                    && pricing_timestamp(&cached.updated_at)
                        .is_some_and(|timestamp| {
                            bundled_timestamp.map_or(true, |bundled| timestamp > bundled)
                        })
            });
        if let Some(cached) = cached {
            bundled.updated_at = cached.updated_at;
            bundled.models.extend(cached.models);
        }
        let mut catalog = Self::from_file(bundled);

        for ov in overrides {
            catalog.overrides.insert(
                ov.model_id.to_lowercase(),
                ModelPrice {
                    model_id: ov.model_id,
                    provider: ov.provider,
                    input_per_mtok: ov.input_per_mtok,
                    output_per_mtok: ov.output_per_mtok,
                    cache_read_per_mtok: ov.cache_read_per_mtok,
                    cache_write_per_mtok: ov.cache_write_per_mtok,
                    above_context_tokens: None,
                    input_above_per_mtok: None,
                    output_above_per_mtok: None,
                    cache_read_above_per_mtok: None,
                    cache_write_above_per_mtok: None,
                },
            );
        }
        catalog
    }

    pub fn all_prices(&self) -> Vec<ModelPrice> {
        let mut merged = self.prices.clone();
        for (k, v) in &self.overrides {
            merged.insert(k.clone(), v.clone());
        }
        let mut list: Vec<_> = merged.into_values().collect();
        list.sort_by(|a, b| a.provider.cmp(&b.provider).then(a.model_id.cmp(&b.model_id)));
        list
    }

    /// Resolves raw model ID: user override → exact match → stripped date suffix → family prefix match.
    pub fn resolve(&self, raw_model: &str) -> Option<&ModelPrice> {
        let key = raw_model.trim().to_lowercase();
        let (_, model) = key.rsplit_once('/').unwrap_or(("", &key));
        if let Some(p) = self.overrides.get(&key) {
            return Some(p);
        }
        if model != key.as_str() {
            return self
                .overrides
                .get(strip_date_suffix(&key))
                .or_else(|| self.overrides.get(model))
                .or_else(|| self.overrides.get(strip_date_suffix(model)))
                .or_else(|| self.prices.get(&key))
                .or_else(|| self.prices.get(strip_date_suffix(&key)))
                .or_else(|| self.prices.get(model))
                .or_else(|| self.prices.get(strip_date_suffix(model)));
        }
        if let Some(p) = self.prices.get(&key) {
            return Some(p);
        }

        // Strip trailing date suffix like `-20250929`
        let stripped = strip_date_suffix(&key);
        if let Some(p) = self.overrides.get(stripped).or_else(|| self.prices.get(stripped)) {
            return Some(p);
        }

        // Longest prefix match in overrides then bundled prices
        for map in [&self.overrides, &self.prices] {
            if let Some((_, best)) = map
                .iter()
                .filter(|(k, _)| {
                    !k.contains('/') && (stripped.starts_with(k.as_str()) || k.starts_with(stripped))
                })
                .max_by_key(|(k, _)| k.len())
            {
                return Some(best);
            }
        }

        // Family fallback
        if key.contains("opus") {
            return self.prices.get("claude-opus-4-5");
        }
        if key.contains("sonnet") {
            return self.prices.get("claude-sonnet-4-5");
        }
        if key.contains("haiku") {
            return self.prices.get("claude-haiku-4-5");
        }
        if key.contains("codex") || key.contains("gpt-5") {
            return self.prices.get("gpt-5-codex");
        }
        if key.contains("gemini") && key.contains("flash") {
            return self.prices.get("gemini-2.5-flash");
        }
        if key.contains("gemini") {
            return self.prices.get("gemini-2.5-pro");
        }
        None
    }

    pub fn compute_cost(&self, rec: &StoredUsageRecord) -> f64 {
        let Some(price) = self.resolve(&rec.model_id) else {
            return 0.0;
        };
        let uncached_input = if rec.harness_id == "codex" {
            rec.input_tokens.saturating_sub(rec.cache_read_tokens)
        } else {
            rec.input_tokens
        };
        let context_tokens = uncached_input
            .saturating_add(rec.cache_read_tokens)
            .saturating_add(rec.cache_write_tokens);
        let tiered = price
            .above_context_tokens
            .is_some_and(|threshold| context_tokens > threshold);
        let rate = |base, above: Option<f64>| {
            if tiered {
                above.unwrap_or(base)
            } else {
                base
            }
        };
        const M: f64 = 1_000_000.0;
        (uncached_input as f64 / M) * rate(price.input_per_mtok, price.input_above_per_mtok)
            + (rec.output_tokens as f64 / M)
                * rate(price.output_per_mtok, price.output_above_per_mtok)
            + (rec.cache_read_tokens as f64 / M)
                * rate(price.cache_read_per_mtok, price.cache_read_above_per_mtok)
            + (rec.cache_write_tokens as f64 / M)
                * rate(price.cache_write_per_mtok, price.cache_write_above_per_mtok)
    }
}

fn pricing_timestamp(date: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(date)
        .map(|timestamp| timestamp.to_utc())
        .ok()
        .or_else(|| {
            chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d")
                .ok()?
                .and_hms_opt(0, 0, 0)
                .map(|timestamp| timestamp.and_utc())
        })
}

fn strip_date_suffix(model: &str) -> &str {
    if let Some((prefix, date)) = model.split_at_checked(model.len().saturating_sub(11)) {
        let bytes = date.as_bytes();
        if bytes.len() == 11
            && matches!(bytes[0], b'-' | b'.' | b'@')
            && bytes[5] == b'-'
            && bytes[8] == b'-'
            && bytes[1..5]
                .iter()
                .chain(&bytes[6..8])
                .chain(&bytes[9..])
                .all(u8::is_ascii_digit)
        {
            return prefix;
        }
    }
    if let Some((prefix, suffix)) = model.rsplit_once(['-', '.', '@']) {
        if suffix.len() == 8 && suffix.chars().all(|c| c.is_ascii_digit()) {
            return prefix;
        }
    }
    model
}

/// Optional unauthenticated HTTPS refresh from a public pricing JSON URL (never sends CLI auth).
pub async fn refresh_pricing_file(url: &str, cache_path: &Path) -> AppResult<PricingFile> {
    let resp = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .map_err(|e| AppError::External(format!("HTTP client error: {e}")))?
        .get(url)
        .send()
        .await
        .map_err(|e| AppError::External(format!("Pricing fetch failed: {e}")))?;

    if !resp.status().is_success() {
        return Err(AppError::External(format!(
            "Pricing endpoint returned HTTP {}",
            resp.status()
        )));
    }

    let parsed: PricingFile = resp
        .json()
        .await
        .map_err(|e| AppError::External(format!("Invalid pricing JSON schema: {e}")))?;

    if parsed.models.is_empty() {
        return Err(AppError::External("Fetched pricing catalog is empty".into()));
    }

    if let Some(parent) = cache_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = cache_path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(&parsed).unwrap_or_default())?;
    std::fs::rename(&tmp, cache_path)?;
    Ok(parsed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_cached_catalog(path: &Path, updated_at: &str) {
        let raw = serde_json::json!({
            "updated_at": updated_at,
            "models": [{
                "model_id": "claude-opus-4-6",
                "provider": "anthropic",
                "input_per_mtok": 15.0,
                "output_per_mtok": 75.0,
                "cache_read_per_mtok": 1.5,
                "cache_write_per_mtok": 18.75
            }]
        });
        std::fs::write(path, raw.to_string()).unwrap();
    }

    #[test]
    fn test_newer_bundled_catalog_supersedes_pre_upgrade_cache() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pricing.json");
        write_cached_catalog(&path, "2026-11-21T00:00:00Z");

        let catalog = PricingCatalog::load_with_cache(&path, vec![]);
        assert_eq!(
            catalog.resolve("claude-opus-4-6").unwrap().input_per_mtok,
            5.0
        );
        assert_eq!(
            catalog
                .resolve("claude-haiku-5-5")
                .unwrap()
                .above_context_tokens,
            Some(100_000)
        );
    }

    #[test]
    fn test_newer_cache_still_takes_precedence() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pricing.json");
        let bundled_time =
            DateTime::parse_from_rfc3339(&PricingCatalog::bundled().updated_at).unwrap();
        let updated_at = (bundled_time + chrono::Duration::days(1)).to_rfc3339();
        write_cached_catalog(&path, &updated_at);

        let catalog = PricingCatalog::load_with_cache(&path, vec![]);
        assert_eq!(catalog.updated_at, updated_at);
        assert_eq!(
            catalog.resolve("claude-opus-4-6").unwrap().input_per_mtok,
            15.0
        );
    }

    fn default_rec() -> StoredUsageRecord {
        StoredUsageRecord {
            harness_id: "claude".into(),
            session_id: "s1".into(),
            message_id: "m1".into(),
            project_path: None,
            model_id: "claude-sonnet-4-5-20250929".into(),
            timestamp_ms: 0,
            input_tokens: 0,
            output_tokens: 0,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
        }
    }

    #[test]
    fn test_codex_cached_input_is_charged_at_cache_rate_only() {
        let catalog = PricingCatalog::bundled();
        let price = catalog.resolve("gpt-5-codex").unwrap();
        let cost = catalog.compute_cost(&StoredUsageRecord {
            harness_id: "codex".into(),
            model_id: "gpt-5-codex".into(),
            input_tokens: 1_000_000,
            cache_read_tokens: 500_000,
            ..default_rec()
        });
        let expected = 0.5 * price.input_per_mtok + 0.5 * price.cache_read_per_mtok;
        assert!((cost - expected).abs() < 1e-9);
    }

    #[test]
    fn test_pricing_resolves_dated_model_ids_and_computes_cache_costs() {
        let cat = PricingCatalog::bundled();
        let price = cat
            .resolve("claude-sonnet-4-5-20250929")
            .expect("sonnet price");
        let cost = cat.compute_cost(&StoredUsageRecord {
            input_tokens: 1_000_000,
            output_tokens: 1_000_000,
            cache_read_tokens: 1_000_000,
            cache_write_tokens: 0,
            model_id: "claude-sonnet-4-5-20250929".into(),
            ..default_rec()
        });
        assert!(
            (cost - (price.input_per_mtok + price.output_per_mtok + price.cache_read_per_mtok))
                .abs()
                < 1e-6
        );
    }

    #[test]
    fn bundled_catalog_has_unique_valid_model_prices() {
        let parsed: PricingFile = serde_json::from_str(BUNDLED_PRICING_JSON).unwrap();
        assert!(!parsed.models.is_empty());
        let mut ids = std::collections::HashSet::new();
        for model in parsed.models {
            assert!(!model.model_id.is_empty() && !model.provider.is_empty());
            assert!(ids.insert(model.model_id.to_lowercase()));
            assert!([
                model.input_per_mtok,
                model.output_per_mtok,
                model.cache_read_per_mtok,
                model.cache_write_per_mtok,
            ]
            .into_iter()
            .all(|rate| rate.is_finite() && rate >= 0.0));
        }
    }

    #[test]
    fn cached_pricing_cannot_mask_a_newer_bundle() {
        let dir = tempfile::tempdir().unwrap();
        let cache_path = dir.path().join("pricing.json");
        let bundled = PricingCatalog::bundled();
        let missing_from_cache = "gemini-3.1-pro-preview";
        let bundled_only_price = bundled.resolve(missing_from_cache).unwrap();
        let mut custom = bundled.resolve("gpt-5").unwrap().clone();
        custom.input_per_mtok = 42.0;
        for (timestamp, use_cache) in [
            ("2000-01-01", false),
            ("unknown", false),
            (&bundled.updated_at, false),
            ("2099-01-01T05:00:00+05:00", true),
        ] {
            let cached = PricingFile {
                updated_at: timestamp.into(),
                models: vec![custom.clone()],
            };
            std::fs::write(&cache_path, serde_json::to_string(&cached).unwrap()).unwrap();
            let selected = PricingCatalog::load_with_cache(&cache_path, vec![]);
            assert_eq!(
                selected.resolve("gpt-5"),
                if use_cache {
                    Some(&custom)
                } else {
                    bundled.resolve("gpt-5")
                },
                "cache timestamp: {timestamp}"
            );
            assert_eq!(
                selected.resolve(missing_from_cache),
                Some(bundled_only_price),
                "a partial cache must not hide bundled prices: {timestamp}"
            );
        }
    }

    #[test]
    fn provider_prices_take_priority_over_bare_catalog_estimates() {
        let mut catalog = PricingCatalog::bundled();
        let mut gateway = catalog.resolve("gpt-5").unwrap().clone();
        gateway.model_id = "example/gpt-5".into();
        gateway.input_per_mtok = 42.0;
        catalog.prices.insert(gateway.model_id.clone(), gateway);

        assert_eq!(
            catalog.resolve("example/gpt-5-2025-08-07").unwrap().input_per_mtok,
            42.0
        );
        assert_eq!(
            catalog.resolve("example/gpt-5@20250807").unwrap().input_per_mtok,
            42.0
        );
        assert_eq!(catalog.resolve("another/gpt-5"), catalog.resolve("gpt-5"));
        assert!(catalog.resolve("another/gpt-5-unknown").is_none());
        let bare = catalog.resolve("gpt-5").unwrap().clone();
        catalog.overrides.insert("gpt-5".into(), bare);
        assert_eq!(catalog.resolve("example/gpt-5"), catalog.resolve("gpt-5"));
    }
}

#[cfg(test)]
mod tier_tests {
    use super::*;

    const EPS: f64 = 1e-6;

    fn rec(
        model_id: &str,
        input: u64,
        output: u64,
        cache_read: u64,
        cache_write: u64,
    ) -> StoredUsageRecord {
        StoredUsageRecord {
            harness_id: "claude".into(),
            session_id: "s1".into(),
            message_id: "m1".into(),
            project_path: None,
            model_id: model_id.into(),
            timestamp_ms: 0,
            input_tokens: input,
            output_tokens: output,
            cache_read_tokens: cache_read,
            cache_write_tokens: cache_write,
        }
    }

    #[test]
    fn test_haiku_5_5_context_above_100k_uses_tier_prices() {
        let cat = PricingCatalog::bundled();
        let small = cat.compute_cost(&rec("claude-haiku-5-5", 99_999, 0, 0, 0));
        let big = cat.compute_cost(&rec("claude-haiku-5-5", 100_001, 0, 0, 0));
        assert!((small - 0.009_999_9).abs() < EPS, "flat: {small}");
        assert!((big - 0.050_000_5).abs() < EPS, "tier: {big}");
        assert!(big / small > 4.9);
    }

    #[test]
    fn test_boundary_100k_is_flat_100001_is_tier() {
        let cat = PricingCatalog::bundled();
        let flat = cat.compute_cost(&rec("claude-haiku-5-5", 0, 0, 100_000, 0));
        let tier = cat.compute_cost(&rec("claude-haiku-5-5", 0, 0, 100_001, 0));
        assert!((flat - 0.001).abs() < EPS);
        assert!((tier - 0.005_000_05).abs() < EPS);
    }

    #[test]
    fn test_tier_counts_all_prompt_tokens_but_not_output_tokens() {
        let cat = PricingCatalog::bundled();
        let flat = cat.compute_cost(&rec("claude-haiku-5-5", 50_000, 10_000, 10_000, 40_000));
        let tier = cat.compute_cost(&rec("claude-haiku-5-5", 50_000, 10_000, 10_000, 40_001));
        assert!((flat - 0.0151).abs() < EPS);
        assert!((tier - 0.075_500_625).abs() < EPS);
    }

    #[test]
    fn test_flat_override_takes_precedence_over_bundled_tier() {
        let dir = tempfile::tempdir().unwrap();
        let model = "claude-haiku-5-5";
        let cat = PricingCatalog::load_with_cache(
            &dir.path().join("pricing.json"),
            vec![PricingOverrideRecord {
                model_id: model.into(),
                provider: "anthropic".into(),
                input_per_mtok: 1.0,
                output_per_mtok: 2.0,
                cache_read_per_mtok: 0.1,
                cache_write_per_mtok: 1.25,
            }],
        );
        let cost = cat.compute_cost(&rec(model, 1_000_000, 1_000_000, 0, 0));
        assert!((cost - 3.0).abs() < EPS);
    }

    #[test]
    fn test_sonnet_4_5_has_no_long_context_tier() {
        let cat = PricingCatalog::bundled();
        let a = cat.compute_cost(&rec("claude-sonnet-4-5", 1_000_000, 0, 0, 0));
        let b = cat.compute_cost(&rec("claude-sonnet-4-5", 1_000_000, 0, 500_000, 0));
        assert!((a - 3.0).abs() < EPS);
        assert!((b - 3.15).abs() < EPS, "got {b}");
    }

    #[test]
    fn test_opus_4_5_and_4_6_use_current_prices_not_legacy() {
        let cat = PricingCatalog::bundled();
        for model in [
            "claude-opus-4-5",
            "claude-opus-4-6",
            "claude-opus-4-8",
            "claude-opus-5",
            "claude-opus-5-5",
        ] {
            let cost = cat.compute_cost(&rec(model, 1_000_000, 1_000_000, 0, 0));
            let expected = if model == "claude-opus-5-5" { 24.0 } else { 30.0 };
            assert!((cost - expected).abs() < EPS, "{model}: got {cost}");
        }
    }

    #[test]
    fn test_new_2026_lineup_priced() {
        let cat = PricingCatalog::bundled();
        for (model, expected) in [
            ("claude-opus-5-5", 24.0),
            ("claude-opus-5", 30.0),
            ("claude-sonnet-5-5", 12.0),
            ("claude-sonnet-5", 12.0),
            ("claude-sonnet-4-6", 18.0),
        ] {
            let cost = cat.compute_cost(&rec(model, 1_000_000, 1_000_000, 0, 0));
            assert!((cost - expected).abs() < EPS, "{model}: got {cost}");
        }
    }
}