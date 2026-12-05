//! Detecting the editors actually installed on this machine.
//!
//! The "Open in editor" flow used to launch whatever preset was saved in
//! Settings, which meant the button could point at an editor that is not
//! installed — the click did nothing and the user had no idea why. Detection
//! fixes that: the button names an editor this machine can actually run, and
//! when the preferred one is missing it says so instead of failing silently.
//!
//! Reuses `harness::detect::detect_command_path`, the same PATH probe the
//! harness detection uses, so there is one way to answer "is this installed".

use serde::Serialize;

use super::{build_editor_argv, launch_editor, resolve_windows_shim, EditorPreset};
use crate::error::AppResult;

/// One editor found on this machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledEditor {
    pub kind: String,
    pub label: String,
    pub command: String,
}

/// The editors we know how to launch, in a stable order (so the picker and the
/// tests see the same list). Each command is one we have verified arguments for
/// — no invented flags.
const KNOWN: &[(&str, &str, EditorPreset)] = &[
    ("vsCode", "VS Code", EditorPreset::VsCode),
    ("cursor", "Cursor", EditorPreset::Cursor),
    ("zed", "Zed", EditorPreset::Zed),
];

fn kind_of(preset: &EditorPreset) -> &'static str {
    match preset {
        EditorPreset::VsCode => "vsCode",
        EditorPreset::Cursor => "cursor",
        EditorPreset::Zed => "zed",
        EditorPreset::Custom(_) => "custom",
    }
}

fn command_for(preset: &EditorPreset) -> &'static str {
    match preset {
        EditorPreset::VsCode => "code",
        EditorPreset::Cursor => "cursor",
        EditorPreset::Zed => "zed",
        EditorPreset::Custom(_) => "code",
    }
}

/// Every known editor that is installed right now.
pub fn detect_installed_editors() -> Vec<InstalledEditor> {
    KNOWN
        .iter()
        .filter_map(|(kind, label, preset)| {
            let command = command_for(preset);
            crate::harness::detect::detect_command_path(command).map(|path| InstalledEditor {
                kind: (*kind).to_string(),
                label: (*label).to_string(),
                command: path,
            })
        })
        .collect()
}

/// The editor to open with: the preferred one when it is installed, otherwise
/// the first installed one, otherwise nothing (and the caller says so).
pub fn best_editor(preferred: &EditorPreset) -> Option<InstalledEditor> {
    // A custom preset is whatever the user wrote: it is "available" by
    // definition, and launching it is their call.
    if let EditorPreset::Custom(_) = preferred {
        return Some(InstalledEditor {
            kind: "custom".into(),
            label: "Custom editor".into(),
            command: String::new(),
        });
    }
    let installed = detect_installed_editors();
    let preferred_kind = kind_of(preferred);
    installed
        .iter()
        .find(|e| e.kind == preferred_kind)
        .or_else(|| installed.first())
        .cloned()
}

/// The outcome of an auto open, so the UI can name what it used — and say when
/// the preferred editor was not installed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenOutcome {
    pub used: InstalledEditor,
    /// True when we fell back because the preferred editor is missing.
    pub fell_back: bool,
    pub preferred_missing: bool,
}

/// Open with the best available editor and report what happened.
pub fn open_preferred(
    preferred: &EditorPreset,
    path: &str,
    line: Option<u32>,
    col: Option<u32>,
) -> AppResult<OpenOutcome> {
    let Some(editor) = best_editor(preferred) else {
        return Err(crate::error::AppError::InvalidInput(
            "no supported editor is installed on this machine (looked for: VS Code, Cursor, Zed — set a custom command in Settings)".into(),
        ));
    };
    let (outcome, program, args) = editor_launch(preferred, editor, path.as_ref(), line, col)?;
    launch_editor(&program, &args)?;
    Ok(outcome)
}

fn editor_launch(
    preferred: &EditorPreset,
    editor: InstalledEditor,
    path: &std::path::Path,
    line: Option<u32>,
    col: Option<u32>,
) -> AppResult<(OpenOutcome, String, Vec<String>)> {
    let fell_back = editor.kind != kind_of(preferred);
    let preset = if editor.kind == "custom" {
        preferred.clone()
    } else {
        KNOWN
            .iter()
            .find(|(kind, _, _)| *kind == editor.kind)
            .map(|(_, _, preset)| preset.clone())
            .unwrap_or_else(|| preferred.clone())
    };
    let (program, args) = build_editor_argv(&preset, path, line, col)?;
    let program = if editor.kind == "custom" { resolve_windows_shim(&program) } else { editor.command };
    Ok((OpenOutcome {
        used: InstalledEditor { command: program.clone(), ..editor },
        fell_back,
        preferred_missing: fell_back,
    }, program, args))
}

