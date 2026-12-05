use cogmint_lib::harness::resume::encode_claude_project_dir;
use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Value};
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};

const WORKSPACES: &str = "SELECT id, name, path, branch FROM workspaces ORDER BY id";
const PANES: &str = "SELECT id, harness_id, title, resume_session_id, attention_state
                    FROM panes WHERE workspace_id = ?1 ORDER BY id";

fn list_activity(
    db: &Connection,
    workspace_id: &str,
    path: &str,
    name: &str,
) -> rusqlite::Result<Vec<Value>> {
    let claude_project = encode_claude_project_dir(Path::new(path));
    // Claude's encoding is lossy. Do not use it if two registered paths share an encoding.
    let mut stmt = db.prepare("SELECT path FROM workspaces WHERE id <> ?1")?;
    let other_paths = stmt.query_map([workspace_id], |row| row.get::<_, String>(0))?;
    let mut unique = true;
    for other in other_paths {
        if encode_claude_project_dir(Path::new(&other?)) == claude_project {
            unique = false;
            break;
        }
    }
    let scope = "WITH pane_sessions AS (
        SELECT DISTINCT harness_id, resume_session_id AS session_id
          FROM panes WHERE workspace_id = ?1 AND resume_session_id IS NOT NULL
    ), scoped_usage AS (
        SELECT u.* FROM usage_records u
          WHERE (u.harness_id = 'claude' AND u.project_path = ?2)
             OR (u.project_path IS NULL AND EXISTS (
                SELECT 1 FROM pane_sessions p
                  WHERE p.harness_id = u.harness_id AND p.session_id = u.session_id
             ))
    )";
    let params = rusqlite::params![workspace_id, unique.then_some(claude_project)];
    if name == "list_sessions" {
        let mut stmt = db.prepare(&format!(
            "{scope}
            SELECT harness_id, session_id FROM pane_sessions
            UNION SELECT harness_id, session_id FROM scoped_usage
            ORDER BY 1, 2"
        ))?;
        let rows = stmt.query_map(params, |row| {
            Ok(json!({"harnessId": row.get::<_, String>(0)?, "sessionId": row.get::<_, String>(1)?}))
        })?;
        rows.collect()
    } else {
        let mut stmt = db.prepare(&format!(
            "{scope}
            SELECT harness_id, model_id, SUM(input_tokens), SUM(output_tokens),
                   SUM(cache_read_tokens), SUM(cache_write_tokens)
            FROM scoped_usage GROUP BY harness_id, model_id ORDER BY 1, 2"
        ))?;
        let rows = stmt.query_map(params, |row| {
            Ok(json!({
                "harnessId": row.get::<_, String>(0)?, "modelId": row.get::<_, String>(1)?,
                "inputTokens": row.get::<_, i64>(2)?, "outputTokens": row.get::<_, i64>(3)?,
                "cacheReadTokens": row.get::<_, i64>(4)?, "cacheWriteTokens": row.get::<_, i64>(5)?,
            }))
        })?;
        rows.collect()
    }
}

const TOOLS: [(&str, &str); 4] = [
    ("list_workspaces", "List registered Cogmint workspaces"),
    (
        "list_panes",
        "List saved pane metadata in a registered workspace",
    ),
    (
        "list_sessions",
        "List known harness sessions in a registered workspace",
    ),
    (
        "list_usage",
        "List cached token totals by harness and model in a registered workspace",
    ),
];

