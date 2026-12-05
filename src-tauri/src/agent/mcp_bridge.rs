//! The MCP **write** bridge: an external agent that was spawned with
//! `--allow-write` can steer the workstation — send a prompt to a running
//! session, answer its approval prompts, close a pane.
//!
//! ## Why a bridge instead of spawning PTYs in this process
//!
//! The read-only server (#200) opens the database directly, which is the right
//! shape for reading. Writing is different: panes, worktrees and the approval
//! firewall all live in the desktop process, and a second implementation of
//! "spawn a harness" is exactly the kind of duplicate this codebase avoids
//! ("never a second path"). So the write path rides the **remote transport**,
//! which already answers every question that matters here:
//!
//! - *who is this?* — a device token, minted for the MCP process and stored
//!   only as a hash,
//! - *may it do this?* — the authorization matrix (`control` scope),
//! - *where does it land?* — the app's port over the same `PtyManager` the UI
//!   drives, so an agent's prompt and a human's prompt travel the same wire.
//!
//! `--allow-write` is the consent: a headless process that can steer sessions
//! is powerful, so it is opt-in, recorded, and always loopback-bound (LAN or
//! Tailscale only when the user names it).

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::time::Duration;

use serde_json::{json, Value};

use crate::remote::{error_code, Action, DeviceScope, PairingOffer, RemoteError, RemoteRequest};
use crate::remote::transport::{bind, spawn_remote_server, RemotePort};

/// The device label the bridge mints, so the UI shows what is connected.
pub const BRIDGE_LABEL: &str = "mcp-bridge";
/// Default bind: this machine only.
pub const DEFAULT_BIND: &str = "127.0.0.1";
/// Default port, same family as the remote listener.
pub const DEFAULT_PORT: u16 = 7808;

/// A live bridge: where to reach the workstation and how to authenticate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bridge {
    pub bind: String,
    pub port: u16,
    pub token: String,
}

