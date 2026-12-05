use serde_json::{json, Value};

use crate::remote::draft_bridge::{submit, DraftAction, DraftRequest};

pub struct Bridge {
    token: String,
}

impl Bridge {
    pub fn new(token: String) -> Result<Self, &'static str> {
        if token.len() != 64 || !token.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(
                "set COGMINT_MCP_TOKEN to the token from a locally redeemed control pairing code",
            );
        }
        Ok(Self { token })
    }

    pub fn send_prompt(&self, args: &Value) -> Value {
        let Some((pane_id, text)) = args["paneId"].as_str().zip(args["text"].as_str()) else {
            return error("paneId and text are required");
        };
        match submit(DraftRequest {
            token: self.token.clone(),
            action: DraftAction::SendPrompt {
                pane_id: pane_id.to_owned(),
                text: text.to_owned(),
            },
        }) {
            Ok(id) => {
                let result = json!({ "draftId": id, "status": "pending_local_review" });
                json!({ "content": [{"type":"text", "text":result.to_string()}], "structuredContent": result })
            }
            Err(reason) => error(&reason),
        }
    }
}

fn error(reason: &str) -> Value {
    json!({ "content": [{"type":"text", "text":reason}], "isError":true })
}
