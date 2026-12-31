//! `q` under `--emit`, when the output needs work the panes have not done
//! (#351, #352).
//!
//! `--emit lines` over a file the view holds only a preview of must read the
//! rest; `--emit files` while the scan has files to answer must wait for
//! them. Either way recon completes the work rather than emitting the part
//! it has, and the user can cancel it: the TUI stays up, the status row
//! shows progress, and `finishing.cancel` (Ctrl-c or Esc) ends the session
//! with nothing on stdout and exit 130.
//!
//! The file is read on a thread of its own, one line at a time, and the
//! lines it emits go to a spool file rather than to memory, so a 20 GB log
//! is slow and never dangerous. The files are read by the scan worker that
//! was already reading them; this only waits for its answers.

use super::viewport::is_interesting;
use super::{App, AppState};
use crate::document::{self, Mode};
use crate::emit;
use crate::filter::ActiveFilters;
use crate::keymap::ActionId;
use crate::syntax::KindSet;
use std::io::{self, BufWriter, Write};
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};

/// The work `q` started, while it runs.
#[derive(Debug)]
pub(super) enum Finish {
    /// The whole of a file the view holds a preview of.
    Lines(LinesJob),
    /// The files the scan has not answered yet. The scan worker reads them;
    /// nothing here does.
    Files,
}

/// The thread reading the rest of a file for `--emit lines`.
#[derive(Debug)]
pub(super) struct LinesJob {
    path: PathBuf,
    cancel: Arc<AtomicBool>,
    /// Bytes read so far, written by the thread.
    read: Arc<AtomicU64>,
    /// The file's length when the read started.
    total: u64,
    done: Receiver<io::Result<Option<Streamed>>>,
}

/// A file read to its end, with its visible lines in a spool.
#[derive(Debug)]
pub(super) struct Streamed {
    /// The spool, taken once by whoever prints or writes it. An `Option`
    /// because `Streamed` implements `Drop` (#648), and a `Drop` type
    /// cannot be moved out of field by field: the exit path takes the
    /// spool instead.
    spool: Option<std::fs::File>,
    emitted: usize,
    interesting: usize,
    /// A finished output file that has not been placed yet: `:w`'s `then`
    /// step writes beside the target and hands the path here, and
    /// `poll_write` renames it into place. A cancel takes the job before
    /// the answer is read, so the answer — this struct and the path in it
    /// — can be dropped unread; the `Drop` below removes the file, which
    /// is what keeps "nothing written" true (#648).
    artifact: Option<PathBuf>,
}

