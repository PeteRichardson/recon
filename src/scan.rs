//! Which files would show a line under the active filters — answered in the
//! background, one file at a time, without loading any of them (#119).
//!
//! Two layers, kept apart so the interesting behaviour is testable without a
//! thread. [`scan`] is a pure core over any `BufRead`: it records which
//! patterns hit each line as a bitset and stops once the lines read mark the
//! file. [`Scanner`] is the thread that drives it per file and streams
//! [`Scanned`] results over a channel.
//!
//! The bitsets are the point. A file matches under a mask iff some line's
//! bitset has a selecting bit and no excluding bit, and each require bit is
//! in a bitset with no excluding bit (#547) — a few integer ops — so a
//! filter toggle re-answers a whole folder with no I/O. See the design at
//! `docs/specs/2026-09-02-explorer-filter-matches-design.md`.

use crate::document::{self, Endian, Sniff};
use crate::filter::{Matcher, Owner};
use std::borrow::Cow;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Instant, SystemTime};

/// How far one file has been read, and what its lines matched.
///
/// `seen` holds every *distinct* per-line bitset met so far, deduplicated. It
/// stays tiny — a real log has single-digit distinct match combinations — so a
/// `Vec` with a linear `contains` beats a hash set. `scanned_to` is a byte
/// offset at a line boundary, which is what lets a later scan resume rather
/// than restart. `eof` says whether `seen` is complete — or an error ended
/// the read; either way nothing more can be read.
///
/// `in_view` says that the file opens in a command view that a scan does
/// not run (`prefetch = false`, `spool = true`, or a picture), so the scan
/// did not read it: the filters run on the lines of the view (ADR 0006),
/// and the raw bytes cannot say which of those lines match. `seen` is then
/// empty and the answer is never known from the scan. A command view that
/// a scan runs gives its lines' answer, not `in_view` (#659).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Progress {
    pub seen: Vec<crate::filter::Bits>,
    pub scanned_to: u64,
    pub eof: bool,
    pub in_view: bool,
}

impl Progress {
    /// A file whose command view the scan did not run, or whose output went
    /// to a spool: `in_view`, and nothing more to read.
    #[must_use]
    pub fn not_run() -> Self {
        Self {
            in_view: true,
            eof: true,
            ..Self::default()
        }
    }

    /// As [`Record::answer`], which is this under the stamp it was read at.
    #[must_use]
    pub fn answer(&self, m: &Matcher) -> Option<bool> {
        if self.in_view {
            return None;
        }
        if m.marks(&self.seen) {
            return Some(true);
        }
        if self.eof {
            return Some(false);
        }
        None
    }
}

/// `(mtime, len)` of a file when it was scanned. A mismatch on re-stat means
/// the file changed; [`grew`] says whether the record can still be resumed.
pub type Stamp = (SystemTime, u64);

/// The most bytes of one line that are read and matched. The rest of the
/// line, up to its newline, is skipped and never held in memory, so a huge file
/// with no newline costs a pass over the disk, not its size in memory (#399).
pub const LINE_MAX_BYTES: u64 = 1 << 20;

/// Whether a file stamped `held` when `progress` was read, and `now` on disk,
/// only grew: its length went up, and the read stopped inside the old length.
///
/// That is the `tail -F` rule (#358): a log is appended to, so the bytes
/// already read are still there and the scan resumes at `scanned_to`. A
/// shorter file, or one of the same length with a new mtime, was rewritten
/// and is read from the top. A file rewritten to a greater length looks the
/// same as one that grew; `resume_at_line` catches the case where that
/// leaves `scanned_to` inside a line, and the rest is the price of the rule.
#[must_use]
pub fn grew(held: Option<Stamp>, now: Option<Stamp>, progress: &Progress) -> bool {
    matches!((held, now), (Some((_, old)), Some((_, new))) if new > old && progress.scanned_to <= old)
}

/// Read a file's [`Stamp`].
///
/// # Errors
/// Whatever `fs::metadata` reports — a missing file, no permission.
pub fn stamp(path: &Path) -> std::io::Result<Stamp> {
    stamp_of(&std::fs::metadata(path)?)
}

/// The stamp in `meta`, for a caller that has already stat'd the file.
pub fn stamp_of(meta: &std::fs::Metadata) -> std::io::Result<Stamp> {
    Ok((meta.modified()?, meta.len()))
}

/// One file's scan state, held in `App`'s cache.
///
/// `stamp` is `None` when the file could not be stat'd; two `None`s compare
/// equal, so an unreadable file is not re-tried on every poll.
#[derive(Debug, Clone)]
pub struct Record {
    pub stamp: Option<Stamp>,
    pub progress: Progress,
}

impl Record {
    /// Whether the file matches under `m`, if that can be known from what has
    /// been read. `None` means resume the scan from `progress.scanned_to`.
    ///
    /// Three outcomes, and the middle one is what makes early exit and the
    /// cache coexist: a selecting bitset answers yes at once; `eof` with none
    /// answers no; a partial read with none is the only case that costs I/O,
    /// and only for the unread remainder.
    #[must_use]
    pub fn answer(&self, m: &Matcher) -> Option<bool> {
        self.progress.answer(m)
    }

    /// Which filter selected the file, for its colour: the highest-ranked
    /// owner across every seen bitset.
    #[must_use]
    pub fn owner(&self, m: &Matcher) -> Option<Owner> {
        m.file_owner(&self.progress.seen)
    }
}

/// One file a [`Request`] asks for, named the way [`Scanned`] names its
/// answer (#171): `index` is the explorer row, `progress` is how far an
/// earlier scan got, so the worker resumes rather than restarts.
///
/// `stamp` is the stamp `progress` was read under. The worker stats the file
/// anyway, so it — not the UI thread — checks that the file is still the one
/// `progress` describes, and starts over when it is not (#156).
#[derive(Debug, Clone)]
pub struct FileToScan {
    pub index: usize,
    pub path: PathBuf,
    pub stamp: Option<Stamp>,
    pub progress: Progress,
}

/// One scan: which files, from where, matched with what.
///
/// `cache_id` is echoed on every [`Scanned`] so the receiver can drop results
/// from a cache that has since been replaced.
#[derive(Debug, Clone)]
pub struct Request {
    pub cache_id: u64,
    pub matcher: Matcher,
    pub files: Vec<FileToScan>,
    /// The directory the files are listed in, for the log (#491).
    pub dir: PathBuf,
    /// Which view each file opens in. A file that opens in a command view
    /// is matched on the lines of the view, or is `in_view` when a scan
    /// does not run that command. `None` reads every file raw.
    pub views: Option<Views>,
}

/// What the file view has when a scan starts: the view table and the cycle
/// steps say which view each file opens in, and the rest is what a scan
/// needs to run a command view (#659).
#[derive(Debug, Clone)]
pub struct Views {
    pub(crate) table: Arc<crate::views::cycle::Table>,
    pub(crate) steps: crate::views::cycle::Steps,
    /// The view cache (ADR 0007), shared with the view pool: a file that the
    /// scan ran its view for opens with no second run.
    pub(crate) cache: Option<Arc<crate::views::cache::Cache>>,
    pub(crate) spooling: crate::views::spool::Spooling,
    pub(crate) index_bytes: u64,
}

/// How a scan reads a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Opens {
    /// Its raw bytes are what the view shows.
    Raw,
    /// It opens in a command view that the scan must not run: one with
    /// `prefetch = false` or `spool = true`, or one that makes a picture.
    /// Its answer is `in_view`.
    NotRun,
    /// It opens in this command view, whose lines the scan matches.
    Command(crate::views::View),
}

impl Views {
    /// The views of `table` with no `-` step taken and no cache.
    #[cfg(test)]
    pub(crate) fn new(table: Arc<crate::views::cycle::Table>) -> Self {
        Self {
            steps: crate::views::cycle::Steps::new(&table),
            table,
            cache: None,
            spooling: crate::views::spool::Spooling::default(),
            index_bytes: document::INDEX_BYTES,
        }
    }

