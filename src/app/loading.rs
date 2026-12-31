//! Showing a file: the request to the view pipeline, the short wait for
//! its answer, and what happens when the answer comes late (#455, ADR 0007).
//!
//! The main thread never reads a file. It sends a job and waits up to
//! `WAIT` for the answer, so that raw and hex show as they did when they
//! were read here. A later answer is adopted by the event loop, and an
//! answer for a file the user has already left is dropped.

use super::App;
use crate::views::cycle::{HandOff, Steps, Table};
use crate::views::pool::{Executor, Request};
use crate::views::read::{self, Contents};
use crate::views::spool::Spooling;
use crate::views::{Done, Extent, Job, Shown, View};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How long the main thread waits for a view before it draws a
/// placeholder. Long enough for a raw or hex read, which then shows with no
/// "loading" frame; short enough that a slow view never stops a held key.
const WAIT: Duration = Duration::from_millis(30);

/// Files prefetched ahead of the selection in the direction of travel.
const PREFETCH_AHEAD: usize = 8;

/// Files prefetched behind the selection.
const PREFETCH_BEHIND: usize = 2;

/// A cell's width in pixels when the terminal does not report its size.
const ASSUMED_CELL_PX: u32 = 8;

/// What the pane shows while a view is late.
pub(super) const PLACEHOLDER: &str = "<loading…>";

/// The spinner's frames, one each `SPIN` while a view is late.
const SPINNER: [char; 10] = ['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];

const SPIN: Duration = Duration::from_millis(100);

/// Where the cursor goes once the view arrives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Landing {
    /// The top of the file: a new file, or a new view of one.
    Top,
    /// Back on this source line, or the nearest visible one: `r`, and a
    /// preview made whole.
    Keep(usize),
    /// The first interesting line from that end: a cross-file step.
    FirstInteresting { backwards: bool },
    /// The last visible line, at the bottom of the pane: a followed file
    /// read again while the cursor was at its end (#493).
    End,
    /// A place in the jump list (#738): this source line and column, or
    /// the nearest visible line.
    At { source: usize, column: usize },
    /// A definition that `D` goes to (#740): as `At`, but in hide mode a
    /// line that the filters hide shows first.
    Reveal { source: usize, column: usize },
}

/// A request whose answer has not come.
#[derive(Debug, Clone)]
struct Pending {
    path: PathBuf,
    extent: Extent,
    landing: Landing,
    since: Instant,
    /// The spinner frame last drawn.
    frame: u128,
}

impl Pending {
    /// The spinner frame for now: one each `SPIN` since the request.
    fn frame_now(&self) -> u128 {
        self.since.elapsed().as_millis() / SPIN.as_millis()
    }
}

/// The view pipeline as `App` sees it.
pub(super) struct Loading {
    /// Where jobs run: a pool in the app, a test executor under test.
    pub(super) executor: Box<dyn Executor>,
    table: Arc<Table>,
    steps: Steps,
    /// The number of the newest request. An answer with another number is
    /// for a file the user has left.
    generation: u64,
    pending: Option<Pending>,
    /// The row of the file on screen and the view the pane shows it in:
    /// the one asked for, or hex when raw failed. `None` when the pane does
    /// not show a file's content: a directory, an error, a placeholder.
    shown: Option<Shown>,
    /// The explorer entry the last preview was for, to tell the direction
    /// of travel.
    last_entry: Option<usize>,
    /// A terminal cell's width in pixels, for a command's `{px}` (#457).
    /// Asked of the terminal once, and again after a resize.
    cell_px: Option<u32>,
    /// Whether a directory listing leads each row with a filetype icon
    /// (#512).
    icons: crate::filetype::Icons,
    /// The size from which a file is read as an index (#51): a test sets
    /// it to a few bytes.
    pub(super) index_bytes: u64,
    /// Where a command view's large output goes, and from what size
    /// (#573): a test sets a few bytes.
    pub(super) spooling: Spooling,
}

