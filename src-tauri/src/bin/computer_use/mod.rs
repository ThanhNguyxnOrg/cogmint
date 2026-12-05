use serde::Deserialize;
use serde_json::{json, Value};
use std::ffi::OsString;
use std::path::PathBuf;

#[cfg(target_os = "linux")]
mod linux;

pub const SNAPSHOT: &str = "computer_use_snapshot";
pub const INPUT: &str = "computer_use_input";
const WIDTH: u16 = 1280;
const HEIGHT: u16 = 800;
const MAX_SCROLL_STEPS: i8 = 10;
const MAX_TEXT_BYTES: usize = 1024;
const MAX_KEY_BYTES: usize = 64;

pub struct ComputerUse {
    app: PathBuf,
    args: Vec<OsString>,
    allow_input: bool,
    #[cfg(target_os = "linux")]
    session: Option<linux::Session>,
}

impl ComputerUse {
    pub fn new(app: PathBuf, args: Vec<OsString>, allow_input: bool) -> Result<Self, &'static str> {
        if !app.is_absolute() {
            return Err("--computer-app requires an absolute path to a trusted executable");
        }
        Ok(Self {
            app,
            args,
            allow_input,
            #[cfg(target_os = "linux")]
            session: None,
        })
    }

    pub fn tools(&self) -> Vec<Value> {
        let mut tools = vec![json!({
            "name": SNAPSHOT,
            "description": "Start the configured app in its private virtual display if needed and read its accessibility tree. Node bounds use sandbox screen coordinates.",
            "inputSchema": {"type":"object","properties":{},"additionalProperties":false},
            "annotations": {"readOnlyHint":false,"destructiveHint":false,"openWorldHint":false}
        })];
        if self.allow_input {
            let point = json!({
                "x":{"type":"integer","minimum":0,"maximum":WIDTH - 1},
                "y":{"type":"integer","minimum":0,"maximum":HEIGHT - 1}
            });
            tools.push(json!({
                "name": INPUT,
                "description": "Send a click, text, key chord, or scroll to the virtual display only. Take a snapshot before sending input.",
                "inputSchema": {"type":"object", "oneOf":[
                    {"properties":{"action":{"const":"click"},"x":point["x"],"y":point["y"]},
                     "required":["action","x","y"],"additionalProperties":false},
                    {"properties":{"action":{"const":"type"},"text":{"type":"string","minLength":1,"maxLength":MAX_TEXT_BYTES}},
                     "required":["action","text"],"additionalProperties":false},
                    {"properties":{"action":{"const":"key"},"key":{"type":"string","pattern":"^[A-Za-z0-9_]+(\\+[A-Za-z0-9_]+)*$","maxLength":MAX_KEY_BYTES}},
                     "required":["action","key"],"additionalProperties":false},
                    {"properties":{"action":{"const":"scroll"},"x":point["x"],"y":point["y"],
                      "steps":{"type":"integer","minimum":-MAX_SCROLL_STEPS,"maximum":MAX_SCROLL_STEPS,"not":{"const":0}}},
                     "required":["action","x","y","steps"],"additionalProperties":false}
                ]},
                "annotations": {"readOnlyHint":false,"destructiveHint":true,"openWorldHint":false}
            }));
        }
        tools
    }

    pub async fn call(&mut self, name: &str, args: &Value) -> Result<Value, String> {
        let input = match name {
            SNAPSHOT if args.is_null() || args.as_object().is_some_and(|obj| obj.is_empty()) => {
                None
            }
            SNAPSHOT => return Err("computer_use_snapshot does not accept arguments".into()),
            INPUT if !self.allow_input => {
                return Err("sandbox input requires --allow-computer-input".into())
            }
            INPUT => Some(Input::parse(args)?),
            _ => return Err("unknown computer-use tool".into()),
        };
        self.execute(input).await
    }

    #[cfg(target_os = "linux")]
    async fn execute(&mut self, input: Option<Input>) -> Result<Value, String> {
        if let Some(input) = input {
            let session = self
                .session
                .as_mut()
                .ok_or("take a snapshot before sending input")?;
            session.input(input).await?;
            return Ok(json!({"ok":true}));
        }
        if self.session.is_none() {
            self.session = Some(linux::Session::start(&self.app, &self.args).await?);
        }
        self.session.as_mut().unwrap().snapshot().await
    }

    #[cfg(not(target_os = "linux"))]
    async fn execute(&mut self, _input: Option<Input>) -> Result<Value, String> {
        let _ = (&self.app, &self.args);
        Err("computer use is unsupported on this platform; Windows UIA and macOS AX backends are not implemented".into())
    }
}

#[derive(Debug, Deserialize)]
#[serde(tag = "action", rename_all = "lowercase", deny_unknown_fields)]
enum Input {
    Click { x: u16, y: u16 },
    Type { text: String },
    Key { key: String },
    Scroll { x: u16, y: u16, steps: i8 },
}

impl Input {
    fn parse(args: &Value) -> Result<Self, String> {
        let input: Self = serde_json::from_value(args.clone())
            .map_err(|err| format!("invalid sandbox input: {err}"))?;
        match &input {
            Self::Click { x, y } | Self::Scroll { x, y, .. } if *x >= WIDTH || *y >= HEIGHT => {
                Err("coordinates are outside the virtual display".into())
            }
            Self::Scroll { steps, .. }
                if *steps == 0 || steps.unsigned_abs() > MAX_SCROLL_STEPS as u8 =>
            {
                Err("scroll steps must be between -10 and 10 and cannot be zero".into())
            }
            Self::Type { text }
                if text.is_empty()
                    || text.len() > MAX_TEXT_BYTES
                    || text.chars().any(char::is_control) =>
            {
                Err("type requires 1–1024 bytes of printable text; use key for control keys".into())
            }
            Self::Key { key }
                if key.len() > MAX_KEY_BYTES
                    || !key.split('+').all(|part| {
                        !part.is_empty()
                            && part.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
                    }) =>
            {
                Err("key requires an X11 keysym or a chord such as ctrl+a".into())
            }
            _ => Ok(input),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_validation_rejects_display_overrides_and_command_options() {
        for args in [
            json!({"action":"click","x":0,"y":0,"display":":0"}),
            json!({"action":"click","x":WIDTH,"y":0}),
            json!({"action":"scroll","x":0,"y":0,"steps":0}),
            json!({"action":"scroll","x":0,"y":0,"steps":-128}),
            json!({"action":"type","text":"bad\u{0000}text"}),
            json!({"action":"key","key":"--window"}),
            json!({"action":"key","key":"ctrl++a"}),
        ] {
            assert!(Input::parse(&args).is_err(), "{args}");
        }
        assert!(Input::parse(&json!({"action":"type","text":"--literal"})).is_ok());
        assert!(Input::parse(&json!({"action":"key","key":"ctrl+a"})).is_ok());
    }
}
