//! Watches the vault directory so changes made by agents (via the MCP
//! server) or other editors show up in the app without a restart.

use std::path::Path;
use std::sync::mpsc::{Receiver, channel};

use notify::{RecommendedWatcher, RecursiveMode, Watcher as _};

pub struct VaultWatcher {
    _watcher: RecommendedWatcher,
    rx: Receiver<()>,
}

impl VaultWatcher {
    pub fn new(root: &Path) -> notify::Result<Self> {
        let (tx, rx) = channel();
        let mut watcher =
            notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                let Ok(event) = event else { return };
                if event.kind.is_access() {
                    return;
                }
                // Our own atomic writes go through a `.md.tmp` file; the rename
                // that follows is the event worth reacting to.
                let relevant = event.paths.iter().any(|p| {
                    let s = p.to_string_lossy();
                    !s.ends_with(".tmp") && !s.contains("/.git/")
                });
                if relevant {
                    tx.send(()).ok();
                }
            })?;
        watcher.watch(root, RecursiveMode::Recursive)?;
        Ok(Self {
            _watcher: watcher,
            rx,
        })
    }

    /// True if anything changed since the last call. Drains pending events.
    pub fn changed(&self) -> bool {
        let mut changed = false;
        while self.rx.try_recv().is_ok() {
            changed = true;
        }
        changed
    }
}
