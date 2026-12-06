use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HeadlessHarness {
    Claude,
    Codex,
}

impl HeadlessHarness {
    pub fn program(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
        }
    }

    pub fn args(self, writable: bool) -> Vec<&'static str> {
        match self {
            Self::Claude => vec![
                "-p",
                "--verbose",
                "--output-format",
                "stream-json",
                "--bare",
                "--restricted",
                "--input-format",
                "text",
                "--strict-mcp-config",
                "--tools",
                if writable {
                    "Read,Glob,Grep,Edit,Write"
                } else {
                    "Read,Glob,Grep"
                },
                "--permission-mode",
                if writable { "acceptEdits" } else { "plan" },
            ],
            Self::Codex => vec![
                "--ask-for-approval",
                "never",
                "-c",
                "sandbox_workspace_write.network_access=false",
                "exec",
                "--json",
                "--sandbox",
                if writable {
                    "workspace-write"
                } else {
                    "read-only"
                },
                "-",
            ],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uses_non_interactive_argv_with_role_specific_permissions() {
        assert_eq!(HeadlessHarness::Claude.program(), "claude");
        assert_eq!(HeadlessHarness::Codex.program(), "codex");
        let claude = HeadlessHarness::Claude.args(false);
        assert_eq!(
            &claude[..4],
            ["-p", "--verbose", "--output-format", "stream-json"]
        );
        assert!(claude.contains(&"--bare"));
        assert!(claude.contains(&"--restricted"));
        assert_eq!(claude[claude.len() - 3], "Read,Glob,Grep");
        assert_eq!(&claude[claude.len() - 2..], ["--permission-mode", "plan"]);
        assert!(HeadlessHarness::Claude.args(true).contains(&"acceptEdits"));
        assert_eq!(
            HeadlessHarness::Codex.args(false),
            [
                "--ask-for-approval",
                "never",
                "-c",
                "sandbox_workspace_write.network_access=false",
                "exec",
                "--json",
                "--sandbox",
                "read-only",
                "-"
            ]
        );
        assert!(HeadlessHarness::Codex
            .args(true)
            .contains(&"workspace-write"));
    }
}
