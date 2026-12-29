use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crossbeam_channel::{Receiver, bounded};
use notify::{
    Config, Event, EventKindMask, RecommendedWatcher, RecursiveMode, WatchedPath, Watcher,
};
use tracing::warn;

/// Owned by the I/O worker. Native callbacks only signal that the library may be dirty.
pub(crate) struct AppWatcher {
    watcher: RecommendedWatcher,
    pub changes: Receiver<()>,
}

impl AppWatcher {
    pub fn start(roots: &[PathBuf]) -> Option<Self> {
        if roots.is_empty() {
            return None;
        }
        let (tx, changes) = bounded(1);
        let filter = roots.to_vec();
        let config = Config::default().with_event_kinds(EventKindMask::CORE);
        let watcher = RecommendedWatcher::new(
            move |result: notify::Result<Event>| {
                match result {
                    Ok(event)
                        if !event.need_rescan()
                            && !event.paths.iter().any(|path| relevant(path, &filter)) =>
                    {
                        return;
                    }
                    Err(error) => warn!("App folder watch error: {error}"),
                    Ok(_) => {}
                }
                let _ = tx.try_send(());
            },
            config,
        )
        .inspect_err(|error| warn!("Cannot start app folder watcher: {error}"))
        .ok()?;
        let mut this = Self { watcher, changes };
        this.refresh(roots);
        Some(this)
    }

    /// Follow missing roots (e.g. ~/Applications) from the nearest existing parent.
    /// Never watch that parent recursively. Rebind before scanning to avoid missing installs.
    pub fn refresh(&mut self, roots: &[PathBuf]) {
        let mut wanted = HashSet::new();
        for root in roots {
            if let Some(path) = root.ancestors().find(|p| p.is_dir()) {
                let mode = if cfg!(windows) && path == root {
                    RecursiveMode::Recursive
                } else {
                    RecursiveMode::NonRecursive
                };
                wanted.insert(WatchedPath::new(path.to_owned(), mode));
            }
        }
        for old in self.watcher.watched_paths().unwrap_or_default() {
            if !wanted.remove(&old) {
                let _ = self.watcher.unwatch(&old.path);
            }
        }
        for dir in wanted {
            if let Err(error) = self.watcher.watch(&dir.path, dir.recursive_mode) {
                warn!("Cannot watch {}: {error}", dir.path.display());
            }
        }
    }
}

fn relevant(path: &Path, roots: &[PathBuf]) -> bool {
    roots.iter().any(|root| {
        if path.starts_with(root) {
            // kqueue reports the directory itself. Windows may move a whole shortcut tree.
            return !cfg!(target_os = "linux")
                || path == root
                || path.extension().is_some_and(|ext| ext == "desktop");
        }
        // Ignore unrelated siblings while watching for a missing directory.
        root.starts_with(path) && (!cfg!(target_os = "macos") || root.is_dir())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, time::Duration};

    #[test]
    fn watches_installs_and_removals_in_a_late_created_folder() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join("Applications");
        let roots = vec![root.clone()];
        let mut watcher = AppWatcher::start(&roots).unwrap();
        let timeout = Duration::from_secs(3);

        fs::create_dir(&root).unwrap();
        watcher.changes.recv_timeout(timeout).unwrap();
        watcher.refresh(&roots);
        assert_eq!(watcher.watcher.watched_paths().unwrap()[0].path, root);

        let app = root.join("Example.desktop");
        fs::write(&app, b"example").unwrap();
        watcher.changes.recv_timeout(timeout).unwrap();
        fs::remove_file(app).unwrap();
        watcher.changes.recv_timeout(timeout).unwrap();
    }

    #[test]
    fn mock_and_unrelated_paths_are_ignored() {
        assert!(AppWatcher::start(&[]).is_none());
        let root = PathBuf::from("home/Applications");
        assert!(!relevant(Path::new("home/Documents"), &[root]));
    }
}
