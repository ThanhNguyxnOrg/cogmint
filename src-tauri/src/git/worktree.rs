use crate::error::{AppError, AppResult};
use crate::git::{git_command, git_discovery};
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
    let out = git_discovery(repo_root, &["worktree", "list", "--porcelain"])?;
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
        .map(|path| repo_root.join(path))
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

    if let Err(err) = copy_worktree_includes(repo_root, &target) {
        eprintln!("Could not read worktree includes for '{target_str}': {err}");
    }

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
        let (path, mode) = match line.rsplit_once(char::is_whitespace) {
            Some((path, "copy")) => (path.trim_end(), IncludeMode::Copy),
            Some((path, "symlink")) => (path.trim_end(), IncludeMode::Symlink),
            _ => (line, IncludeMode::Copy),
        };
        validate_include_name(path)?;
        if out.len() >= MAX_INCLUDES {
            return Err(AppError::InvalidInput(format!(
                ".worktreeinclude has more than {MAX_INCLUDES} entries"
            )));
        }
        out.push(IncludeEntry {
            rel: Path::new(path).components().filter_map(|part| match part {
                Component::Normal(name) => name.to_str(),
                _ => None,
            }).collect::<Vec<_>>().join("/"),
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
    if name.chars().any(char::is_control) {
        return Err(AppError::InvalidInput(
            "Control character in .worktreeinclude entry".into(),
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
    if !rel.components().any(|c| matches!(c, Component::Normal(_)))
        || rel.components().any(|c| match c {
            Component::Normal(part) => {
                let part = part.to_string_lossy();
                let base = part.trim_end_matches(['.', ' ']);
                base.eq_ignore_ascii_case(".git")
                    || cfg!(windows) && (base.eq_ignore_ascii_case("git~1") || part.contains(':'))
            }
            _ => false,
        })
    {
        return Err(AppError::InvalidInput(format!("Reserved .worktreeinclude path: '{name}'")));
    }
    Ok(())
}

/// Materializes `.worktreeinclude` into a fresh worktree.
/// Returns one line per applied entry, e.g. `node_modules -> symlink` or
/// `.env -> copied`, so the caller can show exactly what happened.
pub fn copy_worktree_includes(repo_root: &Path, worktree_path: &Path) -> AppResult<Vec<String>> {
    let original_root = list_worktrees(repo_root).ok()
        .and_then(|worktrees| worktrees.into_iter().find(|tree| tree.is_main))
        .and_then(|tree| std::fs::canonicalize(tree.path).ok());
    let mut include_file = repo_root.join(".worktreeinclude");
    if !include_file.exists() {
        if let Some(root) = &original_root {
            include_file = root.join(".worktreeinclude");
        }
    }
    if !include_file.exists() {
        return Ok(Vec::new());
    }
    let content = std::fs::read_to_string(&include_file)?;
    let entries = parse_worktree_includes(&content)?;
    let canon_root = std::fs::canonicalize(repo_root)?;
    let mut applied = Vec::new();

    for entry in &entries {
        match materialize_include(entry, repo_root, &canon_root, original_root.as_deref(), worktree_path) {
            Ok(Some(result)) => applied.push(result),
            Ok(None) => {}
            Err(err) => eprintln!("Could not apply worktree include '{}': {err}", entry.rel),
        }
    }
    Ok(applied)
}

#[cfg(unix)]
fn is_materialized_include(dir: &Path, original: &Path) -> bool {
    let Ok(mut children) = std::fs::read_dir(dir).map(|entries| entries.peekable()) else {
        return false;
    };
    children.peek().is_some() && children.all(|child| {
        let Ok(child) = child else { return false };
        let Ok(target) = std::fs::read_link(child.path()) else { return false };
        let target = dir.join(target);
        target.file_name() == Some(child.file_name().as_os_str())
            && target.parent().and_then(|parent| parent.canonicalize().ok()).as_deref()
                == Some(original)
    })
}

fn materialize_include(
    entry: &IncludeEntry,
    repo_root: &Path,
    canon_root: &Path,
    original_root: Option<&Path>,
    worktree_path: &Path,
) -> AppResult<Option<String>> {
    let rel = Path::new(&entry.rel);
    let mut src = repo_root.join(rel);
    if !src.exists() && std::fs::symlink_metadata(&src).is_err() {
        if let Some(root) = original_root {
            src = root.join(rel);
        }
    }
    if !src.exists() {
        return Ok(None);
    }
    let canon_src = std::fs::canonicalize(&src)?;
    #[cfg(unix)]
    let canon_src = if entry.mode == IncludeMode::Symlink && canon_src.is_dir() {
        original_root.filter(|root| *root != canon_root)
            .and_then(|root| root.join(rel).canonicalize().ok().filter(|path| path.starts_with(root)))
            .filter(|original| *original != canon_src && is_materialized_include(&canon_src, original))
            .unwrap_or(canon_src)
    } else {
        canon_src
    };
    let inherited = original_root.is_some_and(|root| {
        (entry.mode == IncludeMode::Symlink || src == root.join(rel))
            && root.join(rel).canonicalize().is_ok_and(|path| path == canon_src && path.starts_with(root))
    });
    if !canon_src.starts_with(canon_root) && !inherited {
        return Err(AppError::InvalidInput(format!(
            "Symlink escapes repository root in .worktreeinclude: '{}'",
            entry.rel
        )));
    }
    if !(canon_src.is_file() || entry.mode == IncludeMode::Symlink && canon_src.is_dir()) {
        return Ok(None);
    }

    std::fs::create_dir_all(worktree_path)?;
    let canonical_worktree = std::fs::canonicalize(worktree_path)?;
    let source_root = if canon_src.starts_with(canon_root) {
        canon_root
    } else {
        original_root.expect("validated original worktree")
    };
    if canon_src.starts_with(&canonical_worktree) || canonical_worktree.starts_with(&canon_src) {
        return Err(AppError::InvalidInput(format!("Include points into destination: '{}'", entry.rel)));
    }
    let source_rel = canon_src.strip_prefix(source_root).expect("validated source");
    validate_include_name(&source_rel.to_string_lossy())?;
    let dst = worktree_path.join(rel);
    if entry.mode == IncludeMode::Symlink && std::fs::symlink_metadata(&dst).is_ok() {
        eprintln!("Skipping worktree include '{}': destination already exists", entry.rel);
        return Ok(None);
    }
    if let Some(parent) = dst.parent() {
        create_include_dirs(worktree_path, parent)?;
        if !std::fs::canonicalize(parent)?.starts_with(&canonical_worktree) {
            return Err(AppError::InvalidInput(format!(
                "Destination escapes the worktree: '{}'", entry.rel
            )));
        }
    }
    if std::fs::symlink_metadata(&dst).is_ok_and(|meta| meta.file_type().is_symlink()) {
        return Ok(None);
    }
    match entry.mode {
        IncludeMode::Copy => {
            copy_include_file(&canon_src, &dst)?;
            Ok(Some(format!("{} -> copied", entry.rel)))
        }
        IncludeMode::Symlink => {
            #[cfg(unix)]
            {
                // Relative target keeps the worktree movable.
                let from_dir = dst.parent().unwrap_or(worktree_path);
                let rel_target = relative_path(&std::fs::canonicalize(from_dir)?, &canon_src);
                let ignore_path = if canon_src.is_dir() { format!("{}/", entry.rel) } else { entry.rel.clone() };
                if crate::git::is_git_repo(worktree_path)
                    && git_command(worktree_path, &["check-ignore", "-q", "--", &ignore_path]).is_err() {
                    eprintln!("Skipping worktree include '{}': destination would not be ignored", entry.rel);
                    return Ok(None);
                }
                if canon_src.is_dir() {
                    std::fs::create_dir(&dst)?;
                    let canonical_dst = dst.canonicalize()?;
                    for child in std::fs::read_dir(&canon_src)? {
                        let child = child?;
                        validate_include_name(&child.file_name().to_string_lossy())?;
                        let child_path = child.path();
                        let target_path = match child_path.canonicalize() {
                            Ok(path) => path,
                            Err(err) => {
                                eprintln!("Skipping child '{}' in worktree include '{}': {err}", child.file_name().to_string_lossy(), entry.rel);
                                continue;
                            }
                        };
                        if !target_path.starts_with(canon_root)
                            && !original_root.is_some_and(|root| target_path.starts_with(root))
                            || target_path.starts_with(&canonical_worktree)
                        {
                            eprintln!("Skipping child outside the checkout in worktree include '{}'", entry.rel);
                            continue;
                        }
                        let target_root = original_root.filter(|root| target_path.starts_with(root))
                            .unwrap_or(canon_root);
                        validate_include_name(&target_path.strip_prefix(target_root).expect("validated child").to_string_lossy())?;
                        let target = relative_path(&canonical_dst, &child_path);
                        std::os::unix::fs::symlink(target, dst.join(child.file_name()))?;
                    }
                } else {
                    std::os::unix::fs::symlink(rel_target, &dst)?;
                }
                Ok(Some(format!("{} -> symlinked", entry.rel)))
            }
            #[cfg(not(unix))]
            {
                copy_include_fallback(&canon_src, &dst)?;
                Ok(Some(format!("{} -> copied (symlink unsupported)", entry.rel)))
            }
        }
    }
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

    #[cfg(unix)]
    #[test]
    fn nested_worktree_inherits_directory_links_and_keeps_them_ignored() {
        let repo = init_temp_repo();
        let parent = tempfile::tempdir().unwrap();
        std::fs::create_dir(repo.path().join("dependencies")).unwrap();
        std::fs::write(repo.path().join("dependencies/package"), "package").unwrap();
        std::os::unix::fs::symlink("package", repo.path().join("dependencies/.bin")).unwrap();
        std::os::unix::fs::symlink("missing", repo.path().join("dependencies/.dangling")).unwrap();
        std::fs::create_dir(repo.path().join("shareable")).unwrap();
        std::fs::write(repo.path().join("shareable/package"), "shareable").unwrap();
        std::fs::write(repo.path().join(".gitignore"), "dependencies/\n/shareable\n").unwrap();
        std::fs::write(repo.path().join(".worktreeinclude"), "./dependencies symlink\nshareable symlink\n").unwrap();
        git_command(repo.path(), &["add", ".gitignore"]).unwrap();
        git_command(repo.path(), &["commit", "-m", "configure includes"]).unwrap();
        let first = parent.path().join("first");
        let second = parent.path().join("second");
        for (source, target, branch) in [(repo.path(), &first, "first"), (&first, &second, "second")] {
            create_worktree(&CreateWorktreeRequest {
                repo_root: source.to_string_lossy().into_owned(),
                branch: branch.into(),
                base_ref: None,
                target_dir: Some(target.to_string_lossy().into_owned()),
            }).unwrap();
            assert!(!target.join("dependencies").is_symlink());
            assert!(target.join("dependencies/.bin").is_symlink());
            assert!(std::fs::symlink_metadata(target.join("dependencies/.dangling")).is_err());
            assert_eq!(std::fs::read(target.join("dependencies/.bin")).unwrap(), b"package");
            assert_eq!(std::fs::read(target.join("dependencies/package")).unwrap(), b"package");
            assert!(target.join("shareable/package").is_symlink());
            assert_eq!(std::fs::read(target.join("shareable/package")).unwrap(), b"shareable");
            git_command(target, &["add", "-A"]).unwrap();
            assert!(git_command(target, &["diff", "--cached", "--name-only"]).unwrap().is_empty());
            if target == &first {
                std::fs::write(repo.path().join("dependencies/added-later"), "new package").unwrap();
                assert!(!first.join("dependencies/added-later").exists());
            }
        }
        git_command(repo.path(), &["worktree", "remove", first.to_str().unwrap()]).unwrap();
        assert_eq!(std::fs::read(second.join("dependencies/.bin")).unwrap(), b"package");
        assert_eq!(std::fs::read(second.join("dependencies/added-later")).unwrap(), b"new package");
        std::fs::remove_file(repo.path().join("dependencies/.bin")).unwrap();
        std::os::unix::fs::symlink("added-later", repo.path().join("dependencies/.bin")).unwrap();
        assert_eq!(std::fs::read(second.join("dependencies/.bin")).unwrap(), b"new package");
        let sibling = parent.path().join("sibling");
        git_command(repo.path(), &["worktree", "add", "-b", "sibling", sibling.to_str().unwrap()]).unwrap();
        std::fs::write(sibling.join("dependencies"), "ordinary file").unwrap();
        assert!(git_command(&sibling, &["check-ignore", "-q", "--", "dependencies"]).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn symlink_includes_skip_existing_and_unignored_paths() {
        let repo = init_temp_repo();
        let parent = tempfile::tempdir().unwrap();
        let target = parent.path().join("checkout");
        std::fs::write(repo.path().join("README.md"), "different local content").unwrap();
        std::fs::write(repo.path().join("unignored"), "local content").unwrap();
        std::fs::write(repo.path().join(".worktreeinclude"), "README.md symlink\nunignored symlink\n").unwrap();
        create_worktree(&CreateWorktreeRequest {
            repo_root: repo.path().to_string_lossy().into_owned(),
            branch: "checkout".into(),
            base_ref: None,
            target_dir: Some(target.to_string_lossy().into_owned()),
        }).unwrap();
        assert_eq!(std::fs::read(target.join("README.md")).unwrap(), b"# Test\n");
        assert!(!target.join("unignored").exists());
    }

    #[cfg(unix)]
    #[test]
    fn checked_out_symlink_does_not_block_later_includes() {
        let repo = init_temp_repo();
        let parent = tempfile::tempdir().unwrap();
        let target = parent.path().join("checkout");
        std::os::unix::fs::symlink("README.md", repo.path().join("existing")).unwrap();
        git_command(repo.path(), &["add", "existing"]).unwrap();
        git_command(repo.path(), &["commit", "-m", "track symlink"]).unwrap();
        std::fs::write(repo.path().join(".worktreeinclude"), "existing symlink\nlocal settings.json\n").unwrap();
        std::fs::write(repo.path().join("local settings.json"), "{}").unwrap();
        create_worktree(&CreateWorktreeRequest {
            repo_root: repo.path().to_string_lossy().into_owned(),
            branch: "checkout".into(),
            base_ref: None,
            target_dir: Some(target.to_string_lossy().into_owned()),
        }).unwrap();
        assert_eq!(std::fs::read_link(target.join("existing")).unwrap(), Path::new("README.md"));
        assert_eq!(std::fs::read(target.join("local settings.json")).unwrap(), b"{}");
    }

    #[test]
    fn invalid_include_does_not_orphan_worktree() {
        let repo = init_temp_repo();
        let parent = tempfile::tempdir().unwrap();
        let target = parent.path().join("checkout");
        std::fs::write(repo.path().join(".worktreeinclude"), ".git symlink\n").unwrap();
        let info = create_worktree(&CreateWorktreeRequest {
            repo_root: repo.path().to_string_lossy().into_owned(),
            branch: "checkout".into(),
            base_ref: None,
            target_dir: Some(target.to_string_lossy().into_owned()),
        }).unwrap();
        assert_eq!(info.branch.as_deref(), Some("checkout"));
        assert!(target.join(".git").is_file());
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
    fn parse_rejects_traversal_absolute_and_git_metadata() {
        assert!(parse_worktree_includes("../evil").is_err());
        assert!(parse_worktree_includes("/etc/passwd").is_err());
        assert!(parse_worktree_includes(".git symlink").is_err());
        assert!(parse_worktree_includes("sub/.git/config copy").is_err());
        assert_eq!(parse_worktree_includes("local settings.json").unwrap()[0].rel, "local settings.json");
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
        assert!(meta.is_dir());
        assert_eq!(dependencies.join("package").is_symlink(), cfg!(unix));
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