    /// How the scan reads `path`. Reads the file's head only when a row
    /// asks for it, and from the cache when a view job already read it.
    fn opens(&self, path: &Path) -> Opens {
        let head = || {
            let key = crate::views::cache::Key::of(path);
            let cached = self.cache.as_deref().zip(key.as_ref());
            crate::views::cached_head(path, cached)
        };
        let row = self.table.row_for(path, head);
        let view = self.steps.view(&self.table, row, path);
        match self.table.command(view) {
            None => Opens::Raw,
            Some(command) if !command.runs_unasked() || command.is_image() => Opens::NotRun,
            Some(_) => Opens::Command(view),
        }
    }

    /// The lines of `path` in `view`, matched to the end. Not known when the
    /// output went to a spool, or when a cancel came while the command ran:
    /// a later scan runs it again.
    fn scan(
        &self,
        path: &Path,
        view: crate::views::View,
        matcher: &Matcher,
        cancel: &Arc<AtomicBool>,
    ) -> Progress {
        let job = crate::views::Job {
            steps: self.steps.clone(),
            // Work for each file that no one asked for: logged at `Trace`.
            prefetch: true,
            // A new scan kills this one's command.
            cancel: Some(Arc::clone(cancel)),
            ..crate::views::Job::whole(path, &self.table, &self.spooling, self.index_bytes)
        };
        crate::views::scan_lines(&job, view, self.cache.as_deref())
            .map_or_else(Progress::not_run, |lines| scan_all(lines.iter(), matcher))
    }
}

/// One file's result. `index` is the explorer row the request named; the
/// receiver checks it still names `path` before using it.
#[derive(Debug, Clone)]
pub struct Scanned {
    pub cache_id: u64,
    pub index: usize,
    pub path: PathBuf,
    pub stamp: Option<Stamp>,
    pub progress: Progress,
}

/// Something that runs scan requests. `&self`, like `editor::Launcher`, so a
/// test can hold an `Rc` to a recording double while `App` owns the box.
pub trait Scan {
    /// Start scanning. An in-flight scan is cancelled first; its partial
    /// results still arrive.
    fn start(&self, request: Request);
    /// Stop the in-flight scan, if any.
    fn cancel(&self);
}

/// The real thing: at most one worker thread, results over an `mpsc` channel.
///
/// Holds no cache and no state between requests — that is `App`'s. Its one
/// piece of state is the cancel flag of the current worker.
pub struct Scanner {
    tx: Sender<Scanned>,
    cancel: Mutex<Arc<AtomicBool>>,
}

impl Scanner {
    #[must_use]
    pub fn new(tx: Sender<Scanned>) -> Self {
        Self {
            tx,
            cancel: Mutex::new(Arc::new(AtomicBool::new(false))),
        }
    }
}

impl Scan for Scanner {
    fn start(&self, request: Request) {
        self.cancel();
        let flag = Arc::new(AtomicBool::new(false));
        *self.cancel.lock().unwrap_or_else(PoisonError::into_inner) = Arc::clone(&flag);
        let tx = self.tx.clone();
        // `Builder` and not `thread::spawn`: spawn panics when the OS
        // refuses a thread, and takes the TUI down with it. A refusal here
        // costs the marking, which is worth a line in the log and nothing
        // more (#188).
        if let Err(err) = std::thread::Builder::new()
            .name("recon-scan".to_string())
            .spawn(move || worker(request, &tx, &flag))
        {
            log::warn!("cannot start the scan thread: {err}; files stay unmarked");
        }
    }

    fn cancel(&self) {
        self.cancel
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .store(true, Ordering::Relaxed);
    }
}

/// `scan`, with a panic turned into a finished file.
///
/// `Scanner` keeps its own `Sender`, so a worker that panics never
/// disconnects the channel: nothing on the receiving end can see it die,
/// and the file would stay `Unknown` for ever with nothing said. A caught
/// panic is reported as `eof: true` instead — the file is answered,
/// wrongly but finitely, and the explorer stops waiting (#188).
fn scan_caught(
    lines: impl Lines,
    matcher: &Matcher,
    progress: Progress,
    cancel: &AtomicBool,
) -> Progress {
    // `scan_lines` takes `progress` by value, so the closure moves it —
    // leaving nothing behind to fall back to once it has panicked. Clone
    // first so the caller's progress survives the unwind.
    let fallback = progress.clone();
    let guarded = std::panic::AssertUnwindSafe(|| scan_lines(lines, matcher, progress, cancel));
    std::panic::catch_unwind(guarded).unwrap_or_else(|_| {
        log::warn!("a file's scan panicked; it is reported as read to the end");
        Progress {
            eof: true,
            ..fallback
        }
    })
}

/// The thread body. One file at a time; a cancel between files stops the
/// walk, a cancel inside one returns that file's partial progress — and it is
/// still sent, so nothing read is thrown away.
///
/// The cancel check is *after* a file is processed, not before: a cancel can
/// land the instant a new worker is spawned, before it has run a single
/// instruction (thread creation is not instantaneous), and a check up front
/// would then drop the first file's result entirely. `scan` already handles
/// an already-cancelled flag — it returns `progress` unchanged on its first
/// check — so the file's (possibly untouched) result still reaches `tx`.
///
/// A file that opens in a command view (#659) goes to a helper thread,
/// which runs the command and matches its lines: a command spends its time
/// in a child process, so the commands run side by side, while this thread
/// reads the raw files. Helpers start only when a command view is met, up to
/// [`view_helpers`]; when none can start, this thread runs the commands
/// after the raw files.
///
/// The pass ends with a `Debug` record, and each file has its answer and
/// its time at `Trace` (#491).
fn worker(request: Request, tx: &Sender<Scanned>, cancel: &Arc<AtomicBool>) {
    let Request {
        cache_id,
        matcher,
        files,
        dir,
        views,
    } = request;
    let started = Instant::now();
    let total = files.len();
    let sent = std::sync::atomic::AtomicUsize::new(0);
    let stopped = AtomicBool::new(false);
    // Send one answer; whether the walk goes on.
    let send = |index, path: PathBuf, stamp, progress: Progress, file_started: Instant| {
        log_file(&path, &progress, &matcher, file_started);
        let delivered = tx.send(Scanned {
            cache_id,
            index,
            path,
            stamp,
            progress,
        });
        sent.fetch_add(1, Ordering::Relaxed);
        if delivered.is_err() || cancel.load(Ordering::Relaxed) {
            stopped.store(true, Ordering::Relaxed);
        }
        !stopped.load(Ordering::Relaxed)
    };
    let (jobs, queue) =
        std::sync::mpsc::channel::<(usize, PathBuf, Option<Stamp>, crate::views::View)>();
    let queue = Mutex::new(queue);
    // One helper: commands from the queue until it is empty and closed, or
    // the walk stops.
    let help = |views: &Views| {
        while !stopped.load(Ordering::Relaxed) {
            let next = queue.lock().unwrap_or_else(PoisonError::into_inner).recv();
            let Ok((index, path, stamp, view)) = next else {
                break;
            };
            let file_started = Instant::now();
            // A cancel before the command starts: no child to kill.
            if cancel.load(Ordering::Relaxed) {
                send(index, path, stamp, Progress::default(), file_started);
                break;
            }
            let guarded =
                std::panic::AssertUnwindSafe(|| views.scan(&path, view, &matcher, cancel));
            let progress = std::panic::catch_unwind(guarded).unwrap_or_else(|_| {
                log::warn!("a file's view scan panicked; it is reported as read to the end");
                Progress {
                    eof: true,
                    ..Progress::default()
                }
            });
            // A cancel while the command ran: what it gave is not complete.
            // This check, not the view's, decides what a cancelled file
            // reports.
            let progress = if cancel.load(Ordering::Relaxed) {
                Progress::default()
            } else {
                progress
            };
            send(index, path, stamp, progress, file_started);
        }
    };
    std::thread::scope(|scope| {
        // Each command file starts one more helper, up to `max`.
        let (max, mut helpers) = (view_helpers(), 0);
        for FileToScan {
            index,
            path,
            stamp: held,
            progress,
        } in files
        {
            let file_started = Instant::now();
            let stamp = stamp(&path).ok();
            let opens = views
                .as_ref()
                .map_or(Opens::Raw, |views| views.opens(&path));
            if let (Opens::Command(view), Some(views)) = (opens, &views) {
                if helpers < max {
                    let spawned = std::thread::Builder::new()
                        .name("recon-scan-view".to_string())
                        .spawn_scoped(scope, || help(views));
                    match spawned {
                        Ok(_) => helpers += 1,
                        // Not tried again: a refusal says the OS has no more.
                        Err(err) => {
                            log::warn!("cannot start a scan helper: {err}");
                            helpers = max;
                        }
                    }
                }
                // The receiver is on this frame, so the send cannot fail.
                let _ = jobs.send((index, path, stamp, view));
                continue;
            }
            let progress = if opens == Opens::NotRun {
                Progress::not_run()
            } else {
                scan_raw(&path, held, stamp, progress, &matcher, cancel)
            };
            if !send(index, path, stamp, progress, file_started) {
                break;
            }
        }
        drop(jobs);
        // The commands that are left, with the helpers, or alone when no
        // helper could start.
        if let Some(views) = &views {
            help(views);
        }
    });
    let sent = sent.into_inner();
    let took = started.elapsed();
    if sent == total {
        log::debug!(
            "scan pass ended in {}: {total} files in {took:.1?}",
            dir.display()
        );
    } else {
        log::debug!(
            "scan pass stopped in {}: {sent} of {total} files in {took:.1?}",
            dir.display()
        );
    }
}

