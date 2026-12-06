use crate::db::{Database, WorkspaceRecord};
use crate::error::{AppError, AppResult};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug)]
pub enum TrustCapability {
    AgentExecution,
    Terminal,
    PluginActivation,
    GitExecution,
    Automation,
}

impl TrustCapability {
    pub fn restricted(self) -> AppError {
        let action = match self {
            Self::AgentExecution => "agent execution",
            Self::Terminal => "terminal access",
            Self::PluginActivation => "plugin activation",
            Self::GitExecution => "Git operations",
            Self::Automation => "scheduled automations",
        };
        AppError::InvalidInput(format!(
            "Workspace is in Restricted Mode. Trust this workspace to allow {action}."
        ))
    }
}

#[derive(Debug)]
pub struct TrustedWorkspace {
    pub workspace: WorkspaceRecord,
    pub canonical_path: PathBuf,
}

pub fn canonical_directory(path: &Path) -> Option<PathBuf> {
    if path.as_os_str().is_empty() {
        return None;
    }
    let path = path.canonicalize().ok()?;
    if !path.is_dir() {
        return None;
    }
    // SQLite path keys must be lossless.
    let _ = path.to_str()?;
    #[cfg(windows)]
    {
        let text = path.to_str()?;
        if let Some(unc) = text.strip_prefix(r"\\?\UNC\") {
            return Some(PathBuf::from(format!(r"\\{unc}")));
        }
        if let Some(disk) = text.strip_prefix(r"\\?\") {
            if disk.as_bytes().get(1) == Some(&b':') {
                return Some(PathBuf::from(disk));
            }
        }
    }
    Some(path)
}

pub fn require_trusted_workspace(
    db: &Database,
    workspace_id: &str,
    capability: TrustCapability,
) -> AppResult<TrustedWorkspace> {
    let unknown_workspace = || {
        AppError::NotFound("Select a registered workspace before running this action.".into())
    };
    if workspace_id.is_empty() {
        return Err(unknown_workspace());
    }
    let mut workspace = db.workspace_by_id(workspace_id)?.ok_or_else(unknown_workspace)?;
    let canonical_path =
        require_trusted_path(db, Path::new(&workspace.path), capability)?;
    workspace.trusted = true;
    Ok(TrustedWorkspace { workspace, canonical_path })
}

pub fn is_workspace_trusted(db: &Database, workspace_id: &str) -> bool {
    require_trusted_workspace(db, workspace_id, TrustCapability::AgentExecution).is_ok()
}

pub fn require_trusted_path(
    db: &Database,
    path: &Path,
    capability: TrustCapability,
) -> AppResult<PathBuf> {
    let canonical_path = canonical_directory(path).ok_or_else(|| capability.restricted())?;
    if !db.is_canonical_path_trusted(&canonical_path)? {
        return Err(capability.restricted());
    }
    Ok(canonical_path)
}

pub(crate) fn verify_git_worktree_trust(db: &Database, dir: &Path) -> AppResult<()> {
    let root = crate::git::git_discovery(dir, &["rev-parse", "--show-toplevel"])?;
    let root = Path::new(root.strip_suffix('\n').unwrap_or(&root));
    if db.is_path_trusted(root)? {
        Ok(())
    } else {
        Err(AppError::InvalidInput(format!(
            "Restricted Mode: open and trust the Git worktree root ({}) to allow Git operations.",
            root.display(),
        )))
    }
}

#[cfg(test)]
pub(crate) fn register_test_workspace(db: &Database, id: &str, path: &Path) -> WorkspaceRecord {
    let path = path.to_str().unwrap().to_owned();
    let project = db.upsert_project(&crate::db::ProjectRecord {
        id: id.into(),
        name: id.into(),
        root_path: path.clone(),
        is_git_repo: false,
        created_at: 0,
    }).unwrap();
    db.upsert_workspace(&WorkspaceRecord {
        id: id.into(),
        project_id: project.id,
        name: id.into(),
        path,
        branch: None,
        is_git_repo: false,
        is_worktree: false,
        shell_profile: None,
        trusted: false,
    }).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_and_upgraded_databases_default_to_restricted_and_grants_persist() {
        let temp = tempfile::tempdir().unwrap();
        let db_path = temp.path().join("cogmint.db");
        let root = temp.path().join("repo");
        std::fs::create_dir(&root).unwrap();
        {
            let db = Database::open(&db_path).unwrap();
            assert!(!register_test_workspace(&db, "ws", &root).trusted);
            db.lock_conn().unwrap().execute("DROP TABLE trusted_workspaces", []).unwrap();
        }
        {
            let db = Database::open(&db_path).unwrap();
            assert!(!db.list_workspaces().unwrap()[0].trusted);
            db.trust_path(&root.join(".")).unwrap();
            assert!(is_workspace_trusted(&db, "ws"));
        }
        let db = Database::open(&db_path).unwrap();
        assert!(db.list_workspaces().unwrap()[0].trusted);
        assert_eq!(db.list_trusted_workspaces().unwrap().len(), 1);
        std::fs::remove_dir(&root).unwrap();
        assert!(!db.list_workspaces().unwrap()[0].trusted);
        assert!(!is_workspace_trusted(&db, "ws"));
        assert!(db.trust_path(&root).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn symlink_aliases_share_one_trust_grant() {
        let db = Database::open_in_memory().unwrap();
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("repo");
        let alias = temp.path().join("alias");
        std::fs::create_dir(&root).unwrap();
        std::os::unix::fs::symlink(&root, &alias).unwrap();
        register_test_workspace(&db, "root", &root);
        register_test_workspace(&db, "alias", &alias);
        db.trust_path(&alias).unwrap();
        assert!(is_workspace_trusted(&db, "root"));
        assert!(is_workspace_trusted(&db, "alias"));
        assert!(db.is_path_trusted(&root.join(".")).unwrap());
        std::fs::remove_file(&alias).unwrap();
        assert!(!is_workspace_trusted(&db, "alias"));
        let removed = db.revoke_workspace_paths(alias.to_str().unwrap(), None).unwrap();
        assert_eq!(removed, [canonical_directory(&root).unwrap().to_str().unwrap()]);
        assert!(!is_workspace_trusted(&db, "root"));
    }
}
