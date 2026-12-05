use crate::agent::{builtin_acp_agents, builtin_mcp_tools, McpToolSpec};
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
        .map(|agent| AcpAgentView {
            installed: installed(&agent.command),
            id: agent.id,
            name: agent.name,
            command: agent.command,
            default_args: agent.default_args,
            native_acp: agent.native_acp,
        })
        .collect()
}

#[tauri::command]
pub fn list_mcp_tools() -> Vec<McpToolSpec> {
    builtin_mcp_tools()
}
