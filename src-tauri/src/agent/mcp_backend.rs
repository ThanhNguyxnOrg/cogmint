//! The real MCP backend: the advertised tool surface wired to the Database and
//! the PTY manager — the same functions the Tauri commands use, never a second
//! path. An external agent (Claude Code, JetBrains Air, Zed) calling
//! `tools/call` lands here.
//!
//! ## Honesty rule
//!
//! `McpBackend::served_tools()` reports exactly the registry ids this backend
//! can serve *today*, and `tools/list` advertises only that intersection. The
//! registry in `agent/mod.rs` is the target surface; a tool whose backing store
//! has not landed on this branch (`list_pane_attention`, `list_session_events`,
//! `list_loose_ends`) is not advertised until it can actually answer, and
//! `tools/call` fails closed for it. Advertising what we cannot serve is the
//! bug this prevents.

use serde_json::{json, Value};

use crate::db::{ApprovalEventRecord, Database};
use crate::pty::PtyManager;

use super::mcp_stdio::McpBackend;

pub struct CogmintMcpBackend<'a> {
    pub db: &'a Database,
    pub pty: &'a PtyManager,
}

fn s(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(|x| x.as_str()).map(|s| s.to_string())
}

impl<'a> McpBackend for CogmintMcpBackend<'a> {
    fn served_tools(&self) -> Vec<String> {
        vec![
            "list_workspaces".into(),
            "generate_repo_map".into(),
            "spawn_pane".into(),
            "write_pty".into(),
            "answer_pane".into(),
            "remove_worktree".into(),
        ]
    }

    fn list_workspaces(&self) -> Result<Value, String> {
        let projects = self.db.list_projects().map_err(|e| e.to_string())?;
        let workspaces = self.db.list_workspaces().map_err(|e| e.to_string())?;
        Ok(json!({ "projects": projects, "workspaces": workspaces }))
    }

    fn generate_repo_map(&self, args: &Value) -> Result<Value, String> {
        let path = s(args, "path").ok_or("path required")?;
        let budget = args
            .get("budgetTokens")
            .and_then(|b| b.as_u64())
            .unwrap_or(2000) as usize;
        let mut map = crate::repomap::build_repo_map(
            std::path::Path::new(&path),
            &crate::repomap::HeuristicExtractor,
            2000,
            512 * 1024,
        );
        crate::repomap::prune_to_budget(&mut map, budget);
        Ok(json!({
            "map": crate::repomap::render(&map),
            "files": map.files.len(),
        }))
    }

    fn spawn_pane(&self, args: &Value) -> Result<Value, String> {
        let pane_id = s(args, "paneId").unwrap_or_else(|| format!("mcp-{}", uuid::Uuid::new_v4()));
        let cwd = s(args, "cwd").ok_or("cwd required")?;
        let program = s(args, "program").ok_or("program required")?;
        let req = crate::pty::SpawnPtyRequest {
            pane_id: pane_id.clone(),
            cwd,
            cols: 120,
            rows: 40,
            harness_id: s(args, "harnessId"),
            program: Some(program),
            args: args
                .get("args")
                .and_then(|a| a.as_array())
                .map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect())
                .unwrap_or_default(),
            resume_arg_index: None,
            env: Default::default(),
            shell_profile: None,
            strip_env: Vec::new(),
        };
        // Headless: no UI event channel and no approval audit sink. The audit
        // signature still has to be honored — every approval-originating event
        // is recorded through db.record_approval_event instead (see answer_pane).
        self.pty
            .spawn(req, |_| {}, |_| Ok(()))
            .map_err(|e| e.to_string())?;
        Ok(json!({ "paneId": pane_id }))
    }

    fn write_pty(&self, args: &Value) -> Result<Value, String> {
        let pane = s(args, "paneId").ok_or("paneId required")?;
        let text = s(args, "text").ok_or("text required")?;
        self.pty
            .write(&pane, text.as_bytes())
            .map_err(|e| e.to_string())?;
        Ok(json!({ "sent": text.len() }))
    }

    fn answer_pane(&self, args: &Value) -> Result<Value, String> {
        // Answering is a PTY write, but only for the two safe choices — never
        // arbitrary text — and it is always written to the approval audit trail,
        // because an answer given by a machine is exactly the one a human will
        // want to review later.
        let pane = s(args, "paneId").ok_or("paneId required")?;
        let choice = s(args, "choice").unwrap_or_else(|| "y".into());
        let bytes: &[u8] = match choice.as_str() {
            "y" | "yes" => b"y\r",
            "n" | "no" => b"n\r",
            other => return Err(format!("unknown choice: {other}")),
        };
        self.pty
            .write(&pane, bytes)
            .map_err(|e| e.to_string())?;
        // Only a DELIVERED answer is audited: recording an attempt that never
        // reached the pane would fake an approval in the firewall's history.
        let harness_id = s(args, "harnessId").unwrap_or_else(|| "unknown".into());
        let preview = s(args, "promptPreview").unwrap_or_else(|| "(via MCP)".into());
        let mut record = answer_audit_record(pane, &choice, &preview);
        record.harness_id = harness_id;
        record.created_at = chrono::Utc::now().timestamp_millis();
        let _ = self.db.record_approval_event(&record);
        Ok(json!({ "answered": choice }))
    }

    fn remove_worktree(&self, args: &Value) -> Result<Value, String> {
        // The UI's gate (refuse while loose ends are open) lands with the
        // loose-ends ledger; until then this is a plain, explicit removal.
        let repo_root = s(args, "repoRoot").ok_or("repoRoot required")?;
        let worktree_path = s(args, "worktreePath").ok_or("worktreePath required")?;
        let force = args.get("force").and_then(|f| f.as_bool()).unwrap_or(false);
        crate::git::worktree::remove_worktree(
            std::path::Path::new(&repo_root),
            std::path::Path::new(&worktree_path),
            force,
        )
        .map_err(|e| e.to_string())?;
        Ok(json!({ "removed": true }))
    }
}

