use crate::error::AppResult;
use crate::repomap::{build_repo_map, prune_to_budget, render, HeuristicExtractor};
use std::path::Path;

/// Build a token-budgeted repository map for a path. Pure local work: no
/// network, no AI. The map is what every harness is missing on a cold start.
#[tauri::command]
pub fn generate_repo_map(
    path: String,
    budget_tokens: Option<usize>,
) -> AppResult<String> {
    let root = Path::new(&path);
    if !root.is_dir() {
        return Err(crate::error::AppError::InvalidInput(format!(
            "not a directory: {path}"
        )));
    }
    let extractor = HeuristicExtractor;
    let mut map = build_repo_map(root, &extractor, 2000, 512 * 1024);
    prune_to_budget(&mut map, budget_tokens.unwrap_or(2000));
    Ok(render(&map))
}
