//! Views of a file, and the pipeline that makes them (#455, ADR 0007).
//!
//! A view is a job: (file, view) → contents. Every job runs off the main
//! thread, on `pool::Pool`, so a slow view never stops browsing. The main
//! thread sends a `Job` and adopts the `Done` that comes back.

pub(crate) mod cache;
pub mod command;
pub mod cycle;
pub mod pack;
pub(crate) mod pool;
pub(crate) mod read;
pub(crate) mod spool;

pub use cycle::{FileType, Glob};

use cache::{Cache, Key};
use cycle::{Head, Steps, Table};
use read::{Contents, MAX_PREVIEW_BYTES, PREVIEW_LINES};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

/// One way the file view shows a file. `Table::view_name` gives its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum View {
    /// The file's own text.
    Raw,
    /// The file's own text as an aligned CSV table (#575).
    Table,
    /// The file as a hex dump (#242).
    Hex,
    /// The file as a picture (#458).
    Image,
    /// The output of the `i`th command of the table (#457).
    Command(usize),
}

/// The names of the built-in views, which a command cannot take.
/// `quicklook` is a built-in command, on macOS only (#458).
pub(crate) const BUILT_IN: [&str; 5] = ["raw", "table", "hex", "image", "quicklook"];

impl View {
    /// The built-in view called `name`, if this version can show it.
    pub(crate) fn built_in(name: &str) -> Option<Self> {
        match name {
            "raw" => Some(Self::Raw),
            "table" => Some(Self::Table),
            "hex" => Some(Self::Hex),
            "image" => Some(Self::Image),
            _ => None,
        }
    }
}

/// How much of the file a job reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Extent {
    /// Up to `PREVIEW_LINES` lines and `MAX_PREVIEW_BYTES` bytes: what the
    /// explorer's selection shows as it moves.
    Preview,
    /// The whole file: what the view reads once it is used (#383).
    Full,
}

/// A file to show, with what decides its view: the table and the steps
/// `-` had taken when the job was sent.
#[derive(Debug, Clone)]
pub(crate) struct Job {
    pub(crate) path: PathBuf,
    pub(crate) extent: Extent,
    pub(crate) table: Arc<Table>,
    pub(crate) steps: Steps,
    /// The view pane's width in pixels, for `{px}` (#457).
    pub(crate) px: u32,
    /// Whether the job is a prefetch: a command with `prefetch = false`
    /// does not run for one.
    pub(crate) prefetch: bool,
    /// Whether a directory listing leads each row with a filetype icon
    /// (#512).
    pub(crate) icons: crate::filetype::Icons,
    /// The size from which a whole file is read as an index (#51).
    pub(crate) index_bytes: u64,
    /// Where a command view's large output goes, and from what size
    /// (#573).
    pub(crate) spooling: spool::Spooling,
    /// Set when the job's result is no longer wanted: a running command is
    /// killed (#659). `None` for a view job, which runs to its end.
    pub(crate) cancel: Option<Arc<AtomicBool>>,
}

impl Job {
    /// A job for the whole of `path`, as no one waits for it on screen:
    /// the default steps, no pixels, no icons, no cancel.
    pub(crate) fn whole(
        path: &std::path::Path,
        table: &Arc<Table>,
        spooling: &spool::Spooling,
        index_bytes: u64,
    ) -> Self {
        Self {
            path: path.to_path_buf(),
            extent: Extent::Full,
            table: Arc::clone(table),
            steps: Steps::new(table),
            px: 0,
            prefetch: false,
            icons: crate::filetype::Icons::Off,
            index_bytes,
            spooling: spooling.clone(),
            cancel: None,
        }
    }

    /// Whether the job was cancelled.
    fn cancelled(&self) -> bool {
        self.cancel
            .as_ref()
            .is_some_and(|cancel| cancel.load(Ordering::Relaxed))
    }
}

/// The file's row in the table and the view of its cycle that the job ran.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Shown {
    pub(crate) row: usize,
    pub(crate) view: View,
    /// The file's head, for `o` (#465).
    pub(crate) head: Head,
}

/// What the file view's title says about the file besides its path (#467).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Facts {
    pub(crate) modified: Option<SystemTime>,
    /// `None` for a directory: `stat` gives the size of the directory file,
    /// not of what it holds.
    pub(crate) size: Option<u64>,
    pub(crate) mime: &'static str,
}

/// A job's result.
#[derive(Debug)]
pub(crate) struct Done {
    pub(crate) path: PathBuf,
    pub(crate) contents: Contents,
    /// `None` for a directory, which has no row and no cycle.
    pub(crate) shown: Option<Shown>,
    /// The file's, whatever the view: a command's output is not the file
    /// the title names. `None` when the file could not be read: a FIFO, or
    /// a dangling link, has only its path in the title.
    pub(crate) facts: Option<Facts>,
    /// The spool a command view's output goes to (#573): the lines come
    /// from it as the command writes them. Beside the contents, not in
    /// them, so that the cache never keeps one.
    pub(crate) spool: Option<spool::Spool>,
}