/// No rows of the user's, and an executor that runs nothing: what a
/// `App::default()` holds until `App::new` builds the real one.
impl Default for Loading {
    fn default() -> Self {
        Self::new(
            Box::default(),
            Arc::new(Table::default()),
            crate::filetype::Icons::Off,
        )
    }
}

impl Loading {
    pub(super) fn new(
        executor: Box<dyn Executor>,
        table: Arc<Table>,
        icons: crate::filetype::Icons,
    ) -> Self {
        Self {
            executor,
            steps: Steps::new(&table),
            table,
            generation: 0,
            pending: None,
            shown: None,
            last_entry: None,
            cell_px: None,
            icons,
            index_bytes: crate::document::INDEX_BYTES,
            spooling: Spooling::default(),
        }
    }

    fn job(&self, path: &Path, extent: Extent, prefetch: bool, px: u32) -> Job {
        Job {
            path: path.to_path_buf(),
            extent,
            table: Arc::clone(&self.table),
            steps: self.steps.clone(),
            px,
            prefetch,
            icons: self.icons,
            index_bytes: self.index_bytes,
            spooling: self.spooling.clone(),
            cancel: None,
        }
    }

    /// The names of every view `view NAME` can choose that start with
    /// `partial`: the cycle of the file on screen first, in its order, then
    /// the others.
    pub(super) fn view_names(&self, partial: &str) -> Vec<String> {
        let cycle = self
            .shown
            .map_or(&[][..], |shown| self.table.views(shown.row));
        let others = self.table.every_view().filter(|view| !cycle.contains(view));
        cycle
            .iter()
            .copied()
            .chain(others)
            .map(|view| self.table.view_name(view))
            .filter(|name| name.starts_with(partial))
            .map(ToString::to_string)
            .collect()
    }

    /// The view on screen, for the status line: `None` for raw, which is
    /// what a file is unless the status line says otherwise.
    pub(super) fn view_badge(&self) -> Option<&str> {
        self.shown
            .map(|shown| shown.view)
            .filter(|view| *view != View::Raw)
            .map(|view| self.table.view_name(view))
    }

    /// Where `o` sends `path`, the file on screen (#456). The job that
    /// showed it read its head; only a file not shown yet is read here.
    pub(super) fn hand_off(&self, path: &Path) -> HandOff {
        self.table.hand_off(path, || {
            self.shown
                .map_or_else(|| read::head(path), |shown| shown.head)
        })
    }

    /// The view table and the steps, for a scan to tell which files open
    /// in a command view, and what it needs to run one (#659): the view
    /// cache is shared, so a file the scan ran its view for opens at once.
    pub(super) fn scan_views(&self) -> crate::scan::Views {
        crate::scan::Views {
            table: Arc::clone(&self.table),
            steps: self.steps.clone(),
            cache: self.executor.cache(),
            spooling: self.spooling.clone(),
            index_bytes: self.index_bytes,
        }
    }

    /// The steps, which a scan's answers depend on: a step to or from a
    /// command view changes which lines the scan matches.
    pub(super) fn steps(&self) -> &Steps {
        &self.steps
    }

    /// Whether the pane shows a file in a command view: lines that are not
    /// the file's, which only the view can match (ADR 0006).
    pub(super) fn shows_command(&self) -> bool {
        self.shown
            .is_some_and(|shown| self.table.command(shown.view).is_some())
    }

    /// Whether the pane shows a file's content, in any view: a place in
    /// it can go in the jump list (#738).
    pub(super) fn shows_file(&self) -> bool {
        self.shown.is_some()
    }

    /// Whether `path`, the file on screen, has a view other than raw to
    /// show, though the pane can show raw after that view failed (#518).
    pub(super) fn wants_a_view(&self, path: &Path) -> bool {
        let row = self.shown.map_or_else(
            || self.table.row_for(path, || read::head(path)),
            |shown| shown.row,
        );
        self.steps.view(&self.table, row, path) != View::Raw
    }