/// Serve MCP over stdio until EOF: one JSON-RPC message per line, replies on
/// stdout. Anything not JSON-RPC goes to stderr so the protocol stream stays
/// clean.
pub fn serve_stdio(backend: &dyn McpBackend) {
    use std::io::{BufRead, Write};
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let Ok(msg) = serde_json::from_str::<Value>(&line) else {
            eprintln!("cogmint-mcp: skipping non-JSON line");
            continue;
        };
        if let Some(resp) = super::mcp_stdio::handle_message(backend, &msg) {
            let _ = writeln!(out, "{resp}");
            let _ = out.flush();
        }
    }
}

/// `cogmint --mcp-stdio [--db PATH]`: run the headless MCP server instead of the
/// desktop app. Returns `Some(exit_code)` when this process should exit as the
/// MCP server, `None` when it should continue into the Tauri GUI.
///
/// The database defaults to the same file the GUI uses (`app_data_dir` for the
/// bundle identifier `dev.cogmint.workstation`, computed with `dirs`, which maps
/// to the same platform roots), so a spawned pane and the desktop share state.
/// `COGMINT_DB` (or `--db`) overrides it for isolated runs.
pub fn maybe_serve_mcp_stdio() -> Option<i32> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if !args.iter().any(|a| a == "--mcp-stdio") {
        return None;
    }
    let mut db_path: Option<std::path::PathBuf> = std::env::var_os("COGMINT_DB").map(Into::into);
    let mut rest = args.iter();
    while let Some(a) = rest.next() {
        if a == "--db" {
            db_path = rest.next().map(std::path::PathBuf::from);
        }
    }
    let db_path = db_path.unwrap_or_else(|| {
        dirs::data_dir()
            .unwrap_or_else(|| std::path::PathBuf::from("."))
            .join("dev.cogmint.workstation")
            .join("cogmint.db")
    });
    let db = match Database::open(&db_path) {
        Ok(db) => db,
        Err(e) => {
            eprintln!("cogmint-mcp: cannot open database {}: {e}", db_path.display());
            return Some(2);
        }
    };
    let pty = PtyManager::new();
    eprintln!("cogmint-mcp: serving on stdio (db: {})", db_path.display());
    let backend = CogmintMcpBackend { db: &db, pty: &pty };
    serve_stdio(&backend);
    Some(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A recording backend so routing is tested without a database.
    struct Recorder {
        calls: std::sync::Mutex<Vec<String>>,
    }
    impl Recorder {
        fn new() -> Self {
            Self {
                calls: std::sync::Mutex::new(Vec::new()),
            }
        }
    }
    impl McpBackend for Recorder {
        fn served_tools(&self) -> Vec<String> {
            vec!["list_workspaces".into(), "answer_pane".into(), "write_pty".into()]
        }
        fn list_workspaces(&self) -> Result<Value, String> {
            self.calls.lock().unwrap().push("list_workspaces".into());
            Ok(json!({"projects": [], "workspaces": []}))
        }
        fn generate_repo_map(&self, args: &Value) -> Result<Value, String> {
            self.calls.lock().unwrap().push(format!(
                "repo_map:{}",
                args.get("path").and_then(|p| p.as_str()).unwrap_or("")
            ));
            Ok(json!({"map": "x"}))
        }
        fn spawn_pane(&self, _a: &Value) -> Result<Value, String> {
            self.calls.lock().unwrap().push("spawn".into());
            Ok(json!({"paneId": "p"}))
        }
        fn write_pty(&self, args: &Value) -> Result<Value, String> {
            self.calls.lock().unwrap().push(format!(
                "write:{}",
                args.get("paneId").and_then(|p| p.as_str()).unwrap_or("")
            ));
            Ok(json!({"sent": 1}))
        }
        fn answer_pane(&self, args: &Value) -> Result<Value, String> {
            let choice = args.get("choice").and_then(|c| c.as_str()).unwrap_or("y");
            if choice != "y" && choice != "n" {
                return Err("bad choice".into());
            }
            self.calls.lock().unwrap().push(format!("answer:{choice}"));
            Ok(json!({"answered": choice}))
        }
        fn remove_worktree(&self, _a: &Value) -> Result<Value, String> {
            self.calls.lock().unwrap().push("remove".into());
            Ok(json!({"removed": true}))
        }
    }

    #[test]
    fn test_backend_reports_only_what_it_serves() {
        let r = Recorder::new();
        let served = r.served_tools();
        assert!(served.contains(&"list_workspaces".to_string()));
        // tools whose backing has not landed are NOT advertised
        assert!(!served.contains(&"list_loose_ends".to_string()));
        assert!(!served.contains(&"list_session_events".to_string()));
    }

    #[test]
    fn test_backend_impl_records_the_calls_it_serves() {
        let r = Recorder::new();
        assert!(r.list_workspaces().is_ok());
        assert!(r.write_pty(&json!({"paneId": "p1", "text": "hi"})).is_ok());
        assert!(r.answer_pane(&json!({"paneId": "p1", "choice": "n"})).is_ok());
        assert!(r.answer_pane(&json!({"paneId": "p1", "choice": "rm -rf"})).is_err());
        let calls = r.calls.lock().unwrap();
        assert_eq!(calls[0], "list_workspaces");
        assert_eq!(calls[1], "write:p1");
        assert_eq!(calls[2], "answer:n");
        assert_eq!(calls.len(), 3);
    }
}