/// Run `job` in the caller: the work a worker does. With a cache, a file
/// already read in this view is not read again.
///
/// Logs one record for the job (#491): at `Debug` for a file the user asked
/// for, at `Trace` for a prefetch, which is work for each file.
pub(crate) fn run(job: &Job, cache: Option<&Cache>) -> Done {
    let path = &job.path;
    let done = |contents, shown, facts| Done {
        path: path.clone(),
        contents,
        shown,
        facts,
        spool: None,
    };
    // One stat for all of it. `fs::metadata` follows a link, so a link's
    // facts are its target's, as its contents are.
    let meta = std::fs::metadata(path).ok();
    let modified = meta.as_ref().and_then(|meta| meta.modified().ok());
    if meta.as_ref().is_some_and(std::fs::Metadata::is_dir) {
        let max_lines = match job.extent {
            Extent::Preview => PREVIEW_LINES,
            Extent::Full => usize::MAX,
        };
        let facts = Facts {
            modified,
            size: None,
            mime: crate::mime::DIRECTORY,
        };
        let started = Instant::now();
        let contents = read::directory_listing(path, max_lines, job.icons);
        log_job(job, "directory", "", &contents, None, started.elapsed());
        return done(contents, None, Some(facts));
    }
    let cached = cache.zip(meta.as_ref().and_then(|meta| Key::with_meta(path, meta)));
    // Read for every file, not only when a row asks: the title shows the
    // type (#467). The cache keeps it to one read per version of the file.
    let head = cached_head(path, cached.as_ref().map(|(cache, key)| (*cache, key)));
    // The type the rows matched; `Shown` keeps the file's own, for `o`.
    let facts = job.table.type_head(path, head).mime.map(|mime| Facts {
        modified,
        size: meta.as_ref().map(std::fs::Metadata::len),
        mime,
    });
    let done = |contents, shown| done(contents, shown, facts);
    let row = job.table.row_for(path, || head);
    let view = job.steps.view(&job.table, row, path);
    let shown = Some(Shown { row, view, head });
    // A spooled command runs only for the file the user is on (#573).
    if job.prefetch
        && job
            .table
            .command(view)
            .is_some_and(|command| !command.runs_unasked())
    {
        return done(Contents::default(), shown);
    }
    let size = meta.as_ref().map(std::fs::Metadata::len);
    match cached_view(job, view, cached, size) {
        Viewed::Read(contents) => done(contents, shown),
        // A spool is for the file on screen: a prefetch that went past the
        // threshold kills its command, and the file runs it again when the
        // user comes to it.
        Viewed::Spooled(contents, spool) if !job.prefetch => Done {
            spool: Some(spool),
            ..done(contents, shown)
        },
        // A view job has no cancel, so only a prefetch spool comes here.
        Viewed::Spooled(..) | Viewed::Cancelled => done(Contents::default(), shown),
    }
}

/// The head of `path`, from `cached` when a job already read it, else read
/// and kept there.
pub(crate) fn cached_head(path: &std::path::Path, cached: Option<(&Cache, &Key)>) -> Head {
    if let Some((cache, key)) = cached
        && let Some(head) = cache.head(key)
    {
        return head;
    }
    let head = read::head(path);
    if let Some((cache, key)) = cached {
        cache.set_head(key, head);
    }
    head
}

/// What [`cached_view`] gives.
enum Viewed {
    Read(Contents),
    /// The output goes to a spool, which is never kept in the cache.
    Spooled(Contents, spool::Spool),
    /// The job was cancelled while its command ran: nothing to keep.
    Cancelled,
}

/// `job`'s file in `view`: from the cache when a job already read it, else
/// read and kept there. `size` is the file's, for the log.
fn cached_view(job: &Job, view: View, cached: Option<(&Cache, Key)>, size: Option<u64>) -> Viewed {
    let name = job.table.view_name(view);
    if let Some((cache, key)) = &cached {
        if let Some(contents) = cache.get(key, view, job.extent) {
            crate::logging::count(&crate::logging::CACHE_HITS);
            log::log!(
                job_level(job),
                "view job: {}, cache hit",
                job_names(job, name)
            );
            return Viewed::Read(contents);
        }
        crate::logging::count(&crate::logging::CACHE_MISSES);
    }
    let started = Instant::now();
    let (contents, extent, spool) = read_view(job, view);
    if job.cancelled() {
        return Viewed::Cancelled;
    }
    if let Some(spool) = spool {
        log::log!(
            job_level(job),
            "view job: {}, spooled",
            job_names(job, name)
        );
        return Viewed::Spooled(contents, spool);
    }
    let cache_state = if cached.is_some() {
        ", cache miss"
    } else {
        ", no cache"
    };
    log_job(job, name, cache_state, &contents, size, started.elapsed());
    if let Some((cache, key)) = cached {
        cache.put(key, view, extent, &contents);
    }
    Viewed::Read(contents)
}