/// How many helper threads a scan may run command views on (#659): as many
/// as the view pool has workers. A command waits on a child process, so the
/// helpers cost little of this process's time.
fn view_helpers() -> usize {
    crate::views::pool::workers()
}

/// One file's answer and its time, at `Trace` (#491).
fn log_file(path: &Path, progress: &Progress, matcher: &Matcher, started: Instant) {
    log::trace!(
        "{}: {} in {:.1?}",
        path.display(),
        match progress.answer(matcher) {
            _ if progress.in_view => "not known: its command view does not run for a scan",
            Some(true) => "yes",
            Some(false) => "no",
            None => "not known yet",
        },
        started.elapsed()
    );
}

/// Read the raw bytes of `path` from where `progress` stopped, under the
/// stamp `held` it was read at and `stamp` it has now.
fn scan_raw(
    path: &Path,
    held: Option<Stamp>,
    stamp: Option<Stamp>,
    progress: Progress,
    matcher: &Matcher,
    cancel: &AtomicBool,
) -> Progress {
    // Resuming a file that changed since `progress` was read would add
    // new bytes to old bitsets at an offset that may no longer be a line
    // boundary. `refresh_scan` no longer stats to catch this (#156), so
    // it is caught here, where the stat is already paid for. A file that
    // only grew keeps what was read, and its new end is read (#358).
    let progress = if stamp == held {
        progress
    } else if grew(held, stamp, &progress) {
        Progress {
            eof: false,
            ..progress
        }
    } else {
        Progress::default()
    };
    // `refuse_unreadable` first: a file replaced by a FIFO since the
    // listing would block `File::open` for ever and hold this thread
    // (#399).
    match document::refuse_unreadable(path).and_then(|()| File::open(path)) {
        Ok(file) => scan_file(file, matcher, progress, cancel),
        // Unreadable answers "no", complete: it will show nothing. Not
        // retried until its stamp changes.
        Err(err) => {
            log::warn!("{}: {err}", path.display());
            Progress {
                eof: true,
                ..progress
            }
        }
    }
}

/// Scan an open file from where `progress` stopped, and return how far it
/// got. The explorer's worker and `--emit files` both read a file this way.
///
/// The head is sniffed first, as the view sniffs it. A UTF-16 file with a
/// byte-order mark is decoded before it is matched: matched as raw bytes,
/// `E\0R\0R\0O\0R\0` never hits `ERROR`, and the explorer would say no
/// to a file the view colours (#357). Everything else is read as bytes, a
/// binary file included.
///
/// A read error ends the file: `eof`, with what was read so far.
pub fn scan_file<F: Read + Seek>(
    mut file: F,
    matcher: &Matcher,
    progress: Progress,
    cancel: &AtomicBool,
) -> Progress {
    let sniffed = file
        .seek(SeekFrom::Start(0))
        .and_then(|_| document::sniff(&mut file));
    let endian = match sniffed {
        Ok((Sniff::Utf16(endian), _)) => Some(endian),
        Ok((Sniff::Text | Sniff::Binary, _)) => None,
        Err(err) => {
            log::warn!("scan stopped early: {err}");
            return Progress {
                eof: true,
                ..progress
            };
        }
    };
    let newline: &[u8] = match endian {
        Some(Endian::Little) => &[b'\n', 0],
        Some(Endian::Big) => &[0, b'\n'],
        None => b"\n",
    };
    let progress = match resume_at_line(&mut file, progress, newline) {
        Ok(progress) => progress,
        Err(err) => {
            log::warn!("scan stopped early: {err}");
            return Progress {
                eof: true,
                ..Progress::default()
            };
        }
    };
    let reader = BufReader::new(file);
    match endian {
        Some(endian) => {
            let from_top = progress.scanned_to == 0;
            scan_caught(
                Utf16Lines::new(reader, endian, from_top),
                matcher,
                progress,
                cancel,
            )
        }
        None => scan_caught(ByteLines::new(reader), matcher, progress, cancel),
    }
}

/// Position `file` where the scan goes on: at `progress.scanned_to` when the
/// bytes just before it are a line end, else at the top with nothing kept.
///
/// `scanned_to` is a line boundary when it was read, but a file that grew
/// (#358) may have grown a line that was cut short: a last line written
/// without its newline yet. Resuming there would match its second half as a
/// line of its own, so the file is read again from the top. A seek or read
/// that fails also starts over: that costs a re-read but stays correct,
/// where a scan from an unknown position would give a wrong `scanned_to`.
fn resume_at_line<F: Read + Seek>(
    file: &mut F,
    progress: Progress,
    newline: &[u8],
) -> io::Result<Progress> {
    let at = progress.scanned_to;
    let ends_a_line = |file: &mut F| -> io::Result<bool> {
        let width = newline.len() as u64;
        if at < width {
            return Ok(false);
        }
        file.seek(SeekFrom::Start(at - width))?;
        let mut end = [0; 2];
        let end = &mut end[..newline.len()];
        Ok(read_up_to(file, end)? == end.len() && end == newline)
    };
    if at > 0 {
        match ends_a_line(file) {
            Ok(true) => return Ok(progress),
            Ok(false) => {}
            Err(err) => log::warn!("cannot resume at {at}: {err}"),
        }
    }
    file.seek(SeekFrom::Start(0))?;
    Ok(Progress::default())
}

/// Read into `buf` until it is full or the reader ends; how many bytes were
/// read.
fn read_up_to(reader: &mut impl Read, buf: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        match reader.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(read) => filled += read,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            Err(err) => return Err(err),
        }
    }
    Ok(filled)
}

/// A listed file whose stamp on disk is not the one its record holds, with
/// the stamp it has now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Moved {
    pub path: PathBuf,
    pub stamp: Option<Stamp>,
}

/// Stat every `(path, held stamp)` pair and return the files that moved.
///
/// One `stat` per file — on a 20,000-file folder or a network mount, far too
/// slow for the UI thread (#156). [`check_in_background`] runs it on a thread
/// of its own; tests call it directly.
#[must_use]
pub fn moved(held: Vec<(PathBuf, Option<Stamp>)>) -> Vec<Moved> {
    held.into_iter()
        .filter_map(|(path, held)| {
            let stamp = stamp(&path).ok();
            (stamp != held).then_some(Moved { path, stamp })
        })
        .collect()
}

