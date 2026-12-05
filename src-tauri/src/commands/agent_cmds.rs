use crate::agent::{builtin_acp_agents, mcp_tools_listing, AcpAgentSpec, McpToolSpec};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpAgentView {
    pub id: String,
    pub name: String,
    pub command: String,
    pub default_args: Vec<String>,
    pub native_acp: bool,
    pub installed: bool,
}

fn installed(cmd: &str) -> bool {
    crate::harness::detect::detect_command_path(cmd).is_some()
}

/// ACP-capable agents cogmint can spawn, with PATH detection like the UI does.
#[tauri::command]
pub fn list_acp_agents() -> Vec<AcpAgentView> {
    builtin_acp_agents()
        .into_iter()
        .map(|a: AcpAgentSpec| AcpAgentView {
            id: a.id.clone(),
            name: a.name.clone(),
            command: a.command.clone(),
            default_args: a.default_args.clone(),
            native_acp: a.native_acp,
            installed: installed(&a.command),
        })
        .collect()
}

/// The MCP tool surface cogmint advertises (id, description, access).
#[tauri::command]
pub fn list_mcp_tools() -> Vec<McpToolSpec> {
    let _ = mcp_tools_listing();
    crate::agent::builtin_mcp_tools()
}
