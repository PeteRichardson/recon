//! `:index` in the command palette (#739): scan the project of the open
//! file into a project index, while the session goes on.
//!
//! The index of each project root stays for the session, and on disk for
//! the next sessions (#743). A second `:index` of the same project scans
//! it again from that index: the scan reads only the files that are new or
//! changed, and the index serves, complete, while it runs.

use super::App;
use super::filter_editor::grouped;
use crate::config::Config;
use crate::editor;
use crate::keymap::ActionId;
use crate::project_index::{Cache, Entry, Index, Scan};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The most source files a project can have for its scan to start on its
/// own (#741). A larger project waits for `:index`.
const AUTO_LIMIT: usize = 20_000;

/// What the status row says when the scan that runs ends.
#[derive(Default)]
enum Ending {
    /// The result: the files, the code items and the time. `:index` asked
    /// for the scan.
    #[default]
    Result,
    /// Nothing: the scan started on its own (#741).
    Nothing,
    /// Whether the index has this name: a `D` that found no definition of
    /// it in the file started the scan (#742).
    Name(String),
}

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
    /// What the end of the scan that runs reports.
    ending: Ending,
    /// Whether a scan can start with no command (#741, #742): `[index]
    /// auto`.
    auto: bool,
    /// The most source files for a scan that starts on its own. A test can
    /// make it small.
    pub(super) limit: usize,
    /// Scan on threads under test too.
    #[cfg(test)]
    pub(super) on_threads: bool,
}

impl Indexing {
    /// No index yet, the folder that keeps the index of each project
    /// between sessions, and whether a scan can start with no command.
    pub(super) fn new(cache: Option<PathBuf>, auto: bool) -> Self {
        Self {
            cache: cache.map(|dir| Cache {
                dir,
                build: crate::config::LONG_VERSION,
            }),
            limit: AUTO_LIMIT,
            auto,
            ..Self::default()
        }
    }

    /// A scan of the project at `root`, `from` its index if it has one,
    /// that stops over `limit` files: on threads, or under test in the
    /// caller's thread, one file for each poll.
    fn scan(
        &self,
        root: PathBuf,
        from: Option<Index>,
        limit: Option<usize>,
    ) -> Result<Scan, String> {
        #[cfg(test)]
        if !self.on_threads {
            return Ok(Scan::here(root, from, limit));
        }
        Scan::start(root, from, crate::views::pool::workers(), limit)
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
    /// Start the project index on its own (#741): recon that starts on the
    /// root folder of a project scans it as `:index` does, with no result
    /// on the status row.
    #[must_use]
    pub fn with_auto_index(mut self, config: &Config) -> Self {
        let folder = crate::path::lexical_absolute(Path::new(config.path_or_current_dir()));
        self.scan_alone(folder, Ending::Nothing);
        self
    }

    /// `D` found no definition of `name` in the file (#742): start the scan
    /// of the project of the file, if it can start with no command. Its
    /// end says whether the index has the name. `false` when it did not
    /// start.
    pub(super) fn index_on_miss(&mut self, name: &str) -> bool {
        // One scan runs at a time: a scan of another project goes on.
        if self.indexing.running.is_some() {
            return false;
        }
        let root = self.index_root();
        self.scan_alone(root, Ending::Name(name.to_string()))
    }

    /// `D` found no definition of `name` in the index of the scan that a
    /// miss started, which is not complete yet: the end of the scan
    /// answers for this name, in place of the name before.
    pub(super) fn miss_during_scan(&mut self, name: &str) {
        if let Ending::Name(wanted) = &mut self.indexing.ending {
            *wanted = name.to_string();
        }
    }

    /// Start the scan of the project at `root` with no command, to end
    /// with `ending`: when `[index] auto` is on, and `root` is a folder,
    /// not the folder of links of a `--files-from` list, that itself holds
    /// a project marker, and not the home folder, which holds much more
    /// than one project. The scan stops over the limit. `false` when it
    /// did not start.
    fn scan_alone(&mut self, root: PathBuf, ending: Ending) -> bool {
        let home = self.home.as_deref().map(Path::new);
        let alone = self.indexing.auto
            && self.links.is_none()
            && root.is_dir()
            && editor::is_project_root(&root)
            && home != Some(root.as_path());
        if !alone || self.start_scan(root, Some(self.indexing.limit)).is_err() {
            return false;
        }
        self.indexing.ending = ending;
        true
    }

    /// `index`: scan the project of the file in the view, or of the
    /// explorer's folder when the view shows no file.
    pub(super) fn index_project(&mut self) -> Result<(), String> {
        let root = self.index_root();
        if let Some(scan) = &self.indexing.running {
            if scan.root() == root {
                // The user asked for this scan: it shows its result too.
                self.indexing.ending = Ending::Result;
                return Ok(());
            }
            return Err(format!(
                "index: a scan of {} is running",
                crate::path::file_label(scan.root())
            ));
        }
        self.start_scan(root, None)
    }

    /// Scan the project at `root`, from its index in the session or on
    /// disk if it has one. The scan stops over `limit` files.
    fn start_scan(&mut self, root: PathBuf, limit: Option<usize>) -> Result<(), String> {
        let from = self
            .indexing
            .done
            .remove(&root)
            .or_else(|| self.indexing.cache.as_ref()?.load(&root));
        // An index from an earlier scan holds the whole project, and the
        // scan reads only what changed: the size of the project is no cost.
        let limit = limit.filter(|_| from.is_none());
        let scan = self.indexing.scan(root, from, limit)?;
        self.indexing.shown = scan.progress();
        self.indexing.running = Some(scan);
        self.indexing.ending = Ending::Result;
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
        if scan.too_large() {
            // What it read is a part of the project: keep none of it.
            self.report("project is large: use :index to scan it", false);
            return true;
        }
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
        let mut index = scanned.index;
        let text = match std::mem::take(&mut self.indexing.ending) {
            Ending::Result => Some(text),
            Ending::Nothing => None,
            Ending::Name(name) if index.lookup(&name).is_empty() => {
                Some(format!("no definition of {name} in the project"))
            }
            Ending::Name(name) => Some(match self.keymap.label_for(ActionId::ViewDefinition) {
                Some(key) => format!("{name} found in the project index: press {key} again"),
                None => format!("{name} found in the project index"),
            }),
        };
        self.indexing.done.insert(scanned.root, index);
        if let Some(text) = text {
            self.report(&text, false);
        }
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
