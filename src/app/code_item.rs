//! The code item that holds the cursor, for the title of the view (#797).
//!
//! The name needs a grammar pass over the whole file. A code filter or `D`
//! makes that pass on the main thread, because its answer waits for it. The
//! name can come later, so its pass runs on a worker, and only for a file
//! that has or had the focus: a walk through the explorer starts none.

use super::App;
use crate::syntax::{CodeItems, Name};
use crate::widgets::Focus;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};

/// The largest text scanned for the name alone, in bytes: the size from
/// which the project index skips a file, and the tree-sitter scan too.
const MAX_BYTES: u64 = crate::views::read::MAX_PREVIEW_BYTES;

#[derive(Default)]
enum Scan {
    #[default]
    Idle,
    Running(Receiver<Arc<CodeItems>>),
    /// No thread, or a panic: not tried again for this document.
    Failed,
}

/// The name in the title: whether it is on, and the scan it needs.
#[derive(Default)]
pub(super) struct CodeItemName {
    /// `[view] code_item`, resolved by `Config::code_item`.
    on: bool,
    /// The file that had the focus. It keeps its name when the focus goes
    /// to another pane, until another file shows.
    opened: Option<PathBuf>,
    scan: Scan,
}

impl CodeItemName {
    pub(super) fn new(on: bool) -> Self {
        Self {
            on,
            ..Self::default()
        }
    }

    /// The view shows the document of `path` now.
    pub(super) fn shows(&mut self, path: &Path) {
        self.forget();
        self.opened.take_if(|opened| opened != path);
    }

    /// Drop the scan that runs: the document has other lines now.
    pub(super) fn forget(&mut self) {
        self.scan = Scan::Idle;
    }
}

impl App<'_> {
    /// Start the scan when the file in the view needs one, or take its
    /// answer, and say whether the screen changed.
    pub(super) fn poll_code_items(&mut self) -> bool {
        if self.focus == Focus::View && self.code_item.opened.is_none() {
            self.code_item.opened = Some(self.view.filename().to_path_buf());
        }
        match &self.code_item.scan {
            Scan::Idle => {
                if self.wants_code_items() {
                    self.start_code_item_scan();
                }
                false
            }
            Scan::Running(answer) => match answer.try_recv() {
                Ok(found) => {
                    self.code_item.scan = Scan::Idle;
                    self.document.take_code_items(found);
                    true
                }
                Err(TryRecvError::Empty) => false,
                Err(TryRecvError::Disconnected) => {
                    log::error!("code item scan: the worker panicked");
                    self.code_item.scan = Scan::Failed;
                    false
                }
            },
            Scan::Failed => false,
        }
    }

    /// Whether the title can name a code item: a view such as a diff has the
    /// path of the file, but not its lines.
    fn names_code_item(&self) -> bool {
        self.code_item.on
            && (self.focus == Focus::View || self.code_item.opened.is_some())
            && self.shows_file_text()
    }

    /// A followed file is not scanned: each append would need a new scan
    /// of the whole file, and a scan that holds the lines makes the append
    /// copy them.
    fn wants_code_items(&self) -> bool {
        self.names_code_item()
            && !self.document.has_code_items()
            && !self.view.is_truncated()
            && !self.following_shown()
            && self.document.lines().text_len() as u64 <= MAX_BYTES
    }

    fn start_code_item_scan(&mut self) {
        let (send, answer) = std::sync::mpsc::channel();
        let scan = self.document.code_item_scan();
        let spawned = std::thread::Builder::new()
            .name("recon-code-items".into())
            .spawn(move || {
                // A send fails when the user left the file.
                let _ = send.send(scan());
            });
        self.code_item.scan = match spawned {
            Ok(_) => Scan::Running(answer),
            Err(err) => {
                log::warn!("code item scan: no worker thread ({err})");
                Scan::Failed
            }
        };
    }

    /// The innermost code item that holds the cursor. `None` between code
    /// items, and until a scan has its answer.
    pub(super) fn code_item_at_cursor(&self) -> Option<&Name> {
        if !self.names_code_item() {
            return None;
        }
        // Not `cursor_source`: with every line hidden, the cursor is on no
        // line.
        let row = self.document.source_at(self.view.cursor_visible_row())?;
        self.document.code_item_at(row)
    }
}
