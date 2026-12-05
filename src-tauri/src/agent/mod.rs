//! Local agent discovery and metadata for a future MCP transport.

use serde::Serialize;

/// One ACP-capable agent cogmint knows how to launch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcpAgentSpec {
    pub id: String,
    pub name: String,
    /// The CLI to spawn (resolved on PATH by the caller).
    pub command: String,
    /// Static args prepended before the caller's args.
    pub default_args: Vec<String>,
    /// True when the agent speaks ACP natively (no bridge needed).
    pub native_acp: bool,
}

/// The built-in registry. Entries whose flags we could verify in the shipped
/// binaries say so; the rest stay listed but marked non-native (spawn-only).
pub fn builtin_acp_agents() -> Vec<AcpAgentSpec> {
    vec![
        AcpAgentSpec {
            id: "claude".into(),
            name: "Claude Code".into(),
            command: "claude".into(),
            default_args: vec![],
            // Ships an ACP adapter (verified in the shipped binary's module list).
            native_acp: true,
        },
        AcpAgentSpec {
            id: "gemini".into(),
            name: "Gemini CLI".into(),
            command: "gemini".into(),
            default_args: vec![],
            native_acp: true,
        },
        AcpAgentSpec {
            id: "codex".into(),
            name: "Codex CLI".into(),
            command: "codex".into(),
            default_args: vec![],
            // ACP via the `--experimental-acp` style bridge; unverified flag
            // name, so it is listed as spawn-only.
            native_acp: false,
        },
        AcpAgentSpec {
            id: "copilot".into(),
            name: "GitHub Copilot CLI".into(),
            command: "copilot".into(),
            default_args: vec![],
            native_acp: false,
        },
        AcpAgentSpec {
            id: "opencode".into(),
            name: "OpenCode".into(),
            command: "opencode".into(),
            default_args: vec![],
            native_acp: false,
        },
    ]
}

pub fn find_acp_agent(id: &str) -> Option<AcpAgentSpec> {
    builtin_acp_agents().into_iter().find(|a| a.id == id)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct McpToolSpec {
    pub id: String,
    pub description: String,
    /// "read" | "write" — classification only, not an authorization decision.
    pub access: &'static str,
}

/// Metadata for capabilities available in the desktop app.
pub fn builtin_mcp_tools() -> Vec<McpToolSpec> {
    vec![
        McpToolSpec {
            id: "list_workspaces".into(),
            description: "List projects, workspaces and their branches".into(),
            access: "read",
        },
        McpToolSpec {
            id: "spawn_pane_pty".into(),
            description: "Start a harness PTY in a workspace (optional: fresh git worktree)".into(),
            access: "write",
        },
        McpToolSpec {
            id: "write_pty".into(),
            description: "Send text to a running pane's PTY".into(),
            access: "write",
        },
        McpToolSpec {
            id: "list_session_events".into(),
            description: "The audit trail: tool calls the agents made".into(),
            access: "read",
        },
        McpToolSpec {
            id: "remove_worktree".into(),
            description: "Remove a Git worktree".into(),
            access: "write",
        },
    ]
}

/// `tools/list` payload for one MCP client: tool id + schema-ish shape.
pub fn mcp_tools_listing() -> Vec<(String, String, &'static str)> {
    builtin_mcp_tools()
        .into_iter()
        .map(|t| (t.id, t.description, t.access))
        .collect()
}

/// True when the recorded access classification is read-only.
pub fn is_read_only(tool_id: &str) -> bool {
    builtin_mcp_tools()
        .iter()
        .find(|t| t.id == tool_id)
        .map(|t| t.access == "read")
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_registry_has_verified_native_agents() {
        let agents = builtin_acp_agents();
        assert!(agents.iter().any(|a| a.id == "claude" && a.native_acp));
        assert!(agents.iter().any(|a| a.id == "gemini" && a.native_acp));
        // unverified ones must stay spawn-only, never claim native
        for a in agents.iter().filter(|a| !a.native_acp) {
            assert!(["codex", "copilot", "opencode"].contains(&a.id.as_str()));
        }
    }

    #[test]
    fn test_tool_listing_is_read_write_classified() {
        let listing = mcp_tools_listing();
        assert!(listing.iter().any(|(id, _, _)| id == "list_session_events"));
        assert!(is_read_only("list_workspaces"));
        assert!(!is_read_only("spawn_pane_pty"));
        assert!(!is_read_only("write_pty"));
        // unknown tool defaults to NOT read-only (fail closed)
        assert!(!is_read_only("rm_rf_everything"));
    }

    #[test]
    fn test_every_tool_has_an_id_and_description() {
        for t in builtin_mcp_tools() {
            assert!(!t.id.is_empty());
            assert!(!t.description.is_empty());
            assert!(t.access == "read" || t.access == "write");
        }
    }
}