impl Bridge {
    pub fn endpoint(&self) -> String {
        format!("{}:{}", self.bind, self.port)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum BridgeError {
    #[error("the workstation is not listening on {0}")]
    NotListening(String),
    #[error("the workstation refused this action: {0}")]
    Refused(String),
    #[error("the workstation returned a non-JSON reply")]
    BadReply,
    #[error("no device is paired for the bridge")]
    NoDevice,
}

/// Mint (or reuse) the bridge's device and point at the listener.
///
/// The token is returned to the caller once and stored only as a hash; a
/// second run reuses the same device so revoking it in the UI revokes every
/// future run.
pub fn connect(db_path: &Path, bind: &str, port: u16) -> Result<Bridge, BridgeError> {
    let db = crate::db::Database::open(db_path)
        .map_err(|e| BridgeError::NotListening(e.to_string()))?;
    // Reuse the device if it exists, so revocation is one click in the UI.
    let existing = db
        .list_devices()
        .ok()
        .and_then(|devices| {
            devices
                .into_iter()
                .find(|d| d.label == BRIDGE_LABEL && !d.revoked)
        })
        .map(|d| d.id);
    let token = match existing {
        Some(id) => id,
        None => {
            let now = crate::remote::now_ms();
            let (device, token) =
                crate::remote::device_from_offer(&PairingOffer::new(now, DeviceScope::Control), BRIDGE_LABEL, now);
            db.upsert_device(&device)
                .map_err(|e| BridgeError::NotListening(e.to_string()))?;
            // The device id IS the token prefix; the plaintext token is what
            // authenticates, and it is only ever returned here.
            token
        }
    };
    Ok(Bridge {
        bind: bind.to_string(),
        port,
        token,
    })
}

/// Is a workstation actually listening where the bridge points? Cheap enough to
/// ask once at startup, so the MCP process can say why it cannot steer.
pub fn listener_reachable(bridge: &Bridge) -> bool {
    matches!(
        post_json(&bridge.endpoint(), "/remote/healthz", &bridge.token, "{}"),
        Ok((200, _))
    )
}

/// Start a loopback listener if none is running, and return the bridge for it.
/// The port comes back from the bind, so a busy port fails honestly instead of
/// silently taking over someone else's listener.
pub fn serve(
    db_path: &Path,
    bind_addr: &str,
    port: u16,
    port_impl: std::sync::Arc<dyn RemotePort>,
) -> Result<Bridge, BridgeError> {
    let (listener, bound) = bind(bind_addr, port)
        .map_err(|e| BridgeError::NotListening(format!("{bind_addr}:{port}: {e}")))?;
    spawn_remote_server(db_path, listener, port_impl)
        .map_err(|e| BridgeError::NotListening(e.to_string()))?;
    connect(db_path, bind_addr, bound)
}

/// Map one MCP tool call to a remote action. Pure, so the vocabulary, the
/// argument rules and the y/n-only guard are testable without a socket.
pub fn tool_to_action(name: &str, args: &Value) -> Result<Action, BridgeError> {
    let arg = |key: &str| -> Result<String, BridgeError> {
        args.get(key)
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .ok_or(BridgeError::Refused(format!("missing argument: {key}")))
    };
    match name {
        "list_panes" => Ok(Action::ListPanes),
        "read_output" => Ok(Action::ReadOutput {
            pane_id: arg("paneId")?,
            since: args.get("since").and_then(|v| v.as_u64()).unwrap_or(0),
        }),
        "send_prompt" => Ok(Action::SendPrompt {
            pane_id: arg("paneId")?,
            text: arg("text")?,
        }),
        "answer_prompt" => {
            // The same two-safe-choices rule the UI and the remote surface use.
            let choice = arg("choice")?;
            if !matches!(choice.as_str(), "y" | "yes" | "n" | "no") {
                return Err(BridgeError::Refused(
                    "choice must be y or n — never arbitrary text".into(),
                ));
            }
            Ok(Action::AnswerPrompt {
                pane_id: arg("paneId")?,
                choice,
            })
        }
        "resize_pane" => Ok(Action::Resize {
            pane_id: arg("paneId")?,
            cols: args.get("cols").and_then(|v| v.as_u64()).unwrap_or(120) as u16,
            rows: args.get("rows").and_then(|v| v.as_u64()).unwrap_or(40) as u16,
        }),
        "close_pane" => Ok(Action::ClosePane {
            pane_id: arg("paneId")?,
        }),
        other => Err(BridgeError::Refused(format!("unknown write tool: {other}"))),
    }
}

/// The write tools this bridge exposes, in the same shape the read-only server
/// lists them — so `tools/list` stays one table, with honest annotations.
pub fn write_tool_specs() -> Vec<(&'static str, &'static str)> {
    vec![
        ("list_panes", "The live panes on this workstation, with their state"),
        ("read_output", "The tail of a pane's output, from a byte offset"),
        ("send_prompt", "Send a prompt to a running session (control scope)"),
        ("answer_prompt", "Answer a session's approval prompt with y or n"),
        ("resize_pane", "Resize a pane's terminal"),
        ("close_pane", "Close a pane"),
    ]
}

/// Perform one write call over HTTP. The reply's error codes are the transport's
/// stable codes, so the MCP client can branch without parsing prose.
pub fn call(bridge: &Bridge, tool: &str, args: &Value) -> Result<Value, BridgeError> {
    let action = tool_to_action(tool, args)?;
    let request = RemoteRequest {
        request_id: format!("mcp-{tool}"),
        action,
    };
    let body = serde_json::to_string(&request).map_err(|_| BridgeError::BadReply)?;
    let (status, response) = post_json(&bridge.endpoint(), "/remote/action", &bridge.token, &body)
        .map_err(|_| BridgeError::NotListening(bridge.endpoint()))?;
    let payload: Value = serde_json::from_str(&response).map_err(|_| BridgeError::BadReply)?;
    if status == 200 && payload.get("ok").and_then(|v| v.as_bool()) == Some(true) {
        return Ok(payload.get("payload").cloned().unwrap_or(Value::Null));
    }
    // A refusal is the workstation ANSWERING: 401 (token) and 403 (scope) are
    // not connection failures, and the reason travels in the body.
    if matches!(status, 401 | 403 | 404 | 400) {
        let reason = payload
            .get("reason")
            .and_then(|v| v.as_str())
            .unwrap_or("refused");
        return Err(BridgeError::Refused(reason.to_string()));
    }
    Err(BridgeError::NotListening(format!(
        "{} answered {}",
        bridge.endpoint(),
        status
    )))
}

/// A small HTTP POST — no new dependency in the Tauri crate.
/// Returns (status, body). A transport that refuses is still a transport.
fn post_json(endpoint: &str, path: &str, token: &str, body: &str) -> Result<(u16, String), String> {
    let mut stream =
        TcpStream::connect(endpoint).map_err(|e| format!("connect {endpoint}: {e}"))?;
    stream
        .set_read_timeout(Some(Duration::from_secs(30)))
        .map_err(|e| e.to_string())?;
    let request = format!(
        "POST {path} HTTP/1.1\r\nHost: {endpoint}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream
        .write_all(request.as_bytes())
        .map_err(|e| e.to_string())?;
    stream.flush().map_err(|e| e.to_string())?;
    let mut response = String::new();
    stream
        .read_to_string(&mut response)
        .map_err(|e| e.to_string())?;
    // The JSON body follows the blank line the transport always sends.
    let (headers, json) = response
        .split_once("\r\n\r\n")
        .ok_or_else(|| "malformed HTTP reply".to_string())?;
    let status = headers
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .unwrap_or(0);
    Ok((status, json.to_string()))
}

/// Audit shape: every write an agent performs is reported back with its tool
/// name, so the workstation's history says who steered what.
pub fn audit_note(tool: &str, pane_id: Option<&str>) -> Value {
    json!({ "actor": "mcp", "tool": tool, "paneId": pane_id })
}

/// Translate a transport refusal into the MCP error shape: a failing tool is a
/// successful call with `isError`, never a protocol error.
pub fn mcp_result(value: Result<Value, BridgeError>) -> Value {
    match value {
        Ok(v) => json!({
            "content": [{ "type": "text", "text": v.to_string() }],
            "structuredContent": v,
            "isError": false
        }),
        Err(e) => json!({
            "content": [{ "type": "text", "text": e.to_string() }],
            "isError": true
        }),
    }
}

/// Stable codes for the MCP client.
pub fn bridge_code(e: &BridgeError) -> &'static str {
    match e {
        BridgeError::NotListening(_) => "not_listening",
        BridgeError::Refused(_) => "refused",
        BridgeError::BadReply => "bad_reply",
        BridgeError::NoDevice => "no_device",
    }
}

/// The remote error codes the transport can answer with, re-exported so the
/// bridge's tests and the UI speak one vocabulary.
pub fn remote_codes() -> Vec<&'static str> {
    [
        RemoteError::BadCode,
        RemoteError::Expired,
        RemoteError::BadToken,
        RemoteError::Revoked,
    ]
    .iter()
    .map(|e| error_code(e))
    .chain(std::iter::once(error_code(&RemoteError::NotAllowed("x"))))
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    // ------------------------------ mapping --------------------------------

    #[test]
    fn test_tool_to_action_covers_every_spec() {
        // no tool is advertised that the mapper cannot route
        for (tool, _) in write_tool_specs() {
            let args = json!({ "paneId": "p1", "text": "go", "choice": "y", "since": 0 });
            assert!(
                tool_to_action(tool, &args).is_ok(),
                "{tool} is advertised but unrouted"
            );
        }
        // ...and the mapper refuses what the specs do not list
        assert!(matches!(
            tool_to_action("delete_everything", &json!({})),
            Err(BridgeError::Refused(_))
        ));
    }

    #[test]
    fn test_send_and_answer_need_their_arguments() {
        assert!(tool_to_action("send_prompt", &json!({ "paneId": "p1" })).is_err());
        assert!(tool_to_action("send_prompt", &json!({ "text": "go" })).is_err());
        assert!(tool_to_action("answer_prompt", &json!({ "paneId": "p1" })).is_err());
        let ok = tool_to_action(
            "answer_prompt",
            &json!({ "paneId": "p1", "choice": "n" }),
        )
        .unwrap();
        assert_eq!(
            ok,
            Action::AnswerPrompt {
                pane_id: "p1".into(),
                choice: "n".into()
            }
        );
    }

    #[test]
    fn test_answer_refuses_arbitrary_text() {
        // the same rule the UI and the remote surface enforce, checked here too
        for bad in ["rm -rf /", "y; rm -rf /", "yes please", ""] {
            assert!(
                tool_to_action("answer_prompt", &json!({ "paneId": "p", "choice": bad })).is_err(),
                "{bad} must not be an answer"
            );
        }
        for good in ["y", "yes", "n", "no"] {
            assert!(tool_to_action("answer_prompt", &json!({ "paneId": "p", "choice": good })).is_ok());
        }
    }

    #[test]
    fn test_read_output_defaults_the_offset() {
        let action = tool_to_action("read_output", &json!({ "paneId": "p9" })).unwrap();
        assert_eq!(
            action,
            Action::ReadOutput {
                pane_id: "p9".into(),
                since: 0
            }
        );
        let action = tool_to_action("read_output", &json!({ "paneId": "p9", "since": 42 })).unwrap();
        assert_eq!(
            action,
            Action::ReadOutput {
                pane_id: "p9".into(),
                since: 42
            }
        );
    }

    // ------------------------------- results -------------------------------

    #[test]
    fn test_mcp_result_shapes() {
        let ok = mcp_result(Ok(json!({ "panes": [] })));
        assert_eq!(ok["isError"], json!(false));
        assert!(ok["structuredContent"].is_object());

        let err = mcp_result(Err(BridgeError::Refused("not_allowed".into())));
        assert_eq!(err["isError"], json!(true));
        assert!(err["content"][0]["text"].as_str().unwrap().contains("not_allowed"));
        // a failing tool is a successful CALL: never a protocol error
        assert!(err.get("error").is_none());
    }

    #[test]
    fn test_stable_codes() {
        assert_eq!(bridge_code(&BridgeError::Refused("x".into())), "refused");
        assert_eq!(bridge_code(&BridgeError::NotListening("x".into())), "not_listening");
        assert!(remote_codes().contains(&"revoked"));
        assert!(remote_codes().contains(&"not_allowed"));
    }

    #[test]
    fn test_bridge_endpoint_and_label() {
        let bridge = Bridge {
            bind: "127.0.0.1".into(),
            port: 7808,
            token: "t".into(),
        };
        assert_eq!(bridge.endpoint(), "127.0.0.1:7808");
        assert_eq!(BRIDGE_LABEL, "mcp-bridge");
        assert_eq!(DEFAULT_BIND, "127.0.0.1");
    }

    /// End to end over a real socket: the bridge authenticates as a control
    /// device and the prompt lands on the port — the same wire a phone's.
    #[test]
    fn test_bridge_drives_a_real_transport_over_http() {
        use crate::remote::transport::{
            bind, spawn_remote_server, PaneOutput, PaneSummary, RemotePort,
        };
        use std::sync::Mutex;

        struct InnerRecorder {
            written: Mutex<Vec<(String, Vec<u8>)>>,
        }
        impl RemotePort for InnerRecorder {
            fn panes(&self) -> Vec<PaneSummary> {
                vec![PaneSummary {
                    pane_id: "p1".into(),
                    title: "claude".into(),
                    harness_id: "claude".into(),
                    state: "needs_attention".into(),
                    cwd: "/repo".into(),
                }]
            }
            fn output(&self, pane_id: &str, since: u64) -> Result<PaneOutput, crate::remote::RemoteError> {
                Ok(PaneOutput {
                    text: format!("tail of {pane_id}"),
                    next_offset: since + 7,
                    truncated: false,
                })
            }
            fn write(&self, pane_id: &str, bytes: &[u8]) -> Result<(), crate::remote::RemoteError> {
                self.written.lock().unwrap().push((pane_id.to_string(), bytes.to_vec()));
                Ok(())
            }
            fn resize(&self, _p: &str, _c: u16, _r: u16) -> Result<(), crate::remote::RemoteError> {
                Ok(())
            }
            fn close(&self, _p: &str) -> Result<(), crate::remote::RemoteError> {
                Ok(())
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("cogmint.db");
        let db = crate::db::Database::open(&db_path).unwrap();
        let now = crate::remote::now_ms();
        let (device, token) = crate::remote::device_from_offer(
            &PairingOffer::new(now, DeviceScope::Control),
            "mcp-bridge",
            now,
        );
        db.upsert_device(&device).unwrap();

        let recorder: &'static InnerRecorder = Box::leak(Box::new(InnerRecorder {
            written: Mutex::new(vec![]),
        }));
    struct RecorderHandle(&'static InnerRecorder);
    impl crate::remote::transport::RemotePort for RecorderHandle {
        fn panes(&self) -> Vec<crate::remote::transport::PaneSummary> {
            self.0.panes()
        }
        fn output(
            &self,
            pane_id: &str,
            since: u64,
        ) -> Result<crate::remote::transport::PaneOutput, crate::remote::RemoteError> {
            self.0.output(pane_id, since)
        }
        fn write(&self, pane_id: &str, bytes: &[u8]) -> Result<(), crate::remote::RemoteError> {
            self.0.write(pane_id, bytes)
        }
        fn resize(&self, p: &str, c: u16, r: u16) -> Result<(), crate::remote::RemoteError> {
            self.0.resize(p, c, r)
        }
        fn close(&self, p: &str) -> Result<(), crate::remote::RemoteError> {
            self.0.close(p)
        }
    }

        let (listener, port) = bind("127.0.0.1", 0).unwrap();
        spawn_remote_server(&db_path, listener, std::sync::Arc::new(RecorderHandle(recorder))).unwrap();

        let bridge = Bridge {
            bind: "127.0.0.1".into(),
            port,
            token,
        };
        assert!(listener_reachable(&bridge), "the transport is up");

        // list_panes: the port's panes come back through the MCP call
        let panes = call(&bridge, "list_panes", &json!({})).unwrap();
        assert_eq!(panes["panes"][0]["paneId"], "p1");
        assert_eq!(panes["panes"][0]["state"], "needs_attention");

        // send_prompt lands with the carriage return the harness needs
        call(
            &bridge,
            "send_prompt",
            &json!({ "paneId": "p1", "text": "run the tests" }),
        )
        .unwrap();
        let written = recorder.written.lock().unwrap();
        assert_eq!(written.len(), 1);
        assert_eq!(written[0].1, b"run the tests\r");

        // a bad choice is refused by the mapper before any socket work
        assert!(call(&bridge, "answer_prompt", &json!({"paneId":"p1","choice":"rm -rf /"})).is_err());
        // and a revoked device is refused by the transport
        db.revoke_device(&device.id).unwrap();
        assert!(matches!(
            call(&bridge, "list_panes", &json!({})),
            Err(BridgeError::Refused(_))
        ));
    }

    #[test]
    fn test_audit_note_names_the_actor_and_tool() {
        let note = audit_note("send_prompt", Some("p1"));
        assert_eq!(note["actor"], "mcp");
        assert_eq!(note["tool"], "send_prompt");
        assert_eq!(note["paneId"], "p1");
        let none = audit_note("list_panes", None);
        assert!(none["paneId"].is_null());
    }

    #[test]
    fn test_remote_error_codes_match_the_transport() {
        // the bridge never invents a code the transport does not produce
        for code in ["not_allowed", "revoked", "bad_token"] {
            assert!(remote_codes().contains(&code), "{code} is not a transport code");
        }
        assert!(!remote_codes().contains(&"teapot"));
    }
}