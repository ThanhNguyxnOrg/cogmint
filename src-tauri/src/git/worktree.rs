use crate::error::{AppError, AppResult};
use crate::git::git_command;
use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeInfo {
    pub path: String,
    pub branch: Option<String>,
    pub head_sha: Option<String>,
    pub is_main: bool,
    pub is_prunable: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateWorktreeRequest {
    pub repo_root: String,
    pub branch: String,
    pub base_ref: Option<String>,
    pub target_dir: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeRecoveryReport {
    pub branch_exists: bool,
    pub dir_exists: bool,
    pub registered: bool,
    pub message: String,
}

pub fn list_worktrees(repo_root: &Path) -> AppResult<Vec<WorktreeInfo>> {
    let out = git_command(repo_root, &["worktree", "list", "--porcelain"])?;
    let mut results = Vec::new();
    let mut cur_path: Option<String> = None;
    let mut cur_head: Option<String> = None;
    let mut cur_branch: Option<String> = None;
    let mut cur_prunable = false;

    let flush = |results: &mut Vec<WorktreeInfo>,
                 cur_path: &mut Option<String>,
                 cur_head: &mut Option<String>,
                 cur_branch: &mut Option<String>,
                 cur_prunable: &mut bool| {
        if let Some(path) = cur_path.take() {
            let is_main = results.is_empty();
            results.push(WorktreeInfo {
                path,
                branch: cur_branch.take(),
                head_sha: cur_head.take(),
                is_main,
                is_prunable: *cur_prunable,
            });
            *cur_prunable = false;
        }
    };

    for line in out.lines() {
        if line.trim().is_empty() {
            flush(
                &mut results,
                &mut cur_path,
                &mut cur_head,
                &mut cur_branch,
                &mut cur_prunable,
            );
            continue;
        }
        if let Some(p) = line.strip_prefix("worktree ") {
            cur_path = Some(p.trim().to_string());
        } else if let Some(h) = line.strip_prefix("HEAD ") {
            cur_head = Some(h.trim().to_string());
        } else if let Some(b) = line.strip_prefix("branch ") {
            let trimmed = b.trim();
            let short = trimmed.strip_prefix("refs/heads/").unwrap_or(trimmed);
            cur_branch = Some(short.to_string());
        } else if line.starts_with("prunable") {
            cur_prunable = true;
        }
    }
    flush(
        &mut results,
        &mut cur_path,
        &mut cur_head,
        &mut cur_branch,
        &mut cur_prunable,
    );

    Ok(results)
}

fn branch_exists(repo_root: &Path, branch: &str) -> bool {
    git_command(
        repo_root,
        &["show-ref", "--verify", "--quiet", &format!("refs/heads/{branch}")],
    )
    .is_ok()
}

fn default_worktree_dir(repo_root: &Path, branch: &str) -> PathBuf {
    let safe_branch: String = branch
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' })
        .collect();
    let mut repo_name = repo_root
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("repo");
    if branch.starts_with("cogmint-preset-") {
        while let Some((prefix, _)) = repo_name.rsplit_once("-wt-cogmint-preset-")
            .filter(|(prefix, suffix)| !prefix.is_empty() && uuid::Uuid::parse_str(suffix).is_ok())
        {
            repo_name = prefix;
        }
    }
    let parent = repo_root.parent().unwrap_or(repo_root);
    parent.join(format!("{repo_name}-wt-{safe_branch}"))
}

pub fn create_worktree(
    req: &CreateWorktreeRequest,
) -> Result<WorktreeInfo, (AppError, WorktreeRecoveryReport)> {
    let repo_root = Path::new(&req.repo_root);
    let branch = req.branch.trim();
    if branch.is_empty()
        || branch.starts_with('-')
        || branch.contains("..")
        || branch.contains(' ')
    {
        let report = WorktreeRecoveryReport {
            branch_exists: false,
            dir_exists: false,
            registered: false,
            message: "Branch name is invalid".into(),
        };
        return Err((AppError::InvalidInput("Invalid branch name".into()), report));
    }
    if let Some(base) = req.base_ref.as_deref() {
        if base.trim().starts_with('-') {
            let report = WorktreeRecoveryReport {
                branch_exists: false,
                dir_exists: false,
                registered: false,
                message: "Base ref cannot start with '-'".into(),
            };
            return Err((AppError::InvalidInput("Invalid base ref".into()), report));
        }
    }

    let target = req
        .target_dir
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| default_worktree_dir(repo_root, branch));

    // Never overwrite or auto-delete an existing directory
    if target.exists() {
        let registered = list_worktrees(repo_root)
            .unwrap_or_default()
            .iter()
            .any(|w| Path::new(&w.path) == target);
        let report = WorktreeRecoveryReport {
            branch_exists: branch_exists(repo_root, branch),
            dir_exists: true,
            registered,
            message: format!(
                "Target directory '{}' already exists. Inspect or choose another path; COGMINT will not auto-delete it.",
                target.display()
            ),
        };
        return Err((AppError::Git(report.message.clone()), report));
    }

    let target_str = target.to_string_lossy().to_string();
    let has_branch = branch_exists(repo_root, branch);
    let mut args = vec!["worktree", "add"];
    if has_branch {
        args.push(&target_str);
        args.push(branch);
    } else {
        args.push("-b");
        args.push(branch);
        args.push(&target_str);
        if let Some(base) = req.base_ref.as_deref().filter(|s| !s.trim().is_empty()) {
            args.push(base);
        }
    }

    if let Err(err) = git_command(repo_root, &args) {
        let registered = list_worktrees(repo_root)
            .unwrap_or_default()
            .iter()
            .any(|w| Path::new(&w.path) == target);
        let report = WorktreeRecoveryReport {
            branch_exists: branch_exists(repo_root, branch),
            dir_exists: target.exists(),
            registered,
            message: format!(
                "Worktree creation failed ({err}). Inspect state before retrying; no files were deleted."
            ),
        };
        return Err((err, report));
    }

    let _ = copy_worktree_includes(repo_root, &target);

    let head_sha = git_command(&target, &["rev-parse", "HEAD"])
        .ok()
        .map(|s| s.trim().to_string());

    Ok(WorktreeInfo {
        path: target_str,
        branch: Some(branch.to_string()),
        head_sha,
        is_main: false,
        is_prunable: false,
    })
}

pub fn remove_worktree(repo_root: &Path, worktree_path: &Path, force: bool) -> AppResult<()> {
    let wt_str = worktree_path.to_string_lossy().to_string();
    let mut args = vec!["worktree", "remove"];
    if force {
        args.push("--force");
    }
    args.push(&wt_str);
    git_command(repo_root, &args)?;
    Ok(())
}

/// Copies files listed in `<repo_root>/.worktreeinclude` into the new worktree.
/// How one `.worktreeinclude` entry should be materialized in the new worktree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IncludeMode {
    /// Physical copy (default — backwards compatible with v1 lists).
    Copy,
    /// Symlink to the repo copy (near-zero cost for node_modules/target).
    Symlink,
}

