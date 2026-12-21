pub mod i18n;
pub mod settings;
pub mod themes;

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const LAYOUT_SCHEMA_VERSION: u32 = 2;
pub const MAX_FOLDER_ITEMS: usize = 10;
static ATOMIC_TMP_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("I/O error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),
}

/// Platform-independent desktop application descriptor shared across engine, cache, and UI.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct AppEntry {
    /// Stable platform identifier (macOS bundle ID, Linux `.desktop` ID, Windows AUMID/path hash).
    pub id: String,
    /// Localized display name shown beneath the orb.
    pub name: String,
    /// Alternate names and keywords from the platform scanner.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub search_terms: Vec<String>,
    /// Canonical launch target (`.app` path, `.desktop` path, `.lnk` or exe path).
    pub exec_path: String,
    /// Optional explicit icon name or path (Linux XDG icon name, Windows resource path).
    #[serde(default)]
    pub icon_hint: Option<String>,
    /// Optional command line arguments (parsed from `.desktop` Exec or `.lnk`).
    #[serde(default)]
    pub exec_args: Vec<String>,
    /// Whether this app should launch inside a terminal emulator (Linux `Terminal=true`).
    #[serde(default)]
    pub is_terminal: bool,
    /// Windows Store / MSIX Application User Model ID (`shell:AppsFolder\<AUMID>`).
    #[serde(default)]
    pub aumid: Option<String>,
    /// Modification timestamp in nanoseconds since UNIX epoch for cache validation.
    #[serde(default)]
    pub mtime_ns: u64,
}

/// Serialized folder definition inside `<config_dir>/layout.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderRecord {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub app_ids: Vec<String>,
}

/// Ordered top-level reference inside `<config_dir>/layout.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum GridItemRef {
    App { id: String },
    Folder { id: String },
}

/// Live resolved PS Vita LiveArea folder containing up to 10 apps in a 3-4-3 honeycomb.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderEntry {
    pub id: String,
    pub name: String,
    pub apps: Vec<AppEntry>,
}

/// Live resolved top-level home grid item: either a single application bubble or a translucent folder bubble.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GridItem {
    App(AppEntry),
    Folder(FolderEntry),
}

impl GridItem {
    #[must_use]
    pub fn apps(&self) -> &[AppEntry] {
        match self {
            Self::App(app) => std::slice::from_ref(app),
            Self::Folder(folder) => &folder.apps,
        }
    }

    #[must_use]
    pub fn id(&self) -> &str {
        match self {
            Self::App(app) => &app.id,
            Self::Folder(folder) => &folder.id,
        }
    }

    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            Self::App(app) => &app.name,
            Self::Folder(folder) => &folder.name,
        }
    }

    #[must_use]
    pub const fn is_folder(&self) -> bool {
        matches!(self, Self::Folder(_))
    }

    #[must_use]
    pub const fn as_app(&self) -> Option<&AppEntry> {
        match self {
            Self::App(app) => Some(app),
            Self::Folder(_) => None,
        }
    }

    #[must_use]
    pub const fn as_folder(&self) -> Option<&FolderEntry> {
        match self {
            Self::Folder(folder) => Some(folder),
            Self::App(_) => None,
        }
    }

    #[must_use]
    pub const fn as_folder_mut(&mut self) -> Option<&mut FolderEntry> {
        match self {
            Self::Folder(folder) => Some(folder),
            Self::App(_) => None,
        }
    }
}

/// Persisted custom bubble/folder ordering and last viewed page (`<config_dir>/layout.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayoutState {
    pub schema_version: u32,
    #[serde(default)]
    pub order: Vec<String>,
    #[serde(default)]
    pub items: Vec<GridItemRef>,
    #[serde(default)]
    pub folders: Vec<FolderRecord>,
    pub last_page: usize,
}

impl Default for LayoutState {
    fn default() -> Self {
        Self {
            schema_version: LAYOUT_SCHEMA_VERSION,
            order: Vec::new(),
            items: Vec::new(),
            folders: Vec::new(),
            last_page: 0,
        }
    }
}

