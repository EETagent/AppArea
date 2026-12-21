use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::config::{AppEntry, ConfigError, atomic_write_json};

pub const APPS_CACHE_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Error)]
pub enum AppsCacheError {
    #[error("config persistence error: {0}")]
    Config(#[from] ConfigError),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct AppsCacheDisk {
    schema_version: u32,
    apps: Vec<AppEntry>,
}

/// Loads cached app metadata in `< 1 ms` for instantaneous cold-start presentation.
#[must_use]
pub fn load_apps_cache(path: &Path) -> Option<Vec<AppEntry>> {
    let raw = fs::read_to_string(path).ok()?;
    let disk: AppsCacheDisk = serde_json::from_str(&raw).ok()?;
    if disk.schema_version != APPS_CACHE_SCHEMA_VERSION {
        return None;
    }
    Some(disk.apps)
}

/// Atomically persists scanned app metadata (`<file>.tmp` -> `sync_all()` -> `rename`).
pub fn save_apps_cache(path: &Path, apps: &[AppEntry]) -> Result<(), AppsCacheError> {
    let disk = AppsCacheDisk {
        schema_version: APPS_CACHE_SCHEMA_VERSION,
        apps: apps.to_vec(),
    };
    atomic_write_json(path, &disk)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apps_cache_roundtrip_and_corrupt_recovery() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("apps_cache.json");
        let apps = vec![AppEntry {
            id: "com.example.demo".to_owned(),
            name: "Demo".to_owned(),
            exec_path: "/Applications/Demo.app".to_owned(),
            icon_hint: None,
            exec_args: Vec::new(),
            is_terminal: false,
            search_terms: vec!["Example".to_owned()],
            aumid: None,
            mtime_ns: 42,
        }];
        save_apps_cache(&path, &apps).expect("save");
        let loaded = load_apps_cache(&path).expect("load");
        assert_eq!(loaded, apps);

        fs::write(&path, b"corrupted").expect("corrupt");
        assert!(load_apps_cache(&path).is_none());
    }
}