/// The whole of `path` in `view`, for batch mode (#651): its lines, or
/// why the view failed. No fall back to raw: in a batch run, raw lines are
/// not what the user asked for. A command whose output goes to a spool is
/// waited for to its end.
pub(crate) fn whole_lines(
    path: &std::path::Path,
    view: View,
    table: &Arc<Table>,
    spooling: &spool::Spooling,
    index_bytes: u64,
) -> Result<Arc<crate::lines::Lines>, String> {
    // `try_view` takes the view as given, and reads no steps.
    let job = Job::whole(path, table, spooling, index_bytes);
    let (contents, _, spool) = try_view(&job, view)?;
    // Raw and table give a binary file's refusal here, not as an error.
    if let Some(reason) = contents.fallback {
        return Err(reason);
    }
    match spool {
        Some(spool) => spool.wait_lines().map(Arc::new),
        None => Ok(contents.lines),
    }
}

/// The whole of `job`'s file in `view`, a command view, for the explorer's
/// scan (#659): the lines that the view shows. They come from `cache` when a
/// view job already read them, and go into it for the view to use. A
/// command that fails gives raw, as the view falls back to raw. `None` when
/// the output went to a spool: a large output, which the scan does not
/// wait for, or when the job was cancelled.
pub(crate) fn scan_lines(
    job: &Job,
    view: View,
    cache: Option<&Cache>,
) -> Option<Arc<crate::lines::Lines>> {
    let cached = cache.zip(Key::of(&job.path));
    match cached_view(job, view, cached, None) {
        Viewed::Read(contents) => Some(contents.lines),
        Viewed::Spooled(..) | Viewed::Cancelled => None,
    }
}

/// `Trace` for a prefetch, `Debug` for a file the user asked for.
const fn job_level(job: &Job) -> log::Level {
    if job.prefetch {
        log::Level::Trace
    } else {
        log::Level::Debug
    }
}

/// The start of a job's record: the file, the view, the extent, and
/// whether it is a prefetch.
fn job_names(job: &Job, view: &str) -> String {
    format!(
        "{}, {view}, {}{}",
        job.path.display(),
        match job.extent {
            Extent::Preview => "preview",
            Extent::Full => "full",
        },
        if job.prefetch { ", prefetch" } else { "" },
    )
}

/// The record of a job that read its file: `took` is the whole read, and
/// a picture's decode is part of it (#491). For a picture in a file the
/// decoder reads as it decodes, so the decode time is the read time too.
///
/// A reader that reads the whole file gives no byte count: `size`, from
/// the job's one stat, is the count then.
fn log_job(
    job: &Job,
    view: &str,
    cache_state: &str,
    contents: &Contents,
    size: Option<u64>,
    took: Duration,
) {
    let level = job_level(job);
    if !log::log_enabled!(level) {
        return;
    }
    let decoded = contents.decoded.map_or_else(String::new, |decoded| {
        let scale = if decoded.scale > 1 {
            format!(" at 1/{} scale", decoded.scale)
        } else {
            String::new()
        };
        format!(", decoded in {:.1?}{scale}", decoded.took)
    });
    log::log!(
        level,
        "view job: {}{cache_state}, {} bytes read in {took:.1?}{decoded}",
        job_names(job, view),
        if contents.bytes > 0 {
            contents.bytes
        } else {
            size.unwrap_or(0)
        },
    );
}

/// The job's file in `view`, and how much of it the contents answer for.
///
/// A command's output is the whole view whatever the extent, so it answers
/// for both. A command that fails shows raw, which is hex for a binary file
/// (#457), read to the job's extent. The failure is kept as the contents
/// are, so that prefetch does not run a failing command again on each move.
///
/// A command whose output went to a spool (#573) gives the spool too.
///
/// A cancelled job reads nothing in place of its command: no one waits for
/// it, and its message is not kept in the cache.
fn read_view(job: &Job, view: View) -> (Contents, Extent, Option<spool::Spool>) {
    try_view(job, view).unwrap_or_else(|reason| {
        if job.cancelled() {
            (Contents::message(reason), Extent::Full, None)
        } else {
            fall_back(job, reason)
        }
    })
}

