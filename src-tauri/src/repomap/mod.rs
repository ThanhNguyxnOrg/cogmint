//! A local, dependency-free repository map: the ranked skeleton of a codebase
//! (files + their top-level symbols + how they reference each other), pruned to
//! a token budget — so every harness starts with the shape of the repo instead
//! of grepping it from scratch.
//!
//! Inherited from aider's repomap (tree-sitter graph ranking + token-budget
//! pruning, `aider/repomap.py` + `_posts/2023-10-22-repomap.md`). The symbol
//! extraction here is a documented, conservative **line-based heuristic** behind
//! a trait, so a tree-sitter backend can replace it later without touching the
//! ranking or the pruning. We do not claim to parse these languages.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path};

/// One symbol found in a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Symbol {
    pub name: String,
    /// "fn" | "class" | "struct" | "interface" | "type" | "const" | "other"
    pub kind: String,
    pub line: usize,
}

/// A file in the map: its symbols and the file-level identifiers it references.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    pub path: String,
    pub symbols: Vec<Symbol>,
    /// Other files' symbols this file references (best-effort name match).
    pub refs: BTreeSet<String>,
}

/// The finished map: ranked files, pruned to the budget.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoMap {
    pub root: String,
    pub files: Vec<FileEntry>,
    pub dropped_files: usize,
}

/// Extracts symbols + references from one file's text. Heuristic by design:
/// `Ok(vec![])` means "no confident symbols", never a wrong one.
pub trait SymbolExtractor {
    fn extract(&self, path: &str, text: &str) -> FileEntry;
}

/// Conservative line-based extractor for the languages our targets use most.
/// Only matches top-level declarations it is sure about; everything else is
/// left for the model to read directly.
#[derive(Debug, Default)]
pub struct HeuristicExtractor;

impl SymbolExtractor for HeuristicExtractor {
    fn extract(&self, path: &str, text: &str) -> FileEntry {
        let mut symbols = Vec::new();
        let mut refs = BTreeSet::new();
        let lang = lang_of(path);
        for (idx, raw) in text.lines().enumerate() {
            let line = raw.trim();
            if line.is_empty()
                || line.starts_with("//")
                || line.starts_with('#') && !lang.starts_with("py")
            {
                continue;
            }
            if let Some(sym) = match_decl(&lang, line, idx + 1) {
                if symbols.len() < 64 {
                    symbols.push(sym);
                }
                continue;
            }
            // References: CamelCase or snake_case identifiers of other files'
            // symbols — cheap, and the ranker only uses them as a weak signal.
            for tok in line.split(|c: char| !c.is_alphanumeric() && c != '_') {
                if tok.len() >= 6 && (tok.contains('_') || is_camel(tok)) && !is_keyword(&lang, tok)
                {
                    refs.insert(tok.to_string());
                }
            }
        }
        FileEntry {
            path: path.to_string(),
            symbols,
            refs,
        }
    }
}

fn lang_of(path: &str) -> String {
    let ext = path.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
    match ext {
        "rs" => "rust",
        "ts" | "tsx" | "js" | "jsx" | "mjs" => "ts",
        "py" => "python",
        "go" => "go",
        "java" => "java",
        "c" | "h" | "cpp" | "cc" | "hpp" => "c",
        _ => "other",
    }
    .to_string()
}

fn is_camel(tok: &str) -> bool {
    tok.chars().any(|c| c.is_lowercase()) && tok.chars().skip(1).any(|c| c.is_uppercase())
}

fn is_keyword(lang: &str, tok: &str) -> bool {
    const COMMON: &[&str] = &[
        "function", "return", "import", "export", "const", "class", "public", "private", "static",
    ];
    const RUST: &[&str] = &[
        "impl", "pub", "fn", "let", "mut", "struct", "enum", "trait", "mod", "use", "crate",
        "self", "Self", "match", "where", "dyn", "ref",
    ];
    const PY: &[&str] = &[
        "def", "class", "import", "from", "return", "self", "None", "True", "False",
    ];
    const GO: &[&str] = &[
        "func",
        "package",
        "import",
        "type",
        "struct",
        "interface",
        "return",
        "defer",
        "range",
    ];
    const TS: &[&str] = &[
        "interface",
        "type",
        "enum",
        "namespace",
        "async",
        "await",
        "readonly",
    ];
    let mut list = COMMON.to_vec();
    match lang {
        "rust" => list.extend(RUST),
        "python" => list.extend(PY),
        "go" => list.extend(GO),
        "ts" => list.extend(TS),
        _ => {}
    }
    list.contains(&tok)
}