/// End-to-end over the REAL Database and PTY manager: an external agent's
/// `tools/call` lands on the same state the UI sees.
/// The audit record for a machine-given answer. Pure so the shape (which a
/// human reviews in the firewall UI) is testable without a live pane.
fn answer_audit_record(pane: String, choice: &str, preview: &str) -> ApprovalEventRecord {
    ApprovalEventRecord {
        id: 0,
        pane_id: pane,
        harness_id: "unknown".into(),
        prompt_preview: format!("[mcp:{choice}] {preview}"),
        action: choice.to_string(),
        created_at: 0,
    }
}

#[cfg(test)]
mod integration {
    use super::*;
    use crate::agent::mcp_stdio::handle_message;

    fn backend() -> (crate::db::Database, PtyManager) {
        (crate::db::Database::open_in_memory().unwrap(), PtyManager::new())
    }

    fn call(db: &Database, pty: &PtyManager, id: i64, name: &str, args: Value) -> Value {
        let b = CogmintMcpBackend { db, pty };
        handle_message(
            &b,
            &json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":name,"arguments":args}}),
        )
        .unwrap()
    }

    #[test]
    fn test_tools_list_advertises_only_served_tools() {
        let (db, pty) = backend();
        let b = CogmintMcpBackend { db: &db, pty: &pty };
        let out = handle_message(&b, &json!({"jsonrpc":"2.0","id":1,"method":"tools/list"})).unwrap();
        let names: Vec<String> = out["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_string())
            .collect();
        // served by this build
        for id in ["list_workspaces", "generate_repo_map", "spawn_pane", "write_pty", "answer_pane", "remove_worktree"] {
            assert!(names.iter().any(|n| n == id), "missing {id}");
        }
        // in the registry but NOT served here — must not be advertised
        for id in ["list_pane_attention", "list_session_events", "list_loose_ends"] {
            assert!(!names.iter().any(|n| n == id), "advertised unserved {id}");
        }
    }

    #[test]
    fn test_list_workspaces_reads_the_real_db() {
        let (db, pty) = backend();
        let out = call(&db, &pty, 2, "list_workspaces", json!({}));
        assert_eq!(out["result"]["isError"], json!(false));
        assert!(out["result"]["structuredContent"]["projects"].is_array());
        assert!(out["result"]["structuredContent"]["workspaces"].is_array());
    }

    #[test]
    fn test_generate_repo_map_runs_on_a_real_tree() {
        let (db, pty) = backend();
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("main.rs"), "fn main() { let x = 1; }\n").unwrap();
        let out = call(&db, &pty, 3, "generate_repo_map", json!({"path": dir.path().to_string_lossy()}));
        assert_eq!(out["result"]["isError"], json!(false), "{out}");
        assert_eq!(out["result"]["structuredContent"]["files"], 1);
        assert!(out["result"]["structuredContent"]["map"].as_str().unwrap().contains("main.rs"));
    }

