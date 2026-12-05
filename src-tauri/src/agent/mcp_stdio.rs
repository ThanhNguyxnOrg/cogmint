//! A stdio JSON-RPC MCP server: the advertised tool surface, actually serving.
//!
//! Hand-rolled on purpose (same rule as the steering transport): one more
//! dependency in the Tauri crate is one more thing that can break a build we
//! cannot compile locally, and MCP-over-stdio is a small JSON-RPC subset —
//! `initialize`, `tools/list`, `tools/call`, `ping`.
//!
//! The router is pure and takes a backend trait, so the real Database/Pty
//! wiring and the tests use the same contract. It advertises only what the
//! backend says it serves (`McpBackend::served_tools`), so `tools/list` never
//! promises a tool `tools/call` would only fail on.

use serde_json::{json, Value};

use super::{builtin_mcp_tools, is_read_only};

/// What cogmint can actually do when an agent calls a tool. Implemented over
/// the same core functions the Tauri commands use — never a second path.
pub trait McpBackend {
    /// Registry ids this backend can serve today; `tools/list` advertises only
    /// these (default: everything in the registry).
    fn served_tools(&self) -> Vec<String> {
        builtin_mcp_tools().iter().map(|t| t.id.clone()).collect()
    }
    fn list_workspaces(&self) -> Result<Value, String>;
    fn generate_repo_map(&self, args: &Value) -> Result<Value, String>;
    fn spawn_pane(&self, args: &Value) -> Result<Value, String>;
    fn write_pty(&self, args: &Value) -> Result<Value, String>;
    fn answer_pane(&self, args: &Value) -> Result<Value, String>;
    fn remove_worktree(&self, args: &Value) -> Result<Value, String>;
}

/// Server name/version for the initialize handshake.
pub const SERVER_NAME: &str = "cogmint-mcp";
pub const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const PROTOCOL_VERSION: &str = "2025-06-18";

/// Handle one JSON-RPC message. Returns None for notifications (no id).
pub fn handle_message(backend: &dyn McpBackend, msg: &Value) -> Option<Value> {
    let id = msg.get("id").cloned();
    let method = msg.get("method").and_then(|m| m.as_str()).unwrap_or("");
    let params = msg.get("params").cloned().unwrap_or(Value::Null);

    let result = match method {
        "initialize" => Ok(json!({
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": { "tools": { "listChanged": false } },
            "serverInfo": { "name": SERVER_NAME, "version": SERVER_VERSION }
        })),
        "ping" => Ok(json!({})),
        "tools/list" => {
            let served = backend.served_tools();
            let tools: Vec<Value> = builtin_mcp_tools()
                .iter()
                .filter(|t| served.iter().any(|id| id == &t.id))
                .map(|t| {
                    json!({
                        "name": t.id,
                        "description": t.description,
                        "inputSchema": { "type": "object", "properties": {}, "additionalProperties": true },
                        "annotations": {
                            "readOnlyHint": t.access == "read",
                            "destructiveHint": t.access == "write"
                        }
                    })
                })
                .collect();
            Ok(json!({ "tools": tools }))
        }
        "tools/call" => {
            let name = params.get("name").and_then(|n| n.as_str()).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or(json!({}));
            // Fail closed: a tool this build does not serve is a protocol error,
            // never a silent success.
            let served = backend.served_tools();
            if !served.iter().any(|id| id == name) {
                Err(format!("tool not served by this cogmint build: {name}"))
            } else {
                // A failing tool is still a successful CALL: MCP expects
                // isError:true in the result, not a JSON-RPC error.
                Ok(call_tool(backend, name, &args))
            }
        }
        _ => Err(format!("unknown method: {method}")),
    };

    let id = id?; // notification: nothing to answer
    let payload = match result {
        Ok(v) => json!({ "jsonrpc": "2.0", "id": id, "result": v }),
        Err(e) => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32602, "message": e } }),
    };
    Some(payload)
}

/// One MCP tool result, with isError set on failure (never a protocol error).
fn call_tool(backend: &dyn McpBackend, name: &str, args: &Value) -> Value {
    match dispatch(backend, name, args) {
        Ok(value) => json!({
            "content": [{ "type": "text", "text": value.to_string() }],
            "structuredContent": value,
            "isError": false
        }),
        Err(e) => json!({
            "content": [{ "type": "text", "text": e }],
            "isError": true
        }),
    }
}

fn dispatch(backend: &dyn McpBackend, name: &str, args: &Value) -> Result<Value, String> {
    match name {
        "list_workspaces" => backend.list_workspaces(),
        "generate_repo_map" => backend.generate_repo_map(args),
        "spawn_pane" => backend.spawn_pane(args),
        "write_pty" => backend.write_pty(args),
        "answer_pane" => backend.answer_pane(args),
        "remove_worktree" => backend.remove_worktree(args),
        other => Err(format!("unrouted tool: {other}")),
    }
}

