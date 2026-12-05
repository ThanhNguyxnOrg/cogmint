use crate::db::{
    BootStatus, Database, PaneJournalRecord, ProjectRecord, TrustedWorkspaceRecord, WorkspaceRecord,
};
use crate::error::{AppError, AppResult};
use crate::git::is_git_repo;
use crate::git::worktree::{
    create_worktree as git_create_worktree, list_worktrees, remove_worktree as git_remove_worktree,
    CreateWorktreeRequest, WorktreeInfo, WorktreeRecoveryReport,
};
use crate::pty::PtyManager;
use crate::trust::{
    canonical_directory, require_trusted_path, require_trusted_workspace, TrustCapability,
};
use crate::watcher::WorkspaceWatcher;
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Emitter, State};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceJournalSnapshot {
    pub boot_status: BootStatus,
    pub projects: Vec<ProjectRecord>,
    pub workspaces: Vec<WorkspaceRecord>,
    pub panes: Vec<PaneJournalRecord>,
    pub layouts: HashMap<String, String>,
    pub missing_paths: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateWorktreeResponse {
    pub ok: bool,
    pub workspace: Option<WorkspaceRecord>,
    pub worktree: Option<WorktreeInfo>,
    pub recovery: Option<WorktreeRecoveryReport>,
}

#[tauri::command]
pub fn register_project(
    db: State<'_, Database>,
    root_path: String,
) -> AppResult<(ProjectRecord, Vec<WorkspaceRecord>)> {
    let path = PathBuf::from(&root_path);
    if !path.exists() {
        return Err(AppError::NotFound(format!(
            "Directory does not exist: {root_path}"
        )));
    }
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("project")
        .to_string();
    let git_repo = is_git_repo(&path);
    let project = db.upsert_project(&ProjectRecord {
        id: Uuid::new_v4().to_string(),
        name: name.clone(),
        root_path: root_path.clone(),
        is_git_repo: git_repo,
        created_at: chrono::Utc::now().timestamp_millis(),
    })?;

    let mut created_workspaces = Vec::new();
    if git_repo {
        let wts = list_worktrees(&path).unwrap_or_default();
        for wt in wts {
            let ws_name = wt.branch.clone().unwrap_or_else(|| name.clone());
            let ws = db.upsert_workspace(&WorkspaceRecord {
                id: Uuid::new_v4().to_string(),
                project_id: project.id.clone(),
                name: ws_name,
                path: wt.path,
                branch: wt.branch,
                is_git_repo: true,
                is_worktree: !wt.is_main,
                shell_profile: None,
                trusted: false,
            })?;
            created_workspaces.push(ws);
        }
    } else {
        let ws = db.upsert_workspace(&WorkspaceRecord {
            id: Uuid::new_v4().to_string(),
            project_id: project.id.clone(),
            name,
            path: root_path,
            branch: None,
            is_git_repo: false,
            is_worktree: false,
            shell_profile: None,
            trusted: false,
        })?;
        created_workspaces.push(ws);
    }

    Ok((project, created_workspaces))
}

#[tauri::command]
pub fn list_workspaces(db: State<'_, Database>) -> AppResult<Vec<WorkspaceRecord>> {
    db.list_workspaces()
}

#[tauri::command]
pub fn list_trusted_workspaces(db: State<'_, Database>) -> AppResult<Vec<TrustedWorkspaceRecord>> {
    db.list_trusted_workspaces()
}

fn registered_workspace(db: &Database, workspace_id: &str) -> AppResult<WorkspaceRecord> {
    db.workspace_by_id(workspace_id)?
        .ok_or_else(|| AppError::NotFound("Workspace is not registered.".into()))
}

#[tauri::command]
pub fn trust_workspace(db: State<'_, Database>, workspace_id: String) -> AppResult<WorkspaceRecord> {
    let _trust = db.lock_trust_changes()?;
    let ws = registered_workspace(&db, &workspace_id)?;
    db.trust_path(Path::new(&ws.path))?;
    registered_workspace(&db, &workspace_id)
}

#[tauri::command]
pub fn revoke_workspace_trust(
    db: State<'_, Database>,
    pty: State<'_, PtyManager>,
    workspace_id: String,
) -> AppResult<WorkspaceRecord> {
    revoke_workspace_and_stop_panes(&db, &pty, &workspace_id)
}

pub(super) fn revoke_workspace_and_stop_panes(
    db: &Database,
    pty: &PtyManager,
    workspace_id: &str,
) -> AppResult<WorkspaceRecord> {
    let _trust = db.lock_trust_changes()?;
    let ws = registered_workspace(db, workspace_id)?;
    let canonical = canonical_directory(Path::new(&ws.path));
    let removed = db.revoke_workspace_paths(
        &ws.path,
        canonical.as_deref().and_then(Path::to_str),
    )?;
    pty.kill_for_workspace(Some(workspace_id), canonical.as_deref());
    for path in removed {
        pty.kill_for_workspace(None, Some(Path::new(&path)));
    }
    registered_workspace(db, workspace_id)
}

#[tauri::command]
pub fn revoke_trusted_path(
    db: State<'_, Database>,
    pty: State<'_, PtyManager>,
    canonical_path: String,
) -> AppResult<()> {
    revoke_path_and_stop_panes(&db, &pty, &canonical_path)
}

pub(super) fn revoke_path_and_stop_panes(
    db: &Database,
    pty: &PtyManager,
    canonical_path: &str,
) -> AppResult<()> {
    let _trust = db.lock_trust_changes()?;
    db.revoke_trusted_path(canonical_path)?;
    pty.kill_for_workspace(None, Some(Path::new(canonical_path)));
    Ok(())
}

#[tauri::command]
pub fn delete_project(
    db: State<'_, Database>,
    watcher: State<'_, WorkspaceWatcher>,
    pty: State<'_, PtyManager>,
    project_id: String,
) -> AppResult<()> {
    let _trust = db.lock_trust_changes()?;
    let workspaces = db.list_workspaces()?;
    for ws in workspaces.into_iter().filter(|w| w.project_id == project_id) {
        pty.kill_for_workspace(Some(&ws.id), None);
        watcher.unwatch(&ws.id);
    }
    db.delete_project(&project_id)?;
    Ok(())
}

#[tauri::command]
pub fn create_worktree(
    db: State<'_, Database>,
    project_id: String,
    request: CreateWorktreeRequest,
) -> AppResult<CreateWorktreeResponse> {
    create_trusted_worktree(&db, project_id, request)
}

fn create_trusted_worktree(
    db: &Database,
    project_id: String,
    mut request: CreateWorktreeRequest,
) -> AppResult<CreateWorktreeResponse> {
    let _trust = db.lock_trust_changes()?;
    let source_path = canonical_directory(Path::new(&request.repo_root))
        .ok_or_else(|| TrustCapability::GitExecution.restricted())?;
    let (source_root, source_id) = db.list_workspaces()?.into_iter()
        .filter(|ws| ws.project_id == project_id && ws.is_git_repo)
        .filter_map(|ws| {
            let root = canonical_directory(Path::new(&ws.path))?;
            source_path.starts_with(&root).then_some((root, ws.id))
        })
        .max_by_key(|(root, _)| root.components().count())
        .ok_or_else(|| AppError::InvalidInput(
            "The worktree source must be a registered Git workspace in this project.".into(),
        ))?;
    let trusted = require_trusted_workspace(db, &source_id, TrustCapability::GitExecution)?;
    if trusted.canonical_path != source_root {
        return Err(TrustCapability::GitExecution.restricted());
    }
    request.repo_root = source_root.to_string_lossy().into_owned();
    match git_create_worktree(&request) {
        Ok(mut wt) => {
            let canonical_path = canonical_directory(Path::new(&wt.path)).ok_or_else(|| {
                AppError::InvalidInput("The created worktree directory could not be resolved.".into())
            })?;
            wt.path = canonical_path.to_string_lossy().into_owned();
            let ws = db.upsert_workspace(&WorkspaceRecord {
                id: Uuid::new_v4().to_string(),
                project_id,
                name: wt.branch.clone().unwrap_or_else(|| request.branch.clone()),
                path: wt.path.clone(),
                branch: wt.branch.clone(),
                is_git_repo: true,
                is_worktree: true,
                shell_profile: None,
                trusted: false,
            })?;
            db.trust_path(&canonical_path)?;
            let ws = registered_workspace(db, &ws.id)?;
            Ok(CreateWorktreeResponse {
                ok: true,
                workspace: Some(ws),
                worktree: Some(wt),
                recovery: None,
            })
        }
        Err((_, report)) => Ok(CreateWorktreeResponse {
            ok: false,
            workspace: None,
            worktree: None,
            recovery: Some(report),
        }),
    }
}

#[tauri::command]
pub fn remove_worktree(
    db: State<'_, Database>,
    watcher: State<'_, WorkspaceWatcher>,
    pty: State<'_, PtyManager>,
    workspace_id: String,
    repo_root: String,
    worktree_path: String,
    force: bool,
) -> AppResult<()> {
    let _trust = db.lock_trust_changes()?;
    let wt_path = PathBuf::from(&worktree_path);
    let ws = registered_workspace(&db, &workspace_id)?;
    let wt_canonical = canonical_directory(&wt_path);
    if worktree_path != ws.path
        && (wt_canonical.is_none() || wt_canonical != canonical_directory(Path::new(&ws.path)))
    {
        return Err(AppError::InvalidInput("Worktree path does not match the workspace.".into()));
    }
    let removal = if wt_path.exists() {
        Some((
            require_trusted_path(&db, Path::new(&repo_root), TrustCapability::GitExecution)?,
            require_trusted_path(&db, &wt_path, TrustCapability::GitExecution)?,
        ))
    } else {
        None
    };
    prepare_worktree_removal(&db, &worktree_path, force, || {
        pty.kill_for_workspace(Some(&workspace_id), wt_canonical.as_deref());
        watcher.unwatch(&workspace_id);
    })?;
    if let Some((repo, target)) = removal {
        git_remove_worktree(&repo, &target, force)?;
    }
    db.delete_workspace(&workspace_id)?;
    Ok(())
}

fn prepare_worktree_removal(
    db: &Database,
    worktree_path: &str,
    force: bool,
    release_handles: impl FnOnce(),
) -> AppResult<()> {
    if !force {
        let loose = db.open_loose_ends_for_path(worktree_path)?;
        if let Some(first) = loose.first() {
            return Err(AppError::External(format!(
                "worktree has {} unresolved loose end(s): first: \"{}\" — acknowledge them or pass force",
                loose.len(), first.text
            )));
        }
    }
    release_handles();
    Ok(())
}

#[cfg(test)]
mod loose_end_tests {
    use super::*;
    use crate::db::LooseEndRecord;

    #[test]
    fn refused_removal_does_not_release_workspace_handles() {
        let db = Database::open_in_memory().unwrap();
        db.insert_loose_ends(&[LooseEndRecord {
            id: 0,
            harness_id: "claude".into(),
            session_id: "session".into(),
            worktree_path: "worktree".into(),
            text: "add tests".into(),
            status: "open".into(),
            created_at: 0,
            resolved_at: None,
        }]).unwrap();
        assert!(prepare_worktree_removal(&db, "worktree", false, || panic!("released handles")).is_err());
        let mut released = false;
        prepare_worktree_removal(&db, "worktree", true, || released = true).unwrap();
        assert!(released);
    }
}

#[cfg(test)]
mod trust_tests {
    use super::*;
    use crate::git::git_command;

    #[test]
    fn creation_requires_a_trusted_source_and_only_grants_the_created_worktree() {
        for relative_target in [false, true] {
            assert_created_worktree_trust(relative_target);
        }
    }

    fn assert_created_worktree_trust(relative_target: bool) {
        let db = Database::open_in_memory().unwrap();
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("repo");
        let imported = temp.path().join("imported");
        let new = temp.path().join("new");
        std::fs::create_dir(&root).unwrap();
        git_command(&root, &["init", "-b", "main"]).unwrap();
        git_command(&root, &[
            "-c", "user.name=Test", "-c", "user.email=test@example.com",
            "commit", "--allow-empty", "-m", "Initial commit",
        ]).unwrap();
        git_command(&root, &["worktree", "add", "-b", "imported", imported.to_str().unwrap()])
            .unwrap();
        let mut source = crate::trust::register_test_workspace(&db, "source", &root);
        source.is_git_repo = true;
        db.upsert_workspace(&source).unwrap();
        let mut sibling = crate::trust::register_test_workspace(&db, "imported", &imported);
        sibling.project_id = source.project_id.clone();
        sibling.is_git_repo = true;
        sibling.is_worktree = true;
        assert!(!db.upsert_workspace(&sibling).unwrap().trusted);
        let request = || CreateWorktreeRequest {
            repo_root: source.path.clone(),
            branch: "new-worktree".into(),
            base_ref: Some("HEAD".into()),
            target_dir: Some(if relative_target { "../new" } else { new.to_str().unwrap() }.into()),
        };
        assert!(create_trusted_worktree(&db, source.project_id.clone(), request())
            .unwrap_err().to_string().contains("Restricted Mode"));
        assert!(!new.exists());
        db.trust_path(&root).unwrap();
        let created = create_trusted_worktree(&db, source.project_id, request()).unwrap();
        assert!(created.ok);
        let workspace = created.workspace.unwrap();
        assert!(workspace.trusted);
        let canonical = canonical_directory(&new).unwrap();
        assert_eq!(Path::new(&workspace.path), canonical.as_path());
        assert_eq!(created.worktree.unwrap().path, workspace.path);
        assert_eq!(db.workspace_by_id(&workspace.id).unwrap().unwrap().path, workspace.path);
        assert!(db.is_path_trusted(&new).unwrap());
        assert!(!db.workspace_by_id("imported").unwrap().unwrap().trusted);
        assert_eq!(db.list_trusted_workspaces().unwrap().len(), 2);
    }
}

#[tauri::command]
pub fn unwatch_workspace(watcher: State<'_, WorkspaceWatcher>, workspace_id: String) {
    watcher.unwatch(&workspace_id);
}

#[tauri::command]
pub fn watch_workspace(
    app: AppHandle,
    watcher: State<'_, WorkspaceWatcher>,
    workspace_id: String,
    path: String,
) -> AppResult<()> {
    let target = PathBuf::from(&path);
    if !target.exists() {
        return Ok(());
    }
    watcher.watch(&workspace_id, &target, move |dirty_ws_id| {
        let _ = app.emit("workspace:dirty", dirty_ws_id);
    })
}

#[tauri::command]
pub fn save_workspace_layout(
    db: State<'_, Database>,
    workspace_id: String,
    tree_json: Option<String>,
    panes: Vec<PaneJournalRecord>,
) -> AppResult<()> {
    db.sync_workspace_panes(&workspace_id, tree_json.as_deref(), &panes)
}

#[tauri::command]
pub fn load_workspace_journal(db: State<'_, Database>) -> AppResult<WorkspaceJournalSnapshot> {
    let now_ms = chrono::Utc::now().timestamp_millis();
    let boot_status = db.record_boot_start(now_ms)?;
    let projects = db.list_projects()?;
    let workspaces = db.list_workspaces()?;
    let panes = db.list_panes()?;
    let mut layouts = HashMap::new();
    let mut missing_paths = Vec::new();

    for ws in &workspaces {
        if !std::path::Path::new(&ws.path).exists() {
            missing_paths.push(ws.path.clone());
        }
        if let Some(tree) = db.load_layout_tree(&ws.id)? {
            layouts.insert(ws.id.clone(), tree);
        }
    }

    Ok(WorkspaceJournalSnapshot {
        boot_status,
        projects,
        workspaces,
        panes,
        layouts,
        missing_paths,
    })
}

#[tauri::command]
pub fn mark_boot_clean(db: State<'_, Database>) -> AppResult<()> {
    db.mark_boot_clean()
}