/// [`read_view`] with no fall back: a command or image view that fails
/// gives its reason, and nothing is read in its place. Batch mode skips
/// that file (#651).
fn try_view(job: &Job, view: View) -> Result<(Contents, Extent, Option<spool::Spool>), String> {
    let path = &job.path;
    if let Some(command) = job.table.command(view) {
        let mime = command.output.as_deref();
        let never = AtomicBool::new(false);
        let cancel = job.cancel.as_deref().unwrap_or(&never);
        let output = command::run(
            command,
            path,
            job.px,
            &job.spooling,
            job.index_bytes,
            cancel,
        );
        let (contents, spool) = match output {
            Ok(command::Output::Bytes(output)) if command.is_image() => {
                (read::image_bytes(&output), None)
            }
            Ok(command::Output::Bytes(output)) => {
                (Ok(read::command_output(output, mime, command.align)), None)
            }
            Ok(command::Output::Spooled(spool)) => (Ok(read::spooled(mime)), Some(spool)),
            Err(reason) => (Err(reason), None),
        };
        return contents.map(|contents| (contents, Extent::Full, spool));
    }
    if view == View::Image {
        return read::image_file(path).map(|contents| (contents, Extent::Full, None));
    }
    if view == View::Table {
        // The records are the file's own text, so the read is raw's and
        // only the lines are reformatted: a binary file asked for as a
        // table still falls back to hex, as raw does.
        let (contents, extent, _) = read_view(job, View::Raw);
        return Ok((
            read::csv_aligned(
                contents,
                crate::csv_fmt::delimiter_for_path(job.table.type_path(path)),
            ),
            extent,
            None,
        ));
    }
    let contents = match job.extent {
        Extent::Preview => {
            read::read_preview_with_caps(path, PREVIEW_LINES, MAX_PREVIEW_BYTES, view)
        }
        Extent::Full => read::read_lines(path, view, job.index_bytes),
    };
    Ok((contents, job.extent, None))
}

