use crate::error::{AppError, AppResult};
use crate::repomap::{build_repo_map, prune_to_budget, render, HeuristicExtractor};
use std::path::Path;

/// Build a token-budgeted repository map for a path. Pure local work: no
/// network, no AI. The map is what every harness is missing on a cold start.
#[tauri::command]
pub async fn generate_repo_map(path: String, budget_tokens: Option<usize>) -> AppResult<String> {
    tauri::async_runtime::spawn_blocking(move || {
        let root = Path::new(&path);
        if !root.is_dir() {
            return Err(AppError::InvalidInput(format!("not a directory: {path}")));
        }
        let extractor = HeuristicExtractor;
        let mut map = build_repo_map(root, &extractor, 2000, 512 * 1024);
        prune_to_budget(&mut map, budget_tokens.unwrap_or(2000));
        Ok(render(&map))
    })
    .await
    .map_err(|err| AppError::External(err.to_string()))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn async_command_returns_a_repo_map() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("app.rs"), "fn start_app() {}").unwrap();
        let map = tauri::async_runtime::block_on(generate_repo_map(
            root.path().to_string_lossy().into_owned(),
            None,
        ))
        .unwrap();
        assert!(map.contains("app.rs: fn(start_app)@1"), "{map}");
    }
}
