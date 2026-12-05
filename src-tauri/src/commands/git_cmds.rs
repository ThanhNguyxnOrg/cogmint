use crate::db::Database;
use crate::error::AppResult;
use crate::git::merge_preview::{preview_merge, MergePreview};
use crate::git::{
    commit_changes as git_commit, get_file_diff as git_diff, get_git_status as git_status,
    stage_files as git_stage, unstage_files as git_unstage, FileDiffResult, GitStatusSummary,
};
use crate::trust::{require_trusted_path, TrustCapability};
use std::path::Path;
use tauri::State;

fn in_trusted_git_dir<T>(
    db: &Database,
    dir: &str,
    action: impl FnOnce(&Path) -> AppResult<T>,
) -> AppResult<T> {
    let path = require_trusted_path(db, Path::new(dir), TrustCapability::GitExecution)?;
    action(&path)
}

#[tauri::command]
pub fn get_git_status(db: State<'_, Database>, dir: String) -> AppResult<GitStatusSummary> {
    in_trusted_git_dir(&db, &dir, git_status)
}

#[tauri::command]
pub fn get_file_diff(db: State<'_, Database>, dir: String, rel_path: String, staged: bool) -> AppResult<FileDiffResult> {
    in_trusted_git_dir(&db, &dir, |path| git_diff(path, &rel_path, staged))
}

#[tauri::command]
pub fn stage_files(db: State<'_, Database>, dir: String, paths: Vec<String>) -> AppResult<()> {
    in_trusted_git_dir(&db, &dir, |path| git_stage(path, &paths))
}

#[tauri::command]
pub fn unstage_files(db: State<'_, Database>, dir: String, paths: Vec<String>) -> AppResult<()> {
    in_trusted_git_dir(&db, &dir, |path| git_unstage(path, &paths))
}

#[tauri::command]
pub fn commit_changes(db: State<'_, Database>, dir: String, message: String) -> AppResult<String> {
    in_trusted_git_dir(&db, &dir, |path| git_commit(path, &message))
}

#[tauri::command]
pub fn get_merge_preview(db: State<'_, Database>, dir: String, base_branch: String) -> AppResult<MergePreview> {
    in_trusted_git_dir(&db, &dir, |path| preview_merge(path, &base_branch))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_git_operations_require_trust_before_running() {
        let db = Database::open_in_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().to_str().unwrap();
        crate::trust::register_test_workspace(&db, "ws", dir.path());
        let result: AppResult<()> = in_trusted_git_dir(&db, path, |_| panic!("Git must not run"));
        assert!(result.unwrap_err().to_string().contains("Restricted Mode"));
        crate::git::git_command(dir.path(), &["init"]).unwrap();
        db.trust_path(dir.path()).unwrap();
        assert!(in_trusted_git_dir(&db, path, git_status).unwrap().is_git_repo);
    }
}