/// Raw, which is hex for a binary file, in place of a view that failed
/// for `reason` (#457).
fn fall_back(job: &Job, reason: String) -> (Contents, Extent, Option<spool::Spool>) {
    let (contents, extent, _) = read_view(job, View::Raw);
    let contents = Contents {
        fallback: Some(reason),
        ..contents
    };
    (contents, extent, None)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::fixtures::{fixture_dir, fixture_file};
    use std::path::Path;

    /// A preview job for `path`, as the explorer's selection sends one.
    pub(crate) fn job(path: &Path, table: Table) -> Job {
        let steps = Steps::new(&table);
        Job {
            path: path.to_path_buf(),
            extent: Extent::Preview,
            table: Arc::new(table),
            steps,
            px: 0,
            prefetch: false,
            icons: crate::filetype::Icons::Off,
            index_bytes: crate::document::INDEX_BYTES,
            spooling: spool::Spooling::default(),
            cancel: None,
        }
    }

    #[test]
    fn a_text_file_shows_raw_and_a_binary_one_hex() {
        let text = fixture_file("views_run_text.txt", b"hi\n");
        let binary = fixture_file("views_run_binary.bin", b"a\0b");

        let done = run(&job(&text, Table::default()), None);
        assert_eq!(done.shown.map(|s| s.view), Some(View::Raw));
        assert_eq!(*done.contents.lines, ["hi"]);

        let done = run(&job(&binary, Table::default()), None);
        assert_eq!(done.shown.map(|s| s.view), Some(View::Hex));
        assert!(done.contents.fallback.is_none());
    }

    /// `o` uses the head the job read, so it never reads the file again.
    #[test]
    fn a_job_keeps_the_head_it_read() {
        let binary = fixture_file("views_run_head.bin", b"a\0b");
        let table = Table::new(&[FileType::with_views("*.bin", &[View::Hex])]);
        let done = run(&job(&binary, table), None);
        assert_eq!(
            done.shown.map(|shown| shown.head),
            Some(Head {
                binary: true,
                mime: Some("application/octet-stream")
            })
        );
    }

    /// A row that asks for raw on a binary file: raw fails, and the dump
    /// shows in its place at once.
    #[test]
    fn raw_on_a_binary_file_falls_back_to_hex() {
        let binary = fixture_file("views_run_fallback.bin", b"a\0b");
        let table = Table::new(&[FileType::with_views("*.bin", &[View::Raw])]);

        let done = run(&job(&binary, table), None);

        assert_eq!(done.shown.map(|s| s.view), Some(View::Raw));
        assert_eq!(done.contents.fallback.as_deref(), Some("binary file"));
        assert!(done.contents.hex);
        assert_eq!(*done.contents.lines, [crate::hex::line(0, b"a\0b")]);
    }

    /// A job writes one `Debug` record (#491): the file, the view, the
    /// extent, the cache's answer, the bytes and the time.
    #[test]
    fn a_job_logs_what_it_read_and_how_long_it_took() {
        use crate::logging::capture;
        capture::install();
        let text = fixture_file("views_log_job.txt", b"alpha\nbeta\n");
        let cache = Cache::with_limit(1 << 20);

        run(&job(&text, Table::default()), Some(&cache));

        let records = capture::here_at(log::Level::Debug, "views_log_job.txt");
        assert_eq!(records.len(), 1, "{:?}", capture::here());
        let record = &records[0];
        assert!(record.starts_with("view job: "), "{record}");
        assert!(record.contains(", raw, preview, cache miss,"), "{record}");
        assert!(record.contains(" 11 bytes read in "), "{record}");

        run(&job(&text, Table::default()), Some(&cache));

        let records = capture::here_at(log::Level::Debug, "views_log_job.txt");
        assert_eq!(records.len(), 2, "{:?}", capture::here());
        assert!(
            records[1].ends_with(", raw, preview, cache hit"),
            "{records:?}"
        );
    }

    /// A prefetch is work for each file that no one asked for: `Trace`.
    #[test]
    fn a_prefetch_job_logs_at_trace() {
        use crate::logging::capture;
        capture::install();
        let text = fixture_file("views_log_prefetch.txt", b"alpha\n");

        run(
            &Job {
                prefetch: true,
                icons: crate::filetype::Icons::Off,
                ..job(&text, Table::default())
            },
            None,
        );

        let debug = capture::here_at(log::Level::Debug, "views_log_prefetch.txt");
        assert!(debug.is_empty(), "{debug:?}");
        let records = capture::here_at(log::Level::Trace, "views_log_prefetch.txt");
        assert_eq!(records.len(), 1, "{:?}", capture::here());
        assert!(records[0].contains(", prefetch, no cache,"), "{records:?}");
    }

    /// The table view aligns a CSV file into columns (#575): one line per
    /// record, widths from the file's own cells.
    #[test]
    fn the_table_view_aligns_a_csv_file() {
        let csv = "name,qty\nwidget,3\n\"abacus,x\",120\n";
        let file = fixture_file("views_run_table.csv", csv.as_bytes());
        let table = Table::new(&[FileType::with_views("*.csv", &[View::Table, View::Raw])]);

        let done = run(&job(&file, table), None);

        assert_eq!(done.shown.map(|s| s.view), Some(View::Table));
        assert_eq!(
            *done.contents.lines,
            ["name      qty", "widget    3", "abacus,x  120"]
        );
        assert!(done.contents.text);
        assert!(done.contents.fallback.is_none());
    }

    /// A binary file asked for as a table has no text to align: raw's
    /// fallback applies, as it does for a raw row on the same file.
    #[test]
    fn a_binary_file_asked_for_as_a_table_falls_back_to_hex() {
        let binary = fixture_file("views_run_table_binary.bin", b"a\0b");
        let table = Table::new(&[FileType::with_views("*.bin", &[View::Table])]);

        let done = run(&job(&binary, table), None);

        assert!(done.contents.hex);
        assert_eq!(done.contents.fallback.as_deref(), Some("binary file"));
    }

    /// The table view reads a `.tsv` on tabs.
    #[test]
    fn the_table_view_aligns_a_tsv_file_on_tabs() {
        let tsv = "a\tb\nlong\tx\n";
        let file = fixture_file("views_run_table.tsv", tsv.as_bytes());
        let table = Table::new(&[FileType::with_views("*.tsv", &[View::Table])]);

        let done = run(&job(&file, table), None);

        assert_eq!(*done.contents.lines, ["a     b", "long  x"]);
    }

    /// A command whose CSV output is aligned lines up its columns too
    /// (#575), and the view still carries the command's `output` grammar.
    #[test]
    fn a_command_view_with_align_shows_an_aligned_table() {
        let dir = fixture_dir("views_run_table_command");
        let file = dir.join("a.cmd");
        std::fs::write(&file, "x\n").unwrap();
        let script = "printf 'name,qty\\nwidget,3\\nabacus,120\\n'";
        let command = command::Command::of(&["sh", "-c", script])
            .with_output("text/csv")
            .with_align(true);
        let commands = command::Commands::of([("cmd", command)]);
        let row = FileType::with_view_names("*.cmd", &["cmd"]);
        let done = run(&job(&file, Table::build(&[row], &commands).0), None);

        assert_eq!(done.shown.map(|s| s.view), Some(View::Command(0)));
        assert_eq!(
            *done.contents.lines,
            ["name    qty", "widget  3", "abacus  120"]
        );
        assert_eq!(done.contents.mime.as_deref(), Some("text/csv"));
    }

    #[test]
    fn a_directory_has_a_listing_and_no_row() {
        let dir = fixture_dir("views_run_dir");
        std::fs::write(dir.join("inner.txt"), "x\n").unwrap();
        let done = run(&job(&dir, Table::default()), None);
        assert!(done.shown.is_none());
        assert!(done.contents.directory);
    }

    /// A black PNG `width` × `height` pixels, as a file would hold it.
    pub(crate) fn png(width: u32, height: u32) -> Vec<u8> {
        png_filled(width, height, [0, 0, 0])
    }

    /// A PNG `width` × `height` pixels of one colour.
    pub(crate) fn png_filled(width: u32, height: u32, rgb: [u8; 3]) -> Vec<u8> {
        encoded(
            &image::RgbImage::from_pixel(width, height, image::Rgb(rgb)),
            image::ImageFormat::Png,
        )
    }

    /// `image` as a file in `format` would hold it.
    fn encoded(image: &image::RgbImage, format: image::ImageFormat) -> Vec<u8> {
        let mut bytes = std::io::Cursor::new(Vec::new());
        image.write_to(&mut bytes, format).unwrap();
        bytes.into_inner()
    }

    #[test]
    fn the_image_view_decodes_the_file() {
        let file = fixture_file("views_run_image.png", &png(4, 2));
        let table = Table::new(&[FileType::with_views("*.png", &[View::Image])]);

        let done = run(&job(&file, table), None);

        assert_eq!(done.shown.map(|s| s.view), Some(View::Image));
        let image = done.contents.image.expect("an image");
        assert_eq!((image.width(), image.height()), (4, 2));
        assert!(done.contents.lines.is_empty(), "an image has no lines");
        assert!(done.contents.fallback.is_none());
    }

    /// A photo is far larger than a pane. It is kept no larger than the cap,
    /// in the same shape, so the cache and the draw do not pay for pixels
    /// that no terminal shows.
    #[test]
    fn a_large_image_is_shrunk_to_the_cap() {
        let side = read::MAX_IMAGE_SIDE;
        let file = fixture_file("views_run_large.png", &png(side * 2, side / 2));
        let table = Table::new(&[FileType::with_views("*.png", &[View::Image])]);

        let image = run(&job(&file, table), None).contents.image.unwrap();

        assert_eq!((image.width(), image.height()), (side, side / 4));
    }

    /// A mid-grey baseline JPEG `width` × `height` pixels, written by hand
    /// so a picture far past the memory limit costs only a few MiB (#484).
    ///
    /// One grey component, and each Huffman table has one code, `0`: a
    /// block is two bits, a DC difference of 0 and an end of block.
    fn grey_jpeg(width: u16, height: u16) -> Vec<u8> {
        let [w1, w0] = width.to_be_bytes();
        let [h1, h0] = height.to_be_bytes();
        let mut bytes = vec![0xFF, 0xD8];
        // The quantization table: every step 1.
        bytes.extend([0xFF, 0xDB, 0x00, 0x43, 0x00]);
        bytes.extend([1; 64]);
        bytes.extend([0xFF, 0xC0, 0x00, 0x0B, 8, h1, h0, w1, w0, 1, 1, 0x11, 0]);
        // DC table 0, then AC table 0: one code of length 1, for symbol 0.
        for class in [0x00, 0x10] {
            bytes.extend([0xFF, 0xC4, 0x00, 0x14, class, 1]);
            bytes.extend([0; 15]);
            bytes.push(0);
        }
        bytes.extend([0xFF, 0xDA, 0x00, 0x08, 1, 1, 0x00, 0, 63, 0]);
        let blocks = usize::from(width.div_ceil(8)) * usize::from(height.div_ceil(8));
        bytes.resize(bytes.len() + blocks / 4, 0);
        if blocks % 4 != 0 {
            // The rest of the last byte is padded with 1 bits.
            bytes.push(0xFF >> (2 * (blocks % 4)));
        }
        bytes.extend([0xFF, 0xD9]);
        bytes
    }

    /// A scan is too large to decode at full size inside the memory limit
    /// (#484). It is decoded at a reduced scale, so it shows, and kept no
    /// larger than the cap.
    #[test]
    fn a_jpeg_too_large_to_decode_whole_shows_at_the_cap() {
        let side = read::MAX_IMAGE_SIDE;
        let file = fixture_file("views_run_huge.jpg", &grey_jpeg(32_000, 20_000));
        let table = Table::new(&[FileType::with_views("*.jpg", &[View::Image])]);

        let done = run(&job(&file, table), None);

        assert!(
            done.contents.fallback.is_none(),
            "{:?}",
            done.contents.fallback
        );
        let image = done.contents.image.expect("an image");
        assert_eq!((image.width(), image.height()), (side, side * 5 / 8));
        assert_eq!(image.to_luma8().get_pixel(1000, 500).0, [128]);
    }

    /// The scale is the smallest that still keeps the longest side at the
    /// cap: ½ here, as ¼ would leave 1024 pixels to stretch.
    #[test]
    fn a_jpeg_is_not_scaled_below_the_cap() {
        let side = read::MAX_IMAGE_SIDE;
        let file = fixture_file("views_run_half.jpg", &grey_jpeg(side as u16 * 2, 64));
        let table = Table::new(&[FileType::with_views("*.jpg", &[View::Image])]);

        let image = run(&job(&file, table), None).contents.image.unwrap();

        assert_eq!((image.width(), image.height()), (side, 32));
    }

    /// The record of a picture names its decode, and the scale when it was
    /// reduced (#491).
    #[test]
    fn a_picture_logs_its_decode_and_its_scale() {
        use crate::logging::capture;
        capture::install();
        let side = read::MAX_IMAGE_SIDE as u16;
        let file = fixture_file("views_log_half.jpg", &grey_jpeg(side * 2, 64));
        let table = Table::new(&[FileType::with_views("*.jpg", &[View::Image])]);

        run(&job(&file, table), None);

        let records = capture::here_at(log::Level::Debug, "views_log_half.jpg");
        assert_eq!(records.len(), 1, "{:?}", capture::here());
        assert!(
            records[0].contains(", image, preview, no cache,"),
            "{records:?}"
        );
        assert!(records[0].contains(", decoded in "), "{records:?}");
        assert!(records[0].ends_with(" at 1/2 scale"), "{records:?}");
    }

    /// A JPEG too small to scale decodes as it did before #484, pixel for
    /// pixel.
    #[test]
    fn a_small_jpeg_decodes_as_before() {
        let bytes = encoded(
            &image::RgbImage::from_fn(64, 32, |x, y| image::Rgb([x as u8 * 4, y as u8 * 8, 99])),
            image::ImageFormat::Jpeg,
        );
        let file = fixture_file("views_run_small.jpg", &bytes);
        let table = Table::new(&[FileType::with_views("*.jpg", &[View::Image])]);

        let image = run(&job(&file, table), None).contents.image.unwrap();

        assert_eq!(*image, image::load_from_memory(&bytes).unwrap());
    }

    /// A `.png` that holds text: the view fails, and the text shows with
    /// the reason, as a failed command's does.
    #[test]
    fn a_file_that_is_not_an_image_falls_back_to_raw() {
        let file = fixture_file("views_run_not_image.png", b"not a picture\n");
        let table = Table::new(&[FileType::with_views("*.png", &[View::Image])]);

        let done = run(&job(&file, table), None);

        assert!(done.contents.image.is_none());
        assert_eq!(*done.contents.lines, ["not a picture"]);
        assert!(done.contents.fallback.is_some());
    }

    /// When the file changed, as its metadata says.
    fn modified(path: &Path) -> Option<std::time::SystemTime> {
        std::fs::metadata(path).unwrap().modified().ok()
    }

    /// The title's facts are the file's (#467): its size and type, whatever
    /// row or view shows it.
    #[test]
    fn a_job_carries_the_file_s_facts() {
        let file = fixture_file("views_run_facts.rs", b"fn main() {}\n");
        let table = Table::new(&[FileType::with_views("*.rs", &[View::Hex])]);

        let facts = run(&job(&file, table), None).facts;

        assert_eq!(
            facts,
            Some(Facts {
                modified: modified(&file),
                size: Some(13),
                mime: "text/x-rust",
            })
        );
    }

    /// A command view shows the facts of the file it ran on, not of its
    /// output: the title names the file.
    #[test]
    fn a_command_view_carries_the_file_s_facts_not_the_output_s() {
        let picture = png(1, 1);
        let file = fixture_file("views_run_facts.cmd", &picture);
        let done = run(&command_job(&file, &["echo", "some output"], true), None);

        assert_eq!(done.shown.map(|s| s.view), Some(View::Command(0)));
        assert_eq!(*done.contents.lines, ["some output"]);
        let facts = done.facts.expect("facts");
        assert_eq!(
            (facts.size, facts.mime),
            (Some(picture.len() as u64), "image/png")
        );
    }

    /// A directory has a date and its type, but no size: what `stat` says
    /// is the size of the directory file, not of what it holds.
    #[test]
    fn a_directory_carries_its_date_and_type_and_no_size() {
        let dir = fixture_dir("views_run_facts_dir");
        let facts = run(&job(&dir, Table::default()), None).facts;
        assert_eq!(
            facts,
            Some(Facts {
                modified: modified(&dir),
                size: None,
                mime: crate::mime::DIRECTORY,
            })
        );
    }

    fn command_job(path: &Path, argv: &[&str], prefetch: bool) -> Job {
        let command = command::Command::of(argv).with_prefetch(prefetch);
        let commands = command::Commands::of([("cmd", command)]);
        let row = FileType::with_view_names("*.cmd", &["cmd", "raw"]);
        let table = Table::build(&[row], &commands).0;
        job(path, table)
    }

    /// `mmdc` and `qlmanage` write a picture: it goes to the image view.
    /// Output that does not decode fails the view, as a non-zero exit does.
    #[test]
    fn a_command_with_image_output_shows_an_image() {
        let dir = fixture_dir("views_run_image_command");
        let file = dir.join("a.cmd");
        std::fs::write(&file, png(3, 5)).unwrap();
        let picture = |argv: &[&str]| {
            let command = command::Command::of(argv).with_output("image/png");
            let commands = command::Commands::of([("cmd", command)]);
            let row = FileType::with_view_names("*.cmd", &["cmd", "hex"]);
            job(&file, Table::build(&[row], &commands).0)
        };

        let done = run(&picture(&["cat"]), None);
        let image = done.contents.image.expect("an image");
        assert_eq!((image.width(), image.height()), (3, 5));
        assert_eq!(done.shown.map(|s| s.view), Some(View::Command(0)));

        let done = run(&picture(&["echo", "not a picture"]), None);
        assert!(done.contents.image.is_none());
        assert!(done.contents.fallback.is_some());
    }

    /// The built-in `quicklook` runs the real `qlmanage`: a row that names
    /// it shows the thumbnail, no larger than `{px}`.
    #[cfg(target_os = "macos")]
    #[test]
    fn quicklook_shows_the_thumbnail() {
        let file = fixture_file("views_run_quicklook.md", b"# A heading\n\nSome text.\n");
        let row = FileType::with_view_names("*.md", &["quicklook", "raw"]);
        let mut job = job(&file, Table::new(&[row]));
        job.px = 64;

        let done = run(&job, None);

        assert_eq!(done.contents.fallback, None);
        let image = done.contents.image.expect("a thumbnail");
        assert!(image.width().max(image.height()) <= 64, "{image:?}");
    }

    /// A command marked `prefetch = false` runs only for the file on
    /// screen: an LLM summary must not run for ten files on each move.
    #[test]
    fn a_command_with_prefetch_off_does_not_run_for_a_prefetch() {
        let dir = fixture_dir("views_run_no_prefetch");
        let file = dir.join("a.cmd");
        std::fs::write(&file, "x\n").unwrap();
        let mark = dir.join("ran");
        let script = format!("touch {}", mark.display());
        let mut job = command_job(&file, &["sh", "-c", &script], false);

        job.prefetch = true;
        run(&job, Some(&Cache::default()));
        assert!(!mark.exists(), "the command ran for a prefetch");

        job.prefetch = false;
        run(&job, Some(&Cache::default()));
        assert!(
            mark.exists(),
            "the command did not run for the file on screen"
        );
    }

    /// A command with `spool = true` runs only for the file on screen: it
    /// can run for minutes and write gigabytes (#573).
    #[test]
    fn a_spooled_command_does_not_run_for_a_prefetch() {
        let dir = fixture_dir("views_run_spool_no_prefetch");
        let file = dir.join("a.cmd");
        std::fs::write(&file, "x\n").unwrap();
        let mark = dir.join("ran");
        let script = format!("touch {}", mark.display());
        let command = command::Command::of(&["sh", "-c", &script]).with_spool(true);
        let row = FileType::with_view_names("*.cmd", &["cmd"]);
        let table = Table::build(&[row], &command::Commands::of([("cmd", command)])).0;
        let mut job = job(&file, table);
        job.spooling.dir = dir.clone();

        job.prefetch = true;
        let done = run(&job, Some(&Cache::default()));
        assert!(done.spool.is_none());
        assert!(!mark.exists(), "the command ran for a prefetch");
    }

    /// A spool is never kept: it belongs to the file on screen, and goes
    /// when the user leaves. A prefetch that went past the threshold gives
    /// nothing, and the command runs again when the user comes (#573).
    #[test]
    fn a_spool_is_not_cached() {
        let dir = fixture_dir("views_run_spool_cache");
        let file = dir.join("a.cmd");
        std::fs::write(&file, "x\n").unwrap();
        let mut job = command_job(&file, &["printf", "one\\ntwo\\n"], true);
        job.spooling = spool::Spooling {
            bytes: 1,
            dir: dir.clone(),
        };
        let cache = Cache::default();

        let shown = run(&job, Some(&cache));
        let again = run(&job, Some(&cache));
        let (first, second) = (
            shown.spool.expect("not spooled"),
            again.spool.expect("the spool was cached"),
        );
        assert_ne!(first.path(), second.path(), "the spool was cached");

        job.prefetch = true;
        let prefetched = run(&job, Some(&cache));
        assert!(prefetched.spool.is_none());
        assert!(prefetched.contents.lines.is_empty());
    }

    /// A command's output is kept, so `,` and `.` back to the file do not
    /// run it again. So is a failure, read to the job's extent, so that
    /// prefetch does not run a failing command on each move.
    #[test]
    fn a_command_s_output_and_its_failure_are_cached() {
        let dir = fixture_dir("views_run_command_cache");
        let file = dir.join("a.cmd");
        std::fs::write(&file, "x\n").unwrap();
        let count = dir.join("count");
        let script = format!("echo run >> {}; cat", count.display());
        let runs = || {
            std::fs::read_to_string(&count)
                .unwrap_or_default()
                .lines()
                .count()
        };
        let cache = Cache::default();

        let ok = command_job(&file, &["sh", "-c", &script], true);
        assert_eq!(*run(&ok, Some(&cache)).contents.lines, ["x"]);
        run(
            &Job {
                extent: Extent::Full,
                ..ok
            },
            Some(&cache),
        );
        assert_eq!(runs(), 1, "the output was not kept for either extent");

        let failing = format!("echo run >> {}; exit 1", count.display());
        let bad = command_job(&file, &["sh", "-c", &failing], true);
        let cache = Cache::default();
        let done = run(&bad, Some(&cache));
        assert_eq!(*done.contents.lines, ["x"], "raw is the fallback");
        assert!(done.contents.fallback.is_some());
        run(&bad, Some(&cache));
        assert_eq!(runs(), 2, "a failure was not kept");
        let full = run(
            &Job {
                extent: Extent::Full,
                ..bad
            },
            Some(&cache),
        );
        assert_eq!(
            runs(),
            3,
            "a preview's fallback answered for the whole file"
        );
        assert!(full.contents.fallback.is_some());
    }
}
