use crate::error::{AppError, AppResult};
use reqwest::{redirect::Policy, Url};
use ring::digest::{digest, SHA256};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    fs::{self, File},
    io::{Cursor, Read, Write},
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
    time::{Duration, Instant},
};
use tempfile::{NamedTempFile, TempDir};
use uuid::Uuid;
use zip::ZipArchive;

const MANIFEST: &str = "cogmint-plugin.toml";
const RECORD: &str = "plugin.json";
const MAX_CATALOG: usize = 256 * 1024;
const MAX_PACKAGE: usize = 1024 * 1024;
const MAX_ASSET: usize = 64 * 1024;
const MAX_RECORD: usize = 2 * MAX_ASSET + 8192;
const REVIEW_LIFETIME: Duration = Duration::from_secs(300);

fn invalid(message: impl Into<String>) -> AppError {
    AppError::InvalidInput(message.into())
}

fn parse_error(error: impl std::fmt::Display) -> AppError {
    invalid(error.to_string())
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Theme,
    Previewer,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    id: String,
    name: String,
    version: String,
    schema_version: u32,
    kind: Kind,
    #[serde(default)]
    authors: Vec<String>,
    description: Option<String>,
    repository: Option<String>,
    #[serde(default)]
    themes: Vec<String>,
    #[serde(default)]
    previewers: Vec<String>,
    #[serde(default)]
    permissions: Vec<String>,
}

fn plugin_id(id: &str) -> AppResult<()> {
    if !(1..=64).contains(&id.len())
        || !id.as_bytes()[0].is_ascii_lowercase()
        || !id.as_bytes()[id.len() - 1].is_ascii_alphanumeric()
        || !id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        || matches!(
            id,
            "con"
                | "prn"
                | "aux"
                | "nul"
                | "com1"
                | "com2"
                | "com3"
                | "com4"
                | "com5"
                | "com6"
                | "com7"
                | "com8"
                | "com9"
                | "lpt1"
                | "lpt2"
                | "lpt3"
                | "lpt4"
                | "lpt5"
                | "lpt6"
                | "lpt7"
                | "lpt8"
                | "lpt9"
        )
    {
        return Err(invalid("Invalid plugin ID"));
    }
    Ok(())
}

fn version(value: &str) -> AppResult<()> {
    if value.len() > 64 || semver::Version::parse(value).is_err() {
        return Err(invalid("Plugin version must be SemVer"));
    }
    Ok(())
}

fn relative_path(path: &str) -> AppResult<()> {
    if path.len() > 255
        || !path.split('/').all(|part| {
            !part.is_empty()
                && !matches!(part, "." | "..")
                && !part.ends_with('.')
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        })
    {
        return Err(invalid("Invalid relative package path"));
    }
    Ok(())
}

fn valid_text(text: &str, limit: usize) -> bool {
    !text.trim().is_empty() && text.len() <= limit && !text.chars().any(char::is_control)
}

