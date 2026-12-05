use crate::error::{AppError, AppResult};
use jsonc_parser::{parse_to_serde_value, ParseOptions};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all(serialize = "camelCase"))]
pub(crate) struct RootSettings {
    #[serde(rename(deserialize = "cogmint.defaultHarness"))]
    pub default_harness: Option<String>,
    #[serde(rename(deserialize = "cogmint.worktreeBaseRef"))]
    pub worktree_base_ref: Option<String>,
}

impl RootSettings {
    fn with_defaults(self, defaults: &Self) -> Self {
        Self {
            default_harness: self
                .default_harness
                .or_else(|| defaults.default_harness.clone()),
            worktree_base_ref: self
                .worktree_base_ref
                .or_else(|| defaults.worktree_base_ref.clone()),
        }
    }
}

#[derive(Deserialize)]
struct Manifest {
    folders: Vec<Folder>,
    #[serde(default)]
    settings: RootSettings,
}

#[derive(Deserialize)]
struct Folder {
    path: String,
    name: Option<String>,
}

pub(crate) struct Root {
    pub path: PathBuf,
    pub name: String,
    pub settings: RootSettings,
}

pub(crate) fn path_string(path: &Path) -> AppResult<String> {
    path.to_str().map(str::to_owned).ok_or_else(|| {
        AppError::InvalidInput(format!("Path is not valid UTF-8: {}", path.display()))
    })
}

fn read_jsonc<T: DeserializeOwned>(path: &Path) -> AppResult<T> {
    let text = std::fs::read_to_string(path)
        .map_err(|err| AppError::External(format!("Cannot read {}: {err}", path.display())))?;
    let options = ParseOptions {
        allow_comments: true,
        allow_trailing_commas: true,
        allow_loose_object_property_names: false,
        allow_missing_commas: false,
        allow_single_quoted_strings: false,
        allow_hexadecimal_numbers: false,
        allow_unary_plus_numbers: false,
        allow_bare_decimal_point_numbers: false,
        allow_non_finite_numbers: false,
        allow_extended_string_escapes: false,
    };
    parse_to_serde_value(text.trim_start_matches('\u{feff}'), &options)
        .map_err(|err| AppError::InvalidInput(format!("{}: {err}", path.display())))
}

#[cfg(windows)]
fn check_local_path(path: &Path) -> AppResult<()> {
    use std::path::{Component, Prefix};

    match path.components().next() {
        Some(Component::Prefix(prefix))
            if !matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)) =>
        {
            Err(AppError::InvalidInput(format!(
                "Network and device paths are not supported in workspace files: {}",
                path.display()
            )))
        }
        _ => Ok(()),
    }
}

#[cfg(not(windows))]
fn check_local_path(_path: &Path) -> AppResult<()> {
    Ok(())
}

pub(crate) fn canonical_local_path(path: &Path) -> AppResult<PathBuf> {
    check_local_path(path)?;
    let canonical = dunce::canonicalize(path)?;
    check_local_path(&canonical)?;
    Ok(canonical)
}

pub(crate) fn read_workspace(path: &Path) -> AppResult<Vec<Root>> {
    check_local_path(path)?;
    if !path.is_absolute()
        || path.extension().and_then(|ext| ext.to_str()) != Some("code-workspace")
    {
        return Err(AppError::InvalidInput(
            "Select a local .code-workspace file".into(),
        ));
    }
    let parent = path.parent().expect("absolute workspace file has a parent");
    let manifest: Manifest = read_jsonc(path)?;
    if manifest.folders.is_empty() {
        return Err(AppError::InvalidInput(
            "The workspace has no folders".into(),
        ));
    }
    let mut seen = HashSet::new();
    manifest
        .folders
        .into_iter()
        .map(|folder| {
            if folder.path.trim().is_empty() {
                return Err(AppError::InvalidInput(
                    "Workspace folder paths must not be empty".into(),
                ));
            }
            let joined = parent.join(&folder.path);
            let root_path = canonical_local_path(&joined).map_err(|err| {
                AppError::InvalidInput(format!(
                    "Cannot open workspace folder {}: {err}",
                    joined.display()
                ))
            })?;
            if !root_path.is_dir() {
                return Err(AppError::InvalidInput(format!(
                    "Not a directory: {}",
                    joined.display()
                )));
            }
            if !seen.insert(root_path.clone()) {
                return Err(AppError::InvalidInput(format!(
                    "Duplicate workspace folder: {}",
                    joined.display()
                )));
            }
            let name = folder
                .name
                .filter(|name| !name.trim().is_empty())
                .unwrap_or_else(|| {
                    root_path
                        .file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or(&folder.path)
                        .to_owned()
                });
            let settings_path = root_path.join(".vscode").join("settings.json");
            let settings = if settings_path.try_exists()? {
                read_jsonc::<RootSettings>(&settings_path)?
            } else {
                RootSettings::default()
            };
            Ok(Root {
                path: root_path,
                name,
                settings: settings.with_defaults(&manifest.settings),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[cfg(windows)]
    #[test]
    fn rejects_unc_and_device_paths_without_accessing_them() {
        for path in [
            r"\\hostname\share\repo",
            "//hostname/share/repo",
            r"\\?\UNC\hostname\share\repo",
            r"\\.\GLOBALROOT\Device\repo",
        ] {
            let error = check_local_path(Path::new(path)).unwrap_err();
            assert!(matches!(error, AppError::InvalidInput(_)), "{path}");
        }
        assert!(check_local_path(Path::new(r"C:\projects\repo")).is_ok());
    }

    #[test]
    fn resolves_roots_in_order_and_merges_folder_settings() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        fs::create_dir_all(base.join("api/.vscode")).unwrap();
        fs::create_dir(base.join("web")).unwrap();
        fs::write(
            base.join("api/.vscode/settings.json"),
            r#"{
            /* folder override */ "cogmint.defaultHarness": "codex",
        }"#,
        )
        .unwrap();
        let file = base.join("product.code-workspace");
        fs::write(
            &file,
            format!(
                r#"{{
            // one relative root; one absolute
            "folders": [{{"path": "./api", "name": "API // primary"}}, {{"path": {}}},],
            "settings": {{
                "cogmint.defaultHarness": "claude",
                "cogmint.worktreeBaseRef": "develop",
                "editor.formatOnSave": true,
            }},
        }}"#,
                serde_json::to_string(&base.join("web")).unwrap()
            ),
        )
        .unwrap();
        let roots = read_workspace(&file).unwrap();
        assert_eq!(
            roots[0].path,
            dunce::canonicalize(base.join("api")).unwrap()
        );
        assert_eq!(roots[0].name, "API // primary");
        assert_eq!(roots[0].settings.default_harness.as_deref(), Some("codex"));
        assert_eq!(
            roots[0].settings.worktree_base_ref.as_deref(),
            Some("develop")
        );
        assert_eq!(
            roots[1].path,
            dunce::canonicalize(base.join("web")).unwrap()
        );
        assert_eq!(roots[1].name, "web");
        assert_eq!(roots[1].settings.default_harness.as_deref(), Some("claude"));
    }

    #[test]
    fn rejects_invalid_manifests() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("product.code-workspace");
        for content in [
            r#"{"folders": []}"#,
            r#"{"folders": [{"path": "."}, {"path": "./."}]}"#,
            r#"{"folders": [{"path": "missing"}]}"#,
            r#"{"folders": [{"path": "product.code-workspace"}]}"#,
            r#"{"folders": [{"path": "."} {"path": "another"}]}"#,
        ] {
            fs::write(&file, content).unwrap();
            assert!(read_workspace(&file).is_err(), "{content}");
        }
    }
}