/// One parsed `.worktreeinclude` line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncludeEntry {
    pub rel: String,
    pub mode: IncludeMode,
}

const MAX_INCLUDES: usize = 200;

/// Parses `.worktreeinclude` content. Line format: `<path> [copy|symlink]`.
/// `#` comments, blank lines and over-long lists are handled; every entry is
/// validated (relative, no `..`) so a hostile
/// file cannot escape the repo or the worktree.
pub fn parse_worktree_includes(content: &str) -> AppResult<Vec<IncludeEntry>> {
    let mut out = Vec::new();
    for raw in content.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let path = parts.next().unwrap_or_default();
        let mode = match parts.next() {
            None => IncludeMode::Copy,
            Some("copy") => IncludeMode::Copy,
            Some("symlink") => IncludeMode::Symlink,
            Some(other) => {
                return Err(AppError::InvalidInput(format!(
                    "Unknown .worktreeinclude mode '{other}' (expected 'copy' or 'symlink') for '{path}'"
                )))
            }
        };
        validate_include_name(path)?;
        if out.len() >= MAX_INCLUDES {
            return Err(AppError::InvalidInput(format!(
                ".worktreeinclude has more than {MAX_INCLUDES} entries"
            )));
        }
        out.push(IncludeEntry {
            rel: path.to_string(),
            mode,
        });
    }
    Ok(out)
}

