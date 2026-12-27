//! `:index` in the command palette (#739): scan the project of the open
//! file into a project index, while the session goes on.
//!
//! The index of each project root stays for the session. A second `:index`
//! of the same project scans it again, and the complete index it had stays
//! in use until the new scan is done.

use super::App;
use super::filter_editor::grouped;
use crate::editor;
use crate::project_index::{Entry, Index, Scan};
use std::collections::HashMap;
use std::path::PathBuf;

/// The project indexes of the session, and the scan that runs.
#[derive(Default)]
pub(super) struct Indexing {
    /// The index of each project root whose scan is done.
    done: HashMap<PathBuf, Index>,
    running: Option<Scan>,
    /// The progress the status row shows, to draw again only when it moves.
    shown: (usize, usize),
    /// Scan on threads under test too.
    #[cfg(test)]
    pub(super) on_threads: bool,
}

impl Indexing {
    /// A scan of the project at `root`: on threads, or under test in the
    /// caller's thread, one file for each poll.
    fn scan(&self, root: PathBuf) -> Result<Scan, String> {
        #[cfg(test)]
        if !self.on_threads {
            return Ok(Scan::here(root));
        }
        Scan::start(root, crate::views::pool::workers())
    }
}

/// The definitions of a name in the project index, for a jump (#740).
#[cfg_attr(not(test), expect(dead_code, reason = "#740 jumps with it"))]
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
        let scan = self.indexing.scan(root)?;
        self.indexing.shown = scan.progress();
        self.indexing.running = Some(scan);
        Ok(())
    }

    /// The project root of the file in the view, else of the explorer's
    /// folder.
    fn index_root(&self) -> PathBuf {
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
        let (root, index, took) = scan.finish();
        let text = format!(
            "index: {}, {}, {:.1} s",
            counted(index.files(), "file"),
            counted(index.items(), "code item"),
            took.as_secs_f64()
        );
        self.indexing.done.insert(root, index);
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
    /// in the view. The complete index serves while a second scan of the
    /// project runs; without one, what the first scan found so far.
    /// `None` when the project has no index and no scan.
    #[cfg_attr(not(test), expect(dead_code, reason = "#740 jumps with it"))]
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
            entries: scan.index_mut().lookup(name),
            complete: false,
        })
    }
}