impl LayoutState {
    #[must_use]
    pub fn from_grid_items(grid_items: &[GridItem], last_page: usize) -> Self {
        let mut order = Vec::new();
        let mut items = Vec::with_capacity(grid_items.len());
        let mut folders = Vec::new();

        for item in grid_items {
            match item {
                GridItem::App(app) => {
                    order.push(app.id.clone());
                    items.push(GridItemRef::App { id: app.id.clone() });
                }
                GridItem::Folder(folder) if !folder.apps.is_empty() => {
                    let app_ids: Vec<String> = folder
                        .apps
                        .iter()
                        .take(MAX_FOLDER_ITEMS)
                        .map(|a| a.id.clone())
                        .collect();
                    order.extend(app_ids.iter().cloned());
                    items.push(GridItemRef::Folder {
                        id: folder.id.clone(),
                    });
                    folders.push(FolderRecord {
                        id: folder.id.clone(),
                        name: folder.name.clone(),
                        app_ids,
                    });
                }
                GridItem::Folder(_) => {}
            }
        }

        Self {
            schema_version: LAYOUT_SCHEMA_VERSION,
            order,
            items,
            folders,
            last_page,
        }
    }

    #[must_use]
    pub fn load_or_default(path: &Path) -> Self {
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        match serde_json::from_str::<Self>(&raw) {
            Ok(mut state)
                if state.schema_version == 1 || state.schema_version == LAYOUT_SCHEMA_VERSION =>
            {
                if state.items.is_empty() && !state.order.is_empty() {
                    state.items = state
                        .order
                        .iter()
                        .map(|id| GridItemRef::App { id: id.clone() })
                        .collect();
                }
                state.schema_version = LAYOUT_SCHEMA_VERSION;
                state
            }
            _ => Self::default(),
        }
    }

    pub fn save_atomic(&self, path: &Path) -> Result<(), ConfigError> {
        atomic_write_json(path, self)
    }
}

/// Reconciles a freshly scanned list of installed applications against a saved custom order:
/// - Preserves custom ordering for all apps that still exist.
/// - Prunes uninstalled apps cleanly.
/// - Appends newly discovered apps at the end in case-insensitive alphabetical order.
#[must_use]
pub fn reconcile_app_order(saved_order: &[String], scanned: Vec<AppEntry>) -> Vec<AppEntry> {
    let mut by_id: HashMap<String, AppEntry> = HashMap::with_capacity(scanned.len());
    for app in scanned {
        by_id.entry(app.id.clone()).or_insert(app);
    }

    let mut ordered = Vec::with_capacity(by_id.len());
    let mut seen = HashSet::with_capacity(by_id.len());

    for id in saved_order {
        if seen.insert(id.clone())
            && let Some(app) = by_id.remove(id)
        {
            ordered.push(app);
        }
    }

    let mut newly_added: Vec<AppEntry> = by_id.into_values().collect();
    newly_added.sort_by_key(|a| a.name.to_lowercase());
    ordered.extend(newly_added);
    ordered
}

/// Reconciles a freshly scanned application list against a saved folder-aware `LayoutState`.
/// - Preserves custom top-level app & folder ordering.
/// - Preserves member ordering inside folders (capped at `MAX_FOLDER_ITEMS = 10`).
/// - Prunes uninstalled apps and auto-dissolves any folder whose member apps all disappeared.
/// - Appends newly installed apps at the end in case-insensitive alphabetical order.
#[must_use]
pub fn reconcile_grid_layout(layout: &LayoutState, scanned: Vec<AppEntry>) -> Vec<GridItem> {
    let mut by_id: HashMap<String, AppEntry> = HashMap::with_capacity(scanned.len());
    for app in scanned {
        by_id.entry(app.id.clone()).or_insert(app);
    }

    let folder_map: HashMap<&str, &FolderRecord> =
        layout.folders.iter().map(|f| (f.id.as_str(), f)).collect();

    let mut ordered: Vec<GridItem> = Vec::with_capacity(by_id.len());
    let mut seen_apps: HashSet<String> = HashSet::with_capacity(by_id.len());
    let mut seen_folders: HashSet<String> = HashSet::with_capacity(layout.folders.len());

    let refs: Vec<GridItemRef> = if layout.items.is_empty() {
        layout
            .order
            .iter()
            .map(|id| GridItemRef::App { id: id.clone() })
            .collect()
    } else {
        layout.items.clone()
    };

    for item_ref in refs {
        match item_ref {
            GridItemRef::App { id } => {
                if seen_apps.insert(id.clone())
                    && let Some(app) = by_id.remove(&id)
                {
                    ordered.push(GridItem::App(app));
                }
            }
            GridItemRef::Folder { id } => {
                if !seen_folders.insert(id.clone()) {
                    continue;
                }
                let Some(record) = folder_map.get(id.as_str()) else {
                    continue;
                };
                let mut members = Vec::with_capacity(record.app_ids.len().min(MAX_FOLDER_ITEMS));
                for app_id in &record.app_ids {
                    if members.len() >= MAX_FOLDER_ITEMS {
                        break;
                    }
                    if seen_apps.insert(app_id.clone())
                        && let Some(app) = by_id.remove(app_id)
                    {
                        members.push(app);
                    }
                }
                if !members.is_empty() {
                    let clean_name = if record.name.trim().is_empty() {
                        "Folder".to_owned()
                    } else {
                        record.name.clone()
                    };
                    ordered.push(GridItem::Folder(FolderEntry {
                        id: record.id.clone(),
                        name: clean_name,
                        apps: members,
                    }));
                }
            }
        }
    }

    let mut newly_added: Vec<AppEntry> = by_id.into_values().collect();
    newly_added.sort_by_key(|a| a.name.to_lowercase());
    for app in newly_added {
        ordered.push(GridItem::App(app));
    }
    ordered
}