    /// Whether the pane shows a file's own text in the raw view: the one
    /// view follow mode works in (#493).
    pub(super) fn shows_raw(&self) -> bool {
        self.shown.is_some_and(|shown| shown.view == View::Raw)
    }

    /// The spinner's frame while a view is late.
    pub(super) fn spinner(&self) -> Option<char> {
        let pending = self.pending.as_ref()?;
        let frame = usize::try_from(pending.frame_now()).unwrap_or(0);
        Some(SPINNER[frame % SPINNER.len()])
    }

    /// The file a late view is for, while it is on its way.
    pub(super) fn pending_path(&self) -> Option<&Path> {
        self.pending.as_ref().map(|pending| pending.path.as_path())
    }

    /// Whether `path` is already on its way at `extent`.
    pub(super) fn is_pending(&self, path: &Path, extent: Extent) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|pending| pending.path == path && pending.extent == extent)
    }
}

impl App<'_> {
    /// Show `path` read to `extent`, and put the cursor where `landing`
    /// says. Waits up to `WAIT` for the answer; past that the pane shows a
    /// placeholder, and `drain_views` shows the file when it comes.
    ///
    /// A followed file is always read whole, so that its tail starts at its
    /// end (#493).
    pub(super) fn open_view(&mut self, path: &Path, extent: Extent, landing: Landing) {
        let extent = if self.following.is_followed(path) {
            Extent::Full
        } else {
            extent
        };
        self.opened += 1;
        // The view is about to show something else: a command that runs
        // for the one on screen stops, and its spool goes (#573).
        self.spool = None;
        let px = self.view_px();
        let loading = &mut self.loading;
        loading.steps.open(path);
        loading.generation += 1;
        let generation = loading.generation;
        let job = loading.job(path, extent, false, px);
        loading.executor.submit(Request { generation, job });
        loading.pending = Some(Pending {
            path: path.to_path_buf(),
            extent,
            landing,
            since: Instant::now(),
            frame: 0,
        });
        let deadline = Instant::now() + WAIT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.loading.executor.recv_timeout(left) {
                Some(answer) if answer.generation == generation => {
                    self.adopt_view(answer.done, landing);
                    return;
                }
                // An answer for a file the user has left.
                Some(_) => {}
                None => break,
            }
        }
        // `r` and a preview made whole keep the file on screen meanwhile.
        if !matches!(landing, Landing::Keep(_)) {
            self.show_contents(path, &Contents::message(PLACEHOLDER.to_string()));
        }
    }

    /// Show `contents` under `path`'s title: lines that are not a file's
    /// content, so the pane has no `Shown` view to step.
    fn show_contents(&mut self, path: &Path, contents: &Contents) {
        self.loading.shown = None;
        self.view.show(path, contents);
        self.sync_document(None);
        self.refresh_view_here();
        self.rewatch();
    }

    /// Show an empty view titled `path`, and drop any load still on its way,
    /// so it cannot land on top of the blank later.
    pub(super) fn show_nothing(&mut self, path: &Path) {
        self.loading.generation += 1;
        self.loading.pending = None;
        self.show_contents(path, &Contents::default());
    }

    /// Wait up to `limit` for the view on its way, and show it: say whether
    /// none is left pending. For tests outside the crate, which have no run
    /// loop to call `drain_views` and would otherwise race the load (#723).
    #[doc(hidden)]
    pub fn settle(&mut self, limit: Duration) -> bool {
        let deadline = Instant::now() + limit;
        loop {
            self.drain_views();
            if self.loading.pending.is_none() {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Show any answer that has come since the last wake, and say whether
    /// the screen needs drawing: for an answer, or a new spinner frame.
    pub(super) fn drain_views(&mut self) -> bool {
        let mut changed = false;
        while let Some(answer) = self.loading.executor.recv_timeout(Duration::ZERO) {
            let Some(pending) = self.loading.pending.as_ref() else {
                continue;
            };
            // Only the newest request is pending; any other answer is for a
            // file the user has left.
            if answer.generation == self.loading.generation {
                let landing = pending.landing;
                self.adopt_view(answer.done, landing);
                changed = true;
            }
        }
        // Drawn again once per spinner frame, not on every wake.
        changed
            || self.loading.pending.as_mut().is_some_and(|pending| {
                let frame = pending.frame_now();
                std::mem::replace(&mut pending.frame, frame) != frame
            })
    }

    /// Put an answer on screen.
    fn adopt_view(&mut self, mut done: Done, landing: Landing) {
        self.loading.pending = None;
        self.keep_spool(done.spool.take());
        let contents = &done.contents;
        self.view.show(&done.path, contents);
        self.view.set_facts(done.facts.as_ref());
        // A view that failed shows hex for a binary file and raw for any
        // other: the status line names the one on screen.
        let fell_back_to = if contents.hex { View::Hex } else { View::Raw };
        self.loading.shown = done
            .shown
            .filter(|_| contents.shows_the_file())
            .map(|shown| Shown {
                view: if contents.fallback.is_some() {
                    fell_back_to
                } else {
                    shown.view
                },
                ..shown
            });
        let stamp = done
            .facts
            .as_ref()
            .and_then(|facts| facts.modified.zip(facts.size));
        self.sync_document(stamp);
        self.land(landing);
        self.mark_from_view();
        self.rewatch();
        if let Some(shown) = done.shown
            && let Some(reason) = &contents.fallback
        {
            let table = &self.loading.table;
            let report = format!(
                "{} failed → {}: {reason}",
                table.view_name(shown.view),
                table.view_name(fell_back_to)
            );
            self.report(&report, true);
        }
    }

    /// Put the cursor where `landing` says, on the document just made.
    pub(super) fn land(&mut self, landing: Landing) {
        match landing {
            Landing::Top => self.refresh_view_here(),
            Landing::Keep(source) => {
                self.document.evaluate(&self.filters);
                self.filters.note_over_limit(self.document.over_limit());
                let row = self
                    .document
                    .nearest_visible(source)
                    .and_then(|nearest| self.document.visible_position(nearest))
                    .unwrap_or(0);
                self.place_cursor_on_visible_row(row);
            }
            Landing::FirstInteresting { backwards } => {
                self.refresh_view_here();
                if let Some(target) = self.first_interesting(backwards) {
                    self.land_on(target);
                }
            }
            Landing::End => {
                self.refresh_view_here();
                self.place_cursor_at_end();
            }
            Landing::At { source, column } | Landing::Reveal { source, column } => {
                self.refresh_view_here();
                if matches!(landing, Landing::Reveal { .. }) {
                    self.reveal_line(source);
                }
                // The nearest line: filters can hide the line, and the file
                // can be shorter now.
                if let Some(nearest) = self.document.nearest_visible(source) {
                    self.land_on(nearest);
                    self.view.set_cursor_col(column);
                }
            }
        }
    }

    /// Queue the views of the files near the explorer's selection, so that
    /// they are ready when the selection reaches them.
    pub(super) fn prefetch_near_selection(&mut self) {
        let entry = self.explorer.selected_entry();
        let backwards = matches!(
            (self.loading.last_entry, entry),
            (Some(last), Some(now)) if now < last
        );
        self.loading.last_entry = entry;
        let px = self.view_px();
        let jobs = self
            .explorer
            .files_near(PREFETCH_AHEAD, PREFETCH_BEHIND, backwards)
            .iter()
            .map(|path| self.loading.job(path, Extent::Preview, true, px))
            .collect();
        self.loading.executor.prefetch(jobs);
    }

    /// The view pane's text width in pixels, for `{px}` (#457): its columns
    /// times the terminal's cell width, or `ASSUMED_CELL_PX` when the
    /// terminal does not say. The cell width the terminal answered at
    /// startup comes first (#458): it is the size the picture is drawn at.
    /// In iTerm2 on a Retina display it is 22 px, and a Quick Look
    /// thumbnail made for less showed at a fraction of the pane.
    fn view_px(&mut self) -> u32 {
        let columns = u32::from(self.view_area.width.saturating_sub(2));
        if let Some(cell) = self.view.cell_width() {
            return columns * cell;
        }
        let cell = *self.loading.cell_px.get_or_insert_with(|| {
            crossterm::terminal::window_size()
                .ok()
                .filter(|size| size.width > 0 && size.columns > 0)
                .map_or(ASSUMED_CELL_PX, |size| {
                    u32::from(size.width) / u32::from(size.columns)
                })
        });
        columns * cell
    }

    /// The terminal changed size, and maybe its font: ask for the cell
    /// width again at the next request.
    pub(super) fn forget_cell_size(&mut self) {
        self.loading.cell_px = None;
    }

    /// Make a preview whole, keeping the cursor on its line. No-op when the
    /// view is not a preview, or the whole file is already on its way.
    ///
    /// Every path that uses the view calls this first: a key in the view,
    /// `n`/`N`, and a committed `/`. Without it, `n` would wrap inside the
    /// preview for ever, and `/` would report "no matches" for a pattern
    /// that only occurs past the preview's cap. The read is a job (#383):
    /// when it is late, the key acts on the preview, and the whole file
    /// replaces it with the cursor kept on its line.
    pub(super) fn promote_truncated_preview(&mut self) {
        let path = self.view.filename().to_path_buf();
        if !self.file_view_truncated() || self.loading.is_pending(&path, Extent::Full) {
            return;
        }
        let source = self.cursor_source();
        self.open_view(&path, Extent::Full, Landing::Keep(source));
    }

    /// How much of the file on screen is read: a new read of it reads as
    /// much again, so `r` on a preview of a 2 GB log stays a preview (#383).
    pub(super) fn current_extent(&self) -> Extent {
        if self.file_view_truncated() {
            Extent::Preview
        } else {
            Extent::Full
        }
    }

    /// `-`: the next view in the file's cycle, back to the first after the
    /// last. The step holds for every file of the same row for the session.
    /// From a view of no cycle, `-` shows the view the step is at.
    pub(super) fn next_view(&mut self) {
        let Some(shown) = self.loading.shown else {
            self.report(NO_FILE, false);
            return;
        };
        // From a view `view NAME` chose outside the cycle, back to the
        // step's view.
        if !self.loading.steps.back() {
            if self.loading.table.views(shown.row).len() < 2 {
                self.report("this file has one view", false);
                return;
            }
            self.loading.steps.next(&self.loading.table, shown.row);
        }
        let path = self.view.filename().to_path_buf();
        self.open_view(&path, self.current_extent(), Landing::Top);
    }

    /// `view NAME`: show the open file in the view called `name`. A view
    /// of the file's cycle steps the cycle there, as `-` does; any other
    /// view holds for this file only, until another file opens.
    pub(super) fn choose_view(&mut self, name: &str) -> Result<(), String> {
        let shown = self.loading.shown.ok_or_else(|| NO_FILE.to_string())?;
        let view = self
            .loading
            .table
            .view_named(name)
            .ok_or_else(|| format!("not a view: {name}"))?;
        let path = self.view.filename().to_path_buf();
        self.loading
            .steps
            .choose(&self.loading.table, shown.row, &path, view);
        self.open_view(&path, self.current_extent(), Landing::Top);
        Ok(())
    }
}

/// What `-` and `view NAME` say when the pane shows no file's content.
const NO_FILE: &str = "no file to show in another view";
