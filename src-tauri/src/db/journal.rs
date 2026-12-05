use crate::automations::{Automation, AutomationSchedule, MissedRunPolicy};
use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::harness::auth::HarnessAuthProfile;
use crate::trust::canonical_directory;
use crate::workspace_file::{canonical_local_path, RootSettings};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const CRASH_WINDOW_MS: i64 = 10_000;
const CRASH_LOOP_THRESHOLD: u32 = 2;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BootStatus {
    pub safe_mode: bool,
    pub recent_unclean_boots: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectRecord {
    pub id: String,
    pub name: String,
    pub root_path: String,
    pub is_git_repo: bool,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceRecord {
    pub id: String,
    pub project_id: String,
    pub name: String,
    pub path: String,
    pub branch: Option<String>,
    pub is_git_repo: bool,
    pub is_worktree: bool,
    pub shell_profile: Option<String>,
    #[serde(default)]
    pub trusted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TrustedWorkspaceRecord {
    pub canonical_path: String,
    pub display_path: String,
    pub trusted_at: i64,
}

const WORKSPACE_COLUMNS: &str =
    "id, project_id, name, path, branch, is_git_repo, is_worktree, shell_profile";

fn read_workspace(row: &rusqlite::Row<'_>) -> rusqlite::Result<WorkspaceRecord> {
    Ok(WorkspaceRecord {
        id: row.get(0)?,
        project_id: row.get(1)?,
        name: row.get(2)?,
        path: row.get(3)?,
        branch: row.get(4)?,
        is_git_repo: row.get(5)?,
        is_worktree: row.get(6)?,
        shell_profile: row.get(7)?,
        trusted: false,
    })
}

fn is_canonical_path_trusted(conn: &rusqlite::Connection, path: &Path) -> AppResult<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM trusted_workspaces WHERE canonical_path = ?1)",
        [path.to_str()],
        |row| row.get(0),
    )?)
}

fn populate_trust(conn: &rusqlite::Connection, ws: &mut WorkspaceRecord) -> AppResult<()> {
    ws.trusted = match canonical_directory(Path::new(&ws.path)) {
        Some(path) => is_canonical_path_trusted(conn, &path)?,
        None => false,
    };
    Ok(())
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WorkspaceFileRoot {
    pub source_path: String,
    pub project_id: String,
    pub label: String,
    pub settings: RootSettings,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PaneJournalRecord {
    pub id: String,
    pub workspace_id: String,
    pub harness_id: String,
    pub title: String,
    pub pinned: bool,
    pub resume_session_id: Option<String>,
    pub last_summary: Option<String>,
    pub custom_args: Vec<String>,
    pub attention_state: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shell_profile: Option<String>,
}

/// A reusable launch recipe: named harness + args + injected instructions + worktree policy.
/// Mirrors JetBrains Air presets: everything needed to start a session in one click.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SessionPresetRecord {
    pub id: String,
    pub name: String,
    pub harness_id: String,
    #[serde(default)]
    pub custom_args: Vec<String>,
    /// Instructions sent before the first prompt (Air "Injected instructions").
    #[serde(default)]
    pub instructions: String,
    /// "none" | "worktree" — whether launching this preset creates a git worktree.
    #[serde(default)]
    pub worktree_mode: String,
    #[serde(default)]
    pub accent_color: String,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CustomHarnessRecord {
    pub id: String,
    pub name: String,
    pub command: String,
    pub default_args: Vec<String>,
    pub accent_color: String,
    pub enabled: bool,
    #[serde(default)]
    pub icon_id: Option<String>,
}

/// Stored approval policy for one harness.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalPolicyRecord {
    pub harness_id: String,
    pub enabled: bool,
    pub rules_json: String,
    pub updated_at: i64,
}

/// One launch policy application, for the audit log.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalEventRecord {
    pub id: i64,
    pub pane_id: String,
    pub harness_id: String,
    pub prompt_preview: String,
    pub action: String,
    pub created_at: i64,
}

struct RegisteredPath {
    owner_id: String,
    path: String,
    canonical: Option<PathBuf>,
}