fn call(db: &Connection, name: &str, args: &Value) -> Result<Value, String> {
    let workspace_id = if name == "list_workspaces" {
        None
    } else {
        let workspace_id = args
            .get("workspaceId")
            .and_then(Value::as_str)
            .ok_or("workspaceId is required")?;
        let path = db
            .query_row(
                "SELECT path FROM workspaces WHERE id = ?1",
                [workspace_id],
                |row| row.get::<_, String>(0),
            )
            .map_err(|err| match err {
                rusqlite::Error::QueryReturnedNoRows => "workspace is not registered".into(),
                err => err.to_string(),
            })?;
        if matches!(name, "list_sessions" | "list_usage") {
            let items =
                list_activity(db, workspace_id, &path, name).map_err(|err| err.to_string())?;
            return Ok(json!({"items": items}));
        }
        Some(workspace_id)
    };
    let (sql, fields): (&str, &[&str]) = match name {
        "list_workspaces" => (WORKSPACES, &["id", "name", "path", "branch"]),
        "list_panes" => (
            PANES,
            &[
                "id",
                "harnessId",
                "title",
                "resumeSessionId",
                "attentionState",
            ],
        ),
        _ => return Err("unknown tool".into()),
    };
    let mut stmt = db.prepare(sql).map_err(|err| err.to_string())?;
    let mut rows = stmt
        .query(rusqlite::params_from_iter(workspace_id))
        .map_err(|err| err.to_string())?;
    let mut items = Vec::new();
    while let Some(row) = rows.next().map_err(|err| err.to_string())? {
        let mut item = serde_json::Map::new();
        for (index, field) in fields.iter().enumerate() {
            let value = json!(row
                .get::<_, Option<String>>(index)
                .map_err(|err| err.to_string())?);
            item.insert((*field).to_owned(), value);
        }
        items.push(Value::Object(item));
    }
    Ok(json!({ "items": items }))
}