/// Run [`moved`] on a thread and return where its one answer will arrive.
///
/// `None` when the OS refuses the thread: the poll is skipped, logged, and
/// tried again on the next interval — the same tolerance as `Scanner` (#188).
#[must_use]
pub fn check_in_background(held: Vec<(PathBuf, Option<Stamp>)>) -> Option<Receiver<Vec<Moved>>> {
    let (tx, rx) = std::sync::mpsc::channel();
    match std::thread::Builder::new()
        .name("recon-stamps".to_string())
        .spawn(move || {
            // The receiver may be gone by the time this is done — the app
            // quit. Nothing to report then.
            let _ = tx.send(moved(held));
        }) {
        Ok(_) => Some(rx),
        Err(err) => {
            log::warn!("cannot start the stamp thread: {err}; changes on disk go unseen");
            None
        }
    }
}

/// Runs nothing. So `App` can hold a `Box<dyn Scan>` in a `#[derive(Default)]`
/// struct without the field becoming an `Option` — the same reason
/// `editor::Launcher` has one. `App::new` replaces it with a real `Scanner`.
struct NoScanner;

impl Scan for NoScanner {
    fn start(&self, _: Request) {}
    fn cancel(&self) {}
}

impl Default for Box<dyn Scan> {
    fn default() -> Self {
        Box::new(NoScanner)
    }
}

/// Test doubles. `pub(crate)` so `app`'s tests can install one.
#[cfg(test)]
pub(crate) mod double {
    use super::{Request, Scan};
    use std::sync::{Mutex, PoisonError};

    /// Records every request and cancel, runs nothing.
    #[derive(Default)]
    pub(crate) struct RecordingScanner {
        pub requests: Mutex<Vec<Request>>,
        pub cancels: Mutex<usize>,
    }

    impl RecordingScanner {
        pub(crate) fn requests(&self) -> Vec<Request> {
            self.requests
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone()
        }
    }

    impl Scan for RecordingScanner {
        fn start(&self, request: Request) {
            self.requests
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(request);
        }

        fn cancel(&self) {
            *self.cancels.lock().unwrap_or_else(PoisonError::into_inner) += 1;
        }
    }

    impl Scan for std::rc::Rc<RecordingScanner> {
        fn start(&self, request: Request) {
            (**self).start(request);
        }

        fn cancel(&self) {
            (**self).cancel();
        }
    }
}

/// Read lines from `reader` — already positioned at `from.scanned_to` — and
/// record what each one matched, stopping once the lines read mark the
/// file, at EOF, or when `cancel` is set. [`scan_file`] is the same over a
/// file, with the sniff and the resume check.
#[must_use]
pub fn scan<R: BufRead>(
    reader: R,
    matcher: &Matcher,
    progress: Progress,
    cancel: &AtomicBool,
) -> Progress {
    scan_lines(ByteLines::new(reader), matcher, progress, cancel)
}

/// Every line of `lines`, matched to the end: the bitsets of lines already
/// in memory, such as a command view's (ADR 0006). No early exit, so `seen`
/// is complete and a later filter toggle answers with no new pass.
#[must_use]
pub fn scan_all<'a>(lines: impl Iterator<Item = Cow<'a, str>>, matcher: &Matcher) -> Progress {
    let mut pass = matcher.pass();
    let mut seen = Vec::new();
    for line in lines {
        let bits = pass.bits(&line);
        if !seen.contains(&bits) {
            seen.push(bits);
        }
    }
    Progress {
        seen,
        eof: true,
        ..Progress::default()
    }
}

