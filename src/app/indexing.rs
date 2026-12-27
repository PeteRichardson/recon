//! `:index` in the command palette (#739): scan the project of the open
//! file into a project index, while the session goes on.
//!
//! The index of each project root stays for the session, and on disk for
//! the next sessions (#743). A second `:index` of the same project scans
//! it again from that index: the scan reads only the files that are new or
//! changed, and the index serves, complete, while it runs.

use super::App;
use super::filter_editor::grouped;
use crate::editor;
use crate::project_index::{Cache, Entry, Index, Scan};
use std::collections::HashMap;
use std::path::PathBuf;

/// The project indexes of the session, and the scan that runs.
#[derive(Default)]
pub(super) struct Indexing {
    /// The index of each project root whose scan is done.
    done: HashMap<PathBuf, Index>,
    running: Option<Scan>,
    /// Where the index of each project stays between sessions: `None` when
    /// no folder is named. A test can make the cache of another build.
    pub(super) cache: Option<Cache>,
    /// The progress the status row shows, to draw again only when it moves.
    shown: (usize, usize),
    /// Scan on threads under test too.
    #[cfg(test)]
    pub(super) on_threads: bool,
}

impl Indexing {
    /// No index yet, and the folder that keeps the index of each project
    /// between sessions.
    pub(super) fn new(cache: Option<PathBuf>) -> Self {
        Self {
            cache: cache.map(|dir| Cache {
                dir,
                build: crate::config::LONG_VERSION,
            }),
            ..Self::default()
        }
    }

    /// A scan of the project at `root`, `from` its index if it has one: on
    /// threads, or under test in the caller's thread, one file for each
    /// poll.
    fn scan(&self, root: PathBuf, from: Option<Index>) -> Result<Scan, String> {
        #[cfg(test)]
        if !self.on_threads {
            return Ok(Scan::here(root, from));
        }
        Scan::start(root, from, crate::views::pool::workers())
    }
}

/// The definitions of a name in the project index, for a jump (#740).
pub(super) struct Definitions {
    pub(super) entries: Vec<Entry>,
    /// Whether the index is complete: `false` while the first scan of the
    /// project runs, and the entries are what it found so far.
    pub(super) complete: bool,
}

/// `1 file`, `3,880 files`.
fn counted(n: usize, noun: &str) -> String {
    format!("{} {noun}{}", grouped(n), if n == 1 { "" } else { "s" })
}

impl App<'_> {
    /// `index`: scan the project of the file in the view, or of the
    /// explorer's folder when the view shows no file.
    pub(super) fn index_project(&mut self) -> Result<(), String> {
        let root = self.index_root();
        if let Some(scan) = &self.indexing.running {
            if scan.root() == root {
                // The status row shows its progress.
                return Ok(());
            }
            return Err(format!(
                "index: a scan of {} is running",
                crate::path::file_label(scan.root())
            ));
        }
        let from = self
            .indexing
            .done
            .remove(&root)
            .or_else(|| self.indexing.cache.as_ref()?.load(&root));
        let scan = self.indexing.scan(root, from)?;
        self.indexing.shown = scan.progress();
        self.indexing.running = Some(scan);
        Ok(())
    }

    /// `index.clear`: delete the index of the project of the file in the
    /// view, in the session and on disk, and stop its scan.
    pub(super) fn clear_index(&mut self) -> Result<(), String> {
        let root = self.index_root();
        let label = crate::path::file_label(&root);
        self.indexing.done.remove(&root);
        if self
            .indexing
            .running
            .as_ref()
            .is_some_and(|scan| scan.root() == root)
        {
            // The threads of the scan stop when it drops.
            self.indexing.running = None;
        }
        if let Some(cache) = &self.indexing.cache {
            cache
                .clear(&root)
                .map_err(|error| format!("index: cannot delete the index of {label}: {error}"))?;
        }
        self.report(&format!("index: cleared the index of {label}"), false);
        Ok(())
    }

    /// The project root of the file in the view, else of the explorer's
    /// folder.
    pub(super) fn index_root(&self) -> PathBuf {
        let file = self.view.filename();
        if file.as_os_str().is_empty() || self.view.showing_directory() {
            editor::project_root(self.explorer.dir())
        } else {
            editor::project_root(file)
        }
    }

    /// Take in what the scan read since the last poll. `true` when the
    /// status row changed.
    pub(super) fn poll_index(&mut self) -> bool {
        let Some(scan) = self.indexing.running.as_mut() else {
            return false;
        };
        if !scan.poll() {
            let progress = scan.progress();
            let moved = progress != self.indexing.shown;
            self.indexing.shown = progress;
            return moved;
        }
        let scan = self.indexing.running.take().expect("checked above");
        let scanned = scan.finish();
        let text = format!(
            "index: {} ({} read), {}, {:.1} s",
            counted(scanned.index.files(), "file"),
            grouped(scanned.read),
            counted(scanned.index.items(), "code item"),
            scanned.took.as_secs_f64()
        );
        if let Some(cache) = &self.indexing.cache
            && let Err(error) = cache.save(&scanned.root, &scanned.index)
        {
            log::warn!(
                "index: cannot save the index of {}: {error}",
                scanned.root.display()
            );
        }
        self.indexing.done.insert(scanned.root, scanned.index);
        self.report(&text, false);
        true
    }

    /// The progress of the scan that runs, for the status row.
    pub(super) fn indexing_text(&self) -> Option<String> {
        self.indexing.running.as_ref()?;
        let (scanned, listed) = self.indexing.shown;
        Some(format!(
            "index {}/{}",
            grouped(scanned),
            counted(listed, "file")
        ))
    }

    /// The code items named `name` in the index of the project of the file
    /// in the view, or of the scan of the project that runs. `None` when
    /// the project has no index and no scan.
    pub(super) fn project_definitions(&mut self, name: &str) -> Option<Definitions> {
        let root = self.index_root();
        if let Some(index) = self.indexing.done.get_mut(&root) {
            return Some(Definitions {
                entries: index.lookup(name),
                complete: true,
            });
        }
        let scan = self
            .indexing
            .running
            .as_mut()
            .filter(|scan| scan.root() == root)?;
        Some(Definitions {
            complete: scan.complete(),
            entries: scan.index_mut().lookup(name),
        })
    }
}