impl Manifest {
    fn asset(&self) -> AppResult<&str> {
        plugin_id(&self.id)?;
        version(&self.version)?;
        if self.schema_version != 1
            || !valid_text(&self.name, 128)
            || self.authors.len() > 8
            || self.authors.iter().any(|author| !valid_text(author, 128))
            || self
                .description
                .as_ref()
                .is_some_and(|text| !valid_text(text, 512))
            || self
                .repository
                .as_ref()
                .is_some_and(|url| url.len() > 512 || https_url(url).is_err())
        {
            return Err(invalid("Invalid plugin manifest metadata"));
        }
        let (paths, required_permission) = match self.kind {
            Kind::Theme if self.previewers.is_empty() => (&self.themes, "ui:theme"),
            Kind::Previewer if self.themes.is_empty() => (&self.previewers, "ui:preview"),
            _ => return Err(invalid("Plugin kind and assets do not match")),
        };
        if self.permissions != [required_permission] {
            return Err(invalid(
                "Only the permission for this plugin's UI contribution is allowed",
            ));
        }
        let [asset] = paths.as_slice() else {
            return Err(invalid(
                "A plugin must declare exactly one asset for its kind",
            ));
        };
        relative_path(asset)?;
        if !asset.ends_with(".json") {
            return Err(invalid("Plugin assets must be JSON"));
        }
        Ok(asset)
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CatalogEntry {
    id: String,
    version: String,
    archive: String,
    sha256: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Catalog {
    schema_version: u32,
    plugins: Vec<CatalogEntry>,
}

fn parse_catalog(bytes: &[u8]) -> AppResult<Vec<CatalogEntry>> {
    let catalog: Catalog = serde_json::from_slice(bytes).map_err(parse_error)?;
    if catalog.schema_version != 1 || catalog.plugins.len() > 256 {
        return Err(invalid("Unsupported plugin catalog schema or entry count"));
    }
    let mut ids = HashSet::new();
    for entry in &catalog.plugins {
        plugin_id(&entry.id)?;
        version(&entry.version)?;
        relative_path(&entry.archive)?;
        if !ids.insert(&entry.id)
            || !entry.archive.ends_with(".zip")
            || entry.sha256.len() != 64
            || !entry.sha256.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(invalid("Invalid or duplicate plugin catalog entry"));
        }
    }
    Ok(catalog.plugins)
}

fn https_url(value: &str) -> AppResult<Url> {
    let url = Url::parse(value).map_err(|_| invalid("Invalid HTTPS URL"))?;
    if url.scheme() != "https"
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err(invalid(
            "Expected an HTTPS URL without credentials or a fragment",
        ));
    }
    Ok(url)
}

enum CatalogSource {
    BuiltIn,
    Local(PathBuf),
    Https(Url),
}

impl CatalogSource {
    fn parse(source: &str) -> AppResult<Self> {
        if source.is_empty() {
            Ok(Self::BuiltIn)
        } else if Path::new(source).is_absolute() {
            let path = Path::new(source);
            require_file(path)?;
            Ok(Self::Local(path.canonicalize()?))
        } else {
            Ok(Self::Https(https_url(source)?))
        }
    }

    async fn entries(&self) -> AppResult<Vec<CatalogEntry>> {
        let bytes = match self {
            Self::BuiltIn => {
                return parse_catalog(include_bytes!("../resources/plugin-catalog.json"))
            }
            Self::Local(path) => read_file(path, MAX_CATALOG)?,
            Self::Https(url) => download(url.clone(), MAX_CATALOG).await?,
        };
        parse_catalog(&bytes)
    }