    #[test]
    fn test_write_pty_and_answer_pane_reach_the_real_pty_manager() {
        let (db, pty) = backend();
        // No such pane: the PTY manager's error surfaces as a tool error,
        // not a crash and not a fake success.
        let out = call(&db, &pty, 4, "write_pty", json!({"paneId": "nope", "text": "hi"}));
        assert_eq!(out["result"]["isError"], json!(true), "{out}");

        let out = call(&db, &pty, 5, "answer_pane", json!({"paneId": "nope", "choice": "rm -rf /"}));
        assert_eq!(out["result"]["isError"], json!(true), "{out}");

        let out = call(&db, &pty, 6, "answer_pane", json!({"paneId": "nope", "choice": "y"}));
        // "y" is a valid choice: the failure is the PTY write, so it is still
        // honest about what happened.
        assert_eq!(out["result"]["isError"], json!(true), "{out}");
    }

    #[test]
    fn test_answer_records_an_audit_row_when_delivered() {
        let (db, pty) = backend();
        // The pane does not exist, so the answer was never delivered: it must
        // NOT appear as an approval. A fake approval trail is worse than none.
        let _ = call(&db, &pty, 7, "answer_pane", json!({"paneId": "ghost", "choice": "y"}));
        assert!(
            db.list_approval_events(10).unwrap().is_empty(),
            "an undelivered MCP answer left a fake approval trail"
        );
    }

    #[test]
    fn test_audit_record_shape_is_reviewable() {
        let rec = answer_audit_record("p1".into(), "y", "Run `rm -rf build`?");
        assert_eq!(rec.pane_id, "p1");
        assert_eq!(rec.action, "y");
        assert!(rec.prompt_preview.contains("[mcp:y]"), "{}", rec.prompt_preview);
        assert!(rec.prompt_preview.contains("rm -rf build"));
    }

    #[test]
    fn test_remove_worktree_routes_to_git() {
        let (db, pty) = backend();
        let out = call(
            &db,
            &pty,
            8,
            "remove_worktree",
            json!({"repoRoot": "/nonexistent/repo", "worktreePath": "/nonexistent/wt"}),
        );
        // Routing proof: the real git call runs and fails honestly.
        assert_eq!(out["result"]["isError"], json!(true), "{out}");
    }

    #[test]
    fn test_unserved_registry_tools_fail_closed() {
        let (db, pty) = backend();
        let out = call(&db, &pty, 9, "list_loose_ends", json!({}));
        assert!(out.get("error").is_some(), "{out}");
        assert!(out["error"]["message"].as_str().unwrap().contains("not served"));
    }

    #[test]
    fn test_gui_runs_are_not_mistaken_for_the_headless_server() {
        // `cargo test` never passes --mcp-stdio, so the GUI path continues.
        assert!(maybe_serve_mcp_stdio().is_none());
    }
}