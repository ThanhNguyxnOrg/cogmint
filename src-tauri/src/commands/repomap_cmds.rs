use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::repomap::{build_repo_map, prune_to_budget, render, HeuristicExtractor};
use crate::trust::{require_trusted_path, TrustCapability};
use std::path::Path;
use tauri::State;

/// Build a token-budgeted repository map for a path. Pure local work: no
/// network, no AI. The map is what every harness is missing on a cold start.
#[tauri::command]
pub async fn generate_repo_map(
    db: State<'_, Database>,
    path: String,
    budget_tokens: Option<usize>,
) -> AppResult<String> {
    trusted_repo_map(&db, &path, budget_tokens).await
}

async fn trusted_repo_map(
    db: &Database,
    path: &str,
    budget_tokens: Option<usize>,
) -> AppResult<String> {
    let root = require_trusted_path(db, Path::new(path), TrustCapability::GitExecution)?;
    tauri::async_runtime::spawn_blocking(move || {
        let extractor = HeuristicExtractor;
        let mut map = build_repo_map(&root, &extractor, 2000, 512 * 1024);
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
        let db = Database::open_in_memory().unwrap();
        let path = root.path().to_str().unwrap();
        std::fs::write(root.path().join("app.rs"), "fn start_app() {}").unwrap();
        assert!(tauri::async_runtime::block_on(trusted_repo_map(&db, path, None))
            .unwrap_err().to_string().contains("Restricted Mode"));
        db.trust_path(root.path()).unwrap();
        let map = tauri::async_runtime::block_on(trusted_repo_map(&db, path, None))
        .unwrap();
        assert!(map.contains("app.rs: fn(start_app)@1"), "{map}");
    }
}