/// Flattens all apps across top-level bubbles and folders, returning `(ordered_apps, page0_priority_count)`
/// so both Page 0 apps AND icons inside Page 0 closed folders decode in Wave 1.
#[must_use]
pub fn prioritized_apps_for_prewarm(
    grid_items: &[GridItem],
    items_per_page: usize,
) -> (Vec<AppEntry>, usize) {
    let priority_count = grid_items
        .iter()
        .take(items_per_page.max(1))
        .map(|item| item.apps().len())
        .sum();
    let apps = grid_items
        .iter()
        .flat_map(GridItem::apps)
        .cloned()
        .collect();
    (apps, priority_count)
}

/// Standard directories for AppArea configuration, caches, custom themes, and audio packs.
#[derive(Debug, Clone)]
pub struct AppPaths {
    pub config_dir: PathBuf,
    pub cache_dir: PathBuf,
}

impl AppPaths {
    #[must_use]
    pub fn resolve() -> Self {
        if let Some(proj) = ProjectDirs::from("com.github", "EETagent", "AppArea") {
            Self {
                config_dir: proj.config_dir().to_path_buf(),
                cache_dir: proj.cache_dir().to_path_buf(),
            }
        } else {
            let base = std::env::temp_dir().join("apparea");
            Self {
                config_dir: base.join("config"),
                cache_dir: base.join("cache"),
            }
        }
    }

    #[must_use]
    pub fn settings_path(&self) -> PathBuf {
        self.config_dir.join("settings.json")
    }

    #[must_use]
    pub fn layout_path(&self) -> PathBuf {
        self.config_dir.join("layout.json")
    }

    #[must_use]
    pub fn custom_themes_dir(&self) -> PathBuf {
        self.config_dir.join("themes")
    }

    #[must_use]
    pub fn audio_pack_dir(&self) -> PathBuf {
        self.config_dir.join("audio")
    }

    #[must_use]
    pub fn apps_cache_path(&self) -> PathBuf {
        self.cache_dir.join("apps_cache.json")
    }

    #[must_use]
    pub fn icon_index_path(&self) -> PathBuf {
        self.cache_dir.join("icons_v1.idx")
    }

    #[must_use]
    pub fn pipeline_cache_path(&self) -> PathBuf {
        self.cache_dir.join("pipeline_cache.bin")
    }

    pub fn ensure_dirs(&self) -> Result<(), ConfigError> {
        for dir in [
            &self.config_dir,
            &self.cache_dir,
            &self.custom_themes_dir(),
            &self.audio_pack_dir(),
        ] {
            fs::create_dir_all(dir).map_err(|source| ConfigError::Io {
                path: dir.clone(),
                source,
            })?;
        }
        Ok(())
    }
}

/// Crash-safe atomic JSON write (`<file>.tmp` -> `sync_all()` -> atomic `rename`).
pub fn atomic_write_json<T: Serialize>(path: &Path, value: &T) -> Result<(), ConfigError> {
    let bytes = serde_json::to_vec_pretty(value)?;
    atomic_write_bytes(path, &bytes)
}