fn validate_include_name(name: &str) -> AppResult<()> {
    if name.is_empty() || name.len() > 512 {
        return Err(AppError::InvalidInput(format!(
            "Invalid .worktreeinclude entry: '{name}'"
        )));
    }
    if name.contains('\0') {
        return Err(AppError::InvalidInput(
            "NUL byte in .worktreeinclude entry".into(),
        ));
    }
    let rel = Path::new(name);
    if rel.is_absolute()
        || rel.components().any(|c| {
            matches!(
                c,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
    {
        return Err(AppError::InvalidInput(format!(
            "Path traversal or absolute path not allowed in .worktreeinclude: '{name}'"
        )));
    }
    Ok(())
}

/// Materializes `.worktreeinclude` into a fresh worktree.
/// Returns one line per applied entry, e.g. `node_modules -> symlink` or
/// `.env -> copied`, so the caller can show exactly what happened.
pub fn copy_worktree_includes(repo_root: &Path, worktree_path: &Path) -> AppResult<Vec<String>> {
    let include_file = repo_root.join(".worktreeinclude");
    if !include_file.exists() {
        return Ok(Vec::new());
    }
    let content = std::fs::read_to_string(&include_file)?;
    let entries = parse_worktree_includes(&content)?;
    let canon_root = std::fs::canonicalize(repo_root)?;
    let mut applied = Vec::new();

    for entry in &entries {
        let rel = Path::new(&entry.rel);
        let src = repo_root.join(rel);
        if !src.exists() {
            continue;
        }
        let canon_src = std::fs::canonicalize(&src)?;
        if !canon_src.starts_with(&canon_root) {
            return Err(AppError::InvalidInput(format!(
                "Symlink escapes repository root in .worktreeinclude: '{}'",
                entry.rel
            )));
        }
        if !(canon_src.is_file() || entry.mode == IncludeMode::Symlink && canon_src.is_dir()) {
            continue;
        }

        std::fs::create_dir_all(worktree_path)?;
        let canonical_worktree = std::fs::canonicalize(worktree_path)?;
        let dst = worktree_path.join(rel);
        if let Some(parent) = dst.parent() {
            create_include_dirs(worktree_path, parent)?;
            if !std::fs::canonicalize(parent)?.starts_with(canonical_worktree) {
                return Err(AppError::InvalidInput(format!(
                    "Destination escapes the worktree: '{}'", entry.rel
                )));
            }
        }
        match entry.mode {
            IncludeMode::Copy => {
                copy_include_file(&canon_src, &dst)?;
                applied.push(format!("{} -> copied", entry.rel));
            }
            IncludeMode::Symlink => {
                #[cfg(unix)]
                {
                    // Relative target keeps the worktree movable.
                    let from_dir = dst.parent().unwrap_or(worktree_path);
                    let rel_target = relative_path(&std::fs::canonicalize(from_dir)?, &canon_src);
                    match std::fs::remove_file(&dst) {
                        Ok(()) => {}
                        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                        Err(err) => return Err(err.into()),
                    }
                    std::os::unix::fs::symlink(rel_target, &dst)?;
                    applied.push(format!("{} -> symlinked", entry.rel));
                }
                #[cfg(not(unix))]
                {
                    copy_include_fallback(&canon_src, &dst)?;
                    applied.push(format!("{} -> copied (symlink unsupported)", entry.rel));
                }
            }
        }
    }

    Ok(applied)
}

fn create_include_dirs(root: &Path, dir: &Path) -> AppResult<()> {
    let mut path = root.to_path_buf();
    let relative = dir
        .strip_prefix(root)
        .map_err(|err| AppError::InvalidInput(err.to_string()))?;
    for part in relative.components() {
        path.push(part.as_os_str());
        match std::fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => {}
            Ok(_) => return Err(AppError::InvalidInput(format!(
                "Not a regular worktree directory: '{}'", path.display()
            ))),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => std::fs::create_dir(&path)?,
            Err(err) => return Err(err.into()),
        }
    }
    Ok(())
}

fn copy_include_file(src: &Path, dst: &Path) -> AppResult<()> {
    if std::fs::symlink_metadata(dst).is_ok_and(|meta| meta.file_type().is_symlink()) {
        return Err(AppError::InvalidInput(format!(
            "Cannot copy over a worktree symlink: '{}'", dst.display()
        )));
    }
    std::fs::copy(src, dst)?;
    Ok(())
}

#[cfg(not(unix))]
fn copy_include_fallback(src: &Path, dst: &Path) -> AppResult<()> {
    if src.is_file() {
        return copy_include_file(src, dst);
    }
    std::fs::create_dir(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if !kind.is_symlink() && (kind.is_dir() || kind.is_file()) {
            copy_include_fallback(&entry.path(), &dst.join(entry.file_name()))?;
        }
    }
    Ok(())
}

/// Relative path from directory `from_dir` to file `to` (both canonical),
/// e.g. `/tmp/wt/sub` -> `/tmp/repo/sub/big.bin` gives `../../repo/sub/big.bin`.
#[cfg(unix)]
fn relative_path(from_dir: &Path, to: &Path) -> std::path::PathBuf {
    let from: Vec<_> = from_dir.components().collect();
    let to: Vec<_> = to.components().collect();
    let mut i = 0;
    while i < from.len() && i < to.len() && from[i] == to[i] {
        i += 1;
    }
    let mut out = std::path::PathBuf::new();
    for _ in i..from.len() {
        out.push("..");
    }
    for c in &to[i..] {
        out.push(c.as_os_str());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::is_git_repo;

    fn init_temp_repo() -> tempfile::TempDir {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path();
        git_command(p, &["init", "-b", "main"]).unwrap();
        git_command(p, &["config", "user.email", "test@cogmint.dev"]).unwrap();
        git_command(p, &["config", "user.name", "COGMINT Test"]).unwrap();
        std::fs::write(p.join("README.md"), "# Test\n").unwrap();
        git_command(p, &["add", "."]).unwrap();
        git_command(p, &["commit", "-m", "init"]).unwrap();
        tmp
    }

    #[test]
    fn preset_worktree_name_does_not_inherit_generated_suffixes() {
        let repo = Path::new("projects").join("cogmint");
        let parent = repo.parent().unwrap();
        let branch = "cogmint-preset-aaaaaaaa-aaaa-4aaa-aaaa-aaaaaaaaaaaa";
        let previous = parent.join(concat!(
            "cogmint-wt-cogmint-preset-bbbbbbbb-bbbb-4bbb-bbbb-bbbbbbbbbbbb",
            "-wt-cogmint-preset-cccccccc-cccc-4ccc-cccc-cccccccccccc",
        ));
        assert_eq!(default_worktree_dir(&previous, branch), default_worktree_dir(&repo, branch));
    }

    #[test]
    fn test_create_list_and_remove_worktree_in_temp_git_repo() {
        let repo = init_temp_repo();
        let wt_parent = tempfile::tempdir().unwrap();
        let wt_dir = wt_parent.path().join("wt-feat-test");

        let info = create_worktree(&CreateWorktreeRequest {
            repo_root: repo.path().to_string_lossy().to_string(),
            branch: "feat/test".into(),
            base_ref: None,
            target_dir: Some(wt_dir.to_string_lossy().to_string()),
        })
        .unwrap();
        assert_eq!(info.branch.as_deref(), Some("feat/test"));
        assert_eq!(list_worktrees(repo.path()).unwrap().len(), 2);

        remove_worktree(repo.path(), &wt_dir, false).unwrap();
        assert_eq!(list_worktrees(repo.path()).unwrap().len(), 1);
    }

    #[test]
    fn test_worktreeinclude_copies_valid_files_and_rejects_path_traversal() {
        let repo = init_temp_repo();
        let wt_dir = tempfile::tempdir().unwrap();
        std::fs::write(repo.path().join(".env.local"), "SECRET=1\n").unwrap();
        std::fs::write(repo.path().join(".worktreeinclude"), ".env.local\n").unwrap();

        let copied = copy_worktree_includes(repo.path(), wt_dir.path()).unwrap();
        assert_eq!(copied, vec![".env.local -> copied"]);
        assert_eq!(
            std::fs::read_to_string(wt_dir.path().join(".env.local")).unwrap(),
            "SECRET=1\n"
        );

        std::fs::write(repo.path().join(".worktreeinclude"), "../outside.txt\n").unwrap();
        let err = copy_worktree_includes(repo.path(), wt_dir.path()).unwrap_err();
        assert!(matches!(err, AppError::InvalidInput(_)));
    }

    #[test]
    fn test_create_worktree_existing_dir_returns_recovery_report_without_deleting_dir() {
        let repo = init_temp_repo();
        let existing = tempfile::tempdir().unwrap();
        let sentinel = existing.path().join("keep-me.txt");
        std::fs::write(&sentinel, "important").unwrap();

        let (_, report) = create_worktree(&CreateWorktreeRequest {
            repo_root: repo.path().to_string_lossy().to_string(),
            branch: "feat/existing".into(),
            base_ref: None,
            target_dir: Some(existing.path().to_string_lossy().to_string()),
        })
        .unwrap_err();

        assert!(report.dir_exists);
        assert!(sentinel.exists(), "existing directory must never be deleted");
    }

    #[test]
    fn test_non_git_directory_probe_returns_false_cleanly() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(!is_git_repo(tmp.path()));
    }
}

#[cfg(test)]
mod include_tests {
    use super::*;

    #[test]
    fn parse_modes_default_to_copy() {
        let entries = parse_worktree_includes("# comment\n.env\nnode_modules symlink\ntarget/ copy").unwrap();
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].mode, IncludeMode::Copy);
        assert_eq!(entries[1].mode, IncludeMode::Symlink);
        assert_eq!(entries[2].mode, IncludeMode::Copy);
    }

    #[test]
    fn parse_rejects_traversal_absolute_and_bad_mode() {
        assert!(parse_worktree_includes("../evil").is_err());
        assert!(parse_worktree_includes("/etc/passwd").is_err());
        assert!(parse_worktree_includes("file hardlink").is_err());
        // NUL rejected
        assert!(parse_worktree_includes("a\0b").is_err());
    }

    #[test]
    fn copy_and_symlink_materialize() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("repo");
        let wt = tmp.path().join("wt");
        std::fs::create_dir_all(repo.join("sub")).unwrap();
        std::fs::create_dir_all(&wt).unwrap();
        std::fs::write(repo.join("sub/.env"), "SECRET=1\n").unwrap();
        std::fs::write(repo.join("sub/big.bin"), vec![0u8; 8]).unwrap();
        std::fs::create_dir_all(repo.join("node_modules/package")).unwrap();
        std::fs::write(repo.join("node_modules/package/index.js"), "module").unwrap();
        std::fs::write(
            repo.join(".worktreeinclude"),
            "sub/.env\nsub/big.bin symlink\nnode_modules symlink\n",
        ).unwrap();

        let applied = copy_worktree_includes(&repo, &wt).unwrap();
        let mode = if cfg!(unix) { "symlinked" } else { "copied (symlink unsupported)" };
        assert_eq!(applied, [
            "sub/.env -> copied".to_string(),
            format!("sub/big.bin -> {mode}"),
            format!("node_modules -> {mode}"),
        ]);
        // copied file is a real file with the same bytes
        let copied = std::fs::read(wt.join("sub/.env")).unwrap();
        assert_eq!(copied, b"SECRET=1\n");
        assert!(wt.join("sub/.env").is_file());
        assert!(!std::fs::symlink_metadata(wt.join("sub/.env")).unwrap().file_type().is_symlink());
        // symlinked file follows back to the repo copy
        let meta = std::fs::symlink_metadata(wt.join("sub/big.bin")).unwrap();
        assert_eq!(meta.file_type().is_symlink(), cfg!(unix));
        assert_eq!(std::fs::read(wt.join("sub/big.bin")).unwrap(), vec![0u8; 8]);
        let dependencies = wt.join("node_modules");
        let meta = std::fs::symlink_metadata(&dependencies).unwrap();
        assert_eq!(meta.file_type().is_symlink(), cfg!(unix));
        assert_eq!(std::fs::read(dependencies.join("package/index.js")).unwrap(), b"module");
    }

    #[test]
    fn missing_entries_are_skipped_not_errors() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::write(repo.join(".worktreeinclude"), "nope.bin symlink\n").unwrap();
        assert!(copy_worktree_includes(&repo, &tmp.path().join("wt")).unwrap().is_empty());
    }

    #[test]
    fn over_200_entries_rejected() {
        let many = (0..201).map(|i| format!("f{i}")).collect::<Vec<_>>().join("\n");
        assert!(parse_worktree_includes(&many).is_err());
    }
}