fn registered_paths(conn: &Connection, query: &str) -> AppResult<Vec<RegisteredPath>> {
    let mut stmt = conn.prepare(query)?;
    let rows = stmt.query_map([], |row| {
        let path: String = row.get(1)?;
        Ok(RegisteredPath {
            owner_id: row.get(0)?,
            canonical: canonical_local_path(Path::new(&path)).ok(),
            path,
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

fn match_path<'a>(paths: &'a [RegisteredPath], path: &str) -> Option<&'a RegisteredPath> {
    paths.iter().find(|entry| entry.path == path).or_else(|| {
        paths.iter().find(|entry| entry.canonical.as_deref() == Some(Path::new(path)))
    })
}

impl Database {
    pub fn upsert_automation(&self, a: &Automation) -> AppResult<()> {
        let conn = self.lock_conn()?;
        let schedule_json = serde_json::to_string(&a.schedule)
            .map_err(|err| crate::error::AppError::External(err.to_string()))?;
        let policy = match a.missed_run_policy {
            MissedRunPolicy::RunOnceWithinGrace => "run_once_within_grace",
            MissedRunPolicy::Skip => "skip",
        };
        conn.execute(
            "INSERT INTO automations (id, name, prompt, harness_id, schedule_json, minute_of_day,
                workspace_mode, workspace_id, base_branch, precheck, missed_run_policy,
                missed_run_grace_minutes, enabled, next_run_at, last_run_at, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)
             ON CONFLICT(id) DO UPDATE SET
               name = excluded.name,
               prompt = excluded.prompt,
               harness_id = excluded.harness_id,
               schedule_json = excluded.schedule_json,
               minute_of_day = excluded.minute_of_day,
               workspace_mode = excluded.workspace_mode,
               workspace_id = excluded.workspace_id,
               base_branch = excluded.base_branch,
               precheck = excluded.precheck,
               missed_run_policy = excluded.missed_run_policy,
               missed_run_grace_minutes = excluded.missed_run_grace_minutes,
               enabled = excluded.enabled,
               next_run_at = excluded.next_run_at,
               last_run_at = excluded.last_run_at,
               updated_at = excluded.updated_at",
            params![
                a.id,
                a.name,
                a.prompt,
                a.harness_id,
                schedule_json,
                a.minute_of_day as i64,
                a.workspace_mode,
                a.workspace_id,
                a.base_branch,
                a.precheck,
                policy,
                a.missed_run_grace_minutes as i64,
                a.enabled as i32,
                a.next_run_at,
                a.last_run_at,
                a.created_at,
                a.updated_at,
            ],
        )?;
        Ok(())
    }

    pub fn list_automations(&self) -> AppResult<Vec<Automation>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, name, prompt, harness_id, schedule_json, minute_of_day, workspace_mode,
                    workspace_id, base_branch, precheck, missed_run_policy, missed_run_grace_minutes,
                    enabled, next_run_at, last_run_at, created_at, updated_at
             FROM automations ORDER BY created_at DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            let schedule_json: String = row.get(4)?;
            let schedule: AutomationSchedule = serde_json::from_str(&schedule_json)
                .unwrap_or(AutomationSchedule::Custom(schedule_json));
            let policy: MissedRunPolicy =
                serde_json::from_str(&format!("\"{}\"", row.get::<_, String>(10)?))
                    .unwrap_or(MissedRunPolicy::Skip);
            Ok(Automation {
                id: row.get(0)?,
                name: row.get(1)?,
                prompt: row.get(2)?,
                harness_id: row.get(3)?,
                schedule,
                minute_of_day: row.get::<_, i64>(5)?.max(0) as u32,
                workspace_mode: row.get(6)?,
                workspace_id: row.get(7)?,
                base_branch: row.get(8)?,
                precheck: row.get(9)?,
                missed_run_policy: policy,
                missed_run_grace_minutes: row.get::<_, i64>(11)?.max(0) as u32,
                enabled: row.get::<_, i32>(12)? != 0,
                next_run_at: row.get(13)?,
                last_run_at: row.get(14)?,
                created_at: row.get(15)?,
                updated_at: row.get(16)?,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn delete_automation(&self, id: &str) -> AppResult<()> {
        let conn = self.lock_conn()?;
        conn.execute("DELETE FROM automations WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn advance_automation(&self, expected: &Automation, next: i64, attempted: Option<i64>) -> AppResult<bool> {
        let conn = self.lock_conn()?;
        Ok(conn.execute(
            "UPDATE automations SET next_run_at = ?1, last_run_at = COALESCE(?2, last_run_at)
             WHERE id = ?3 AND enabled = 1 AND next_run_at = ?4 AND updated_at = ?5",
            params![next, attempted, expected.id, expected.next_run_at, expected.updated_at],
        )? == 1)
    }

    pub fn record_boot_start(&self, now_ms: i64) -> AppResult<BootStatus> {
        let conn = self.lock_conn()?;
        let window_start = now_ms.saturating_sub(CRASH_WINDOW_MS);
        let recent_unclean: u32 = conn.query_row(
            "SELECT COUNT(*) FROM boot_history WHERE clean = 0 AND started_at >= ?1",
            params![window_start],
            |row| row.get(0),
        )?;

        conn.execute(
            "INSERT INTO boot_history (started_at, clean) VALUES (?1, 0)",
            params![now_ms],
        )?;

        Ok(BootStatus {
            safe_mode: recent_unclean >= CRASH_LOOP_THRESHOLD,
            recent_unclean_boots: recent_unclean,
        })
    }

    pub fn mark_boot_clean(&self) -> AppResult<()> {
        let conn = self.lock_conn()?;
        conn.execute("UPDATE boot_history SET clean = 1 WHERE clean = 0", [])?;
        Ok(())
    }

    pub fn upsert_project(&self, project: &ProjectRecord) -> AppResult<ProjectRecord> {
        let conn = self.lock_conn()?;
        Self::save_project(&conn, project)
    }

    fn save_project(conn: &Connection, project: &ProjectRecord) -> AppResult<ProjectRecord> {
        conn.execute(
            "INSERT INTO projects (id, name, root_path, is_git_repo, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(root_path) DO UPDATE SET
               name = excluded.name,
               is_git_repo = excluded.is_git_repo",
            params![
                project.id,
                project.name,
                project.root_path,
                project.is_git_repo as i32,
                project.created_at,
            ],
        )?;
        let saved = conn.query_row(
            "SELECT id, name, root_path, is_git_repo, created_at FROM projects WHERE root_path = ?1",
            params![project.root_path],
            |row| {
                Ok(ProjectRecord {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    root_path: row.get(2)?,
                    is_git_repo: row.get::<_, i32>(3)? != 0,
                    created_at: row.get(4)?,
                })
            },
        )?;
        Ok(saved)
    }

    pub fn list_projects(&self) -> AppResult<Vec<ProjectRecord>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, name, root_path, is_git_repo, created_at FROM projects ORDER BY created_at ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(ProjectRecord {
                id: row.get(0)?,
                name: row.get(1)?,
                root_path: row.get(2)?,
                is_git_repo: row.get::<_, i32>(3)? != 0,
                created_at: row.get(4)?,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn delete_project(&self, project_id: &str) -> AppResult<()> {
        let conn = self.lock_conn()?;
        conn.execute("DELETE FROM projects WHERE id = ?1", params![project_id])?;
        Ok(())
    }

    pub fn upsert_workspace(&self, ws: &WorkspaceRecord) -> AppResult<WorkspaceRecord> {
        let conn = self.lock_conn()?;
        Self::save_workspace(&conn, ws)
    }

    fn save_workspace(conn: &Connection, ws: &WorkspaceRecord) -> AppResult<WorkspaceRecord> {
        conn.execute(
            "INSERT INTO workspaces (id, project_id, name, path, branch, is_git_repo, is_worktree, shell_profile)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(path) DO UPDATE SET
               project_id = excluded.project_id,
               name = excluded.name,
               branch = excluded.branch,
               is_git_repo = excluded.is_git_repo,
               is_worktree = excluded.is_worktree,
               shell_profile = excluded.shell_profile
             WHERE workspaces.project_id = excluded.project_id OR NOT EXISTS (
                 SELECT 1 FROM workspace_file_roots r JOIN projects p ON p.id = r.project_id
                 WHERE p.id = workspaces.project_id AND p.root_path = workspaces.path
             )",
            params![
                ws.id,
                ws.project_id,
                ws.name,
                ws.path,
                ws.branch,
                ws.is_git_repo as i32,
                ws.is_worktree as i32,
                ws.shell_profile,
            ],
        )?;
        let mut saved = conn.query_row(
            &format!("SELECT {WORKSPACE_COLUMNS} FROM workspaces WHERE path = ?1"),
            params![ws.path],
            read_workspace,
        )?;
        populate_trust(conn, &mut saved)?;
        Ok(saved)
    }

    pub fn workspace_by_id(&self, id: &str) -> AppResult<Option<WorkspaceRecord>> {
        let conn = self.lock_conn()?;
        let mut ws = conn.query_row(
            &format!("SELECT {WORKSPACE_COLUMNS} FROM workspaces WHERE id = ?1"),
            [id],
            read_workspace,
        ).optional()?;
        if let Some(ws) = &mut ws {
            populate_trust(&conn, ws)?;
        }
        Ok(ws)
    }

    pub(crate) fn import_workspace_roots(
        &self,
        source_path: &str,
        roots: Vec<(ProjectRecord, WorkspaceRecord, String, RootSettings)>,
    ) -> AppResult<(Vec<WorkspaceFileRoot>, String)> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM workspace_file_roots WHERE source_path = ?1", [source_path])?;
        let project_paths = registered_paths(&tx, "SELECT id, root_path FROM projects")?;
        let workspace_paths = registered_paths(&tx, "SELECT project_id, path FROM workspaces")?;
        let mut imported = Vec::new();
        let mut first_workspace_id = None;
        for (position, (mut project, mut workspace, label, settings)) in roots.into_iter().enumerate() {
            let path = &workspace.path;
            let project_match = match_path(&project_paths, path);
            let workspace_match = match_path(&workspace_paths, path);
            if let Some(saved_workspace) = workspace_match {
                if project_match.is_none_or(|saved_project| saved_project.owner_id != saved_workspace.owner_id) {
                    return Err(AppError::InvalidInput(format!(
                        "{} is already registered as part of another project", saved_workspace.path
                    )));
                }
            }
            if let Some(saved_project) = project_match {
                // Keep the actual workspace path (and its pane/usage associations) stable.
                let root_path = &workspace_match.unwrap_or(saved_project).path;
                if *root_path != saved_project.path {
                    tx.execute(
                        "UPDATE projects SET root_path = ?1 WHERE id = ?2",
                        params![root_path, saved_project.owner_id],
                    )?;
                }
                project.root_path.clone_from(root_path);
                workspace.path.clone_from(root_path);
            }
            let project = Self::save_project(&tx, &project)?;
            let owner: Option<String> = tx.query_row(
                "SELECT source_path FROM workspace_file_roots WHERE project_id = ?1",
                [&project.id], |row| row.get(0),
            ).optional()?;
            if let Some(owner) = owner {
                return Err(AppError::InvalidInput(format!(
                    "{} already belongs to {owner}", project.root_path
                )));
            }
            let existing: Option<String> = tx.query_row(
                "SELECT id FROM workspaces WHERE path = ?1",
                [&workspace.path], |row| row.get(0),
            ).optional()?;
            let workspace_id = match existing {
                Some(id) => {
                    tx.execute(
                        "UPDATE workspaces SET name = ?1, branch = ?2, is_git_repo = ?3 WHERE id = ?4",
                        params![workspace.name, workspace.branch, workspace.is_git_repo, id],
                    )?;
                    id
                }
                None => {
                    workspace.project_id.clone_from(&project.id);
                    Self::save_workspace(&tx, &workspace)?.id
                }
            };
            if position == 0 {
                first_workspace_id = Some(workspace_id);
            }
            tx.execute(
                "INSERT INTO workspace_file_roots
                 (project_id, source_path, position, label, default_harness, worktree_base_ref)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![project.id, source_path, position as i64, label,
                    settings.default_harness, settings.worktree_base_ref],
            )?;
            imported.push(WorkspaceFileRoot {
                source_path: source_path.to_owned(), project_id: project.id, label, settings,
            });
        }
        let first_workspace_id = first_workspace_id.ok_or_else(|| {
            AppError::InvalidInput("The workspace has no folders".into())
        })?;
        tx.commit()?;
        Ok((imported, first_workspace_id))
    }

    pub(crate) fn list_workspace_file_roots(&self) -> AppResult<Vec<WorkspaceFileRoot>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT source_path, project_id, label, default_harness, worktree_base_ref
             FROM workspace_file_roots ORDER BY source_path, position",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(WorkspaceFileRoot {
                source_path: row.get(0)?,
                project_id: row.get(1)?,
                label: row.get(2)?,
                settings: RootSettings {
                    default_harness: row.get(3)?,
                    worktree_base_ref: row.get(4)?,
                },
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn list_workspaces(&self) -> AppResult<Vec<WorkspaceRecord>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT {WORKSPACE_COLUMNS} FROM workspaces ORDER BY is_worktree ASC, name ASC"
        ))?;
        let mut rows = stmt.query_map([], read_workspace)?.collect::<Result<Vec<_>, _>>()?;
        for ws in &mut rows {
            populate_trust(&conn, ws)?;
        }
        Ok(rows)
    }

    pub fn list_trusted_workspaces(&self) -> AppResult<Vec<TrustedWorkspaceRecord>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT canonical_path, display_path, trusted_at FROM trusted_workspaces ORDER BY display_path",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(TrustedWorkspaceRecord {
                canonical_path: row.get(0)?,
                display_path: row.get(1)?,
                trusted_at: row.get(2)?,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn is_path_trusted(&self, path: &Path) -> AppResult<bool> {
        match canonical_directory(path) {
            Some(path) => self.is_canonical_path_trusted(&path),
            None => Ok(false),
        }
    }

    pub(crate) fn is_canonical_path_trusted(&self, path: &Path) -> AppResult<bool> {
        let conn = self.lock_conn()?;
        is_canonical_path_trusted(&conn, path)
    }

    pub fn trust_path(&self, path: &Path) -> AppResult<()> {
        let canonical = canonical_directory(path).ok_or_else(|| {
            crate::error::AppError::InvalidInput(
                "Cannot trust a workspace whose directory cannot be resolved.".into(),
            )
        })?;
        self.lock_conn()?.execute(
            "INSERT INTO trusted_workspaces (canonical_path, display_path, trusted_at)
             VALUES (?1, ?2, ?3) ON CONFLICT(canonical_path) DO NOTHING",
            params![canonical.to_str(), path.to_str(), chrono::Utc::now().timestamp_millis()],
        )?;
        Ok(())
    }

    pub fn revoke_trusted_path(&self, canonical_path: &str) -> AppResult<()> {
        self.lock_conn()?.execute(
            "DELETE FROM trusted_workspaces WHERE canonical_path = ?1",
            [canonical_path],
        )?;
        Ok(())
    }

    pub(crate) fn revoke_workspace_paths(
        &self,
        path: &str,
        canonical_path: Option<&str>,
    ) -> AppResult<Vec<String>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "DELETE FROM trusted_workspaces
             WHERE canonical_path IN (?1, ?2) OR (display_path = ?1 AND ?2 IS NULL)
             RETURNING canonical_path",
        )?;
        let rows = stmt.query_map(params![path, canonical_path], |row| row.get(0))?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn delete_workspace(&self, workspace_id: &str) -> AppResult<()> {
        let conn = self.lock_conn()?;
        conn.execute("DELETE FROM workspaces WHERE id = ?1", params![workspace_id])?;
        Ok(())
    }

    pub fn save_layout_tree(&self, workspace_id: &str, tree_json: &str) -> AppResult<()> {
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO layout_trees (workspace_id, tree_json) VALUES (?1, ?2)
             ON CONFLICT(workspace_id) DO UPDATE SET tree_json = excluded.tree_json",
            params![workspace_id, tree_json],
        )?;
        Ok(())
    }

    pub fn load_layout_tree(&self, workspace_id: &str) -> AppResult<Option<String>> {
        let conn = self.lock_conn()?;
        let tree = conn
            .query_row(
                "SELECT tree_json FROM layout_trees WHERE workspace_id = ?1",
                params![workspace_id],
                |row| row.get(0),
            )
            .optional()?;
        Ok(tree)
    }

    pub fn upsert_pane(&self, pane: &PaneJournalRecord) -> AppResult<()> {
        let conn = self.lock_conn()?;
        let args_json = serde_json::to_string(&pane.custom_args).unwrap_or_else(|_| "[]".into());
        conn.execute(
            "INSERT INTO panes (id, workspace_id, harness_id, title, pinned, resume_session_id, last_summary, custom_args_json, attention_state, shell_profile)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT(id) DO UPDATE SET
               workspace_id = excluded.workspace_id,
               harness_id = excluded.harness_id,
               title = excluded.title,
               pinned = excluded.pinned,
               resume_session_id = excluded.resume_session_id,
               last_summary = excluded.last_summary,
               custom_args_json = excluded.custom_args_json,
               attention_state = excluded.attention_state,
               shell_profile = excluded.shell_profile",
            params![
                pane.id,
                pane.workspace_id,
                pane.harness_id,
                pane.title,
                pane.pinned as i32,
                pane.resume_session_id,
                pane.last_summary,
                args_json,
                pane.attention_state,
                pane.shell_profile,
            ],
        )?;
        Ok(())
    }

    pub fn replace_pane_resume_session(
        &self,
        pane_id: &str,
        discarded_id: &str,
        replacement_id: Option<&str>,
    ) -> AppResult<()> {
        let conn = self.lock_conn()?;
        conn.execute(
            "UPDATE panes SET resume_session_id = ?1 WHERE id = ?2 AND resume_session_id = ?3",
            params![replacement_id, pane_id, discarded_id],
        )?;
        Ok(())
    }

    pub fn list_panes(&self) -> AppResult<Vec<PaneJournalRecord>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, workspace_id, harness_id, title, pinned, resume_session_id, last_summary, custom_args_json, attention_state, shell_profile
             FROM panes",
        )?;
        let rows = stmt.query_map([], |row| {
            let args_json: String = row.get(7)?;
            let custom_args: Vec<String> = serde_json::from_str(&args_json).unwrap_or_default();
            Ok(PaneJournalRecord {
                id: row.get(0)?,
                workspace_id: row.get(1)?,
                harness_id: row.get(2)?,
                title: row.get(3)?,
                pinned: row.get::<_, i32>(4)? != 0,
                resume_session_id: row.get(5)?,
                last_summary: row.get(6)?,
                custom_args,
                attention_state: row.get(8)?,
                shell_profile: row.get(9)?,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn delete_pane(&self, pane_id: &str) -> AppResult<()> {
        let conn = self.lock_conn()?;
        conn.execute("DELETE FROM panes WHERE id = ?1", params![pane_id])?;
        Ok(())
    }

    pub fn sync_workspace_panes(
        &self,
        workspace_id: &str,
        tree_json: Option<&str>,
        panes: &[PaneJournalRecord],
    ) -> AppResult<()> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;
        match tree_json {
            Some(tree) => {
                tx.execute(
                    "INSERT INTO layout_trees (workspace_id, tree_json) VALUES (?1, ?2)
                     ON CONFLICT(workspace_id) DO UPDATE SET tree_json = excluded.tree_json",
                    params![workspace_id, tree],
                )?;
            }
            None => {
                tx.execute(
                    "DELETE FROM layout_trees WHERE workspace_id = ?1",
                    params![workspace_id],
                )?;
            }
        }
        tx.execute(
            "DELETE FROM panes WHERE workspace_id = ?1",
            params![workspace_id],
        )?;
        for pane in panes {
            let args_json = serde_json::to_string(&pane.custom_args).unwrap_or_else(|_| "[]".into());
            tx.execute(
                "INSERT INTO panes (id, workspace_id, harness_id, title, pinned, resume_session_id, last_summary, custom_args_json, attention_state, shell_profile)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    pane.id,
                    workspace_id,
                    pane.harness_id,
                    pane.title,
                    pane.pinned as i32,
                    pane.resume_session_id,
                    pane.last_summary,
                    args_json,
                    pane.attention_state,
                    pane.shell_profile,
                ],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn upsert_custom_harness(&self, rec: &CustomHarnessRecord) -> AppResult<()> {
        let conn = self.lock_conn()?;
        let args_json = serde_json::to_string(&rec.default_args).unwrap_or_else(|_| "[]".into());
        conn.execute(
            "INSERT INTO custom_harnesses (id, name, command, default_args_json, accent_color, enabled, icon_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(id) DO UPDATE SET
               name = excluded.name,
               command = excluded.command,
               default_args_json = excluded.default_args_json,
               accent_color = excluded.accent_color,
               enabled = excluded.enabled,
               icon_id = excluded.icon_id",
            params![
                rec.id,
                rec.name,
                rec.command,
                args_json,
                rec.accent_color,
                rec.enabled as i32,
                rec.icon_id,
            ],
        )?;
        Ok(())
    }

    pub fn list_custom_harnesses(&self) -> AppResult<Vec<CustomHarnessRecord>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, name, command, default_args_json, accent_color, enabled, icon_id FROM custom_harnesses",
        )?;
        let rows = stmt.query_map([], |row| {
            let args_json: String = row.get(3)?;
            Ok(CustomHarnessRecord {
                id: row.get(0)?,
                name: row.get(1)?,
                command: row.get(2)?,
                default_args: serde_json::from_str(&args_json).unwrap_or_default(),
                accent_color: row.get(4)?,
                enabled: row.get::<_, i32>(5)? != 0,
                icon_id: row.get(6)?,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn delete_custom_harness(&self, id: &str) -> AppResult<()> {
        let conn = self.lock_conn()?;
        conn.execute("DELETE FROM custom_harnesses WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn upsert_session_preset(&self, rec: &SessionPresetRecord) -> AppResult<()> {
        let conn = self.lock_conn()?;
        let args_json = serde_json::to_string(&rec.custom_args).unwrap_or_else(|_| "[]".into());
        conn.execute(
            "INSERT INTO session_presets (id, name, harness_id, custom_args_json, instructions, worktree_mode, accent_color, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)
             ON CONFLICT(id) DO UPDATE SET
               name = excluded.name,
               harness_id = excluded.harness_id,
               custom_args_json = excluded.custom_args_json,
               instructions = excluded.instructions,
               worktree_mode = excluded.worktree_mode,
               accent_color = excluded.accent_color,
               updated_at = excluded.updated_at",
            params![
                rec.id,
                rec.name,
                rec.harness_id,
                args_json,
                rec.instructions,
                rec.worktree_mode,
                rec.accent_color,
                rec.updated_at,
            ],
        )?;
        Ok(())
    }

    pub fn list_session_presets(&self) -> AppResult<Vec<SessionPresetRecord>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, name, harness_id, custom_args_json, instructions, worktree_mode, accent_color, created_at, updated_at
             FROM session_presets ORDER BY updated_at DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            let args_json: String = row.get(3)?;
            Ok(SessionPresetRecord {
                id: row.get(0)?,
                name: row.get(1)?,
                harness_id: row.get(2)?,
                custom_args: serde_json::from_str(&args_json).unwrap_or_default(),
                instructions: row.get(4)?,
                worktree_mode: row.get(5)?,
                accent_color: row.get(6)?,
                created_at: row.get(7)?,
                updated_at: row.get(8)?,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn delete_session_preset(&self, id: &str) -> AppResult<()> {
        let conn = self.lock_conn()?;
        conn.execute("DELETE FROM session_presets WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn upsert_harness_auth_profile(&self, profile: &HarnessAuthProfile) -> AppResult<()> {
        let conn = self.lock_conn()?;
        let extra_json =
            serde_json::to_string(&profile.extra_env).unwrap_or_else(|_| "{}".into());
        conn.execute(
            "INSERT INTO harness_auth_profiles (harness_id, api_key, base_url, extra_env_json, use_custom_env, env_mode)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(harness_id) DO UPDATE SET
               api_key = excluded.api_key,
               base_url = excluded.base_url,
               extra_env_json = excluded.extra_env_json,
               use_custom_env = excluded.use_custom_env,
               env_mode = excluded.env_mode",
            params![
                profile.harness_id,
                profile.api_key,
                profile.base_url,
                extra_json,
                profile.use_custom_env as i32,
                profile.env_mode.as_deref().unwrap_or("inject"),
            ],
        )?;
        Ok(())
    }

    pub fn get_harness_auth_profile(
        &self,
        harness_id: &str,
    ) -> AppResult<Option<HarnessAuthProfile>> {
        let conn = self.lock_conn()?;
        let row = conn
            .query_row(
                "SELECT harness_id, api_key, base_url, extra_env_json, use_custom_env, env_mode
                 FROM harness_auth_profiles WHERE harness_id = ?1",
                params![harness_id],
                |row| {
                    let extra_json: String = row.get(3)?;
                    let extra_env: HashMap<String, String> =
                        serde_json::from_str(&extra_json).unwrap_or_default();
                    Ok(HarnessAuthProfile {
                        harness_id: row.get(0)?,
                        api_key: row.get(1)?,
                        base_url: row.get(2)?,
                        extra_env,
                        use_custom_env: row.get::<_, i32>(4)? != 0,
                        env_mode: row.get(5)?,
                    })
                },
            )
            .optional()?;
        Ok(row)
    }

    pub fn list_harness_auth_profiles(&self) -> AppResult<Vec<HarnessAuthProfile>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT harness_id, api_key, base_url, extra_env_json, use_custom_env, env_mode
             FROM harness_auth_profiles",
        )?;
        let rows = stmt.query_map([], |row| {
            let extra_json: String = row.get(3)?;
            let extra_env: HashMap<String, String> =
                serde_json::from_str(&extra_json).unwrap_or_default();
            Ok(HarnessAuthProfile {
                harness_id: row.get(0)?,
                api_key: row.get(1)?,
                base_url: row.get(2)?,
                extra_env,
                use_custom_env: row.get::<_, i32>(4)? != 0,
                env_mode: row.get(5)?,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn delete_harness_auth_profile(&self, harness_id: &str) -> AppResult<()> {
        let conn = self.lock_conn()?;
        conn.execute(
            "DELETE FROM harness_auth_profiles WHERE harness_id = ?1",
            params![harness_id],
        )?;
        Ok(())
    }
    pub fn upsert_approval_policy(&self, rec: &ApprovalPolicyRecord) -> AppResult<()> {
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO approval_policies (harness_id, enabled, rules_json, updated_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(harness_id) DO UPDATE SET
               enabled = excluded.enabled,
               rules_json = excluded.rules_json,
               updated_at = excluded.updated_at",
            params![rec.harness_id, rec.enabled as i32, rec.rules_json, rec.updated_at],
        )?;
        Ok(())
    }

    pub fn get_approval_policy(&self, harness_id: &str) -> AppResult<Option<ApprovalPolicyRecord>> {
        let conn = self.lock_conn()?;
        conn.query_row(
            "SELECT harness_id, enabled, rules_json, updated_at
             FROM approval_policies WHERE harness_id = ?1",
            params![harness_id],
            |row| {
                Ok(ApprovalPolicyRecord {
                    harness_id: row.get(0)?,
                    enabled: row.get::<_, i32>(1)? != 0,
                    rules_json: row.get(2)?,
                    updated_at: row.get(3)?,
                })
            },
        )
        .optional()
        .map_err(Into::into)
    }

    pub fn list_approval_policies(&self) -> AppResult<Vec<ApprovalPolicyRecord>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT harness_id, enabled, rules_json, updated_at FROM approval_policies
             ORDER BY harness_id",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(ApprovalPolicyRecord {
                harness_id: row.get(0)?,
                enabled: row.get::<_, i32>(1)? != 0,
                rules_json: row.get(2)?,
                updated_at: row.get(3)?,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn record_approval_event(&self, ev: &ApprovalEventRecord) -> AppResult<()> {
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO approval_events (pane_id, harness_id, prompt_preview, action, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                ev.pane_id,
                ev.harness_id,
                ev.prompt_preview,
                ev.action,
                ev.created_at
            ],
        )?;
        Ok(())
    }

    pub fn list_approval_events(&self, limit: i64) -> AppResult<Vec<ApprovalEventRecord>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, pane_id, harness_id, prompt_preview, action, created_at
             FROM approval_events ORDER BY id DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit.max(1)], |row| {
            Ok(ApprovalEventRecord {
                id: row.get(0)?,
                pane_id: row.get(1)?,
                harness_id: row.get(2)?,
                prompt_preview: row.get(3)?,
                action: row.get(4)?,
                created_at: row.get(5)?,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_session_preset_upsert_list_delete_roundtrip() {
        let db = Database::open_in_memory().unwrap();
        let preset = SessionPresetRecord {
            id: String::new(),
            name: "Deep review".to_string(),
            harness_id: "claude".to_string(),
            custom_args: vec!["--model".to_string(), "opus".to_string()],
            instructions: "Review every diff line before finishing".to_string(),
            worktree_mode: "worktree".to_string(),
            accent_color: "#10B981".to_string(),
            created_at: 1_000,
            updated_at: 1_000,
        };
        db.upsert_session_preset(&preset).unwrap();
        let saved = db.list_session_presets().unwrap();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].name, "Deep review");
        assert_eq!(saved[0].custom_args, vec!["--model", "opus"]);
        assert_eq!(saved[0].worktree_mode, "worktree");

        let mut updated = saved[0].clone();
        updated.name = "Renamed".to_string();
        updated.updated_at = 2_000;
        db.upsert_session_preset(&updated).unwrap();
        let after = db.list_session_presets().unwrap();
        assert_eq!(after.len(), 1, "upsert with same id must not duplicate");
        assert_eq!(after[0].name, "Renamed");

        db.delete_session_preset(&updated.id).unwrap();
        assert!(db.list_session_presets().unwrap().is_empty());
    }

    #[test]
    fn test_crash_loop_guard_enters_safe_mode() {
        let db = Database::open_in_memory().unwrap();
        let b1 = db.record_boot_start(1_000).unwrap();
        assert!(!b1.safe_mode);
        let b2 = db.record_boot_start(4_000).unwrap();
        assert!(!b2.safe_mode);
        let b3 = db.record_boot_start(8_000).unwrap();
        assert!(b3.safe_mode);
        assert_eq!(b3.recent_unclean_boots, 2);
    }

    #[test]
    fn test_clean_boot_resets_crash_loop_counter() {
        let db = Database::open_in_memory().unwrap();
        db.record_boot_start(1_000).unwrap();
        db.mark_boot_clean().unwrap();
        let b2 = db.record_boot_start(3_000).unwrap();
        assert!(!b2.safe_mode);
        assert_eq!(b2.recent_unclean_boots, 0);
    }

    #[test]
    fn test_workspace_layout_and_pane_roundtrip() {
        let db = Database::open_in_memory().unwrap();
        let proj = ProjectRecord {
            id: "proj-1".into(),
            name: "cogmint".into(),
            root_path: "/repos/cogmint".into(),
            is_git_repo: true,
            created_at: 100,
        };
        db.upsert_project(&proj).unwrap();

        let ws = WorkspaceRecord {
            id: "ws-1".into(),
            project_id: "proj-1".into(),
            name: "feat/pty".into(),
            path: "/repos/cogmint-wt-pty".into(),
            branch: Some("feat/pty".into()),
            is_git_repo: true,
            is_worktree: true,
            shell_profile: Some("pwsh".into()),
            trusted: false,
        };
        db.upsert_workspace(&ws).unwrap();

        let pane = PaneJournalRecord {
            id: "pane-1".into(),
            workspace_id: "ws-1".into(),
            harness_id: "claude".into(),
            title: "Claude Code".into(),
            pinned: true,
            resume_session_id: Some("sess-abc".into()),
            last_summary: Some("Refactored PTY".into()),
            custom_args: vec!["--verbose".into()],
            attention_state: None,
            shell_profile: Some("wsl:Ubuntu".into()),
        };
        db.upsert_pane(&pane).unwrap();
        db.save_layout_tree("ws-1", r#"{"type":"leaf","id":"l1","paneIds":["pane-1"]}"#)
            .unwrap();

        assert_eq!(db.list_projects().unwrap(), vec![proj]);
        assert_eq!(db.list_workspaces().unwrap(), vec![ws]);
        assert_eq!(db.list_panes().unwrap(), vec![pane]);
        assert_eq!(
            db.load_layout_tree("ws-1").unwrap().as_deref(),
            Some(r#"{"type":"leaf","id":"l1","paneIds":["pane-1"]}"#)
        );

        db.replace_pane_resume_session("pane-1", "sess-abc", Some("replacement"))
            .unwrap();
        db.replace_pane_resume_session("pane-1", "sess-abc", None)
            .unwrap();
        assert_eq!(
            db.list_panes().unwrap()[0].resume_session_id.as_deref(),
            Some("replacement")
        );
        db.replace_pane_resume_session("pane-1", "replacement", None)
            .unwrap();
        assert_eq!(db.list_panes().unwrap()[0].resume_session_id, None);

        let mut panes = db.list_panes().unwrap();
        for state in ["working", "needs_attention", "orphaned"] {
            panes[0].attention_state = Some(state.into());
            db.sync_workspace_panes("ws-1", None, &panes).unwrap();
            let restored = db.list_panes().unwrap();
            assert_eq!(restored, panes);
            assert_eq!(serde_json::to_value(&restored[0]).unwrap()["attentionState"], state);
        }
        for (profile, expected) in [
            (Some("wsl:Ubuntu".into()), Some("wsl:Ubuntu")),
            (Some(String::new()), Some("")),
            (None, None),
        ] {
            panes[0].shell_profile = profile;
            db.sync_workspace_panes("ws-1", None, &panes).unwrap();
            let restored = db.list_panes().unwrap();
            assert_eq!(restored, panes);
            assert_eq!(
                serde_json::to_value(&restored[0]).unwrap().get("shellProfile").and_then(|value| value.as_str()),
                expected
            );
        }
    }

    #[test]
    fn test_re_registering_same_project_path_returns_existing_id() {
        let db = Database::open_in_memory().unwrap();
        let first = db
            .upsert_project(&ProjectRecord {
                id: "id-1".into(),
                name: "cogmint".into(),
                root_path: "/repos/cogmint".into(),
                is_git_repo: true,
                created_at: 100,
            })
            .unwrap();
        let second = db
            .upsert_project(&ProjectRecord {
                id: "id-2-new-uuid".into(),
                name: "cogmint".into(),
                root_path: "/repos/cogmint".into(),
                is_git_repo: true,
                created_at: 200,
            })
            .unwrap();
        assert_eq!(first.id, second.id);
        assert_eq!(db.list_projects().unwrap().len(), 1);
    }
}