fn match_decl(lang: &str, line: &str, lineno: usize) -> Option<Symbol> {
    match lang {
        "rust" => {
            let l = line.strip_prefix("pub ").unwrap_or(line);
            for (kw, kind) in [
                ("fn ", "fn"),
                ("struct ", "struct"),
                ("enum ", "type"),
                ("trait ", "interface"),
                ("type ", "type"),
                ("const ", "const"),
                ("mod ", "other"),
            ] {
                if let Some(rest) = l.strip_prefix(kw) {
                    let name = rest
                        .chars()
                        .take_while(|c| c.is_alphanumeric() || *c == '_')
                        .collect::<String>();
                    if !name.is_empty() {
                        return Some(Symbol {
                            name,
                            kind: kind.into(),
                            line: lineno,
                        });
                    }
                }
            }
            None
        }
        "python" => {
            for (kw, kind) in [("def ", "fn"), ("class ", "class")] {
                if let Some(rest) = line.strip_prefix(kw) {
                    let name = rest
                        .chars()
                        .take_while(|c| c.is_alphanumeric() || *c == '_')
                        .collect::<String>();
                    if !name.is_empty() {
                        return Some(Symbol {
                            name,
                            kind: kind.into(),
                            line: lineno,
                        });
                    }
                }
            }
            None
        }
        "go" => {
            for (kw, kind) in [("func ", "fn"), ("type ", "type")] {
                if let Some(rest) = line.strip_prefix(kw) {
                    let name = rest.split('(').next().unwrap_or("").trim().to_string();
                    if !name.is_empty() {
                        return Some(Symbol {
                            name,
                            kind: kind.into(),
                            line: lineno,
                        });
                    }
                }
            }
            None
        }
        "ts" => {
            let mut l = line;
            if let Some(rest) = l.strip_prefix("export ") {
                l = rest.trim_start();
                if let Some(rest) = l.strip_prefix("default ") {
                    l = rest.trim_start();
                }
            }
            if let Some(rest) = l.strip_prefix("async ") {
                l = rest.trim_start();
            }
            for (kw, kind) in [
                ("function", "fn"),
                ("class", "class"),
                ("interface", "interface"),
                ("type", "type"),
                ("enum", "type"),
                ("const", "const"),
            ] {
                if let Some(rest) = l
                    .strip_prefix(kw)
                    .filter(|s| s.starts_with(char::is_whitespace))
                {
                    let name = rest
                        .trim_start()
                        .chars()
                        .take_while(|c| c.is_alphanumeric() || *c == '_')
                        .collect::<String>();
                    if !name.is_empty() && !name.chars().all(|c| c.is_uppercase()) {
                        return Some(Symbol {
                            name,
                            kind: kind.into(),
                            line: lineno,
                        });
                    }
                }
            }
            None
        }
        "c" | "java" => {
            let l = line
                .strip_prefix("pub ")
                .or_else(|| line.strip_prefix("public "))
                .unwrap_or(line);
            if let Some(rest) = l.strip_prefix("struct ") {
                let name = rest
                    .chars()
                    .take_while(|c| c.is_alphanumeric() || *c == '_')
                    .collect::<String>();
                if !name.is_empty() {
                    return Some(Symbol {
                        name,
                        kind: "struct".into(),
                        line: lineno,
                    });
                }
            }
            None
        }
        _ => None,
    }
}

