use crate::db::Database;
use crate::error::AppResult;
use crate::git::merge_preview::{preview_merge, MergePreview};
use crate::git::{
    commit_changes as git_commit, get_file_diff as git_diff, get_git_status as git_status,
    is_git_repo, stage_files as git_stage, unstage_files as git_unstage, FileDiffResult,
    GitStatusSummary,
};
use crate::trust::{require_trusted_path, verify_git_worktree_trust, TrustCapability};
use std::path::Path;
use tauri::State;

fn in_trusted_git_dir<T>(
    db: &Database,
    dir: &str,
    action: impl FnOnce(&Path) -> AppResult<T>,
) -> AppResult<T> {
    let _trust = db.lock_trust_changes()?;
    let path = require_trusted_path(db, Path::new(dir), TrustCapability::GitExecution)?;
    verify_git_worktree_trust(db, &path)?;
    action(&path)
}

#[tauri::command]
pub fn get_git_status(db: State<'_, Database>, dir: String) -> AppResult<GitStatusSummary> {
    trusted_git_status(&db, &dir)
}

fn trusted_git_status(db: &Database, dir: &str) -> AppResult<GitStatusSummary> {
    let _trust = db.lock_trust_changes()?;
    let path = require_trusted_path(db, Path::new(dir), TrustCapability::GitExecution)?;
    if !is_git_repo(&path) {
        return Ok(GitStatusSummary::default());
    }
    verify_git_worktree_trust(db, &path)?;
    git_status(&path)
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
        assert!(trusted_git_status(&db, path).unwrap().is_git_repo);
    }

    #[test]
    fn git_operations_from_a_trusted_subdirectory_also_require_worktree_trust() {
        let db = Database::open_in_memory().unwrap();
        let repo = tempfile::tempdir().unwrap();
        crate::git::git_command(repo.path(), &["init"]).unwrap();
        let folder = repo.path().join("subdirectory");
        std::fs::create_dir(&folder).unwrap();
        db.trust_path(&folder).unwrap();
        let path = folder.to_str().unwrap();
        let result: AppResult<()> = in_trusted_git_dir(&db, path, |_| panic!("Git must not run"));
        assert!(result.unwrap_err().to_string().contains("Restricted Mode"));
        assert!(trusted_git_status(&db, path).unwrap_err().to_string().contains("Restricted Mode"));
        db.trust_path(repo.path()).unwrap();
        assert!(in_trusted_git_dir(&db, path, git_status).unwrap().is_git_repo);
    }
}