/// Exposed for the UI: which tools are read-only AND served (no consent needed).
pub fn read_only_tools(backend: &dyn McpBackend) -> Vec<String> {
    let served = backend.served_tools();
    served
        .into_iter()
        .filter(|id| is_read_only(id))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake;
    impl McpBackend for Fake {
        fn served_tools(&self) -> Vec<String> {
            // Everything the registry has, so the full surface is tested here.
            vec![
                "list_workspaces",
                "generate_repo_map",
                "spawn_pane",
                "write_pty",
                "answer_pane",
                "remove_worktree",
            ]
            .into_iter()
            .map(String::from)
            .collect()
        }
        fn list_workspaces(&self) -> Result<Value, String> {
            Ok(json!({"workspaces": [{"id": "w1", "name": "repo-a"}]}))
        }
        fn generate_repo_map(&self, args: &Value) -> Result<Value, String> {
            let path = args.get("path").and_then(|p| p.as_str()).unwrap_or("");
            if path.is_empty() {
                return Err("path required".into());
            }
            Ok(json!({"map": "repo-a: fn(main)@1"}))
        }
        fn spawn_pane(&self, _a: &Value) -> Result<Value, String> {
            Ok(json!({"paneId": "p9"}))
        }
        fn write_pty(&self, _a: &Value) -> Result<Value, String> {
            Ok(json!({"sent": true}))
        }
        fn answer_pane(&self, _a: &Value) -> Result<Value, String> {
            Ok(json!({"answered": true}))
        }
        fn remove_worktree(&self, _a: &Value) -> Result<Value, String> {
            Ok(json!({"removed": true}))
        }
    }

    #[test]
    fn test_initialize_handshake() {
        let out = handle_message(&Fake, &json!({"jsonrpc":"2.0","id":1,"method":"initialize"})).unwrap();
        assert_eq!(out["result"]["serverInfo"]["name"], SERVER_NAME);
        assert!(out["result"]["protocolVersion"].is_string());
    }

    #[test]
    fn test_tools_list_has_read_only_annotations() {
        let out = handle_message(&Fake, &json!({"jsonrpc":"2.0","id":2,"method":"tools/list"})).unwrap();
        let tools = out["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 6);
        let ws = tools.iter().find(|t| t["name"] == "list_workspaces").unwrap();
        assert_eq!(ws["annotations"]["readOnlyHint"], json!(true));
        let spawn = tools.iter().find(|t| t["name"] == "spawn_pane").unwrap();
        assert_eq!(spawn["annotations"]["readOnlyHint"], json!(false));
    }

    #[test]
    fn test_tools_call_routes_to_backend() {
        let out = handle_message(
            &Fake,
            &json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"generate_repo_map","arguments":{"path":"/tmp"}}}),
        )
        .unwrap();
        assert_eq!(out["result"]["isError"], json!(false));
        assert_eq!(out["result"]["structuredContent"]["map"], "repo-a: fn(main)@1");
    }

    #[test]
    fn test_unknown_tool_and_method_fail_closed() {
        let out = handle_message(
            &Fake,
            &json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"rm_rf","arguments":{}}}),
        )
        .unwrap();
        assert!(out.get("error").is_some(), "{out}");
        let out2 = handle_message(&Fake, &json!({"jsonrpc":"2.0","id":5,"method":"nope"})).unwrap();
        assert!(out2.get("error").is_some());
    }

    #[test]
    fn test_notifications_get_no_reply() {
        assert!(handle_message(&Fake, &json!({"jsonrpc":"2.0","method":"initialized"})).is_none());
    }

    #[test]
    fn test_backend_error_becomes_tool_error() {
        let out = handle_message(
            &Fake,
            &json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"generate_repo_map","arguments":{}}}),
        )
        .unwrap();
        assert_eq!(out["result"]["isError"], json!(true));
        assert!(out.get("error").is_none());
    }

    #[test]
    fn test_read_only_tools_matches_registry() {
        let ro = read_only_tools(&Fake);
        assert!(ro.contains(&"list_workspaces".to_string()));
        assert!(!ro.contains(&"write_pty".to_string()));
    }

    /// A backend that cannot serve a registry tool must not advertise it.
    struct Sparse;
    impl McpBackend for Sparse {
        fn served_tools(&self) -> Vec<String> {
            vec!["list_workspaces".into()]
        }
        fn list_workspaces(&self) -> Result<Value, String> {
            Ok(json!({}))
        }
        fn generate_repo_map(&self, _a: &Value) -> Result<Value, String> {
            Err("unavailable".into())
        }
        fn spawn_pane(&self, _a: &Value) -> Result<Value, String> {
            Err("unavailable".into())
        }
        fn write_pty(&self, _a: &Value) -> Result<Value, String> {
            Err("unavailable".into())
        }
        fn answer_pane(&self, _a: &Value) -> Result<Value, String> {
            Err("unavailable".into())
        }
        fn remove_worktree(&self, _a: &Value) -> Result<Value, String> {
            Err("unavailable".into())
        }
    }

    #[test]
    fn test_unserved_tools_are_not_advertised() {
        let out = handle_message(&Sparse, &json!({"jsonrpc":"2.0","id":7,"method":"tools/list"})).unwrap();
        let tools = out["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0]["name"], "list_workspaces");

        // ...and calling one fails closed with a protocol error.
        let out2 = handle_message(
            &Sparse,
            &json!({"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"remove_worktree","arguments":{}}}),
        )
        .unwrap();
        assert!(out2.get("error").is_some(), "{out2}");
        assert!(out2["error"]["message"].as_str().unwrap().contains("not served"));
    }
}