/// One line at a time from a file, in the encoding it was sniffed as.
trait Lines {
    /// The next line, without its line end, and how many bytes of the file
    /// it took. `None` at the end of the file.
    fn next_line(&mut self) -> io::Result<Option<(u64, Cow<'_, str>)>>;
}

/// Lines as bytes, decoded lossily from UTF-8.
///
/// Bytes, not `str`: a log with one bad byte on line 40,000 must still get an
/// answer. `from_utf8_lossy` is a `Cow` that allocates only on an invalid line,
/// the same tolerance `read_lines` got in 7d6e587.
///
/// A line longer than [`LINE_MAX_BYTES`] is matched on its first
/// `LINE_MAX_BYTES` and the rest skipped to its newline (#399).
struct ByteLines<R> {
    reader: R,
    buf: Vec<u8>,
}

impl<R> ByteLines<R> {
    fn new(reader: R) -> Self {
        Self {
            reader,
            buf: Vec::new(),
        }
    }
}

impl<R: BufRead> Lines for ByteLines<R> {
    fn next_line(&mut self) -> io::Result<Option<(u64, Cow<'_, str>)>> {
        self.buf.clear();
        let mut read = (&mut self.reader)
            .take(LINE_MAX_BYTES)
            .read_until(b'\n', &mut self.buf)? as u64;
        if read == 0 {
            return Ok(None);
        }
        if read == LINE_MAX_BYTES && self.buf.last() != Some(&b'\n') {
            read += self.reader.skip_until(b'\n')? as u64;
        }
        let line = match String::from_utf8_lossy(&self.buf) {
            Cow::Borrowed(line) => Cow::Borrowed(line.trim_end_matches(['\n', '\r'])),
            Cow::Owned(line) => Cow::Owned(line.trim_end_matches(['\n', '\r']).to_string()),
        };
        Ok(Some((read, line)))
    }
}

/// Lines of a UTF-16 file, decoded one line at a time in `endian`'s order.
///
/// Streamed, unlike `document::read_utf16_lines`: a scan stops at the first
/// line that selects, and resumes at a line end, which here is the two-byte
/// unit `0A 00` (or `00 0A`). The byte-order mark is dropped from the first
/// line, an unpaired surrogate becomes U+FFFD, and so does an odd byte at
/// the end. A line is cut at [`LINE_MAX_BYTES`] of the file, as `ByteLines`
/// cuts it.
struct Utf16Lines<R> {
    reader: R,
    endian: Endian,
    units: Vec<u16>,
    line: String,
    from_top: bool,
}

impl<R> Utf16Lines<R> {
    fn new(reader: R, endian: Endian, from_top: bool) -> Self {
        Self {
            reader,
            endian,
            units: Vec::new(),
            line: String::new(),
            from_top,
        }
    }
}

impl<R: BufRead> Lines for Utf16Lines<R> {
    fn next_line(&mut self) -> io::Result<Option<(u64, Cow<'_, str>)>> {
        self.units.clear();
        let mut read = 0;
        loop {
            let mut pair = [0; 2];
            let got = read_up_to(&mut self.reader, &mut pair)?;
            read += got as u64;
            if got < pair.len() {
                if got == 1 {
                    self.units.push(0xfffd);
                }
                break;
            }
            let unit = match self.endian {
                Endian::Little => u16::from_le_bytes(pair),
                Endian::Big => u16::from_be_bytes(pair),
            };
            if read <= LINE_MAX_BYTES {
                self.units.push(unit);
            }
            if unit == u16::from(b'\n') {
                break;
            }
        }
        if read == 0 {
            return Ok(None);
        }
        self.line = String::from_utf16_lossy(&self.units);
        let mut line = self.line.trim_end_matches(['\n', '\r']);
        if std::mem::take(&mut self.from_top) {
            line = line.strip_prefix('\u{feff}').unwrap_or(line);
        }
        Ok(Some((read, Cow::Borrowed(line))))
    }
}

/// The scan itself, over lines in any encoding.
///
/// Early exit is why a matching file is free: a 2 GB log that matches on line
/// three costs three lines. The price is that `seen` is only complete at
/// `eof`, which `Record::answer` accounts for. The line end is stripped so
/// `foo$` matches the way it does against a `Document` line.
///
/// `cancel` is checked per line — an atomic load, not a syscall — and a
/// cancelled scan returns what it has. Nothing read is ever thrown away.
fn scan_lines(
    mut lines: impl Lines,
    matcher: &Matcher,
    mut progress: Progress,
    cancel: &AtomicBool,
) -> Progress {
    let mut pass = matcher.pass();
    loop {
        if cancel.load(Ordering::Relaxed) {
            return progress;
        }
        let (read, line) = match lines.next_line() {
            Ok(Some(next)) => next,
            Ok(None) => {
                progress.eof = true;
                return progress;
            }
            Err(err) => {
                log::warn!("scan stopped early: {err}");
                progress.eof = true;
                return progress;
            }
        };
        progress.scanned_to += read;
        let bits = pass.bits(&line);
        // Only a new bitset can change the answer: `seen` is a set.
        if !progress.seen.contains(&bits) {
            progress.seen.push(bits);
            if matcher.marks(&progress.seen) {
                return progress;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filter::{ActiveFilters, Engine, Sense};
    use crate::fixtures::append;
    use std::io::Cursor;

    fn matcher(includes: &[&str], excludes: &[&str]) -> Matcher {
        let mut set = ActiveFilters::new();
        for pattern in includes {
            set.add(pattern).expect("valid pattern");
        }
        for pattern in excludes {
            set.add_excluding(pattern).expect("valid pattern");
        }
        set.matcher().expect("something selects")
    }

    fn never() -> Arc<AtomicBool> {
        Arc::new(AtomicBool::new(false))
    }

    #[test]
    fn stops_at_the_first_selecting_line() {
        let text = "one\ntwo\nalpha here\nthree\n";
        let progress = scan(
            Cursor::new(text),
            &matcher(&["alpha"], &[]),
            Progress::default(),
            &never(),
        );

        assert!(!progress.eof, "kept reading past the first match");
        assert_eq!(progress.scanned_to, "one\ntwo\nalpha here\n".len() as u64);
        assert!(
            progress.seen.contains(&0b1),
            "the matching line's bitset was not recorded"
        );
    }

    /// A run of hits changes how the set is asked (#592); the bitsets must
    /// not change with it. Each new bitset comes just after a change, as
    /// `seen` keeps only the first of each. No line selects, so the scan
    /// reads to the end.
    #[test]
    fn bitsets_hold_across_runs_of_hits_and_misses() {
        let mut text = "INFO up\n".repeat(300);
        text.push_str("DEBUG down\nINFO DEBUG both\n");
        text.push_str(&"plain\n".repeat(600));
        text.push_str("WARN late\n");
        let progress = scan(
            Cursor::new(text),
            &matcher(&["needle"], &["INFO", "DEBUG", "WARN"]),
            Progress::default(),
            &never(),
        );

        assert!(progress.eof);
        assert_eq!(progress.seen, [0b0010, 0b0100, 0b0110, 0b0000, 0b1000]);
    }

    #[test]
    fn reads_to_eof_when_nothing_selects() {
        let text = "one\ntwo\nthree";
        let progress = scan(
            Cursor::new(text),
            &matcher(&["alpha"], &[]),
            Progress::default(),
            &never(),
        );

        assert!(progress.eof);
        assert_eq!(
            progress.scanned_to,
            text.len() as u64,
            "a last line without a newline still counts"
        );
        assert_eq!(progress.seen, vec![0]);
    }

    #[test]
    fn resumes_from_where_it_stopped_and_reads_nothing_twice() {
        let text = "alpha\nbeta\n";
        let m = matcher(&["alpha", "beta"], &[]);
        let first = scan(Cursor::new(text), &m, Progress::default(), &never());
        assert_eq!(first.scanned_to, 6);

        // The driver seeks; the core is handed a reader already positioned.
        let mut rest = Cursor::new(text);
        rest.set_position(first.scanned_to);
        let second = scan(rest, &m, first.clone(), &never());

        assert_eq!(second.scanned_to, text.len() as u64);
        assert!(second.seen.contains(&0b10));
    }

    #[test]
    fn distinct_bitsets_are_recorded_once_each() {
        let text = "x\nx\nx\nbeta\nbeta\n";
        // `beta` is a context-only hit: it must be recorded but must not stop the scan.
        let mut set = ActiveFilters::new();
        set.add("alpha").expect("valid pattern");
        set.add("beta").expect("valid pattern");
        set.toggle_context(1);
        let progress = scan(
            Cursor::new(text),
            &set.matcher().expect("alpha selects"),
            Progress::default(),
            &never(),
        );

        assert!(progress.eof);
        assert_eq!(progress.seen, vec![0, 0b10]);
    }

    #[test]
    fn an_excluded_line_does_not_select_but_is_still_recorded() {
        let text = "alpha noise\nalpha\n";
        let progress = scan(
            Cursor::new(text),
            &matcher(&["alpha"], &["noise"]),
            Progress::default(),
            &never(),
        );

        assert_eq!(
            progress.scanned_to,
            text.len() as u64,
            "stopped on the excluded line"
        );
        assert_eq!(progress.seen, vec![0b11, 0b01]);
    }

    #[test]
    fn cancel_returns_what_it_had_so_far() {
        let text = "one\ntwo\n";
        let cancel = AtomicBool::new(true);
        let progress = scan(
            Cursor::new(text),
            &matcher(&["alpha"], &[]),
            Progress::default(),
            &cancel,
        );

        assert_eq!(
            progress,
            Progress::default(),
            "read a line after being told to stop"
        );
    }

    #[test]
    fn a_line_that_is_not_utf8_does_not_abort_the_file() {
        let bytes = b"one\n\xff\xfe bad\nalpha\n";
        let progress = scan(
            Cursor::new(&bytes[..]),
            &matcher(&["alpha"], &[]),
            Progress::default(),
            &never(),
        );

        assert_eq!(progress.scanned_to, bytes.len() as u64);
        assert!(progress.seen.contains(&0b1));
    }

    /// Patterns anchored at the end must see the line without its newline,
    /// the way `Document` lines have none.
    #[test]
    fn the_newline_is_not_part_of_the_line() {
        let progress = scan(
            Cursor::new("alpha\r\n"),
            &matcher(&["alpha$"], &[]),
            Progress::default(),
            &never(),
        );

        assert!(progress.seen.contains(&0b1));
    }

    // ---- require (#547) ----------------------------------------------------

    /// `includes`, then `requires`, in that order: bit `i` of a line is
    /// `includes[i]`, and the require bits follow.
    fn requiring(includes: &[&str], requires: &[&str]) -> ActiveFilters {
        let mut set = ActiveFilters::new();
        for pattern in includes {
            set.add(pattern).expect("valid pattern");
        }
        for pattern in requires {
            set.add_as(pattern, Sense::Require, Engine::Standard)
                .expect("valid pattern");
        }
        set
    }

    #[test]
    fn a_require_filter_keeps_the_scan_going_past_the_first_include_line() {
        let text = "error here\nother\nHost: Zeus\nmore\n";
        let m = requiring(&["error"], &["Host: Zeus"])
            .matcher()
            .expect("something selects");
        let progress = scan(Cursor::new(text), &m, Progress::default(), &never());

        assert_eq!(
            progress.scanned_to,
            "error here\nother\nHost: Zeus\n".len() as u64,
            "stopped before the require line, or read past it"
        );
        assert_eq!(progress.answer(&m), Some(true));
    }

    #[test]
    fn a_file_with_no_line_for_a_require_filter_is_not_marked() {
        let m = requiring(&["error"], &["Host: Zeus"])
            .matcher()
            .expect("something selects");
        let progress = scan(
            Cursor::new("error here\nHost: Hera\n"),
            &m,
            Progress::default(),
            &never(),
        );

        assert!(progress.eof);
        assert_eq!(progress.answer(&m), Some(false));
    }

    #[test]
    fn each_require_filter_must_match_a_line() {
        let m = requiring(&[], &["Host: Zeus", "Commit: 0374"])
            .matcher()
            .expect("require filters alone select");

        assert_eq!(
            record(&[0b01], true).answer(&m),
            Some(false),
            "only the first require filter matched"
        );
        assert_eq!(record(&[0b01, 0b10], true).answer(&m), Some(true));
    }

    #[test]
    fn with_no_include_filter_the_require_filters_alone_decide() {
        let m = requiring(&[], &["Host: Zeus"])
            .matcher()
            .expect("require filters alone select");

        assert_eq!(record(&[0, 0b1], false).answer(&m), Some(true));
        assert_eq!(record(&[0], true).answer(&m), Some(false));
        assert_eq!(record(&[0], false).answer(&m), None);
    }

    #[test]
    fn an_excluded_line_does_not_satisfy_a_require_filter() {
        let mut set = requiring(&["error"], &["Host: Zeus"]);
        set.add_excluding("noise").expect("valid pattern");
        let m = set.matcher().expect("something selects");

        // error; Host: Zeus with noise
        assert_eq!(record(&[0b001, 0b110], true).answer(&m), Some(false));
    }

    /// A toggle re-answers from the same bitsets, with no read.
    #[test]
    fn disabling_a_require_filter_needs_no_new_scan() {
        let mut set = requiring(&["error"], &["Host: Zeus"]);
        let rec = record(&[0b01], true);

        assert_eq!(rec.answer(&set.matcher().expect("selects")), Some(false));
        set.set_enabled(1, false);
        assert_eq!(rec.answer(&set.matcher().expect("selects")), Some(true));
    }

    /// The colour is the include filter's. With none enabled, it is the
    /// lowest require filter's.
    #[test]
    fn the_owner_is_an_include_filter_while_one_is_enabled() {
        let m = requiring(&["error"], &["Host: Zeus"])
            .matcher()
            .expect("selects");
        assert_eq!(record(&[0b10, 0b01], true).owner(&m), Some(0));

        let m = requiring(&[], &["Host: Zeus"]).matcher().expect("selects");
        assert_eq!(record(&[0, 0b1], true).owner(&m), Some(0));
    }

    // ---- records ---------------------------------------------------------

    fn record(seen: &[crate::filter::Bits], eof: bool) -> Record {
        Record {
            stamp: None,
            progress: Progress {
                seen: seen.to_vec(),
                scanned_to: 0,
                eof,
                in_view: false,
            },
        }
    }

    #[test]
    fn a_seen_selecting_bitset_answers_yes_without_reading() {
        let m = matcher(&["alpha"], &[]);
        assert_eq!(record(&[0, 0b1], false).answer(&m), Some(true));
    }

    #[test]
    fn eof_with_no_selecting_bitset_answers_no() {
        let m = matcher(&["alpha"], &[]);
        assert_eq!(record(&[0], true).answer(&m), Some(false));
    }

    #[test]
    fn partial_with_no_selecting_bitset_needs_a_resume() {
        let m = matcher(&["alpha"], &[]);
        assert_eq!(record(&[0], false).answer(&m), None);
    }

    /// The same bitsets, a different mask: this is the toggle that costs no I/O.
    #[test]
    fn the_answer_follows_the_mask_not_the_scan() {
        let mut set = ActiveFilters::new();
        set.add("alpha").expect("valid pattern");
        set.add_excluding("noise").expect("valid pattern");
        let rec = record(&[0b11], true); // every alpha line also had noise

        assert_eq!(rec.answer(&set.matcher().expect("selects")), Some(false));
        set.set_enabled(1, false);
        assert_eq!(rec.answer(&set.matcher().expect("selects")), Some(true));
    }

    #[test]
    fn the_owner_is_the_highest_ranked_across_every_seen_bitset() {
        let mut set = ActiveFilters::new();
        set.add("alpha").expect("valid pattern");
        set.add("beta").expect("valid pattern");
        let m = set.matcher().expect("selects");

        assert_eq!(
            record(&[m.bits("beta"), m.bits("alpha")], false).owner(&m),
            Some(0)
        );
        assert_eq!(record(&[m.bits("beta")], false).owner(&m), Some(1));
        assert_eq!(record(&[0], true).owner(&m), None);
    }

    /// A panic inside one file's scan must not lose the file. It is reported
    /// complete, so the explorer stops waiting on it, and the run continues
    /// with the next file (#188).
    #[test]
    fn a_panicking_read_is_reported_complete_rather_than_lost() {
        struct Panicking;

        impl std::io::Read for Panicking {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                panic!("the reader panicked");
            }
        }

        impl std::io::BufRead for Panicking {
            fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
                panic!("the reader panicked");
            }

            fn consume(&mut self, _: usize) {}
        }

        // `matcher` and `never` are this module's own test helpers.
        let matcher = matcher(&["hit"], &[]);
        let cancel = never();

        let progress = scan_caught(
            ByteLines::new(Panicking),
            &matcher,
            Progress::default(),
            &cancel,
        );

        assert!(progress.eof, "a panicked file must not stay unanswered");
    }

    #[test]
    fn stamp_reads_mtime_and_length() {
        let dir = std::path::Path::new("target/test-scan");
        std::fs::create_dir_all(dir).expect("fixture dir");
        let path = dir.join("stamp.txt");
        std::fs::write(&path, "hello").expect("write");

        let (_, len) = stamp(&path).expect("stat");
        assert_eq!(len, 5);
        assert!(stamp(&dir.join("missing.txt")).is_err());
    }

    /// Run the worker over one file and return what it sent.
    fn work(path: &Path, stamp: Option<Stamp>, progress: Progress) -> Scanned {
        let (tx, rx) = std::sync::mpsc::channel();
        worker(
            Request {
                cache_id: 1,
                matcher: matcher(&["alpha"], &[]),
                files: vec![FileToScan {
                    index: 0,
                    path: path.to_path_buf(),
                    stamp,
                    progress,
                }],
                dir: PathBuf::new(),
                views: None,
            },
            &tx,
            &never(),
        );
        rx.recv().expect("one result")
    }

    /// The views of `rows`, each a glob and its one command, as the file
    /// view has them with no `-` step taken.
    fn views_of(rows: &[(&str, crate::views::command::Command)]) -> Views {
        use crate::views::FileType;
        use crate::views::command::Commands;
        use crate::views::cycle::Table;
        const NAMES: [&str; 4] = ["view0", "view1", "view2", "view3"];
        let types: Vec<FileType> = rows
            .iter()
            .zip(NAMES)
            .map(|((glob, _), name)| FileType::with_view_names(glob, &[name]))
            .collect();
        let commands = Commands::of(
            rows.iter()
                .zip(NAMES)
                .map(|((_, command), name)| (name, command.clone())),
        );
        let (table, _) = Table::build(&types, &commands);
        Views::new(Arc::new(table))
    }

    /// Run one scan in the caller, and give each file's progress by its
    /// explorer row: commands run on more than one thread, so the answers
    /// can come in any order.
    fn scan_by_index(
        matcher: &Matcher,
        paths: &[&Path],
        views: Views,
    ) -> std::collections::BTreeMap<usize, Progress> {
        let (tx, rx) = std::sync::mpsc::channel();
        let files = paths
            .iter()
            .enumerate()
            .map(|(index, path)| FileToScan {
                index,
                path: path.to_path_buf(),
                stamp: None,
                progress: Progress::default(),
            })
            .collect();
        worker(
            Request {
                cache_id: 1,
                matcher: matcher.clone(),
                files,
                dir: PathBuf::from("."),
                views: Some(views),
            },
            &tx,
            &never(),
        );
        drop(tx);
        rx.iter()
            .map(|scanned| (scanned.index, scanned.progress))
            .collect()
    }

    /// A file that opens in a command view is matched on the lines of the
    /// view, not its raw bytes (ADR 0006, #659). A command that must not
    /// run for a scan leaves its file not known. A command that fails
    /// shows raw in the view, so the scan matches the raw text. A file of
    /// no command row is read as before.
    #[test]
    fn a_command_view_file_is_matched_on_the_lines_of_its_view() {
        use crate::views::command::Command;
        let dir = crate::fixtures::fixture_dir("scan_in_view");
        let paths = ["a.view", "b.later", "c.fails", "d.log"].map(|name| dir.join(name));
        for path in &paths {
            std::fs::write(path, "alpha\n").expect("write");
        }
        let views = views_of(&[
            (
                "*.view",
                Command::of(&["sh", "-c", "echo VIEWED", "sh", "{file}"]),
            ),
            (
                "*.later",
                Command::of(&["sh", "-c", "echo VIEWED", "sh", "{file}"]).with_prefetch(false),
            ),
            (
                "*.fails",
                Command::of(&["sh", "-c", "exit 3", "sh", "{file}"]),
            ),
        ]);
        let refs: Vec<&Path> = paths.iter().map(PathBuf::as_path).collect();
        let viewed = matcher(&["VIEWED"], &[]);
        let raw = matcher(&["alpha"], &[]);

        let got = scan_by_index(&viewed, &refs, views.clone());
        assert_eq!(got.len(), 4, "{got:?}");
        assert_eq!(
            got[&0].answer(&viewed),
            Some(true),
            "view lines not matched"
        );
        assert!(!got[&0].in_view);
        assert!(got[&1].in_view, "a prefetch = false command ran");
        assert_eq!(got[&1].answer(&viewed), None);
        assert_eq!(got[&2].answer(&viewed), Some(false));
        assert_eq!(got[&3].answer(&viewed), Some(false));

        let got = scan_by_index(&raw, &refs, views);
        assert_eq!(got[&0].answer(&raw), Some(false), "raw bytes matched");
        assert_eq!(got[&2].answer(&raw), Some(true), "no raw fall back");
        assert_eq!(got[&3].answer(&raw), Some(true));
    }

    /// The scan keeps the view it ran in the cache it shares with the view
    /// pool (#659): the file then opens with no second run of its command.
    #[test]
    fn a_view_the_scan_ran_opens_from_the_cache() {
        use crate::views::command::Command;
        let dir = crate::fixtures::fixture_dir("scan_view_cache");
        let file = dir.join("a.view");
        std::fs::write(&file, "alpha\n").expect("write");
        let script = r#"echo run >> "$1.count"; echo VIEWED"#;
        let mut views = views_of(&[("*.view", Command::of(&["sh", "-c", script, "sh", "{file}"]))]);
        let cache = Arc::new(crate::views::cache::Cache::default());
        views.cache = Some(Arc::clone(&cache));
        let viewed = matcher(&["VIEWED"], &[]);

        let got = scan_by_index(&viewed, &[&file], views.clone());
        assert_eq!(got[&0].answer(&viewed), Some(true));

        let job = crate::views::Job {
            path: file.clone(),
            extent: crate::views::Extent::Preview,
            table: Arc::clone(&views.table),
            steps: views.steps.clone(),
            px: 0,
            prefetch: false,
            icons: crate::filetype::Icons::Off,
            index_bytes: views.index_bytes,
            spooling: views.spooling.clone(),
            cancel: None,
        };
        let done = crate::views::run(&job, Some(&cache));
        assert_eq!(done.contents.lines.get(0).as_deref(), Some("VIEWED"));
        let runs = std::fs::read_to_string(dir.join("a.view.count")).expect("count");
        assert_eq!(runs.lines().count(), 1, "the command ran again");
    }

    /// `scan_all` reads every line, past the first that marks the file, so
    /// its bitsets are complete.
    #[test]
    fn scan_all_records_every_bitset_and_is_complete() {
        let m = matcher(&["alpha", "beta"], &[]);
        let lines = ["alpha", "beta", "gamma"].map(Cow::Borrowed);
        let progress = scan_all(lines.into_iter(), &m);
        assert!(progress.eof);
        assert_eq!(progress.seen.len(), 3, "it stopped early");
        assert_eq!(progress.answer(&m), Some(true));
    }

    /// A pass ends with one `Debug` record, and each file has its answer and
    /// its time at `Trace` (#491).
    #[test]
    fn a_pass_logs_its_end_and_each_file() {
        use crate::logging::capture;
        capture::install();
        let dir = crate::fixtures::fixture_dir("scan_log_pass");
        let (yes, no) = (dir.join("yes.log"), dir.join("no.log"));
        std::fs::write(&yes, "alpha\n").expect("write");
        std::fs::write(&no, "beta\n").expect("write");
        let file = |index, path: &Path| FileToScan {
            index,
            path: path.to_path_buf(),
            stamp: None,
            progress: Progress::default(),
        };
        let (tx, _rx) = std::sync::mpsc::channel();

        worker(
            Request {
                cache_id: 1,
                matcher: matcher(&["alpha"], &[]),
                files: vec![file(0, &yes), file(1, &no)],
                dir: dir.clone(),
                views: None,
            },
            &tx,
            &never(),
        );

        let ended = capture::here_at(log::Level::Debug, "scan_log_pass");
        assert_eq!(ended.len(), 1, "{:?}", capture::here());
        assert!(
            ended[0].starts_with(&format!(
                "scan pass ended in {}: 2 files in ",
                dir.display()
            )),
            "{ended:?}"
        );
        let yes_record = capture::here_at(log::Level::Trace, &yes.display().to_string());
        assert_eq!(yes_record.len(), 1, "{:?}", capture::here());
        assert!(yes_record[0].contains(": yes in "), "{yes_record:?}");
        let no_record = capture::here_at(log::Level::Trace, &no.display().to_string());
        assert!(no_record[0].contains(": no in "), "{no_record:?}");
    }

    /// `refresh_scan` no longer stats before a resume (#156), so the worker
    /// must notice the file changed and read it from the top: resuming at
    /// the old offset would skip the new first line.
    #[test]
    fn a_file_whose_stamp_moved_is_read_from_the_top() {
        let dir = std::path::Path::new("target/test-scan");
        std::fs::create_dir_all(dir).expect("fixture dir");
        let path = dir.join("restart.txt");
        std::fs::write(&path, "alpha\nnoise noise\n").expect("write");
        let old = Some((SystemTime::UNIX_EPOCH, 3));
        let partial = Progress {
            seen: vec![0],
            scanned_to: 6,
            eof: false,
            in_view: false,
        };

        let result = work(&path, old, partial);

        assert!(result.progress.seen.contains(&0b1), "{:?}", result.progress);
        assert_eq!(result.progress.scanned_to, 6, "stopped at the first line");
    }

    #[test]
    fn a_file_whose_stamp_held_is_resumed() {
        let dir = std::path::Path::new("target/test-scan");
        std::fs::create_dir_all(dir).expect("fixture dir");
        let path = dir.join("resume.txt");
        std::fs::write(&path, "alpha\nnoise\n").expect("write");
        let partial = Progress {
            seen: vec![0],
            scanned_to: 6,
            eof: false,
            in_view: false,
        };

        let result = work(&path, stamp(&path).ok(), partial);

        assert_eq!(result.progress.seen, vec![0], "re-read the first line");
        assert!(result.progress.eof);
    }

    #[test]
    fn moved_names_only_the_files_whose_stamp_changed() {
        let dir = std::path::Path::new("target/test-scan");
        std::fs::create_dir_all(dir).expect("fixture dir");
        let same = dir.join("moved-same.txt");
        let changed = dir.join("moved-changed.txt");
        std::fs::write(&same, "x").expect("write");
        std::fs::write(&changed, "x").expect("write");

        let result = moved(vec![
            (same.clone(), stamp(&same).ok()),
            (changed.clone(), Some((SystemTime::UNIX_EPOCH, 1))),
        ]);

        assert_eq!(
            result,
            vec![Moved {
                stamp: stamp(&changed).ok(),
                path: changed,
            }]
        );
    }

    #[test]
    fn a_background_check_answers_once() {
        let dir = std::path::Path::new("target/test-scan");
        std::fs::create_dir_all(dir).expect("fixture dir");
        let path = dir.join("background.txt");
        std::fs::write(&path, "x").expect("write");

        let rx = check_in_background(vec![(path.clone(), None)]).expect("a thread");

        let answer = rx.recv().expect("an answer");
        assert_eq!(answer.len(), 1);
        assert_eq!(answer[0].path, path);
    }

    // ---- growth, encodings and hostile files (#358, #357, #399) -----------

    /// `matcher(&["alpha"])` sets bit 0 only, so a `seen` that still holds
    /// this was kept from the progress the worker was handed, not re-read.
    const KEPT: crate::filter::Bits = 0b100;

    fn fixture(name: &str, content: &[u8]) -> PathBuf {
        let dir = std::path::Path::new("target/test-scan");
        std::fs::create_dir_all(dir).expect("fixture dir");
        let path = dir.join(name);
        std::fs::write(&path, content).expect("write");
        path
    }

    fn read_to(scanned_to: u64) -> Progress {
        Progress {
            seen: vec![KEPT],
            scanned_to,
            eof: true,
            in_view: false,
        }
    }

    #[test]
    fn only_a_longer_file_read_inside_its_old_length_grew() {
        let at = |len| Some((SystemTime::UNIX_EPOCH, len));
        let to = |scanned_to| Progress {
            scanned_to,
            ..Progress::default()
        };

        assert!(grew(at(10), at(20), &to(10)));
        assert!(!grew(at(10), at(5), &to(5)), "a shorter file was rewritten");
        assert!(!grew(at(10), at(10), &to(10)), "same length, new mtime");
        assert!(!grew(at(10), at(20), &to(15)), "read past the old length");
        assert!(!grew(None, at(20), &to(0)), "no stamp to compare");
        assert!(!grew(at(10), None, &to(0)), "gone from disk");
    }

    /// A log that grew is read from where the last scan stopped, not from
    /// byte 0 (#358).
    #[test]
    fn a_file_that_grew_is_resumed_not_restarted() {
        let path = fixture("grew.txt", b"noise\n");
        let held = stamp(&path).ok();
        append(&path, b"alpha\n");

        let result = work(&path, held, read_to(6));

        assert!(
            result.progress.seen.contains(&KEPT),
            "{:?}",
            result.progress
        );
        assert!(result.progress.seen.contains(&0b1), "{:?}", result.progress);
        assert_eq!(result.progress.scanned_to, 12);
        assert_eq!(result.stamp, stamp(&path).ok());
    }

    /// The last scan ended inside a line written without its newline yet.
    /// Its second half is not a line of its own, so the file is read again.
    #[test]
    fn a_file_that_grew_a_cut_line_is_read_from_the_top() {
        let path = fixture("grew-cut.txt", b"noise alp");
        let held = stamp(&path).ok();
        append(&path, b"ha\n");

        let result = work(&path, held, read_to(9));

        assert!(
            !result.progress.seen.contains(&KEPT),
            "{:?}",
            result.progress
        );
        assert!(result.progress.seen.contains(&0b1), "missed `noise alpha`");
    }

    #[test]
    fn a_shorter_file_is_read_from_the_top() {
        let path = fixture("shrank.txt", b"alpha\nnoise\n");

        let result = work(&path, Some((SystemTime::UNIX_EPOCH, 100)), read_to(40));

        assert!(
            !result.progress.seen.contains(&KEPT),
            "{:?}",
            result.progress
        );
        assert!(result.progress.seen.contains(&0b1));
    }

    fn utf16(text: &str, endian: Endian) -> Vec<u8> {
        std::iter::once(0xfeff)
            .chain(text.encode_utf16())
            .flat_map(|unit| match endian {
                Endian::Little => unit.to_le_bytes(),
                Endian::Big => unit.to_be_bytes(),
            })
            .collect()
    }

    /// Matched as bytes, `E\0R\0R\0O\0R\0` never hits `ERROR` (#357).
    #[test]
    fn a_utf16_file_is_decoded_before_it_is_matched() {
        let m = matcher(&["^ERROR$"], &[]);
        for endian in [Endian::Little, Endian::Big] {
            let bytes = utf16("ok\r\nERROR\r\n", endian);

            let progress = scan_file(Cursor::new(&bytes), &m, Progress::default(), &never());

            assert_eq!(progress.seen, vec![0, 0b1], "{endian:?}");
            assert_eq!(progress.scanned_to, bytes.len() as u64, "{endian:?}");
        }
    }

    /// The byte-order mark is not part of the first line.
    #[test]
    fn a_utf16_first_line_loses_its_byte_order_mark() {
        let bytes = utf16("alpha\n", Endian::Little);

        let progress = scan_file(
            Cursor::new(&bytes),
            &matcher(&["^alpha"], &[]),
            Progress::default(),
            &never(),
        );

        assert_eq!(progress.seen, vec![0b1]);
    }

    #[test]
    fn a_utf16_file_resumes_at_its_line_end() {
        let first = utf16("noise\n", Endian::Little);
        let mut bytes = first.clone();
        bytes.extend(utf16("alpha\n", Endian::Little).into_iter().skip(2));

        let progress = scan_file(
            Cursor::new(&bytes),
            &matcher(&["alpha"], &[]),
            read_to(first.len() as u64),
            &never(),
        );

        assert!(progress.seen.contains(&KEPT), "{progress:?}");
        assert!(progress.seen.contains(&0b1), "{progress:?}");
        assert_eq!(progress.scanned_to, bytes.len() as u64);
    }

    /// A line past the cap is matched on its head, and the scan goes on at
    /// the next line rather than reading the rest into memory (#399).
    #[test]
    fn a_line_longer_than_the_cap_is_cut_and_the_next_line_is_read() {
        let cap = usize::try_from(LINE_MAX_BYTES).expect("fits");
        let mut text = "x".repeat(cap + 10);
        text.push_str(" alpha\nalpha\n");

        let progress = scan(
            Cursor::new(&text),
            &matcher(&["alpha"], &[]),
            Progress::default(),
            &never(),
        );

        assert_eq!(progress.seen, vec![0, 0b1], "alpha past the cut was seen");
        assert_eq!(progress.scanned_to, text.len() as u64);
    }

    #[test]
    fn a_utf16_line_longer_than_the_cap_is_cut_and_the_next_line_is_read() {
        let cap = usize::try_from(LINE_MAX_BYTES).expect("fits");
        let mut text = "x".repeat(cap);
        text.push_str(" alpha\nalpha\n");
        let bytes = utf16(&text, Endian::Little);

        let progress = scan_file(
            Cursor::new(&bytes),
            &matcher(&["alpha"], &[]),
            Progress::default(),
            &never(),
        );

        assert_eq!(progress.seen, vec![0, 0b1], "alpha past the cut was seen");
        assert_eq!(progress.scanned_to, bytes.len() as u64);
    }

    /// A file replaced by a FIFO after the listing is refused, not opened:
    /// the open would block for ever with no writer (#399).
    #[cfg(unix)]
    #[test]
    fn a_fifo_is_refused_without_blocking() {
        let path = std::path::Path::new("target/test-scan/fifo");
        let _ = std::fs::remove_file(path);
        std::fs::create_dir_all("target/test-scan").expect("fixture dir");
        let made = std::process::Command::new("mkfifo")
            .arg(path)
            .status()
            .expect("run mkfifo");
        assert!(made.success());

        let (tx, rx) = std::sync::mpsc::channel();
        let path = path.to_path_buf();
        std::thread::spawn(move || {
            let _ = tx.send(work(&path, None, Progress::default()));
        });

        let result = rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("the worker blocked on the FIFO");
        assert!(result.progress.eof);
    }

    // ---- the recording double --------------------------------------------

    /// The double itself, not just its trait impl: a later task's `App`
    /// tests lean on `requests()`/`cancels` reflecting reality, so that
    /// contract is worth its own cheap check here rather than only being
    /// exercised indirectly once `App` wires it in.
    #[test]
    fn the_recording_scanner_records_starts_and_counts_cancels() {
        let recording = double::RecordingScanner::default();
        assert!(recording.requests().is_empty());

        recording.start(Request {
            cache_id: 7,
            matcher: matcher(&["alpha"], &[]),
            files: vec![],
            dir: PathBuf::new(),
            views: None,
        });
        recording.cancel();

        let requests = recording.requests();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].cache_id, 7);
        assert_eq!(
            *recording
                .cancels
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
            1
        );
    }

    /// `Rc<RecordingScanner>` delegates rather than recording separately —
    /// the point of the `Rc` impl, which lets a test keep a handle while
    /// `App` owns the `Box<dyn Scan>`.
    #[test]
    fn an_rc_recording_scanner_shares_its_recording() {
        let recording = std::rc::Rc::new(double::RecordingScanner::default());
        let handle = std::rc::Rc::clone(&recording);

        Scan::start(
            &handle,
            Request {
                cache_id: 3,
                matcher: matcher(&["alpha"], &[]),
                files: vec![],
                dir: PathBuf::new(),
                views: None,
            },
        );
        Scan::cancel(&handle);

        assert_eq!(recording.requests().len(), 1);
        assert_eq!(
            *recording
                .cancels
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
            1
        );
    }
}