/// Build a map from a directory tree, cheaply: bounded file count and size.
pub fn build_repo_map(
    root: &Path,
    extractor: &dyn SymbolExtractor,
    max_files: usize,
    max_bytes_per_file: u64,
) -> RepoMap {
    let mut files = Vec::new();
    let mut dropped = 0usize;
    if let Some(paths) = git_source_paths(root) {
        for path in paths {
            if files.len() >= max_files {
                dropped += 1;
                break;
            }
            if path
                .ancestors()
                .skip(1)
                .take_while(|p| !p.as_os_str().is_empty())
                .any(|parent| {
                    !std::fs::symlink_metadata(root.join(parent))
                        .is_ok_and(|metadata| metadata.is_dir())
                })
            {
                continue;
            }
            collect_file(
                root,
                &root.join(path),
                extractor,
                &mut files,
                &mut dropped,
                max_bytes_per_file,
            );
        }
    } else {
        collect(
            root,
            root,
            extractor,
            &mut files,
            &mut dropped,
            max_files,
            max_bytes_per_file,
        );
    }
    for f in &mut files {
        f.symbols.sort_by_key(|s| s.line);
    }
    rank_files(&mut files);
    RepoMap {
        root: root.to_string_lossy().to_string(),
        files,
        dropped_files: dropped,
    }
}

fn is_dependency_dir(name: &str) -> bool {
    matches!(
        name,
        "node_modules"
            | "target"
            | "dist"
            | "build"
            | ".git"
            | ".venv"
            | "venv"
            | "vendor"
            | "__pycache__"
            | "out"
    )
}

fn git_source_paths(root: &Path) -> Option<BTreeSet<std::path::PathBuf>> {
    let output = crate::git::git_discovery_raw(
        root,
        &[
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ],
    )
    .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(
        output
            .stdout
            .split(|byte| *byte == 0)
            .filter_map(|bytes| std::str::from_utf8(bytes).ok())
            .map(Path::new)
            .filter(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(is_source)
            })
            .filter(|path| {
                path.components()
                    .all(|part| matches!(part, Component::Normal(_)))
            })
            .filter(|path| {
                !path.parent().is_some_and(|parent| {
                    parent
                        .components()
                        .any(|part| part.as_os_str().to_str().is_some_and(is_dependency_dir))
                })
            })
            .map(Path::to_path_buf)
            .collect(),
    )
}

fn collect_file(
    root: &Path,
    path: &Path,
    extractor: &dyn SymbolExtractor,
    out: &mut Vec<FileEntry>,
    dropped: &mut usize,
    max_bytes: u64,
) {
    let Ok(metadata) = std::fs::symlink_metadata(path) else {
        return;
    };
    if !metadata.is_file() {
        return;
    }
    if metadata.len() > max_bytes {
        *dropped += 1;
        return;
    }
    if let Ok(text) = std::fs::read_to_string(path) {
        let rel = path
            .strip_prefix(root)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/");
        out.push(extractor.extract(&rel, &text));
    }
}

fn collect(
    root: &Path,
    dir: &Path,
    extractor: &dyn SymbolExtractor,
    out: &mut Vec<FileEntry>,
    dropped: &mut usize,
    max_files: usize,
    max_bytes: u64,
) {
    if out.len() >= max_files {
        *dropped += 1;
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        if out.len() >= max_files {
            *dropped += 1;
            return;
        }
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_string();
        let Ok(metadata) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if metadata.is_dir() {
            if is_dependency_dir(&name) {
                continue;
            }
            collect(root, &path, extractor, out, dropped, max_files, max_bytes);
        } else if metadata.is_file() && is_source(&name) {
            collect_file(root, &path, extractor, out, dropped, max_bytes);
        }
    }
}

fn is_source(name: &str) -> bool {
    matches!(
        name.rsplit_once('.').map(|(_, e)| e),
        Some(
            "rs" | "ts"
                | "tsx"
                | "js"
                | "jsx"
                | "mjs"
                | "py"
                | "go"
                | "java"
                | "c"
                | "h"
                | "cpp"
                | "cc"
                | "hpp"
        )
    )
}