/// What the argv would be, for tests and for the UI's "what will this run?".
pub fn argv_for(preset: &EditorPreset, path: &str) -> AppResult<(String, Vec<String>)> {
    build_editor_argv(preset, &std::path::PathBuf::from(path), None, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_detection_returns_only_installed_editors() {
        // Whatever this machine has, every entry must be one we can launch and
        // carry a real path.
        for editor in detect_installed_editors() {
            assert!(
                ["vsCode", "cursor", "zed"].contains(&editor.kind.as_str()),
                "unknown kind: {}",
                editor.kind
            );
            assert!(!editor.label.is_empty());
            assert!(!editor.command.is_empty());
            assert!(!editor.command.contains('\n'));
        }
    }

    #[test]
    fn test_best_editor_prefers_the_users_choice_when_installed() {
        let installed = detect_installed_editors();
        if let Some(first) = installed.first() {
            let preferred = if first.kind == "vsCode" {
                EditorPreset::VsCode
            } else if first.kind == "cursor" {
                EditorPreset::Cursor
            } else {
                EditorPreset::Zed
            };
            let best = best_editor(&preferred).unwrap();
            assert_eq!(best.kind, first.kind, "the installed preference must win");
        }
    }

    #[test]
    fn test_best_editor_falls_back_to_the_first_installed() {
        // Ask for Zed specifically; if Zed is missing we must still get an
        // answer when anything else is installed.
        let installed = detect_installed_editors();
        let best = best_editor(&EditorPreset::Zed);
        if installed.is_empty() {
            assert!(best.is_none(), "nothing installed must mean nothing to open with");
        } else {
            let best = best.unwrap();
            assert!(!best.command.is_empty());
            assert!(installed.iter().any(|e| e.kind == best.kind));
        }
    }

    #[test]
    fn test_a_custom_preset_is_always_available() {
        // The user's own command is their call; detection cannot judge it.
        let custom = EditorPreset::Custom("nvim +{line} {path}".into());
        let best = best_editor(&custom).unwrap();
        assert_eq!(best.kind, "custom");
        let (outcome, _, _) = editor_launch(&custom, best, "/repo/file".as_ref(), None, None).unwrap();
        assert!(!outcome.preferred_missing);
        assert!(!outcome.fell_back);
    }

    #[test]
    fn test_editor_launch_uses_the_detected_path_and_fallback_arguments() {
        let editor = InstalledEditor {
            kind: "vsCode".into(),
            label: "VS Code".into(),
            command: "/opt/editors/bin/code".into(),
        };
        let (outcome, program, args) =
            editor_launch(&EditorPreset::Zed, editor, "/repo/file".as_ref(), Some(5), None).unwrap();
        assert!(outcome.preferred_missing && outcome.fell_back);
        assert_eq!(program, "/opt/editors/bin/code");
        assert_eq!(outcome.used.command, program);
        assert_eq!(args, ["--goto", "/repo/file:5"]);
    }

    #[test]
    fn test_argv_is_the_verified_command_for_each_preset() {
        assert_eq!(
            argv_for(&EditorPreset::VsCode, "/repo/main.rs").unwrap(),
            ("code".into(), vec!["--goto".to_string(), "/repo/main.rs".to_string()])
        );
        assert_eq!(
            argv_for(&EditorPreset::Cursor, "/repo/main.rs").unwrap(),
            ("cursor".into(), vec!["--goto".to_string(), "/repo/main.rs".to_string()])
        );
        assert_eq!(
            argv_for(&EditorPreset::Zed, "/repo/main.rs").unwrap(),
            ("zed".into(), vec!["/repo/main.rs".to_string()])
        );
        // a custom template keeps the user's own flags
        let (prog, args) = argv_for(&EditorPreset::Custom("subl {path}".into()), "/repo/main.rs").unwrap();
        assert_eq!(prog, "subl");
        assert_eq!(args, vec!["/repo/main.rs".to_string()]);
    }

    #[test]
    fn test_custom_with_no_command_is_refused_not_launched() {
        // The same guard the editor module has: an empty template is an error.
        assert!(argv_for(&EditorPreset::Custom("   ".into()), "/repo/main.rs").is_err());
    }
}