/// Crash-safe atomic binary write (`<file>.tmp` -> `sync_all()` -> atomic `rename`).
pub fn atomic_write_bytes(path: &Path, bytes: &[u8]) -> Result<(), ConfigError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|source| ConfigError::Io {
            path: parent.to_path_buf(),
            source,
        })?;
    }

    let seq = ATOMIC_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_name = format!(
        "{}.{}.{}.tmp",
        path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("apparea"),
        std::process::id(),
        seq
    );
    let tmp_path = path.with_file_name(tmp_name);

    let write_res: Result<(), ConfigError> = (|| {
        let mut file = File::create(&tmp_path).map_err(|source| ConfigError::Io {
            path: tmp_path.clone(),
            source,
        })?;
        file.write_all(bytes).map_err(|source| ConfigError::Io {
            path: tmp_path.clone(),
            source,
        })?;
        file.sync_all().map_err(|source| ConfigError::Io {
            path: tmp_path.clone(),
            source,
        })?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    if let Err(source) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(ConfigError::Io {
            path: path.to_path_buf(),
            source,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_app(id: &str, name: &str) -> AppEntry {
        AppEntry {
            id: id.to_owned(),
            name: name.to_owned(),
            exec_path: format!("/apps/{id}"),
            icon_hint: None,
            exec_args: Vec::new(),
            is_terminal: false,
            search_terms: Vec::new(),
            aumid: None,
            mtime_ns: 1,
        }
    }

    #[test]
    fn reconcile_preserves_order_prunes_removed_appends_new() {
        let saved = vec![
            "b".to_owned(),
            "removed".to_owned(),
            "a".to_owned(),
            "b".to_owned(),
        ];
        let scanned = vec![
            mk_app("a", "Alpha"),
            mk_app("b", "Beta"),
            mk_app("d", "Delta"),
            mk_app("c", "Charlie"),
        ];
        let reconciled = reconcile_app_order(&saved, scanned);
        let ids: Vec<&str> = reconciled.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, vec!["b", "a", "c", "d"]);
    }

    #[test]
    fn atomic_layout_roundtrip() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("layout.json");
        let items = vec![
            GridItem::Folder(FolderEntry {
                id: "folder.1".to_owned(),
                name: "Favorites".to_owned(),
                apps: vec![mk_app("one", "One"), mk_app("two", "Two")],
            }),
            GridItem::App(mk_app("three", "Three")),
        ];
        let (apps, priority) = prioritized_apps_for_prewarm(&items, 1);
        assert_eq!(priority, 2);
        assert_eq!(
            apps,
            [
                mk_app("one", "One"),
                mk_app("two", "Two"),
                mk_app("three", "Three")
            ]
        );

        let layout = LayoutState::from_grid_items(&items, 2);
        layout.save_atomic(&path).expect("save");
        let loaded = LayoutState::load_or_default(&path);
        assert_eq!(loaded, layout);
        assert_eq!(loaded.folders.len(), 1);
        assert_eq!(loaded.folders[0].name, "Favorites");
    }

    #[test]
    fn v1_layout_migrates_cleanly_to_v2() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("layout.json");
        fs::write(
            &path,
            br#"{"schema_version":1,"order":["b","a"],"last_page":1}"#,
        )
        .expect("write v1");
        let loaded = LayoutState::load_or_default(&path);
        assert_eq!(loaded.schema_version, LAYOUT_SCHEMA_VERSION);
        assert_eq!(loaded.last_page, 1);
        assert_eq!(
            loaded.items,
            vec![
                GridItemRef::App { id: "b".to_owned() },
                GridItemRef::App { id: "a".to_owned() },
            ]
        );
    }

    #[test]
    fn reconcile_grid_layout_preserves_folders_and_auto_dissolves_empty() {
        let layout = LayoutState {
            schema_version: LAYOUT_SCHEMA_VERSION,
            order: Vec::new(),
            items: vec![
                GridItemRef::Folder {
                    id: "f.fav".to_owned(),
                },
                GridItemRef::Folder {
                    id: "f.gone".to_owned(),
                },
                GridItemRef::App { id: "c".to_owned() },
            ],
            folders: vec![
                FolderRecord {
                    id: "f.fav".to_owned(),
                    name: "Favorites".to_owned(),
                    app_ids: vec!["b".to_owned(), "removed".to_owned(), "a".to_owned()],
                },
                FolderRecord {
                    id: "f.gone".to_owned(),
                    name: "Empty".to_owned(),
                    app_ids: vec!["ghost".to_owned()],
                },
            ],
            last_page: 0,
        };
        let scanned = vec![
            mk_app("a", "Alpha"),
            mk_app("b", "Beta"),
            mk_app("c", "Charlie"),
            mk_app("d", "Delta"),
        ];
        let reconciled = reconcile_grid_layout(&layout, scanned);
        assert_eq!(reconciled.len(), 3);
        let fav = reconciled[0].as_folder().expect("folder");
        assert_eq!(fav.name, "Favorites");
        assert_eq!(fav.apps.len(), 2);
        assert_eq!(fav.apps[0].id, "b");
        assert_eq!(fav.apps[1].id, "a");
        assert_eq!(reconciled[1].id(), "c");
        assert_eq!(reconciled[2].id(), "d");
    }

    #[test]
    fn corrupt_layout_falls_back_to_default() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("layout.json");
        fs::write(&path, b"{not valid json").expect("write corrupt");
        let loaded = LayoutState::load_or_default(&path);
        assert_eq!(loaded, LayoutState::default());
    }
}