    async fn package(&self, archive: &str) -> AppResult<Vec<u8>> {
        match self {
            Self::BuiltIn => Err(invalid("Built-in catalog has no packages")),
            Self::Https(url) => {
                download(url.join(archive).map_err(parse_error)?, MAX_PACKAGE).await
            }
            Self::Local(path) => {
                let base = path
                    .parent()
                    .ok_or_else(|| invalid("Invalid local catalog directory"))?;
                let archive = base.join(archive);
                require_file(&archive)?;
                let archive = archive.canonicalize()?;
                if !archive.starts_with(base) {
                    return Err(invalid("Package is outside the local catalog directory"));
                }
                read_file(&archive, MAX_PACKAGE)
            }
        }
    }
}

async fn download(url: Url, limit: usize) -> AppResult<Vec<u8>> {
    let network_error = |err: reqwest::Error| AppError::External(err.without_url().to_string());
    let client = reqwest::Client::builder()
        .redirect(Policy::none())
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(network_error)?;
    let mut response = client.get(url).send().await.map_err(network_error)?;
    if !response.status().is_success() {
        return Err(AppError::External(format!(
            "Plugin download returned HTTP {}",
            response.status()
        )));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(network_error)? {
        if bytes.len().saturating_add(chunk.len()) > limit {
            return Err(invalid("Plugin download exceeds the size limit"));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

fn require_file(path: &Path) -> AppResult<()> {
    if !fs::symlink_metadata(path)?.file_type().is_file() {
        return Err(invalid("Expected a regular plugin file"));
    }
    Ok(())
}

fn read_file(path: &Path, limit: usize) -> AppResult<Vec<u8>> {
    require_file(path)?;
    read_limited(File::open(path)?, limit)
}

fn read_limited(reader: impl Read, limit: usize) -> AppResult<Vec<u8>> {
    let mut bytes = Vec::new();
    reader.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err(invalid("Plugin file exceeds the size limit"));
    }
    Ok(bytes)
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum PreviewFormat {
    Text,
    Json,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Contribution {
    Theme {
        colors: BTreeMap<String, String>,
    },
    Previewer {
        label: String,
        format: PreviewFormat,
    },
}

fn luminance(color: &str) -> AppResult<f64> {
    let rgb = u32::from_str_radix(&color[1..], 16).map_err(parse_error)?;
    let linear = |shift: u32| {
        let channel = f64::from((rgb >> shift) & 0xff) / 255.0;
        if channel <= 0.04045 {
            channel / 12.92
        } else {
            ((channel + 0.055) / 1.055).powf(2.4)
        }
    };
    Ok(0.2126 * linear(16) + 0.7152 * linear(8) + 0.0722 * linear(0))
}

fn validate_theme_contrast(colors: &BTreeMap<String, String>) -> AppResult<()> {
    // Fallbacks match the built-in tokens in src/styles/theme.css.
    let effective =
        |token: &str, fallback: &str| luminance(colors.get(token).map_or(fallback, String::as_str));
    for (background, fallback) in [
        ("canvas", "#101416"),
        ("raised", "#1d2428"),
        ("rail", "#151a1d"),
    ] {
        let bg = effective(background, fallback)?;
        for (foreground, fallback) in [("fg", "#edf2ef"), ("fg-2", "#a6b3ad")] {
            let fg = effective(foreground, fallback)?;
            let contrast = (fg.max(bg) + 0.05) / (fg.min(bg) + 0.05);
            if contrast < 4.5 {
                return Err(invalid(format!(
                    "Theme contrast between {foreground} and {background} must be at least 4.5:1 (found {contrast:.2}:1)"
                )));
            }
        }
    }
    Ok(())
}

impl Contribution {
    fn validate(&self, kind: Kind) -> AppResult<()> {
        match self {
            Self::Theme { colors } if kind == Kind::Theme => {
                if colors.is_empty()
                    || !colors.iter().all(|(key, value)| {
                        matches!(
                            key.as_str(),
                            "canvas"
                                | "rail"
                                | "raised"
                                | "hover"
                                | "sunken"
                                | "fg"
                                | "fg-2"
                                | "fg-3"
                                | "cobalt"
                                | "cobalt-hover"
                                | "mint"
                        ) && value.len() == 7
                            && value.starts_with('#')
                            && value.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit)
                    })
                {
                    return Err(invalid(
                        "Theme must use known color tokens with #RRGGBB values",
                    ));
                }
                validate_theme_contrast(colors)?;
            }
            Self::Previewer { label, .. } if kind == Kind::Previewer && valid_text(label, 80) => {}
            _ => return Err(invalid("Invalid plugin contribution")),
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct InstalledPlugin {
    manifest: Manifest,
    contribution: Contribution,
    enabled: bool,
}

fn read_package(entry: &CatalogEntry, bytes: &[u8]) -> AppResult<InstalledPlugin> {
    if bytes.len() > MAX_PACKAGE
        || !hex::encode(digest(&SHA256, bytes)).eq_ignore_ascii_case(&entry.sha256)
    {
        return Err(invalid(
            "Plugin package size or SHA-256 does not match the catalog",
        ));
    }
    let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(parse_error)?;
    if archive.len() > 32 || archive.has_overlapping_entries().map_err(parse_error)? {
        return Err(invalid("Invalid ZIP entry count or overlapping entries"));
    }
    archive.validate_header_consistency().map_err(parse_error)?;
    let mut names = HashSet::new();
    let mut files = BTreeMap::new();
    for index in 0..archive.len() {
        let file = archive.by_index(index).map_err(parse_error)?;
        let name = std::str::from_utf8(file.name_raw()).map_err(parse_error)?;
        let directory = file.is_dir();
        let path = if directory {
            name.strip_suffix('/').unwrap_or(name)
        } else {
            name
        };
        relative_path(path)?;
        let expected_type = if directory { 0o040_000 } else { 0o100_000 };
        if !names.insert(path.to_ascii_lowercase())
            || file.is_symlink()
            || file.unix_mode().is_some_and(|mode| {
                !matches!(mode & 0o170_000, 0) && mode & 0o170_000 != expected_type
            })
            || (directory && file.size() != 0)
        {
            return Err(invalid(
                "ZIP contains duplicate paths or non-regular entries",
            ));
        }
        if !directory {
            if files.len() == 2 || file.size() > MAX_ASSET as u64 {
                return Err(invalid(
                    "ZIP must contain only the manifest and a bounded UI asset",
                ));
            }
            let path = path.to_owned();
            files.insert(path, read_limited(file, MAX_ASSET)?);
        }
    }
    let manifest = files
        .remove(MANIFEST)
        .ok_or_else(|| invalid("Plugin manifest is missing"))?;
    let manifest: Manifest = toml::from_str(std::str::from_utf8(&manifest).map_err(parse_error)?)
        .map_err(parse_error)?;
    let asset = manifest.asset()?;
    if manifest.id != entry.id || manifest.version != entry.version {
        return Err(invalid(
            "Plugin manifest identity does not match the catalog",
        ));
    }
    let document = files
        .remove(asset)
        .ok_or_else(|| invalid("Declared plugin asset is missing"))?;
    let contribution: Contribution = serde_json::from_slice(&document).map_err(parse_error)?;
    contribution.validate(manifest.kind)?;
    Ok(InstalledPlugin {
        manifest,
        contribution,
        enabled: true,
    })
}

#[derive(Serialize)]
pub(crate) struct Review {
    token: Uuid,
    manifest: Manifest,
}

struct PendingReview {
    token: Uuid,
    created: Instant,
    plugin: InstalledPlugin,
}

pub(crate) struct PluginManager {
    root: Option<PathBuf>,
    pending: Mutex<Option<PendingReview>>,
}

fn ensure_dir(path: &Path) -> AppResult<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => Ok(()),
        Ok(_) => Err(invalid("Expected a regular plugin directory")),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => match fs::create_dir(path) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => ensure_dir(path),
            Err(err) => Err(err.into()),
        },
        Err(err) => Err(err.into()),
    }
}

fn write_record(dir: &Path, plugin: &InstalledPlugin) -> AppResult<()> {
    let mut staged = NamedTempFile::new_in(dir)?;
    let bytes = serde_json::to_vec(plugin).map_err(parse_error)?;
    staged.write_all(&bytes)?;
    staged.as_file().sync_all()?;
    staged.persist(dir.join(RECORD)).map_err(|err| err.error)?;
    Ok(())
}

fn read_record(dir: &Path, id: &str) -> AppResult<InstalledPlugin> {
    if !fs::symlink_metadata(dir)?.is_dir() {
        return Err(invalid("Expected an installed plugin directory"));
    }
    let plugin: InstalledPlugin =
        serde_json::from_slice(&read_file(&dir.join(RECORD), MAX_RECORD)?).map_err(parse_error)?;
    plugin.manifest.asset()?;
    plugin.contribution.validate(plugin.manifest.kind)?;
    if plugin.manifest.id != id {
        return Err(invalid(
            "Installed plugin identity does not match its directory",
        ));
    }
    Ok(plugin)
}

impl PluginManager {
    pub(crate) fn new(root: Option<PathBuf>) -> Self {
        Self {
            root,
            pending: Mutex::new(None),
        }
    }

    fn lock(&self) -> AppResult<MutexGuard<'_, Option<PendingReview>>> {
        self.pending
            .lock()
            .map_err(|_| AppError::External("Plugin manager is unavailable".into()))
    }

    fn dirs(&self) -> AppResult<(PathBuf, PathBuf)> {
        let root = self
            .root
            .as_ref()
            .ok_or_else(|| AppError::External("OS data directory is unavailable".into()))?;
        let app_dir = root
            .parent()
            .ok_or_else(|| invalid("Invalid plugin data directory"))?;
        let data_dir = app_dir
            .parent()
            .ok_or_else(|| invalid("Invalid plugin data directory"))?;
        fs::create_dir_all(data_dir)?;
        ensure_dir(app_dir)?;
        ensure_dir(root)?;
        let installed = root.join("installed");
        let work = root.join("work");
        ensure_dir(&installed)?;
        ensure_dir(&work)?;
        Ok((installed, work))
    }

    fn list(&self) -> AppResult<Vec<InstalledPlugin>> {
        let _lock = self.lock()?;
        let (installed, _) = self.dirs()?;
        let mut plugins = Vec::new();
        for dir in fs::read_dir(installed)? {
            let dir = dir?;
            if let Some(id) = dir.file_name().to_str().filter(|id| plugin_id(id).is_ok()) {
                plugins.push(read_record(&dir.path(), id)?);
            }
        }
        plugins.sort_by(|a, b| a.manifest.id.cmp(&b.manifest.id));
        Ok(plugins)
    }

    fn review(&self, plugin: InstalledPlugin) -> AppResult<Review> {
        let mut pending = self.lock()?;
        let (installed, _) = self.dirs()?;
        if installed
            .join(&plugin.manifest.id)
            .symlink_metadata()
            .is_ok()
        {
            return Err(invalid(
                "Plugin is already installed; uninstall it before installing another version",
            ));
        }
        let token = Uuid::new_v4();
        let review = Review {
            token,
            manifest: plugin.manifest.clone(),
        };
        *pending = Some(PendingReview {
            token,
            created: Instant::now(),
            plugin,
        });
        Ok(review)
    }

    fn install(&self, token: Uuid) -> AppResult<InstalledPlugin> {
        let mut pending = self.lock()?;
        if !pending.as_ref().is_some_and(|review| {
            review.token == token && review.created.elapsed() < REVIEW_LIFETIME
        }) {
            return Err(invalid(
                "Plugin review expired or is invalid; review the package again",
            ));
        }
        let review = pending
            .take()
            .ok_or_else(|| invalid("Plugin review is missing"))?;
        let (installed, work) = self.dirs()?;
        let destination = installed.join(&review.plugin.manifest.id);
        if destination.symlink_metadata().is_ok() {
            return Err(invalid("Plugin is already installed"));
        }
        let stage = TempDir::new_in(work)?;
        let package = stage.path().join("package");
        fs::create_dir(&package)?;
        write_record(&package, &review.plugin)?;
        fs::rename(&package, destination)?;
        Ok(review.plugin)
    }

    fn set_enabled(&self, id: &str, enabled: bool) -> AppResult<InstalledPlugin> {
        plugin_id(id)?;
        let _lock = self.lock()?;
        let (installed, _) = self.dirs()?;
        let dir = installed.join(id);
        let mut plugin = read_record(&dir, id)?;
        plugin.enabled = enabled;
        write_record(&dir, &plugin)?;
        Ok(plugin)
    }

    fn uninstall(&self, id: &str) -> AppResult<()> {
        plugin_id(id)?;
        let mut pending = self.lock()?;
        let (installed, work) = self.dirs()?;
        let stage = TempDir::new_in(work)?;
        fs::rename(installed.join(id), stage.path().join("removed"))?;
        if pending
            .as_ref()
            .is_some_and(|review| review.plugin.manifest.id == id)
        {
            pending.take();
        }
        Ok(())
    }
}

#[tauri::command]
pub(crate) async fn plugin_catalog(source: String) -> AppResult<Vec<CatalogEntry>> {
    CatalogSource::parse(source.trim())?.entries().await
}

#[tauri::command]
pub(crate) fn list_plugins(
    manager: tauri::State<'_, PluginManager>,
) -> AppResult<Vec<InstalledPlugin>> {
    manager.list()
}

#[tauri::command]
pub(crate) async fn review_plugin(
    manager: tauri::State<'_, PluginManager>,
    source: String,
    entry: CatalogEntry,
) -> AppResult<Review> {
    let source = CatalogSource::parse(source.trim())?;
    let selected = source
        .entries()
        .await?
        .into_iter()
        .find(|candidate| {
            candidate.id == entry.id
                && candidate.version == entry.version
                && candidate.archive == entry.archive
                && candidate.sha256 == entry.sha256
        })
        .ok_or_else(|| invalid("Catalog entry changed; reload the catalog before reviewing"))?;
    let bytes = source.package(&selected.archive).await?;
    manager.review(read_package(&selected, &bytes)?)
}

#[tauri::command]
pub(crate) fn install_plugin(
    manager: tauri::State<'_, PluginManager>,
    token: String,
) -> AppResult<InstalledPlugin> {
    manager.install(Uuid::parse_str(&token).map_err(parse_error)?)
}

#[tauri::command]
pub(crate) fn set_plugin_enabled(
    manager: tauri::State<'_, PluginManager>,
    id: String,
    enabled: bool,
) -> AppResult<InstalledPlugin> {
    manager.set_enabled(&id, enabled)
}

#[tauri::command]
pub(crate) fn uninstall_plugin(
    manager: tauri::State<'_, PluginManager>,
    id: String,
) -> AppResult<()> {
    manager.uninstall(&id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

    const THEME: &str = r##"{"kind":"theme","colors":{"canvas":"#112233"}}"##;
    const THEME_PATH: &str = "themes/blue.json";
    const GOOD_MANIFEST: &str = r#"
id = "blue"
name = "Blue"
version = "1.0.0"
schema_version = 1
kind = "theme"
authors = ["Cogmint"]
themes = ["themes/blue.json"]
permissions = ["ui:theme"]
"#;

    fn zip(files: &[(&str, &str)]) -> Vec<u8> {
        let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for (path, contents) in files {
            archive.start_file(*path, options).unwrap();
            archive.write_all(contents.as_bytes()).unwrap();
        }
        archive.finish().unwrap().into_inner()
    }

    fn entry(bytes: &[u8]) -> CatalogEntry {
        CatalogEntry {
            id: "blue".to_owned(),
            version: "1.0.0".to_owned(),
            archive: "blue.zip".to_owned(),
            sha256: hex::encode(digest(&SHA256, bytes)),
        }
    }

    #[test]
    fn manifest_requires_the_supported_metadata_and_ui_permission() {
        let manifest: Manifest = toml::from_str(GOOD_MANIFEST).unwrap();
        assert_eq!(manifest.asset().unwrap(), THEME_PATH);
        for (original, replacement) in [
            ("blue\"", "../blue\""),
            ("blue\"", "con\""),
            ("1.0.0", "01.0.0"),
            ("schema_version = 1", "schema_version = 2"),
            ("ui:theme", "process:exec"),
            ("ui:theme", "fs:write"),
            ("ui:theme", "ui:preview"),
            ("ui:theme", "ui:theme\", \"fs:read"),
            (THEME_PATH, "../blue.json"),
        ] {
            let invalid: Manifest =
                toml::from_str(&GOOD_MANIFEST.replace(original, replacement)).unwrap();
            assert!(invalid.asset().is_err(), "accepted {replacement}");
        }
        assert!(
            toml::from_str::<Manifest>(&format!("{GOOD_MANIFEST}lib = \"plugin.wasm\"")).is_err()
        );
    }

    #[test]
    fn zip_refuses_unsafe_paths_and_symlinks() {
        for path in [
            "../theme.json",
            "/theme.json",
            "themes/../theme.json",
            "C:/theme.json",
            r"themes\theme.json",
        ] {
            let bytes = zip(&[(MANIFEST, GOOD_MANIFEST), (path, THEME)]);
            let err = read_package(&entry(&bytes), &bytes).unwrap_err();
            assert!(
                err.to_string().contains("relative package path"),
                "{path}: {err}"
            );
        }

        let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
        archive
            .start_file(MANIFEST, SimpleFileOptions::default())
            .unwrap();
        archive.write_all(GOOD_MANIFEST.as_bytes()).unwrap();
        archive
            .add_symlink(THEME_PATH, "other.json", SimpleFileOptions::default())
            .unwrap();
        let bytes = archive.finish().unwrap().into_inner();
        assert!(read_package(&entry(&bytes), &bytes)
            .unwrap_err()
            .to_string()
            .contains("non-regular"));
    }

    #[test]
    fn verifies_checksum_identity_and_asset_constraints() {
        let bytes = zip(&[(MANIFEST, GOOD_MANIFEST), (THEME_PATH, THEME)]);
        let mut catalog = entry(&bytes);
        assert!(read_package(&catalog, &bytes).is_ok());
        catalog.version = "1.0.1".to_owned();
        assert!(read_package(&catalog, &bytes)
            .unwrap_err()
            .to_string()
            .contains("identity"));
        catalog.sha256 = "0".repeat(64);
        assert!(read_package(&catalog, &bytes)
            .unwrap_err()
            .to_string()
            .contains("SHA-256"));

        let invalid_asset =
            r#"{"kind":"theme","colors":{"canvas":"url(https://example.org/pixel)"}}"#;
        let bytes = zip(&[(MANIFEST, GOOD_MANIFEST), (THEME_PATH, invalid_asset)]);
        assert!(read_package(&entry(&bytes), &bytes).is_err());
        let oversized = " ".repeat(MAX_ASSET + 1);
        let bytes = zip(&[(MANIFEST, GOOD_MANIFEST), (THEME_PATH, &oversized)]);
        assert!(read_package(&entry(&bytes), &bytes).is_err());
    }

    #[test]
    fn rejects_themes_that_make_settings_text_unreadable() {
        let validate = |colors: &[(&str, &str)]| {
            Contribution::Theme {
                colors: colors
                    .iter()
                    .map(|(token, value)| ((*token).into(), (*value).into()))
                    .collect(),
            }
            .validate(Kind::Theme)
        };
        assert!(validate(&[("mint", "#00ffaa")]).is_ok());
        assert!(validate(&[("canvas", "#101416"), ("fg", "#101416")])
            .unwrap_err()
            .to_string()
            .contains("fg and canvas must be at least 4.5:1 (found 1.00:1)"));
        assert!(validate(&[("raised", "#ededed")])
            .unwrap_err()
            .to_string()
            .contains("fg and raised must be at least 4.5:1"));
        assert!(validate(&[("rail", "#555555")])
            .unwrap_err()
            .to_string()
            .contains("fg-2 and rail must be at least 4.5:1"));
        assert!(validate(&[("fg-2", "#4a4a4a")])
            .unwrap_err()
            .to_string()
            .contains("fg-2 and canvas must be at least 4.5:1"));
        assert!(validate(&[
            ("canvas", "#ffffff"),
            ("raised", "#fafafa"),
            ("rail", "#ededed"),
            ("fg", "#1b1b1b"),
            ("fg-2", "#393939"),
        ])
        .is_ok());
    }

    #[tokio::test]
    async fn local_catalog_loads_relative_packages_only() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("catalog.json");
        let bytes = zip(&[(MANIFEST, GOOD_MANIFEST), (THEME_PATH, THEME)]);
        let mut catalog = entry(&bytes);
        fs::write(root.path().join(&catalog.archive), &bytes).unwrap();
        let catalog_json = |entry: &CatalogEntry| {
            serde_json::json!({"schema_version": 1, "plugins": [entry]}).to_string()
        };
        fs::write(&path, catalog_json(&catalog)).unwrap();
        let source = CatalogSource::parse(path.to_str().unwrap()).unwrap();
        let entries = source.entries().await.unwrap();
        assert_eq!(source.package(&entries[0].archive).await.unwrap(), bytes);
        catalog.archive = "../blue.zip".to_owned();
        fs::write(path, catalog_json(&catalog)).unwrap();
        assert!(source.entries().await.is_err());
    }

    #[test]
    fn consent_is_required_single_use_and_expires() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("cogmint/plugins");
        let manager = PluginManager::new(Some(root.clone()));
        let bytes = zip(&[(MANIFEST, GOOD_MANIFEST), (THEME_PATH, THEME)]);
        let package = read_package(&entry(&bytes), &bytes).unwrap();
        let expired = manager.review(package.clone()).unwrap();
        manager.lock().unwrap().as_mut().unwrap().created -= REVIEW_LIFETIME;
        assert!(manager.install(expired.token).is_err());
        let review = manager.review(package.clone()).unwrap();
        assert!(manager.install(Uuid::new_v4()).is_err());
        assert!(manager.list().unwrap().is_empty());

        assert!(manager.install(review.token).unwrap().enabled);
        assert!(manager.install(review.token).is_err());
        assert!(manager.review(package).is_err());
        assert_eq!(fs::read_dir(root.join("work")).unwrap().count(), 0);
        manager.set_enabled("blue", false).unwrap();
        let reopened = PluginManager::new(Some(root.clone()));
        assert!(!reopened.list().unwrap()[0].enabled);
        assert!(reopened.set_enabled("blue", true).unwrap().enabled);
        assert!(reopened.uninstall("../blue").is_err());
        reopened.uninstall("blue").unwrap();
        assert!(reopened.list().unwrap().is_empty());
        assert_eq!(fs::read_dir(root.join("work")).unwrap().count(), 0);
    }
}
