//! Unmanaged API-key detection + env modes.
//!
//! An `ANTHROPIC_API_KEY` sitting in your shell silently turns a Claude
//! subscription into pay-as-you-go. cogmint's promise is per-harness profiles
//! *without* mutating external CLI config — so the honest version of that
//! promise is being able to **strip** the ambient key and say so out loud.
//!
//! Inherited from vibe-kanban's `disable_api_key` / `warn_if_unmanaged_key`
//! (crates/executors/src/executors/claude.rs:650, 918).

use crate::harness::auth::{builtin_auth_meta, HarnessAuthProfile};

/// How a profile treats harness credentials in the child environment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EnvMode {
    /// Merge the profile's keys/base URL into the child env (default).
    #[default]
    Inject,
    /// Remove the harness' credential vars so the CLI's own login is used.
    Strip,
}

impl EnvMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            EnvMode::Inject => "inject",
            EnvMode::Strip => "strip",
        }
    }

    pub fn from_saved(s: &str) -> Self {
        match s {
            "strip" => EnvMode::Strip,
            _ => EnvMode::Inject,
        }
    }
}

/// What the ambient environment looks like for one harness.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AmbientKeyState {
    /// No ambient credential — the CLI will use its own login or the profile.
    Clean,
    /// A credential var is set in this process' environment and would reach
    /// the CLI unmanaged (billing surprise).
    Unmanaged { var: String },
}

/// Which env vars count as the harness' credentials.
fn credential_vars(harness_id: &str) -> Vec<String> {
    let meta = builtin_auth_meta(harness_id);
    let mut vars = Vec::new();
    if let Some(v) = meta.api_key_env {
        vars.push(v.to_string());
    }
    for v in meta.alt_api_key_envs {
        if !vars.contains(&v.to_string()) {
            vars.push(v.to_string());
        }
    }
    vars
}

/// Detect an ambient, unmanaged credential for this harness.
pub fn detect_ambient_key(harness_id: &str) -> AmbientKeyState {
    for var in credential_vars(harness_id) {
        if let Ok(v) = std::env::var(&var) {
            if !v.trim().is_empty() {
                return AmbientKeyState::Unmanaged { var };
            }
        }
    }
    AmbientKeyState::Clean
}

/// The vars the spawn path must REMOVE from the child environment.
/// Empty for Inject mode (nothing is removed).
pub fn vars_to_strip(harness_id: &str, profile: &HarnessAuthProfile) -> Vec<String> {
    if EnvMode::from_saved(profile.env_mode.as_deref().unwrap_or_default()) == EnvMode::Strip {
        credential_vars(harness_id)
    } else {
        Vec::new()
    }
}

pub fn vars_to_strip_for_program(
    harness_id: &str,
    program: Option<&str>,
    profile: &HarnessAuthProfile,
) -> Vec<String> {
    if EnvMode::from_saved(profile.env_mode.as_deref().unwrap_or_default()) != EnvMode::Strip {
        return Vec::new();
    }
    let vars = credential_vars(harness_id);
    if !vars.is_empty() {
        return vars;
    }
    let executable = program
        .unwrap_or_default()
        .trim()
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let name = [".exe", ".cmd", ".bat"]
        .into_iter()
        .find_map(|suffix| executable.strip_suffix(suffix))
        .unwrap_or(&executable);
    credential_vars(match name {
        "agy" => "antigravity",
        "cursor-agent" => "cursor",
        "kilocode" => "kilo",
        "kiro-cli" => "kiro",
        "roo" => "roocode",
        "q" => "amazonq",
        name => name,
    })
}

/// Human-readable warning for the settings UI + logs.
pub fn unmanaged_warning(harness_id: &str) -> Option<String> {
    match detect_ambient_key(harness_id) {
        AmbientKeyState::Unmanaged { var } => Some(format!(
            "{var} is set in your environment and may override your CLI login. Save the profile in Strip mode to remove it from new panes."
        )),
        AmbientKeyState::Clean => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(mode: Option<&str>) -> HarnessAuthProfile {
        HarnessAuthProfile {
            harness_id: "claude".into(),
            api_key: None,
            base_url: None,
            extra_env: Default::default(),
            use_custom_env: false,
            env_mode: mode.map(String::from),
        }
    }

    #[test]
    fn test_env_mode_roundtrip() {
        assert_eq!(EnvMode::from_saved("strip"), EnvMode::Strip);
        assert_eq!(EnvMode::from_saved("inject"), EnvMode::Inject);
        assert_eq!(EnvMode::from_saved("garbage"), EnvMode::Inject);
        assert_eq!(EnvMode::Strip.as_str(), "strip");
    }

    #[test]
    fn test_strip_returns_credential_vars_only_in_strip_mode() {
        assert!(vars_to_strip("claude", &profile(None)).is_empty());
        assert!(vars_to_strip("claude", &profile(Some("inject"))).is_empty());
        let stripped = vars_to_strip("claude", &profile(Some("strip")));
        assert!(stripped.contains(&"ANTHROPIC_API_KEY".to_string()));
        assert!(stripped.contains(&"ANTHROPIC_AUTH_TOKEN".to_string()));
    }

    #[test]
    fn test_credential_vars_are_harness_specific() {
        let codex = vars_to_strip("codex", &profile(Some("strip")));
        assert!(codex.contains(&"OPENAI_API_KEY".to_string()));
        // an unknown harness has no known credential vars — nothing to strip
        assert!(vars_to_strip("custom-cli", &profile(Some("strip"))).is_empty());
    }

    #[test]
    fn strip_custom_harness_uses_the_configured_cli_credentials() {
        let strip = profile(Some("strip"));
        let expected = vars_to_strip("claude", &strip);
        assert!(!expected.is_empty());
        for program in ["claude", "/home/dev/bin/claude", r"C:\dev\Claude.CMD"] {
            assert_eq!(
                vars_to_strip_for_program("custom-claude", Some(program), &strip),
                expected,
            );
        }
        assert!(vars_to_strip_for_program("custom-claude", Some("wrapper"), &strip).is_empty());
        assert!(vars_to_strip_for_program("custom-claude", Some("claude"), &profile(None)).is_empty());
    }
}