fn error(id: &Value, code: i32, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

/// Attach the write bridge: authenticate as the workstation's local control
/// device. The panes live in the desktop process, so this **never** binds its
/// own listener — it reaches the one the user started in Settings → Remote.
/// If nothing is listening, it says so once and the write tools fail per call
/// with `not_listening` rather than pretending.
fn write_bridge(
    db_path: &Path,
) -> Result<cogmint_lib::agent::mcp_bridge::Bridge, Box<dyn std::error::Error>> {
    use cogmint_lib::agent::mcp_bridge::{connect, DEFAULT_BIND, DEFAULT_PORT};
    let bridge = connect(db_path, DEFAULT_BIND, DEFAULT_PORT)?;
    if !cogmint_lib::agent::mcp_bridge::listener_reachable(&bridge) {
        return Err(format!(
            "no cogmint workstation is listening on {}. Start its remote listener (Settings → Remote → Start listener), then re-run.",
            bridge.endpoint()
        )
        .into());
    }
    Ok(bridge)
}

fn handle_request_with(
    db: &Connection,
    msg: &Value,
    bridge: Option<&cogmint_lib::agent::mcp_bridge::Bridge>,
) -> Option<Value> {
    let Some(method) = msg.get("method").and_then(Value::as_str) else {
        return Some(error(&Value::Null, -32600, "invalid request"));
    };
    let id = msg.get("id")?;
    let params = &msg["params"];
    let result = match method {
        "initialize" => {
            let version = params["protocolVersion"].as_str().unwrap_or("");
            let version = match version {
                "2024-11-05" | "2025-03-26" | "2025-06-18" => version,
                _ => "2025-06-18",
            };
            json!({
                "protocolVersion": version, "capabilities": { "tools": {} },
                "serverInfo": { "name": "cogmint-mcp", "version": env!("CARGO_PKG_VERSION") }
            })
        }
        "ping" => json!({}),
        "tools/list" => {
            let mut tools: Vec<Value> = TOOLS
                .iter()
                .map(|(name, description)| {
                    let input = if *name == "list_workspaces" {
                        json!({"type":"object","properties":{},"additionalProperties":false})
                    } else {
                        json!({"type":"object","properties":{"workspaceId":{"type":"string"}},"required":["workspaceId"],"additionalProperties":false})
                    };
                    json!({ "name": name, "description": description, "inputSchema": input,
                            "annotations": { "readOnlyHint": true, "destructiveHint": false } })
                })
                .collect();
            if bridge.is_some() {
                for (name, description) in cogmint_lib::agent::mcp_bridge::write_tool_specs() {
                    tools.push(json!({
                        "name": name,
                        "description": description,
                        "inputSchema": {"type":"object","properties":{
                            "paneId":{"type":"string"},
                            "text":{"type":"string"},
                            "choice":{"type":"string","enum":["y","yes","n","no"]},
                            "since":{"type":"integer"},
                            "cols":{"type":"integer"},
                            "rows":{"type":"integer"}
                        },"additionalProperties":false},
                        "annotations": { "readOnlyHint": false, "destructiveHint": true }
                    }));
                }
            }
            json!({ "tools": tools })
        }
        "tools/call" => {
            let name = params["name"].as_str().unwrap_or("");
            let args = &params["arguments"];
            // Write tools ride the bridge; a failing one is isError, never a
            // protocol error.
            if let Some(bridge) = bridge {
                if cogmint_lib::agent::mcp_bridge::write_tool_specs()
                    .iter()
                    .any(|(tool, _)| *tool == name)
                {
                    let result = cogmint_lib::agent::mcp_bridge::call(bridge, name, args);
                    return Some(json!({ "jsonrpc": "2.0", "id": id,
                        "result": cogmint_lib::agent::mcp_bridge::mcp_result(result) }));
                }
            }
            if !TOOLS.iter().any(|(tool, _)| *tool == name) {
                return Some(error(id, -32602, "unknown tool"));
            }
            match call(db, name, args) {
                Ok(value) => {
                    json!({"content":[{"type":"text","text":value.to_string()}],"structuredContent":value})
                }
                Err(err) => json!({"content":[{"type":"text","text":err}],"isError":true}),
            }
        }
        _ => return Some(error(id, -32601, "unknown method")),
    };
    Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

fn handle_message_with(
    db: &Connection,
    msg: &Value,
    bridge: Option<&cogmint_lib::agent::mcp_bridge::Bridge>,
) -> Option<Value> {
    match msg.as_array() {
        None => handle_request_with(db, msg, bridge),
        Some(batch) if batch.is_empty() => Some(error(&Value::Null, -32600, "invalid request")),
        Some(batch) => {
            let replies: Vec<_> = batch
                .iter()
                .filter_map(|msg| handle_request_with(db, msg, bridge))
                .collect();
            (!replies.is_empty()).then_some(Value::Array(replies))
        }
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let mut allow_write = false;
    let path = match args.next().as_deref() {
        Some(flag) if flag == "--db" => PathBuf::from(args.next().ok_or("--db requires a path")?),
        None => std::env::var_os("COGMINT_DB")
            .map(PathBuf::from)
            .or_else(|| {
                dirs::data_dir().map(|path| path.join("dev.cogmint.workstation/cogmint.db"))
            })
            .ok_or("no default database path; pass --db")?,
        _ => return Err("usage: cogmint-mcp [--db PATH]".into()),
    };
    if let Some(flag) = args.next().as_deref() {
        match flag.to_str() {
            Some("--allow-write") => allow_write = true,
            _ => return Err("usage: cogmint-mcp [--db PATH] [--allow-write]".into()),
        }
    }
    if args.next().is_some() {
        return Err("usage: cogmint-mcp [--db PATH] [--allow-write]".into());
    }
    // The write bridge needs to mint a device row, so it opens the database
    // itself; reads keep using the read-only connection above.
    let bridge = if allow_write {
        let bridge = write_bridge(&path)?;
        eprintln!(
            "cogmint-mcp: write bridge on {} (steering tools advertised)",
            bridge.endpoint()
        );
        Some(bridge)
    } else {
        None
    };
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut stdout = io::stdout().lock();
    for line in io::stdin().lock().lines() {
        let response = match serde_json::from_str(&line?) {
            Ok(msg) => handle_message_with(&db, &msg, bridge.as_ref()),
            Err(_) => Some(error(&Value::Null, -32700, "parse error")),
        };
        if let Some(response) = response {
            writeln!(stdout, "{response}")?;
            stdout.flush()?;
        }
    }
    Ok(())
}

fn main() {
    if let Err(err) = run() {
        eprintln!("cogmint-mcp: {err}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_registered_workspace_data_is_served() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cogmint.db");
        drop(cogmint_lib::db::Database::open(&path).unwrap());
        let db = Connection::open(&path).unwrap();
        db.execute_batch("INSERT INTO projects (id,name,root_path,created_at) VALUES ('p','Project','/root',0);
                          INSERT INTO workspaces (id,project_id,name,path) VALUES ('w','p','Workspace','/root');
                          INSERT INTO workspaces (id,project_id,name,path) VALUES ('other','p','Other','/other'), ('collision1','p','Collision 1','/foo/bar'), ('collision2','p','Collision 2','/foo-bar');
                          INSERT INTO panes (id,workspace_id,harness_id,title,resume_session_id) VALUES
                            ('p1','w','claude','Pane','saved'), ('p2','w','codex','Codex','codex-in'),
                            ('p3','w','opencode','OpenCode','open-in'), ('p4','other','codex','Other','codex-out');
                          INSERT INTO usage_records (harness_id,session_id,message_id,project_path,model_id,timestamp_ms,input_tokens)
                          VALUES ('claude','inside','1','-root','model',0,7), ('claude','outside','2','-other','model',0,99),
                                 ('codex','codex-in','3',NULL,'model',0,11), ('codex','codex-out','4',NULL,'model',0,99),
                                 ('opencode','open-in','5',NULL,'model',0,13), ('opencode','unknown','6',NULL,'model',0,99),
                                 ('claude','collision','7','-foo-bar','model',0,99);").unwrap();
        drop(db);
        let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        let args = json!({"workspaceId":"w"});
        assert_eq!(
            call(&db, "list_workspaces", &Value::Null).unwrap()["items"]
                .as_array()
                .unwrap()
                .len(),
            4
        );
        assert_eq!(
            call(&db, "list_panes", &args).unwrap()["items"][0]["id"],
            "p1"
        );
        assert_eq!(
            call(&db, "list_sessions", &args).unwrap()["items"],
            json!([
                {"harnessId":"claude","sessionId":"inside"},
                {"harnessId":"claude","sessionId":"saved"},
                {"harnessId":"codex","sessionId":"codex-in"},
                {"harnessId":"opencode","sessionId":"open-in"}
            ])
        );
        assert_eq!(
            call(&db, "list_usage", &args).unwrap()["items"][0]["inputTokens"],
            7
        );
        assert!(call(&db, "list_usage", &json!({"workspaceId":"/other"})).is_err());
        let usage = call(&db, "list_usage", &args).unwrap();
        assert_eq!(usage["items"].as_array().unwrap().len(), 3);
        assert_eq!(usage["items"][1]["inputTokens"], 11);
        assert_eq!(usage["items"][2]["inputTokens"], 13);
        assert_eq!(
            call(&db, "list_usage", &json!({"workspaceId":"collision1"})).unwrap()["items"],
            json!([])
        );
        assert!(db.execute("DELETE FROM workspaces", []).is_err());
    }

    #[test]
    fn march_protocol_preserves_batch_replies_and_skips_notifications() {
        let db = Connection::open_in_memory().unwrap();
        let initialized = handle_message_with(
            &db,
            &json!({"id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}}),
            None,
        )
        .unwrap();
        assert_eq!(initialized["result"]["protocolVersion"], "2025-03-26");
        let notification = json!({"method":"tools/call","params":{"name":"list_workspaces"}});
        let batch = json!([
            {"id":2,"method":"ping"}, notification, {"id":3,"method":"tools/list"},
            {}, false, {"id":4,"method":null}
        ]);
        let responses = handle_message_with(&db, &batch, None).unwrap();
        let replies = responses.as_array().unwrap();
        assert_eq!(replies.len(), 5);
        assert_eq!(replies[0]["id"], 2);
        assert_eq!(replies[1]["id"], 3);
        for invalid in &replies[2..] {
            assert_eq!(invalid["id"], Value::Null);
            assert_eq!(invalid["error"]["code"], -32600);
        }
        assert!(handle_message_with(&db, &json!([notification]), None).is_none());
        assert_eq!(
            handle_message_with(&db, &json!([]), None).unwrap()["error"]["code"],
            -32600
        );
    }

    #[test]
    fn router_only_advertises_read_tools_and_ignores_notifications() {
        let db = Connection::open_in_memory().unwrap();
        let list = handle_message_with(&db, &json!({"id":1,"method":"tools/list"}), None).unwrap();
        let tools = list["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 4);
        assert!(tools
            .iter()
            .all(|tool| tool["annotations"]["readOnlyHint"] == true));
        assert!(handle_message_with(
            &db,
            &json!({"method":"tools/call","params":{"name":"list_workspaces"}}),
            None,
        )
        .is_none());
        for name in ["write_pty", "answer_pane", "spawn_pane", "remove_worktree"] {
            let msg = json!({"id":2,"method":"tools/call","params":{"name":name}});
            assert_eq!(handle_message_with(&db, &msg, None).unwrap()["error"]["code"], -32602);
        }
    }
}