/// Rank by inbound reference weight (how many OTHER files name this file's
/// symbols), with a small floor for files nobody references so they aren't
/// invisible in a fresh repo.
fn rank_files(files: &mut [FileEntry]) {
    let mut by_symbol = BTreeMap::new();
    for file in files.iter() {
        for name in &file.refs {
            *by_symbol.entry(name).or_insert(0usize) += 1;
        }
    }
    let weight: Vec<_> = files
        .iter()
        .map(|file| {
            1 + file
                .symbols
                .iter()
                .map(|symbol| {
                    by_symbol
                        .get(&symbol.name)
                        .copied()
                        .unwrap_or(0)
                        .saturating_sub(usize::from(file.refs.contains(&symbol.name)))
                })
                .sum::<usize>()
        })
        .collect();
    let mut order: Vec<usize> = (0..files.len()).collect();
    order.sort_by(|a, b| {
        weight[*b]
            .cmp(&weight[*a])
            .then_with(|| files[*a].path.cmp(&files[*b].path))
    });
    let sorted: Vec<FileEntry> = order.into_iter().map(|i| files[i].clone()).collect();
    files.clone_from_slice(&sorted);
}

/// Rough token estimate (4 chars/token) for pruning.
pub fn estimate_tokens(entry: &FileEntry) -> usize {
    let chars: usize = entry
        .symbols
        .iter()
        .map(|s| s.name.len() + s.kind.len() + 6)
        .sum::<usize>()
        + entry.path.len()
        + 8;
    chars.div_ceil(4)
}

/// Prune to an estimated token budget, keeping the highest-ranked files that fit.
pub fn prune_to_budget(map: &mut RepoMap, budget_tokens: usize) {
    let mut used = 0usize;
    let mut kept = Vec::new();
    for f in std::mem::take(&mut map.files) {
        let cost = estimate_tokens(&f);
        if used + cost > budget_tokens {
            map.dropped_files += 1;
            continue;
        }
        used += cost;
        kept.push(f);
    }
    map.files = kept;
}

