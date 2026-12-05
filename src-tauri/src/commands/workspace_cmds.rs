use crate::db::{BootStatus, Database, PaneJournalRecord, ProjectRecord, WorkspaceRecord};
use crate::error::{AppError, AppResult};
use crate::git::is_git_repo;
use crate::git::worktree::{
    create_worktree as git_create_worktree, list_worktrees, remove_worktree as git_remove_worktree,
    CreateWorktreeRequest, WorktreeInfo, WorktreeRecoveryReport,
};
use crate::pty::PtyManager;
use crate::watcher::WorkspaceWatcher;
use serde::Serialize;
use std::collections::HashMap;
use std::path::PathBuf;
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
pub fn delete_project(
    db: State<'_, Database>,
    watcher: State<'_, WorkspaceWatcher>,
    pty: State<'_, PtyManager>,
    project_id: String,
) -> AppResult<()> {
    let workspaces = db.list_workspaces()?;
    for ws in workspaces.into_iter().filter(|w| w.project_id == project_id) {
        pty.kill_in_cwd(&PathBuf::from(&ws.path));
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
    match git_create_worktree(&request) {
        Ok(wt) => {
            let ws = db.upsert_workspace(&WorkspaceRecord {
                id: Uuid::new_v4().to_string(),
                project_id,
                name: wt.branch.clone().unwrap_or_else(|| request.branch.clone()),
                path: wt.path.clone(),
                branch: wt.branch.clone(),
                is_git_repo: true,
                is_worktree: true,
                shell_profile: None,
            })?;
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
    let wt_path = PathBuf::from(&worktree_path);
    prepare_worktree_removal(&db, &worktree_path, force, || {
        pty.kill_in_cwd(&wt_path);
        watcher.unwatch(&workspace_id);
    })?;
    if wt_path.exists() {
        git_remove_worktree(&PathBuf::from(repo_root), &wt_path, force)?;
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
