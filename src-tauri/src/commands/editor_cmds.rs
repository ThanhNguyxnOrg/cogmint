use crate::editor::{open_in_editor as launch_editor, EditorPreset};
use crate::error::AppResult;
use std::path::PathBuf;

#[tauri::command]
pub fn open_in_editor(
    preset: EditorPreset,
    path: String,
    line: Option<u32>,
    col: Option<u32>,
) -> AppResult<()> {
    launch_editor(&preset, &PathBuf::from(path), line, col)
}

/// The editors installed on this machine, for the picker and the fallback.
#[tauri::command]
pub fn detect_editors() -> Vec<crate::editor::detect::InstalledEditor> {
    crate::editor::detect::detect_installed_editors()
}

/// Open a path in the best available editor: the preferred one when it is
/// installed, otherwise the first installed one. The outcome says which editor
/// was used and whether we fell back, so the UI can be honest about it.
#[tauri::command]
pub fn open_in_editor_auto(
    preset: EditorPreset,
    path: String,
    line: Option<u32>,
    col: Option<u32>,
) -> AppResult<crate::editor::detect::OpenOutcome> {
    crate::editor::detect::open_preferred(&preset, &path, line, col)
}