/// Render a compact map: path + its symbols. This is what gets injected.
pub fn render(map: &RepoMap) -> String {
    let mut out = format!(
        "repo map ({} files{})\n",
        map.files.len(),
        if map.dropped_files > 0 {
            format!(", {} omitted", map.dropped_files)
        } else {
            String::new()
        }
    );
    for f in &map.files {
        if f.symbols.is_empty() {
            out.push_str(&format!("{}\n", f.path));
            continue;
        }
        let sig = f
            .symbols
            .iter()
            .map(|s| format!("{}({})@{}", s.kind, s.name, s.line))
            .collect::<Vec<_>>()
            .join(" ");
        out.push_str(&format!("{}: {}\n", f.path, sig));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skips_dependency_directories_before_applying_the_file_limit() {
        let root = tempfile::tempdir().unwrap();
        for path in [".venv", "vendor", "src"] {
            let dir = root.path().join(path);
            std::fs::create_dir(&dir).unwrap();
            std::fs::write(dir.join("module.py"), "def run():\n    pass\n").unwrap();
        }
        let map = build_repo_map(root.path(), &HeuristicExtractor, 1, 1024);
        assert_eq!(map.files.len(), 1);
        assert_eq!(map.files[0].path, "src/module.py");
    }

    #[test]
    fn honors_gitignore_before_applying_the_file_limit() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        crate::git::git_command(root, &["init"]).unwrap();
        std::fs::write(root.join(".gitignore"), "generated/\n*.cache.py\n").unwrap();
        std::fs::create_dir(root.join("generated")).unwrap();
        std::fs::write(root.join("generated/dependency.py"), "def ignored(): pass").unwrap();
        std::fs::write(root.join("keep.cache.py"), "def tracked(): pass").unwrap();
        crate::git::git_command(root, &["add", "-f", "keep.cache.py"]).unwrap();
        std::fs::write(root.join("src.py"), "def app(): pass").unwrap();
        let map = build_repo_map(root, &HeuristicExtractor, 2, 1024);
        assert_eq!(
            map.files
                .iter()
                .map(|entry| entry.path.as_str())
                .collect::<Vec<_>>(),
            ["keep.cache.py", "src.py"]
        );
    }

    #[test]
    fn test_extracts_symbols_across_languages() {
        let e = HeuristicExtractor;
        let rust = e.extract(
            "src/main.rs",
            "pub fn main() {}\npub struct Config {}\nimpl Config {}\n",
        );
        assert_eq!(rust.symbols[0].name, "main");
        assert_eq!(rust.symbols[1].kind, "struct");

        let ts = e.extract(
            "src/a.ts",
            "export function helper() {}\nexport const x = 1\n",
        );
        assert_eq!(ts.symbols[0].name, "helper");

        let py = e.extract("a.py", "def run():\nclass Runner:\n");
        assert_eq!(py.symbols[0].name, "run");
        assert_eq!(py.symbols[1].kind, "class");
    }

    #[test]
    fn extracts_ts_function_modifiers_without_treating_jsx_class_name_as_a_class() {
        let entry = HeuristicExtractor.extract(
            "src/view.tsx",
            "export default function View() {}\nexport async function fetchData() {}\n\
             export default async function loadView() {}\nclassName=\"panel\"\nclass Panel {}",
        );
        let symbols: Vec<_> = entry
            .symbols
            .iter()
            .map(|symbol| (symbol.name.as_str(), symbol.kind.as_str()))
            .collect();
        assert_eq!(
            symbols,
            [
                ("View", "fn"),
                ("fetchData", "fn"),
                ("loadView", "fn"),
                ("Panel", "class"),
            ]
        );
    }

    #[test]
    fn test_budget_pruning_keeps_top_files() {
        let mut map = RepoMap {
            root: "/r".into(),
            dropped_files: 0,
            files: vec![
                FileEntry {
                    path: "a.rs".into(),
                    symbols: vec![Symbol {
                        name: "aaaa".into(),
                        kind: "fn".into(),
                        line: 1,
                    }],
                    refs: Default::default(),
                },
                FileEntry {
                    path: "b.rs".into(),
                    symbols: vec![Symbol {
                        name: "bbbb".into(),
                        kind: "fn".into(),
                        line: 1,
                    }],
                    refs: Default::default(),
                },
            ],
        };
        // each entry costs ~6 tokens (path + one small symbol)
        prune_to_budget(&mut map, 6);
        assert_eq!(map.files.len(), 1);
        assert_eq!(map.files[0].path, "a.rs");
        assert_eq!(map.dropped_files, 1);
        prune_to_budget(&mut map, 1);
        assert!(map.files.is_empty());
        assert_eq!(map.dropped_files, 2);
    }

    #[test]
    fn ranks_inbound_references_from_later_files() {
        let mut files = vec![
            HeuristicExtractor.extract("a.rs", "fn unrelated() {}"),
            HeuristicExtractor.extract("b.rs", "fn used_symbol() {}"),
            HeuristicExtractor.extract("c.rs", "used_symbol();"),
        ];
        rank_files(&mut files);
        assert_eq!(files[0].path, "b.rs");
    }

    #[test]
    fn ranks_files_referenced_by_lower_camel_case_symbols() {
        let mut files = vec![
            HeuristicExtractor.extract("a.ts", "function unrelated() {}"),
            HeuristicExtractor.extract("b.ts", "export function findFileLinks() {}"),
            HeuristicExtractor.extract("c.ts", "findFileLinks();"),
        ];
        rank_files(&mut files);
        assert_eq!(files[0].path, "b.ts");
    }

    #[test]
    fn test_render_is_compact() {
        let map = RepoMap {
            root: "/r".into(),
            dropped_files: 0,
            files: vec![FileEntry {
                path: "a.rs".into(),
                symbols: vec![Symbol {
                    name: "main".into(),
                    kind: "fn".into(),
                    line: 3,
                }],
                refs: Default::default(),
            }],
        };
        let text = render(&map);
        assert!(text.contains("a.rs: fn(main)@3"), "{text}");
        assert!(text.lines().count() == 2);
    }
}