impl App<'_> {
    /// `q`: quit and emit — after the work the output still needs, if it
    /// needs any.
    ///
    /// A file set changed in memory stops the first `q` with a warning
    /// (#348): nothing saves the change, and the session holds the only
    /// copy. A second `q` quits. `Q` never asks.
    pub(super) fn quit_emitting(&mut self) {
        if !self.quit_confirmed
            && let Some(warning) = self.unsaved_warning()
        {
            self.report(&warning, true);
            self.quit_warned = true;
            return;
        }
        self.finish_pass_here();
        let finish = match self.emit {
            Some(emit::Emit::Lines) if self.lines_need_finishing() => {
                Some(Finish::Lines(self.start_lines_job(Ok)))
            }
            Some(emit::Emit::Files) if self.files_need_finishing() => Some(Finish::Files),
            _ => None,
        };
        self.state = if finish.is_some() {
            AppState::Finishing
        } else {
            AppState::Quit { emit: true }
        };
        self.finishing = finish;
    }

    /// What the first `q` says when a file set has changes no file holds,
    /// or `None` when every one is as its file has it.
    fn unsaved_warning(&self) -> Option<String> {
        let sets = self.filters.unsaved_sets();
        let names = match sets.as_slice() {
            [] => return None,
            [one] => format!("set {one:?} has"),
            more => format!(
                "sets {} have",
                more.iter()
                    .map(|name| format!("{name:?}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        };
        let key = self
            .keymap
            .label_for(ActionId::GlobalQuit)
            .unwrap_or("quit");
        Some(format!(
            "{names} changes that are not saved: {key} again to quit"
        ))
    }

    /// Start the read of the whole file the view shows, for the lines
    /// visible now, with `then` run on the thread once the spool is full.
    pub(super) fn start_lines_job(
        &self,
        then: impl FnOnce(Streamed) -> io::Result<Streamed> + Send + 'static,
    ) -> LinesJob {
        // As `Document::emitted`.
        let mut filters = self.filters.snapshot();
        if !self.emit_neighbors {
            filters.clear_neighbors();
        }
        LinesJob::start(
            self.view.filename(),
            self.view.type_name(),
            filters,
            self.document.mode(),
            self.line_numbers,
            then,
        )
    }

    /// The end of a progress line: the key that cancels the work, when
    /// the keymap in force binds `action` to one.
    pub(super) fn with_cancel_key(&self, progress: String, action: ActionId) -> String {
        match self.keymap.label_for(action) {
            Some(key) => format!("{progress} — {key} to cancel"),
            None => progress,
        }
    }

    /// Whether `--emit lines` needs more of the file than the view holds:
    /// the view is showing a file's text, and only a preview of it (#351).
    pub(super) fn lines_need_finishing(&self) -> bool {
        !self.view.showing_directory() && self.view.is_text() && self.view.is_truncated()
    }

    /// Whether `--emit files` would list a file the scan has not answered
    /// (#352). Dim mode lists it either way, but its answer is what the
    /// summary counts, and a completed run has no "unscanned".
    fn files_need_finishing(&self) -> bool {
        self.filters.is_scanning()
            && self
                .explorer
                .listed_files()
                .iter()
                .any(|file| file.matched.is_none())
    }

    /// See whether the work `q` started is done, and end the session when it
    /// is. Returns whether the screen needs drawing again.
    pub(super) fn poll_finish(&mut self) -> bool {
        let before = self.finishing_text();
        let done = match &self.finishing {
            None => return false,
            Some(Finish::Files) => !self.files_need_finishing(),
            Some(Finish::Lines(job)) => match job.poll() {
                Some(result) => {
                    self.finished = Some(self.streamed_exit(&job.path, result));
                    true
                }
                None => false,
            },
        };
        if done {
            self.finishing = None;
            self.state = AppState::Quit { emit: true };
            return true;
        }
        self.finishing_text() != before
    }

    /// `finishing.cancel`: stop the work and emit nothing.
    pub(super) fn cancel_finish(&mut self) {
        self.stop_finishing();
        self.state = AppState::Cancelled;
    }

    /// Stop the work `q` started, if any is running. The caller says what
    /// state the session ends in.
    pub(super) fn stop_finishing(&mut self) {
        if let Some(Finish::Lines(job)) = &self.finishing {
            job.stop();
        }
        self.finishing = None;
    }

    /// What the status row says while the work runs: how far it has got,
    /// and the key that cancels it, as the keymap in force binds it.
    pub(super) fn finishing_text(&self) -> Option<String> {
        let progress = match self.finishing.as_ref()? {
            Finish::Lines(job) => format!(
                "finishing {}: {}",
                crate::path::file_label(&job.path),
                job.progress(),
            ),
            Finish::Files => {
                let (answered, total) = self.explorer.answered();
                format!("finishing: {answered} of {total} files scanned")
            }
        };
        Some(self.with_cancel_key(progress, ActionId::FinishingCancel))
    }

    /// The session's result from the reading thread's.
    fn streamed_exit(&self, path: &Path, result: io::Result<Option<Streamed>>) -> emit::Exit {
        match result {
            Ok(Some(mut streamed)) => emit::Exit::Spooled {
                summary: self.lines_summary(streamed.emitted, streamed.interesting),
                spool: streamed
                    .spool
                    .take()
                    .expect("the spool is handed over once"),
            },
            // Only a cancel stops the thread early, and a cancel ends the
            // session before its answer is read.
            Ok(None) => emit::Exit::Cancelled,
            // Nothing on stdout: part of a file is not the file. Exit 2 is
            // batch mode's code for an input that could not be read.
            Err(err) => emit::Exit::Emit {
                lines: Vec::new(),
                summary: format!("recon: cannot read {}: {err}", path.display()),
                failed: 1,
            },
        }
    }
}

impl Streamed {
    /// Copy the visible lines to `out`, as `q` prints them.
    pub(super) fn copy_to(&mut self, out: &mut impl Write) -> io::Result<()> {
        emit::write_spool(self.spool.as_mut().expect("the spool is read once"), out)
    }

    /// How many lines the spool holds.
    pub(super) fn emitted(&self) -> usize {
        self.emitted
    }

    /// Attach the output file the `then` step made, for whoever reads the
    /// answer to place — or, when the answer is dropped unread, remove.
    pub(super) fn with_artifact(mut self, path: PathBuf) -> Self {
        self.artifact = Some(path);
        self
    }

    /// Take the artifact out, once the caller has placed or removed it.
    pub(super) fn take_artifact(&mut self) -> Option<PathBuf> {
        self.artifact.take()
    }
}

impl Drop for Streamed {
    fn drop(&mut self) {
        // A canceled write's answer is dropped without ever being read: the
        // `Writing` went with the cancel, and the thread's result now has
        // nowhere to go. The artifact is the output made beside the target
        // — removing it here is what keeps "nothing written" true whatever
        // the thread had reached when the cancel landed (#648).
        if let Some(path) = &self.artifact {
            let _ = std::fs::remove_file(path);
        }
    }
}

impl LinesJob {
    fn start(
        path: &Path,
        type_name: &Path,
        filters: ActiveFilters,
        mode: Mode,
        line_numbers: bool,
        then: impl FnOnce(Streamed) -> io::Result<Streamed> + Send + 'static,
    ) -> Self {
        let path = path.to_path_buf();
        let type_name = type_name.to_path_buf();
        let cancel = Arc::new(AtomicBool::new(false));
        let read = Arc::new(AtomicU64::new(0));
        let total = std::fs::metadata(&path).map_or(0, |meta| meta.len());
        let (send, done) = std::sync::mpsc::channel();
        {
            let (path, cancel, read) = (path.clone(), Arc::clone(&cancel), Arc::clone(&read));
            std::thread::spawn(move || {
                let result = stream(
                    &path,
                    &type_name,
                    &filters,
                    mode,
                    line_numbers,
                    &cancel,
                    &read,
                )
                .and_then(|streamed| streamed.map(then).transpose());
                // The receiver is gone only when the session ended first.
                let _ = send.send(result);
            });
        }
        Self {
            path,
            cancel,
            read,
            total,
            done,
        }
    }

    /// The thread's answer, or `None` while it reads.
    pub(super) fn poll(&self) -> Option<io::Result<Option<Streamed>>> {
        match self.done.try_recv() {
            Ok(result) => Some(result),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                Some(Err(io::Error::other("the reading thread stopped")))
            }
        }
    }

    /// Tell the thread to stop. It answers `None`, which nothing waits for.
    pub(super) fn stop(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    /// How far the read has got: `1.2 MB of 3.4 MB`.
    pub(super) fn progress(&self) -> String {
        format!(
            "{} of {}",
            size(self.read.load(Ordering::Relaxed).min(self.total)),
            size(self.total),
        )
    }
}

/// Read `path` to its end, and write the lines visible in `mode` to a spool,
/// each prefixed by its line number and a tab under `-n` — what
/// `collect_lines` emits from a document held whole, from a file that is
/// not. `None` when `cancel` stopped it. `type_name` is the name that says
/// the file's type: `path`, or the one `--type` gives (#518).
///
/// A code filter needs the grammar of the whole file, which one line
/// at a time cannot give, so with one enabled the file is read whole, as
/// the view reads it when it is promoted.
pub(super) fn stream(
    path: &Path,
    type_name: &Path,
    filters: &ActiveFilters,
    mode: Mode,
    line_numbers: bool,
    cancel: &AtomicBool,
    read: &AtomicU64,
) -> io::Result<Option<Streamed>> {
    let mut out = BufWriter::new(emit::spool()?);
    let (mut emitted, mut interesting) = (0, 0);
    let mut put = |row: usize, text: &str| -> io::Result<()> {
        if line_numbers {
            write!(out, "{}\t", row + 1)?;
        }
        out.write_all(text.as_bytes())?;
        out.write_all(b"\n")?;
        emitted += 1;
        Ok(())
    };
    let complete = if filters.needs_kinds() {
        let mut whole = document::Document::read_as(path, type_name, document::INDEX_BYTES)?;
        read.store(
            std::fs::metadata(path).map_or(0, |meta| meta.len()),
            Ordering::Relaxed,
        );
        whole.set_mode(mode);
        whole.evaluate(filters);
        interesting = whole.interesting_count();
        let mut complete = true;
        let mut written = Ok(());
        whole
            .lines()
            .try_each_of(whole.visible().iter(), |row, text| {
                if cancel.load(Ordering::Relaxed) {
                    complete = false;
                    return ControlFlow::Break(());
                }
                written = put(row, text);
                if written.is_ok() {
                    ControlFlow::Continue(())
                } else {
                    ControlFlow::Break(())
                }
            });
        written?;
        complete
    } else {
        let mut shown = document::Shown::new(filters, mode);
        let mut pass = filters.pass();
        let mut row = 0;
        document::each_line(path, read, |text| {
            if cancel.load(Ordering::Relaxed) {
                return Ok(false);
            }
            let verdict = pass.verdict(&text, KindSet::EMPTY);
            if is_interesting(verdict) {
                interesting += 1;
            }
            shown.line(row, &text, verdict, &mut put)?;
            row += 1;
            Ok(true)
        })?
    };
    if !complete {
        return Ok(None);
    }
    let spool = out.into_inner().map_err(io::IntoInnerError::into_error)?;
    Ok(Some(Streamed {
        spool: Some(spool),
        emitted,
        interesting,
        artifact: None,
    }))
}

/// A byte count for the progress line: `812 B`, `4.1 KB`, `20.0 GB`.
pub(super) fn size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1000 {
        return format!("{bytes} B");
    }
    #[allow(clippy::cast_precision_loss)]
    let mut value = bytes as f64 / 1000.0;
    let mut unit = 0;
    while value >= 1000.0 && unit < UNITS.len() - 1 {
        value /= 1000.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::fixture_file;
    use std::io::{Read, Seek, SeekFrom};

    /// #587: a file read a line at a time gives the neighbor lines a file
    /// held whole does: the one before a match too, after it was read.
    #[test]
    fn a_streamed_file_emits_the_neighbor_lines() {
        let file = fixture_file("finish_stream_neighbors.log", b"a\nb\nhit\nc\nd\n");
        let filters = crate::filter::test_support::with_count("hit", 1, 1);
        let (cancel, read) = (AtomicBool::new(false), AtomicU64::new(0));
        let mut streamed = stream(
            &file,
            &file,
            &filters,
            Mode::FilteredOnly,
            true,
            &cancel,
            &read,
        )
        .expect("readable")
        .expect("not cancelled");
        let mut text = String::new();
        let spool = streamed.spool.as_mut().expect("the spool is there");
        spool.seek(SeekFrom::Start(0)).expect("seek");
        spool.read_to_string(&mut text).expect("utf-8");
        assert_eq!(text, "2\tb\n3\thit\n4\tc\n");
        assert_eq!((streamed.emitted, streamed.interesting), (3, 1));
    }

    #[test]
    fn sizes_read_as_a_person_would_say_them() {
        assert_eq!(size(812), "812 B");
        assert_eq!(size(4_100), "4.1 KB");
        assert_eq!(size(20_000_000_000), "20.0 GB");
    }
}
