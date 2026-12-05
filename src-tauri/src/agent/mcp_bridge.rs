use ring::signature::Ed25519KeyPair;
use serde_json::{json, Value};

use crate::remote::draft_bridge::{submit, DraftAction};
use crate::remote::pairing_key;

pub struct Bridge {
    key: Ed25519KeyPair,
}

impl Bridge {
    pub fn new(token: String) -> Result<Self, &'static str> {
        let key = pairing_key(&token).ok_or(
            "set COGMINT_MCP_TOKEN to the token from a locally redeemed control pairing code",
        )?;
        Ok(Self { key })
    }

    pub fn send_prompt(&self, args: &Value) -> Value {
        let Some((pane_id, text)) = args["paneId"].as_str().zip(args["text"].as_str()) else {
            return error("paneId and text are required");
        };
        match submit(
            &self.key,
            DraftAction::SendPrompt {
                pane_id: pane_id.to_owned(),
                text: text.to_owned(),
            },
        ) {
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
