//! Batch mode (#143, #439): `--batch`, or `--emit` with stdin that is not a
//! terminal.
//!
//! The pieces `App` composes — `ActiveFilters`, `Document`, `scan::scan` —
//! with no explorer, no view and no terminal. Files come from the `PATH`
//! argument or a `--files-from` list; with `-` as `PATH`, the input is the
//! lines on stdin (#517). The output goes to stdout as it is made
//! (#219, #379); the end of the run — summary, failure count, how the
//! writing went — leaves through the same `Exit` a TUI session hands back,
//! so `main` finishes both the same way.

use crate::app::viewport::is_interesting;
use crate::document::{self, Document, Mode, Shown};
use crate::emit::{Emit, Exit, path_bytes};
use crate::filter::{ActiveFilters, Matcher};
use crate::follow::{Change, Tail};
use crate::lines::Lines;
use crate::path::{file_label, lexical_absolute};
use crate::scan::{self, Progress};
use crate::startup::Startup;
use crate::stdin::WholeCopy;
use crate::syntax::KindSet;
use crate::views::View;
use crate::views::cycle::Table;
use crate::views::spool::Spooling;
use crate::widgets::explorer::sorted_entries;
use color_eyre::{Result, eyre::eyre};
use std::fs::File;
use std::io::{self, BufRead, Write};
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

/// The files a batch run reads, and where the list came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Inputs {
    /// Absolute, in the order they were given.
    pub files: Vec<PathBuf>,
    pub from: Source,
    /// The size from which a file is read as an index (#51): a test sets
    /// it to a few bytes.
    pub index_bytes: u64,
}

/// How a batch run reads each file (#651): the view table, and where a
/// command view's large output goes.
#[derive(Debug, Clone, Default)]
pub(crate) struct Reading {
    pub table: Arc<Table>,
    pub spooling: Spooling,
    /// `--view NAME`, or `--raw`: the view of every file. `None`: the
    /// file's own row decides.
    pub view: Option<View>,
    /// `--fail-fast`: the first file that fails ends the run.
    pub fail_fast: bool,
}

/// Where the input list came from — the summary and `cwd` differ by it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Source {
    /// One path per line, from `--files-from`.
    List,
    /// `PATH` named a directory: its files, in the explorer's order.
    Directory(PathBuf),
    /// `PATH` named a file — or nothing that exists: that path alone.
    File,
}

/// Run in batch mode: read the input list, build the filters `--set` asks for,
/// and write what `--emit` names to `out`, always in hide mode (#511): with
/// no grey and no `u` on stdout, dim mode would only hide the matches among
/// the rest. Read-failure warnings go to stderr as they are met; the `Exit`
/// carries the summary, the failure count and any write error for `main` to
/// deliver.
///
/// `stop` ends `--follow`, which runs until it is set: `main` sets it from
/// SIGINT and SIGTERM (#493).
pub fn run(startup: &Startup, out: &mut impl Write, stop: &AtomicBool) -> Result<Exit> {
    let config = &startup.config;
    let Some(what) = config.emit else {
        return Err(eyre!("batch mode needs --emit"));
    };
    let filters = filters_for(startup)?;
    // Built and checked first, so a broken filter still stops the run; then
    // set aside, as nothing is hidden (#724).
    let filters = if config.no_hide {
        ActiveFilters::new()
    } else {
        filters
    };
    let summarize = |exit| {
        if config.no_hide {
            without_hiding(exit)
        } else {
            exit
        }
    };
    // Before any input is read, as the filters are: an unknown view or one
    // this run cannot read stops it here (#651). `--follow` reads raw lines,
    // for stdin with a `--type` too (#518).
    let view = config
        .view_choice(&startup.table, true)?
        .or(config.follow.then_some(View::Raw));
    let reading = Reading {
        table: Arc::clone(&startup.table),
        spooling: Spooling {
            dir: config.spool_dir(std::env::var("HOME").ok().as_deref()),
            ..Spooling::default()
        },
        view,
        fail_fast: config.fail_fast(),
    };
    // `check_flags` has refused `-` with any `--emit` but `lines`. Stdin
    // is always followed, so `--follow` only turns off a view.
    if config.path_is_stdin() {
        // `stream_stdin` flushes when no input waits, as `BufReader::buffer`
        // shows. `Stdin` keeps its own buffer private.
        #[allow(unknown_lints, reason = "clippy before 1.101 has no `bufreader_stdin`")]
        #[expect(clippy::bufreader_stdin, reason = "see the comment above")]
        let stdin = io::BufReader::new(io::stdin());
        return Ok(summarize(collect_stdin(
            stdin,
            &reading,
            &filters,
            config.line_numbers,
            out,
            &mut io::stderr(),
        )));
    }
    let path = Path::new(config.path_or_current_dir());
    // `--emit cwd` needs no list, so it never reads one (#353).
    let inputs = if what == Emit::Cwd {
        path_inputs(path)?
    } else {
        inputs(path, config.files_from.as_deref(), io::stdin().lock())?
    };
    if config.follow {
        return follow_lines(
            &inputs,
            &startup.table,
            &filters,
            config.line_numbers,
            out,
            &mut io::stderr(),
            || {
                std::thread::sleep(crate::follow::INTERVAL);
                !stop.load(std::sync::atomic::Ordering::Relaxed)
            },
        )
        .map(summarize);
    }
    Ok(summarize(collect(
        what,
        &inputs,
        &reading,
        &filters,
        config.line_numbers,
        out,
        &mut io::stderr(),
    )))
}

/// `exit` with its summary saying that nothing was hidden (#724): `no
/// hide` in place of the `hide mode` that `lines_summary` and
/// `collect_files` end with, and no `no filter`, since the filters were set
/// aside, not missing. `--emit cwd`'s summary names no mode and is kept.
fn without_hiding(mut exit: Exit) -> Exit {
    if let Exit::Streamed { summary, .. } = &mut exit
        && let Some(end) = summary.find(", hide mode")
    {
        summary.replace_range(end.., ", no hide");
    }
    exit
}

/// The startup filter set: the loaded sets with the startup set flags
/// applied by `ActiveFilters::apply_startup`, as `App::new` does.
fn filters_for(startup: &Startup) -> Result<ActiveFilters> {
    let config = &startup.config;
    let mut filters = ActiveFilters::with_sets(Some(config.filter_palette()), &startup.filter_sets);
    filters.set_background(config.background());
    filters.set_step_limit(config.advanced_step_limit());
    filters.set_comment_lines(config.comment_lines());
    if let Some(failed) = filters.apply_startup(config).into_iter().next() {
        return Err(eyre!("{failed}"));
    }
    // A run that cannot apply a filter the user turned on must not give
    // output that looks right (#473): stop, and name every one.
    let broken: Vec<String> = filters
        .broken_references()
        .into_iter()
        .map(|(filter, broken)| format!("filter {filter} has a broken reference: {broken}"))
        .collect();
    if !broken.is_empty() {
        return Err(eyre!("{}", broken.join("\n")));
    }
    if config.no_neighbors {
        filters.clear_neighbors();
    }
    Ok(filters)
}

/// What `--emit` names, over `inputs`, written to `out` one line at a time
/// as each input is answered. `warnings` gets one line per input that could
/// not be read.
///
/// The first write error stops the run: no later input is read, so
/// `recon --emit lines big.log | head -2` ends when `head` does (#219). The
/// error goes back in `Exit::Streamed` for `deliver` to judge, and the
/// summary counts the lines handed to `out` before it.
pub(crate) fn collect(
    what: Emit,
    inputs: &Inputs,
    reading: &Reading,
    filters: &ActiveFilters,
    line_numbers: bool,
    out: &mut impl Write,
    warnings: &mut impl Write,
) -> Exit {
    match what {
        Emit::Lines => collect_lines(inputs, reading, filters, line_numbers, out, warnings),
        Emit::Files => collect_files(inputs, reading, filters, out, warnings),
        Emit::Cwd => collect_cwd(inputs, out),
    }
}

/// The input list: the files `--files-from` lists, read from `stdin` when
/// it is `-`, else what `path` names. Stdin is read for nothing else
/// (#517): a shell loop's list is not eaten, and a run over ssh does not
/// wait on a stdin nobody writes (#353).
fn inputs(path: &Path, files_from: Option<&str>, stdin: impl BufRead) -> Result<Inputs> {
    let files = match files_from {
        None => return path_inputs(path).map_err(Into::into),
        Some(crate::config::STDIN_PATH) => listed_files(stdin)?,
        Some(list) => File::open(list)
            .map(io::BufReader::new)
            .and_then(listed_files)
            .map_err(|err| eyre!("--files-from {list}: {}", reason(&err)))?,
    };
    Ok(Inputs {
        files,
        from: Source::List,
        index_bytes: document::INDEX_BYTES,
    })
}

/// What `path` names: a directory's files in the explorer's order, or the
/// file itself.
fn path_inputs(path: &Path) -> io::Result<Inputs> {
    let path = lexical_absolute(path);
    if path.is_dir() {
        let files = sorted_entries(&path)?
            .into_iter()
            .filter(|entry| entry.kind.is_readable())
            .map(|entry| path.join(entry.name))
            .collect();
        return Ok(Inputs {
            files,
            from: Source::Directory(path),
            index_bytes: document::INDEX_BYTES,
        });
    }
    Ok(Inputs {
        files: vec![path],
        from: Source::File,
        index_bytes: document::INDEX_BYTES,
    })
}

/// Every non-blank line of `list`, as an absolute path.
///
/// Lines are bytes, not `String`s, for the reason `Entry::name` is an
/// `OsString`: a Unix filename need not be UTF-8, and `ls -1` writes it
/// verbatim. A trailing `\r` is dropped so a CRLF list works; nothing else
/// is trimmed, since a name can end in a space. A line that is only
/// whitespace is skipped.
fn listed_files(mut list: impl BufRead) -> io::Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    let mut line = Vec::new();
    loop {
        line.clear();
        if list.read_until(b'\n', &mut line)? == 0 {
            break;
        }
        files.extend(listed_path(&line));
    }
    Ok(files)
}

/// The path one line of a `--files-from` list names, absolute, or `None`
/// for a line that is only whitespace. The TUI's list (#519) reads its
/// lines by this rule too.
pub(crate) fn listed_path(line: &[u8]) -> Option<PathBuf> {
    let bytes = strip_line_end(line);
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return None;
    }
    Some(lexical_absolute(&path_from_bytes(bytes)))
}

/// `--emit lines`: every input's visible lines in hide mode, in input order,
/// each prefixed by `path<TAB>` when there is more than one input and by
/// `N<TAB>` under `-n` — so `path<TAB>N<TAB>line`, and with one input
/// exactly what the TUI emits under `--hide`.
///
/// Each file's lines are written once it is evaluated, so memory holds one
/// file at a time, not the whole output.
fn collect_lines(
    inputs: &Inputs,
    reading: &Reading,
    filters: &ActiveFilters,
    line_numbers: bool,
    out: &mut impl Write,
    warnings: &mut impl Write,
) -> Exit {
    let several = inputs.files.len() > 1;
    let mut emitted = 0;
    let mut read = 0;
    let mut failed = 0;
    let mut written = Ok(());
    let require = require_matcher(filters);
    'files: for path in &inputs.files {
        let document = match read_in_view(path, inputs.index_bytes, reading) {
            Ok(document) => document,
            Err(failure) => {
                failure.warn(warnings, path);
                failed += 1;
                if reading.fail_fast {
                    break;
                }
                continue;
            }
        };
        read += 1;
        // Before `hidden`, so a file that fails is not evaluated for nothing.
        if !requires_met(&document, require.as_ref()) {
            continue;
        }
        let document = hidden(document, filters);
        let prefix = several.then(|| path_bytes(path));
        document
            .lines()
            .try_each_of(document.visible().iter(), |source, text| {
                written = write_line(out, prefix.as_deref(), line_numbers, source, text);
                if written.is_err() {
                    return ControlFlow::Break(());
                }
                emitted += 1;
                ControlFlow::Continue(())
            });
        if written.is_err() {
            break 'files;
        }
        // A large file read from its index (#51) that became shorter in
        // the run: some lines it wrote were empty.
        if document.lines().changed() {
            let changed = io::Error::other("it became shorter while it was read");
            warn(warnings, path, &changed);
            failed += 1;
            if reading.fail_fast {
                break;
            }
        }
    }
    let written = written.and_then(|()| out.flush());
    let subject = match inputs.files.as_slice() {
        [only] => file_label(only),
        _ => count(read, "file"),
    };
    Exit::Streamed {
        summary: lines_summary(emitted, &subject),
        failed,
        written,
    }
}

/// `--emit lines` over the lines of `stdin`, `-` as `PATH` (#517).
///
/// A code filter needs the grammar of the whole input, which one
/// line at a time cannot give, so with one enabled stdin is read to its
/// end first, as `q` under `--emit lines` reads a file (#351). So does a
/// require filter, which is a condition on the whole input (#547), and a
/// view other than raw, from `--view` or from `--type`, whose lines are what
/// the filters read (#802, #518).
/// Otherwise each line is filtered as it comes: see [`stream_stdin`].
fn collect_stdin<R: io::Read>(
    stdin: io::BufReader<R>,
    reading: &Reading,
    filters: &ActiveFilters,
    line_numbers: bool,
    out: &mut impl Write,
    warnings: &mut impl Write,
) -> Exit {
    let mut emitted = 0;
    let require = require_matcher(filters);
    let view = stdin_view(reading);
    let (read, written) = if view.is_some() || filters.needs_kinds() || require.is_some() {
        let whole = match view {
            Some(view) => stdin_in_view(stdin, view, reading),
            None => stdin_whole(stdin, &reading.table)
                .map(|document| (document, None))
                .map_err(Failure::Read),
        };
        match whole {
            // `_copy` lives until the lines are written: the lines of a
            // large input are read from it as they are asked for (#51).
            Ok((document, _copy)) => {
                let shown = requires_met(&document, require.as_ref());
                let document = hidden(document, filters);
                let end = if shown { document.lines().len() } else { 0 };
                (
                    Ok(()),
                    write_new(&document, &mut 0, end, line_numbers, out, &mut emitted),
                )
            }
            Err(failure) => (Err(failure), Ok(())),
        }
    } else {
        let (read, written) = stream_stdin(stdin, filters, line_numbers, out, &mut emitted);
        (read.map_err(Failure::Read), written)
    };
    let failed = match read {
        Ok(()) => 0,
        Err(failure) => {
            failure.warn(warnings, Path::new(crate::stdin::LABEL));
            1
        }
    };
    Exit::Streamed {
        summary: lines_summary(emitted, crate::stdin::LABEL),
        failed,
        written: written.and_then(|()| out.flush()),
    }
}

/// The view other than raw that `reading` gives stdin, if there is one:
/// `--view NAME`, else the first view with lines of the row for `--type`.
fn stdin_view(reading: &Reading) -> Option<View> {
    reading
        .view
        .or_else(|| reading.table.stdin_view())
        .filter(|view| *view != View::Raw)
}

/// Filter `stdin` one line at a time, so a stream that never ends (`log
/// stream | recon -b -`) is filtered as it comes. The output is flushed
/// whenever no more input is waiting, the moment the next read could
/// block: a match is never held back for a line that has not come, and a
/// file's worth of matches already read is still written in large blocks.
///
/// How the read and the writing went, apart: a write error stops the read.
///
/// A line before a match is held until the match comes: see [`Shown`].
fn stream_stdin<R: io::Read>(
    mut stdin: io::BufReader<R>,
    filters: &ActiveFilters,
    line_numbers: bool,
    out: &mut impl Write,
    emitted: &mut usize,
) -> (io::Result<()>, io::Result<()>) {
    let mut shown = Shown::new(filters, Mode::FilteredOnly);
    let mut pass = filters.pass();
    let mut buf = Vec::new();
    for source in 0.. {
        buf.clear();
        match stdin.read_until(b'\n', &mut buf) {
            Ok(0) => break,
            Ok(_) => {}
            Err(err) => return (Err(err), Ok(())),
        }
        // As `read_lossy_line` ends a line, with no copy of a valid one.
        let text = String::from_utf8_lossy(&buf);
        let text = text.trim_end_matches(['\n', '\r']);
        let verdict = pass.verdict(text, KindSet::EMPTY);
        let mut write = || {
            shown.line(source, text, verdict, |row, text| {
                write_line(out, None, line_numbers, row, text)?;
                *emitted += 1;
                Ok(())
            })?;
            if stdin.buffer().is_empty() {
                out.flush()?;
            }
            Ok(())
        };
        if let Err(err) = write() {
            return (Ok(()), Err(err));
        }
    }
    (Ok(()), Ok(()))
}

/// Every line of `stdin`, as a document a code filter can parse.
fn stdin_whole(mut stdin: impl BufRead, table: &Table) -> io::Result<Document> {
    let mut bytes = Vec::new();
    stdin.read_to_end(&mut bytes)?;
    Ok(Document::for_file(
        table.type_path(Path::new(crate::stdin::LABEL)),
        Lines::from_bytes(bytes),
    ))
}

/// Every line of `view` over all of `stdin`, as a document, and the file
/// that the view read it from.
fn stdin_in_view(
    stdin: impl io::Read,
    view: View,
    reading: &Reading,
) -> Result<(Document, Option<WholeCopy>), Failure> {
    let copy = WholeCopy::of(stdin).map_err(Failure::Read)?;
    let lines = view_lines(copy.path(), view, document::INDEX_BYTES, reading)?;
    let label = Path::new(crate::stdin::LABEL);
    let document = Document::for_file(reading.table.type_path(label), lines);
    Ok((document, Some(copy)))
}

/// `path` read and evaluated against `filters` in hide mode, which is batch
/// mode's only mode.
fn read_hidden(path: &Path, table: &Table, filters: &ActiveFilters) -> io::Result<Document> {
    let document = Document::read_as(path, table.type_path(path), document::INDEX_BYTES)?;
    Ok(hidden(document, filters))
}

/// `document` evaluated against `filters` in hide mode.
fn hidden(mut document: Document, filters: &ActiveFilters) -> Document {
    // The mode first: `evaluate` derives the visible set from the verdicts
    // *and* the mode, so setting it afterwards would need a second pass.
    document.set_mode(Mode::FilteredOnly);
    document.evaluate(filters);
    document
}

/// The `--emit lines` summary: what was emitted, of what.
fn lines_summary(emitted: usize, subject: &str) -> String {
    format!("recon: emitted {emitted} lines of {subject}, hide mode")
}

/// `--emit lines --follow` (#493): the one input's visible lines, then each
/// new visible line as the file grows, until `wait` says to stop. `wait`
/// runs between two looks at the file: in `run` it sleeps
/// `follow::INTERVAL` and reads the SIGINT and SIGTERM flag.
///
/// Each line is flushed as it is written, so a pipe gets it at once. A
/// last line with no line end yet is held until its end comes, so that it
/// is written once, whole, and not again as it grows; at the stop it is
/// written as it is. A file that became shorter or was replaced is read
/// again from the start, as `tail -F` does, with a warning.
///
/// # Errors
/// A directory, or a list of more than one file: follow mode follows one.
pub(crate) fn follow_lines(
    inputs: &Inputs,
    table: &Table,
    filters: &ActiveFilters,
    line_numbers: bool,
    out: &mut impl Write,
    warnings: &mut impl Write,
    mut wait: impl FnMut() -> bool,
) -> Result<Exit> {
    let path = match (&inputs.from, inputs.files.as_slice()) {
        (Source::Directory(_), _) => {
            return Err(eyre!(crate::config::FOLLOW_NEEDS_ONE_FILE));
        }
        (_, [only]) => only.clone(),
        (_, files) => return Err(eyre!("--follow needs one file, not {}", files.len())),
    };
    let subject = file_label(&path);
    let read = |warnings: &mut _| {
        read_hidden(&path, table, filters)
            .map_err(|err| warn(warnings, &path, &err))
            .ok()
    };
    let Some(mut document) = read(warnings) else {
        return Ok(Exit::Streamed {
            summary: lines_summary(0, &subject),
            failed: 1,
            written: Ok(()),
        });
    };
    let mut tail = Tail::after_lines(&path, document.lines().len());
    let mut emitted = 0;
    // The source line after the last one written. A hidden line after it
    // can still become a neighbor line of a match to come.
    let mut done = 0;
    let mut written;
    loop {
        let whole = document.lines().len() - usize::from(tail.partial());
        written = write_new(&document, &mut done, whole, line_numbers, out, &mut emitted);
        if written.is_err() || !wait() {
            break;
        }
        match tail.poll() {
            None => {}
            Some(Change::Grew {
                replace_last,
                lines,
            }) => document.append(lines, replace_last, filters),
            Some(Change::Reset) => {
                let _ = writeln!(
                    warnings,
                    "recon: {} became shorter or was replaced: read again from the start",
                    path.display()
                );
                // A file that cannot be read now is followed from nothing.
                document = read(warnings).unwrap_or_default();
                tail = Tail::after_lines(&path, document.lines().len());
                done = 0;
            }
            Some(Change::Gone) => {
                let _ = writeln!(
                    warnings,
                    "recon: {} is gone: waiting for it to come back",
                    path.display()
                );
            }
        }
    }
    if written.is_ok() {
        let end = document.lines().len();
        written = write_new(&document, &mut done, end, line_numbers, out, &mut emitted);
    }
    Ok(Exit::Streamed {
        summary: lines_summary(emitted, &subject),
        failed: 0,
        written,
    })
}

/// Write the visible lines from source line `*next` up to `end`, and flush
/// them. `*next` moves past each line written.
fn write_new(
    document: &Document,
    next: &mut usize,
    end: usize,
    line_numbers: bool,
    out: &mut impl Write,
    emitted: &mut usize,
) -> io::Result<()> {
    let visible = document.visible();
    let first = visible.rows_before(*next);
    let text = document.lines();
    for source in visible.iter_from(first).take_while(|&source| source < end) {
        write_line(out, None, line_numbers, source, &text.line(source))?;
        *emitted += 1;
        *next = source + 1;
    }
    out.flush()
}

/// One `--emit lines` line: `path<TAB>` when there is a `path`, `N<TAB>`
/// under `-n`, the text, a newline. Straight to `out`, with no line built
/// in between.
fn write_line(
    out: &mut impl Write,
    path: Option<&[u8]>,
    line_numbers: bool,
    source: usize,
    text: &str,
) -> io::Result<()> {
    if let Some(path) = path {
        out.write_all(path)?;
        out.write_all(b"\t")?;
    }
    if line_numbers {
        write!(out, "{}\t", source + 1)?;
    }
    out.write_all(text.as_bytes())?;
    out.write_all(b"\n")
}

/// `--emit files`: the inputs the matcher selects — or every readable input
/// when nothing selects, which is the explorer's rule in hide mode: it
/// hides nothing it cannot mark.
///
/// One scan per file, stopping once the file is marked, which is what
/// the explorer's scan costs. With nothing to scan, each input is still
/// opened, so an unreadable one is warned about and skipped.
/// The summary's `from <dir>` / `of N inputs` follows where the list came
/// from; there is no `unscanned` here, since every scan runs to its answer
/// before its file's line prints.
///
/// A code filter takes a parse, not a scan (#224): a scan reads only
/// text, so the matcher skips it. When one is effective, every file is
/// answered by `file_defines` instead — every filter, regex ones too, from
/// one read and one grammar pass per file. The navigator's marks cannot
/// afford that per frame; a batch run can, so batch mode differs from `q`
/// here.
fn collect_files(
    inputs: &Inputs,
    reading: &Reading,
    filters: &ActiveFilters,
    out: &mut impl Write,
    warnings: &mut impl Write,
) -> Exit {
    let parse = filters.needs_kinds();
    let matcher = if parse { None } else { filters.matcher() };
    // The parse path reads each file whole, so it checks the require
    // filters on the lines; a scan's matcher applies them itself.
    let require = if parse {
        require_matcher(filters)
    } else {
        None
    };
    // Whether some filter decides the answer. `false` is the explorer's
    // "nothing to mark", and the summary's `no filter`.
    let live = parse || matcher.is_some();
    // An include asked for matching and there is none, so every file reads
    // as unmatched. Said once, on the warnings channel, so a script does not
    // take the result for a real answer (#306). Only a scan has the limit.
    if !parse && let Some(off) = filters.scan_off() {
        let _ = writeln!(warnings, "recon: {off}; no file is matched");
    }
    let mut emitted = 0;
    let mut failed = 0;
    let mut written = Ok(());
    let index_bytes = inputs.index_bytes;
    for path in &inputs.files {
        let answer = match &matcher {
            _ if parse => file_defines(path, index_bytes, reading, filters, require.as_ref()),
            Some(matcher) => file_matches(path, index_bytes, reading, matcher),
            None => open_input(path).map(|_| false).map_err(Failure::Read),
        };
        let yes = match answer {
            Ok(yes) => yes,
            Err(failure) => {
                failure.warn(warnings, path);
                failed += 1;
                if reading.fail_fast {
                    break;
                }
                continue;
            }
        };
        if yes || !live {
            written = out
                .write_all(&path_bytes(path))
                .and_then(|()| out.write_all(b"\n"));
            if written.is_err() {
                break;
            }
            emitted += 1;
        }
    }
    let written = written.and_then(|()| out.flush());
    let origin = match &inputs.from {
        Source::Directory(dir) => format!("from {}", dir.display()),
        Source::List | Source::File => format!("of {}", count(inputs.files.len(), "input")),
    };
    let no_filter = if live { "" } else { ", no filter" };
    Exit::Streamed {
        summary: format!("recon: emitted {emitted} files {origin}, hide mode{no_filter}"),
        failed,
        written,
    }
}

/// Open an input for scanning. A directory is refused up front: `File::open`
/// accepts one on Unix and only the read fails, and `scan` swallows a read
/// error as end of file. So is a FIFO, socket or device (#221), whose open
/// would block or whose read has no end — `document::refuse_unreadable` is
/// the one stat both readers share.
fn open_input(path: &Path) -> io::Result<File> {
    document::refuse_unreadable(path)?;
    File::open(path)
}

/// Whether the lines of `path` mark it under `matcher` — `Record::answer`'s
/// rule, over a scan run to its answer. The lines are the ones `--emit
/// lines` filters (#659): the file's view, else its raw text, read as the
/// explorer reads it, so a UTF-16 log is decoded here too (#357).
fn file_matches(
    path: &Path,
    index_bytes: u64,
    reading: &Reading,
    matcher: &Matcher,
) -> Result<bool, Failure> {
    let progress = match command_view(path, reading) {
        None => scan::scan_file(
            open_input(path).map_err(Failure::Read)?,
            matcher,
            Progress::default(),
            &AtomicBool::new(false),
        ),
        Some(view) => scan::scan_all(
            view_lines(path, view, index_bytes, reading)?.iter(),
            matcher,
        ),
    };
    // The positive half of `scan::Record::answer`.
    Ok(matcher.marks(&progress.seen))
}

/// Whether any line of `path` is included by `filters`, read and evaluated
/// as `--emit lines` reads it: in its view, else raw (#659). The whole
/// file is read: a kind the grammar never names anywhere in the file falls
/// back to keywords (`syntax::code_items`), so no line can answer early.
///
/// A file `Document::read` refuses as binary has no grammar to parse, so
/// it defines nothing: `Ok(false)`, not a failure.
fn file_defines(
    path: &Path,
    index_bytes: u64,
    reading: &Reading,
    filters: &ActiveFilters,
    require: Option<&Matcher>,
) -> Result<bool, Failure> {
    let mut document = match read_in_view(path, index_bytes, reading) {
        Ok(document) => document,
        Err(Failure::Read(err)) if document::is_binary(&err) => return Ok(false),
        Err(failure) => return Err(failure),
    };
    if !requires_met(&document, require) {
        return Ok(false);
    }
    document.evaluate(filters);
    Ok(document.verdicts().iter().copied().any(is_interesting))
}

/// The matcher batch mode checks a document's require filters with (#547),
/// made once per run: `None` when no require filter is enabled, and when
/// there is no matcher — more patterns than a scan takes — which is the
/// explorer's answer then too. A require filter with a code-item predicate
/// is not in it, as the explorer's scan does not read code items.
fn require_matcher(filters: &ActiveFilters) -> Option<Matcher> {
    filters.matcher().filter(Matcher::requires)
}

/// Whether each require filter in `require` hits a line of `document` that
/// no exclude filter hits. Batch mode leaves out a file that fails, and
/// does not change the lines of a file that passes.
fn requires_met(document: &Document, require: Option<&Matcher>) -> bool {
    require.is_none_or(|m| m.lines_meet_requires(document.lines().iter()))
}

/// `--emit cwd`: the directory `PATH` named, or the first input's. Nothing
/// is read.
fn collect_cwd(inputs: &Inputs, out: &mut impl Write) -> Exit {
    let dir = match &inputs.from {
        Source::Directory(dir) => dir.clone(),
        Source::List | Source::File => inputs
            .files
            .first()
            .and_then(|file| file.parent())
            .map_or_else(|| PathBuf::from("/"), Path::to_path_buf),
    };
    let written = out
        .write_all(&path_bytes(&dir))
        .and_then(|()| out.write_all(b"\n"))
        .and_then(|()| out.flush());
    Exit::Streamed {
        summary: format!("recon: emitted {}", dir.display()),
        failed: 0,
        written,
    }
}

/// Why a file of a batch run gives no lines.
#[derive(Debug)]
enum Failure {
    /// The file cannot be read.
    Read(io::Error),
    /// Its view failed (#651), for the reason given.
    View { name: String, reason: String },
}

impl Failure {
    /// `recon: cannot read PATH: reason` or `recon: VIEW failed on PATH:
    /// reason`, written as the failure is met.
    fn warn(&self, warnings: &mut impl Write, path: &Path) {
        match self {
            Self::Read(err) => warn(warnings, path, err),
            Self::View { name, reason } => {
                let _ = writeln!(
                    warnings,
                    "recon: {name} failed on {}: {reason}",
                    path.display()
                );
            }
        }
    }
}

/// `path` as batch mode filters it (#651): in the view `reading` gives
/// it, else as raw lines.
fn read_in_view(path: &Path, index_bytes: u64, reading: &Reading) -> Result<Document, Failure> {
    let type_path = reading.table.type_path(path);
    match command_view(path, reading) {
        None => Document::read_as(path, type_path, index_bytes).map_err(Failure::Read),
        Some(view) => view_lines(path, view, index_bytes, reading)
            .map(|lines| Document::for_file(type_path, lines)),
    }
}

/// The view other than raw that `reading` gives `path`, if there is one:
/// `--view NAME`, else the first view with lines of the file's own row.
fn command_view(path: &Path, reading: &Reading) -> Option<View> {
    reading
        .view
        .or_else(|| {
            reading
                .table
                .batch_view(path, || crate::views::read::head(path))
        })
        .filter(|view| *view != View::Raw)
}

/// The whole of `path` in `view`, or why the view failed.
fn view_lines(
    path: &Path,
    view: View,
    index_bytes: u64,
    reading: &Reading,
) -> Result<Arc<crate::lines::Lines>, Failure> {
    let table = &reading.table;
    crate::views::whole_lines(path, view, table, &reading.spooling, index_bytes).map_err(|reason| {
        Failure::View {
            name: table.view_name(view).to_string(),
            reason,
        }
    })
}

/// `recon: cannot read PATH: reason`, written as the failure is met.
fn warn(warnings: &mut impl Write, path: &Path, err: &io::Error) {
    let _ = writeln!(
        warnings,
        "recon: cannot read {}: {}",
        path.display(),
        reason(err)
    );
}

/// The reason in the words a person reads, where the kind is plain; the OS
/// message, `(os error N)` and all, where it is not.
fn reason(err: &io::Error) -> String {
    match err.kind() {
        io::ErrorKind::NotFound => "no such file".to_string(),
        io::ErrorKind::PermissionDenied => "permission denied".to_string(),
        io::ErrorKind::IsADirectory => "is a directory".to_string(),
        _ if document::is_binary(err) => document::BINARY_FILE.to_string(),
        _ => err.to_string(),
    }
}

/// `1 file`, `3 files`.
pub(crate) fn count(n: usize, noun: &str) -> String {
    if n == 1 {
        format!("1 {noun}")
    } else {
        format!("{n} {noun}s")
    }
}

fn strip_line_end(line: &[u8]) -> &[u8] {
    let line = line.strip_suffix(b"\n").unwrap_or(line);
    line.strip_suffix(b"\r").unwrap_or(line)
}

#[cfg(unix)]
fn path_from_bytes(bytes: &[u8]) -> PathBuf {
    use std::os::unix::ffi::OsStrExt;
    PathBuf::from(std::ffi::OsStr::from_bytes(bytes))
}

#[cfg(not(unix))]
fn path_from_bytes(bytes: &[u8]) -> PathBuf {
    PathBuf::from(String::from_utf8_lossy(bytes).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::emit::{Emit, Exit};
    use crate::filter::ActiveFilters;
    use crate::fixtures::{append, fixture_dir, fixture_file, fixture_path};
    use std::fs;
    use std::io::Cursor;

    // ---- inputs ------------------------------------------------------------

    #[test]
    fn stdin_lines_are_paths_absolutised_in_order_with_blanks_skipped() {
        let got =
            listed_files(Cursor::new(&b"b.log\n\n  \n/abs/a.log\r\nc.log"[..])).expect("reads");

        let cwd = std::env::current_dir().expect("cwd");
        assert_eq!(
            got,
            vec![
                cwd.join("b.log"),
                PathBuf::from("/abs/a.log"),
                cwd.join("c.log"),
            ]
        );
    }

    #[test]
    fn a_path_directory_lists_its_files_in_explorer_order_without_directories() {
        let dir = fixture_dir("batch_inputs_dir");
        fs::write(dir.join("b.log"), "x").expect("write");
        fs::write(dir.join("A.log"), "x").expect("write");
        fs::create_dir(dir.join("sub")).expect("mkdir");

        let got = path_inputs(&dir).expect("reads");

        let dir = lexical_absolute(&dir);
        assert_eq!(got.from, Source::Directory(dir.clone()));
        assert_eq!(got.files, vec![dir.join("A.log"), dir.join("b.log")]);
    }

    /// A FIFO under the directory would block the first read for ever — a
    /// cron job that never finishes (#221). The explorer's `Kind::Special`
    /// is what `path_inputs` skips, so the two agree on what a file is.
    #[cfg(unix)]
    #[test]
    fn a_path_directory_skips_sockets_and_fifos() {
        let dir = fixture_dir("batch_inputs_special");
        fs::write(dir.join("a.log"), "x").expect("write");
        let _listener = std::os::unix::net::UnixListener::bind(dir.join("sock")).expect("bind");
        // `mkfifo` rather than libc, which is not a dependency; a system
        // without it (none known) skips the FIFO half rather than failing.
        let fifo = std::process::Command::new("mkfifo")
            .arg(dir.join("fifo"))
            .status()
            .is_ok_and(|status| status.success());

        let got = path_inputs(&dir).expect("reads");

        let dir = lexical_absolute(&dir);
        assert_eq!(got.files, vec![dir.join("a.log")], "fifo made: {fifo}");
    }

    /// `PATH` naming a FIFO directly: refused by the stat, not read. Without
    /// the guard this test would hang rather than fail.
    #[cfg(unix)]
    #[test]
    fn a_fifo_named_directly_is_a_read_failure_not_a_hang() {
        let dir = fixture_dir("batch_fifo_direct");
        let fifo = dir.join("fifo");
        if !std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .is_ok_and(|status| status.success())
        {
            eprintln!("skipping: no mkfifo");
            return;
        }

        let err = open_input(&fifo).expect_err("a FIFO is refused");
        assert_eq!(reason(&err), "not a regular file");

        let mut warnings = Vec::new();
        let mut out = Vec::new();
        let exit = collect(
            Emit::Lines,
            &Inputs {
                files: vec![fifo.clone()],
                from: Source::File,
                index_bytes: document::INDEX_BYTES,
            },
            &Reading::default(),
            &ActiveFilters::new(),
            false,
            &mut out,
            &mut warnings,
        );
        let (lines, _, failed) = emitted(exit, &out);
        assert!(lines.is_empty(), "{lines:?}");
        assert_eq!(failed, 1);
        assert_eq!(
            String::from_utf8_lossy(&warnings),
            format!(
                "recon: cannot read {}: not a regular file\n",
                fifo.display()
            )
        );
    }

    #[test]
    fn a_path_file_is_the_one_input_even_when_it_does_not_exist() {
        let file = fixture_file("batch_inputs_file.log", b"x\n");

        let got = path_inputs(&file).expect("reads");

        assert_eq!(got.from, Source::File);
        assert_eq!(got.files, vec![lexical_absolute(&file)]);

        let missing = Path::new("target/batch_inputs_no_such_file.log");
        let got = path_inputs(missing).expect("reads");
        assert_eq!(got.from, Source::File);
        assert_eq!(got.files, vec![lexical_absolute(missing)]);
    }

    /// Stdin that fails the test if anything reads it: a terminal, or a
    /// pipe that belongs to someone else.
    struct Unread;

    impl io::Read for Unread {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            panic!("stdin must not be read here");
        }
    }

    impl BufRead for Unread {
        fn fill_buf(&mut self) -> io::Result<&[u8]> {
            panic!("stdin must not be read here");
        }
        fn consume(&mut self, _: usize) {}
    }

    /// #517: with no `PATH` and no `--files-from`, stdin is not read,
    /// pipe or terminal: the current directory is the input.
    #[test]
    fn with_no_path_stdin_is_not_read_and_the_current_directory_is_the_input() {
        let got = inputs(Path::new("."), None, Unread).expect("reads");

        assert_eq!(
            got.from,
            Source::Directory(lexical_absolute(Path::new(".")))
        );
    }

    /// #353: an explicit `PATH` wins. `while read f; do recon --emit lines
    /// "$f"; done < list` must not let the first run eat the list, and
    /// `ssh host recon --emit files /var/log` must not wait on stdin.
    #[test]
    fn a_path_argument_leaves_a_pipe_on_stdin_unread() {
        let file = fixture_file("batch_inputs_path_given.log", b"x\n");

        let got = inputs(&file, None, Unread).expect("reads");

        assert_eq!(got.from, Source::File);
        assert_eq!(got.files, vec![lexical_absolute(&file)]);
    }

    /// #517: `--files-from -` reads the list on stdin, which `-` as `PATH`
    /// did before.
    #[test]
    fn files_from_dash_reads_the_list_on_stdin() {
        let got = inputs(
            Path::new("."),
            Some("-"),
            Cursor::new(&b"/only/this.log\n"[..]),
        )
        .expect("reads");

        assert_eq!(got.from, Source::List);
        assert_eq!(got.files, vec![PathBuf::from("/only/this.log")]);
    }

    /// `--files-from` names no file to fall back on: an empty list is no
    /// input, not the current directory.
    #[test]
    fn files_from_an_empty_list_is_no_input() {
        let got = inputs(Path::new("."), Some("-"), Cursor::new(&b""[..])).expect("reads");

        assert_eq!(got.from, Source::List);
        assert!(got.files.is_empty(), "{:?}", got.files);
    }

    /// `--files-from FILE` reads the list from FILE, and leaves stdin.
    #[test]
    fn files_from_a_file_reads_its_list_and_not_stdin() {
        let list = fixture_file("batch_inputs_list.txt", b"/only/this.log\n");

        let got = inputs(Path::new("."), list.to_str(), Unread).expect("reads");

        assert_eq!(got.from, Source::List);
        assert_eq!(got.files, vec![PathBuf::from("/only/this.log")]);
    }

    /// The README's promise: a filename is carried as the bytes the
    /// filesystem holds, so a name that is not UTF-8 reaches the output
    /// unchanged. No fixture — the path need not exist to be listed.
    #[cfg(unix)]
    #[test]
    fn a_non_utf8_stdin_line_keeps_its_bytes() {
        use std::os::unix::ffi::OsStrExt;

        let got = listed_files(Cursor::new(&b"/tmp/we\xffird.log\n"[..])).expect("reads");

        assert_eq!(got[0].as_os_str().as_bytes(), b"/tmp/we\xffird.log");
    }

    // ---- shared helpers ----------------------------------------------------

    fn filters_matching(pattern: &str) -> ActiveFilters {
        let mut filters = ActiveFilters::new();
        filters.add(pattern).expect("valid pattern");
        filters
    }

    /// The lines written to `out`, and the summary and failure count of
    /// the `Exit::Streamed` that ended the run — which wrote every line.
    fn emitted(exit: Exit, out: &[u8]) -> (Vec<String>, String, usize) {
        match exit {
            Exit::Streamed {
                summary,
                failed,
                written,
            } => {
                written.expect("every line written");
                let out = String::from_utf8(out.to_vec()).expect("utf-8 fixture");
                assert!(out.is_empty() || out.ends_with('\n'), "{out:?}");
                let lines = out.lines().map(str::to_string).collect();
                (lines, summary, failed)
            }
            other => panic!("batch returns only Streamed, not {other:?}"),
        }
    }

    fn one_file(name: &str, body: &[u8]) -> Inputs {
        let file = fixture_file(name, body);
        Inputs {
            files: vec![lexical_absolute(&file)],
            from: Source::File,
            index_bytes: document::INDEX_BYTES,
        }
    }

    /// A directory of `files`, listed as stdin would give them: in the
    /// order of `files`, not the explorer's.
    fn from_stdin(name: &str, files: &[(&str, &str)]) -> Inputs {
        let dir = fixture_dir(name);
        let files = files
            .iter()
            .map(|(file, body)| {
                let path = dir.join(file);
                fs::write(&path, body).expect("write fixture");
                lexical_absolute(&path)
            })
            .collect();
        Inputs {
            files,
            from: Source::List,
            index_bytes: document::INDEX_BYTES,
        }
    }

    fn warnings_of(buf: &[u8]) -> String {
        String::from_utf8(buf.to_vec()).expect("utf-8 warnings")
    }

    // ---- --follow (#493) ----------------------------------------------------

    /// The matching lines, then each new one as it comes; a line with no
    /// line end yet waits for its end, so it is printed once, whole.
    #[test]
    fn follow_prints_each_new_matching_line_as_it_comes() {
        let inputs = one_file("batch_follow.log", b"hit\nmiss\n");
        let path = inputs.files[0].clone();
        let mut out = Vec::new();
        let mut warnings = Vec::new();
        let mut step = 0;
        let exit = follow_lines(
            &inputs,
            &Table::default(),
            &filters_matching("hit"),
            true,
            &mut out,
            &mut warnings,
            || {
                step += 1;
                match step {
                    1 => append(&path, b"hit two\nmiss\nhit thr"),
                    2 => append(&path, b"ee\n"),
                    _ => return false,
                }
                true
            },
        )
        .expect("one file");
        let (lines, summary, failed) = emitted(exit, &out);
        assert_eq!(lines, ["1\thit", "3\thit two", "5\thit three"]);
        assert_eq!(failed, 0);
        assert_eq!(
            summary,
            "recon: emitted 3 lines of batch_follow.log, hide mode"
        );
        assert_eq!(warnings_of(&warnings), "");
    }

    /// What `--follow -n --set code:functions` writes for a Rust file that
    /// gets a second function while it is followed, with `no_neighbors`
    /// as `--no-neighbors` sets it, and `table` as `--type` does.
    fn follow_functions(name: &str, no_neighbors: bool, table: &Table) -> Vec<String> {
        let inputs = one_file(name, b"fn one() {\n    1;\n}\n");
        let path = inputs.files[0].clone();
        let mut filters = functions_only(ActiveFilters::new());
        if no_neighbors {
            filters.clear_neighbors();
        }
        let (mut out, mut warnings) = (Vec::new(), Vec::new());
        let mut step = 0;
        let exit = follow_lines(
            &inputs,
            table,
            &filters,
            true,
            &mut out,
            &mut warnings,
            || {
                step += 1;
                if step == 1 {
                    append(&path, b"fn two() {\n    2;\n}\n");
                }
                step < 2
            },
        )
        .expect("one file");
        assert_eq!(warnings_of(&warnings), "");
        emitted(exit, &out).0
    }

    /// #760: `--follow` keeps the end lines of a code filter, and
    /// `--no-neighbors` leaves them out, in the lines that come later too.
    #[test]
    fn follow_with_no_neighbors_leaves_out_the_end_lines() {
        assert_eq!(
            follow_functions("batch_follow_end_lines.rs", false, &Table::default()),
            ["1\tfn one() {", "3\t}", "4\tfn two() {", "6\t}"]
        );
        assert_eq!(
            follow_functions("batch_follow_no_end_lines.rs", true, &Table::default()),
            ["1\tfn one() {", "4\tfn two() {"]
        );
    }

    /// #518: a followed file is parsed as the type `--type` gives it.
    #[test]
    fn follow_uses_the_given_type() {
        let rust = "rs".parse().expect("a type");
        assert_eq!(
            follow_functions(
                "batch_follow_type",
                true,
                &Table::default().with_given_type(None, rust)
            ),
            ["1\tfn one() {", "4\tfn two() {"]
        );
    }

    #[test]
    fn follow_reads_a_truncated_file_again_from_the_start() {
        let inputs = one_file("batch_follow_truncated.log", b"hit one\n");
        let path = inputs.files[0].clone();
        let mut out = Vec::new();
        let mut warnings = Vec::new();
        let mut step = 0;
        let exit = follow_lines(
            &inputs,
            &Table::default(),
            &filters_matching("hit"),
            false,
            &mut out,
            &mut warnings,
            || {
                step += 1;
                if step == 1 {
                    fs::write(&path, b"hit\n").expect("truncate");
                }
                step < 2
            },
        )
        .expect("one file");
        let (lines, _, _) = emitted(exit, &out);
        assert_eq!(lines, ["hit one", "hit"]);
        assert!(
            warnings_of(&warnings).contains("read again from the start"),
            "{}",
            warnings_of(&warnings)
        );
    }

    #[test]
    fn follow_refuses_a_directory_and_more_than_one_file() {
        let dir = fixture_dir("batch_follow_dir");
        fs::write(dir.join("a.log"), "x").expect("write");
        let listed = path_inputs(&dir).expect("lists");
        let err = follow_lines(
            &listed,
            &Table::default(),
            &ActiveFilters::new(),
            false,
            &mut Vec::new(),
            &mut Vec::new(),
            || false,
        )
        .expect_err("a directory is refused");
        assert_eq!(err.to_string(), "--follow needs one file, not a directory");

        let two = from_stdin("batch_follow_two", &[("a.log", "x"), ("b.log", "y")]);
        let err = follow_lines(
            &two,
            &Table::default(),
            &ActiveFilters::new(),
            false,
            &mut Vec::new(),
            &mut Vec::new(),
            || false,
        )
        .expect_err("two files are refused");
        assert_eq!(err.to_string(), "--follow needs one file, not 2");
    }

    // ---- lines -------------------------------------------------------------

    /// A writer that truncates `path` at the first line it is given: a
    /// copytruncate in the middle of a run.
    struct Truncates<'a> {
        path: &'a Path,
        out: Vec<u8>,
    }

    impl Write for Truncates<'_> {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            if self.out.is_empty() {
                fs::write(self.path, b"").expect("truncate");
            }
            self.out.write(buf)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    /// A view table with one `[[filetype]]` row: `*.cmd` files show the
    /// command `cmd`, which runs `script`.
    fn command_reading(script: &str) -> Reading {
        row_reading(&["cmd"], sh(script))
    }

    /// The command that runs `script` in `sh`.
    fn sh(script: &str) -> crate::views::command::Command {
        crate::views::command::Command::of(&["sh", "-c", script])
    }

    /// A view table with one `[[filetype]]` row: `*.cmd` files show
    /// `views`, where `cmd` is `command`.
    fn row_reading(views: &[&str], command: crate::views::command::Command) -> Reading {
        use crate::views::FileType;
        use crate::views::command::Commands;
        let row = FileType::with_view_names("*.cmd", views);
        Reading {
            table: Arc::new(Table::build(&[row], &Commands::of([("cmd", command)])).0),
            ..Reading::default()
        }
    }

    /// The lines a batch run over `inputs` emits for the filter `pattern`,
    /// the number of failed files, and what it wrote to stderr.
    fn filtered(inputs: &Inputs, reading: &Reading, pattern: &str) -> (Vec<String>, usize, String) {
        let mut out = Vec::new();
        let mut warnings = Vec::new();
        let exit = collect_lines(
            inputs,
            reading,
            &filters_matching(pattern),
            false,
            &mut out,
            &mut warnings,
        );
        let (lines, _, failed) = emitted(exit, &out);
        (lines, failed, String::from_utf8(warnings).expect("utf-8"))
    }

    /// The files `--emit files` lists for the filter `pattern`, the number
    /// of failed files, and what it wrote to stderr.
    fn listed(inputs: &Inputs, reading: &Reading, pattern: &str) -> (Vec<String>, usize, String) {
        let mut out = Vec::new();
        let mut warnings = Vec::new();
        let exit = collect_files(
            inputs,
            reading,
            &filters_matching(pattern),
            &mut out,
            &mut warnings,
        );
        let (lines, _, failed) = emitted(exit, &out);
        (lines, failed, String::from_utf8(warnings).expect("utf-8"))
    }

    /// `--emit files` matches a file on the lines of its view (#659), as
    /// `--emit lines` does: a file whose view has the match is listed, one
    /// whose raw text alone has it is not, and a view that fails skips its
    /// file.
    #[test]
    fn files_are_matched_on_the_lines_of_their_view() {
        let inputs = from_stdin(
            "batch_files_view",
            &[("a.cmd", "raw miss\n"), ("b.log", "b hit\n")],
        );
        let a = inputs.files[0].display().to_string();
        let b = inputs.files[1].display().to_string();

        let (files, failed, _) = listed(&inputs, &command_reading("echo view hit"), "hit");
        assert_eq!(files, [a.clone(), b.clone()]);
        assert_eq!(failed, 0);

        let (files, _, _) = listed(&inputs, &command_reading("echo view"), "raw");
        assert_eq!(files, Vec::<String>::new(), "the raw text was matched");

        let (files, failed, warnings) =
            listed(&inputs, &command_reading("echo boom >&2; exit 3"), "hit");
        assert_eq!(files, [b]);
        assert_eq!(failed, 1);
        assert_eq!(warnings, format!("recon: cmd failed on {a}: boom\n"));
    }

    /// The lines a batch run filters are the first view of the file's own
    /// `[[filetype]]` row (#651), as the TUI shows it, not the file's raw
    /// text.
    #[test]
    fn lines_come_from_the_first_view_of_the_files_row() {
        let inputs = one_file("batch_view_row.cmd", b"raw hit\n");
        let reading = command_reading("printf 'view hit\\nview miss\\n'");

        let (lines, failed, warnings) = filtered(&inputs, &reading, "hit");

        assert_eq!(lines, ["view hit"]);
        assert_eq!(failed, 0);
        assert!(warnings.is_empty(), "{warnings}");
    }

    /// A view with no lines, such as `image`, is passed over (#651): the
    /// file's default view is the next one of its row, else raw.
    #[test]
    fn the_default_view_passes_over_a_view_with_no_lines() {
        let inputs = one_file("batch_view_image_first.cmd", b"raw hit\n");
        let lines_in =
            |views: &[&str]| filtered(&inputs, &row_reading(views, sh("echo view hit")), "hit").0;

        assert_eq!(lines_in(&["image", "cmd"]), ["view hit"]);
        assert_eq!(lines_in(&["image"]), ["raw hit"]);
    }

    /// A command whose output goes to a spool (#573) is read to its end
    /// (#651): its lines are the file's, and a spool stopped by an error
    /// is a failed view.
    #[test]
    fn a_spooled_view_is_read_to_its_end() {
        let spooled = |script: &str| row_reading(&["cmd"], sh(script).with_spool(true));
        let inputs = one_file("batch_view_spooled.cmd", b"raw hit\n");
        let run = |reading: &Reading| filtered(&inputs, reading, "hit");

        let (lines, failed, _) = run(&spooled("echo one hit; sleep 0.2; echo two hit"));
        assert_eq!(lines, ["one hit", "two hit"]);
        assert_eq!(failed, 0);

        let (lines, failed, warnings) = run(&spooled("echo one hit; echo boom >&2; exit 4"));
        assert!(lines.is_empty(), "{lines:?}");
        assert_eq!(failed, 1);
        assert!(warnings.ends_with(": boom\n"), "{warnings}");
    }

    /// A view that fails skips its file (#651): no raw lines stand in for
    /// it, stderr names the view, the file and the reason, the run goes on
    /// to the next file, and the failure counts for exit status 2.
    #[test]
    fn a_failed_view_skips_its_file_and_the_run_goes_on() {
        let inputs = from_stdin(
            "batch_view_fails",
            &[("a.cmd", "raw hit\n"), ("b.log", "b hit\n")],
        );
        let reading = command_reading("echo boom >&2; exit 3");

        let (lines, failed, warnings) = filtered(&inputs, &reading, "hit");

        let b = inputs.files[1].display();
        assert_eq!(lines, [format!("{b}\tb hit")]);
        assert_eq!(failed, 1);
        assert_eq!(
            warnings,
            format!("recon: cmd failed on {}: boom\n", inputs.files[0].display())
        );
    }

    /// `--view NAME` (#651) reads every file in that view, with or without
    /// a row of its own; `--raw`, which is `--view raw`, reads the raw
    /// lines of a file whose row has a command view.
    #[test]
    fn the_view_flag_wins_over_the_files_row() {
        let inputs = from_stdin(
            "batch_view_flag",
            &[("a.cmd", "a raw hit\n"), ("b.log", "b raw hit\n")],
        );
        let reading = command_reading("echo view hit");
        let cmd = reading.table.view_named("cmd");
        let run = |view| {
            let reading = Reading {
                view,
                ..reading.clone()
            };
            filtered(&inputs, &reading, "hit")
                .0
                .iter()
                .map(|line| line.rsplit('\t').next().unwrap_or_default().to_string())
                .collect::<Vec<_>>()
        };

        assert_eq!(run(cmd), ["view hit", "view hit"]);
        assert_eq!(run(Some(View::Raw)), ["a raw hit", "b raw hit"]);
    }

    /// With `--fail-fast` (#651), the first file that fails ends the run:
    /// no later file is read, and the failure counts for exit status 2.
    #[test]
    fn fail_fast_stops_the_run_at_the_first_failed_file() {
        let inputs = from_stdin(
            "batch_view_fail_fast",
            &[("a.cmd", "raw hit\n"), ("b.log", "b hit\n")],
        );
        let reading = Reading {
            fail_fast: true,
            ..command_reading("echo boom >&2; exit 3")
        };

        let (lines, failed, _) = filtered(&inputs, &reading, "hit");

        assert!(lines.is_empty(), "{lines:?}");
        assert_eq!(failed, 1);
    }

    /// A large file read from its index (#51) that becomes shorter while
    /// its lines are written: the lines read after it are empty, so the
    /// run warns and counts the file as failed, not as written. More than
    /// one chunk of lines, so that a read comes after the truncate.
    #[test]
    fn lines_of_an_index_that_became_shorter_are_a_failure() {
        let body = "a line of the log\n".repeat(200_000);
        let inputs = Inputs {
            index_bytes: 1,
            ..one_file("batch_lines_index_shorter.log", body.as_bytes())
        };
        let mut out = Truncates {
            path: &inputs.files[0],
            out: Vec::new(),
        };
        let mut warnings = Vec::new();

        let exit = collect_lines(
            &inputs,
            &Reading::default(),
            &ActiveFilters::new(),
            false,
            &mut out,
            &mut warnings,
        );

        let (_, _, failed) = emitted(exit, &out.out);
        assert_eq!(failed, 1);
        let warnings = String::from_utf8(warnings).expect("utf-8");
        assert!(
            warnings.contains("batch_lines_index_shorter.log")
                && warnings.contains("it became shorter while it was read"),
            "{warnings}"
        );
    }

    #[test]
    fn lines_over_one_file_is_the_matches() {
        let inputs = one_file("batch_lines_one.log", b"hit\nmiss\nhit again\n");

        let mut out = Vec::new();
        let exit = collect_lines(
            &inputs,
            &Reading::default(),
            &filters_matching("hit"),
            false,
            &mut out,
            &mut Vec::new(),
        );

        let (lines, summary, _) = emitted(exit, &out);
        assert_eq!(lines, ["hit", "hit again"]);
        assert_eq!(
            summary,
            "recon: emitted 2 lines of batch_lines_one.log, hide mode"
        );
    }

    #[test]
    fn line_numbers_are_the_file_s_own_with_a_tab() {
        let inputs = one_file("batch_lines_numbered.log", b"hit\nmiss\nhit again\n");

        let mut out = Vec::new();
        let exit = collect_lines(
            &inputs,
            &Reading::default(),
            &filters_matching("hit"),
            true,
            &mut out,
            &mut Vec::new(),
        );

        let (lines, _, _) = emitted(exit, &out);
        assert_eq!(lines, ["1\thit", "3\thit again"]);
    }

    #[test]
    fn several_files_prefix_each_line_with_its_path_in_input_order() {
        let inputs = from_stdin(
            "batch_lines_several",
            &[("b.log", "miss\nhit\n"), ("a.log", "hit\n")],
        );
        let [b, a] = inputs.files.as_slice() else {
            panic!("two inputs")
        };

        let mut out = Vec::new();
        let exit = collect_lines(
            &inputs,
            &Reading::default(),
            &filters_matching("hit"),
            true,
            &mut out,
            &mut Vec::new(),
        );

        let (lines, summary, _) = emitted(exit, &out);
        assert_eq!(
            lines,
            [
                format!("{}\t2\thit", b.display()),
                format!("{}\t1\thit", a.display()),
            ],
            "b before a: the input order, not the explorer's"
        );
        assert_eq!(summary, "recon: emitted 2 lines of 2 files, hide mode");
    }

    #[test]
    fn several_files_without_n_still_prefix_the_path() {
        let inputs = from_stdin(
            "batch_lines_several_no_n",
            &[("a.log", "hit\n"), ("b.log", "hit\n")],
        );

        let mut out = Vec::new();
        let exit = collect_lines(
            &inputs,
            &Reading::default(),
            &filters_matching("hit"),
            false,
            &mut out,
            &mut Vec::new(),
        );

        let (lines, summary, _) = emitted(exit, &out);
        assert_eq!(
            lines,
            [
                format!("{}\thit", inputs.files[0].display()),
                format!("{}\thit", inputs.files[1].display()),
            ]
        );
        assert_eq!(summary, "recon: emitted 2 lines of 2 files, hide mode");
    }

    #[test]
    fn an_unreadable_input_is_warned_about_skipped_and_counted() {
        let mut inputs = from_stdin("batch_lines_unreadable", &[("a.log", "hit\n")]);
        let missing = lexical_absolute(&fixture_path("batch_lines_unreadable").join("missing.log"));
        inputs.files.insert(0, missing.clone());
        let mut warnings = Vec::new();

        let mut out = Vec::new();
        let exit = collect_lines(
            &inputs,
            &Reading::default(),
            &filters_matching("hit"),
            false,
            &mut out,
            &mut warnings,
        );

        let (lines, summary, failed) = emitted(exit, &out);
        assert_eq!(
            warnings_of(&warnings),
            format!("recon: cannot read {}: no such file\n", missing.display())
        );
        assert_eq!(lines, [format!("{}\thit", inputs.files[1].display())]);
        assert_eq!(summary, "recon: emitted 1 lines of 1 file, hide mode");
        assert_eq!(failed, 1);
    }

    #[test]
    fn a_binary_input_and_a_directory_input_are_read_failures() {
        let dir = fixture_dir("batch_lines_binary_and_dir");
        let binary = dir.join("core.bin");
        fs::write(&binary, b"ab\0cd\n").expect("write");
        let inputs = Inputs {
            files: vec![lexical_absolute(&binary), lexical_absolute(&dir)],
            from: Source::List,
            index_bytes: document::INDEX_BYTES,
        };
        let mut warnings = Vec::new();

        let mut out = Vec::new();
        let exit = collect_lines(
            &inputs,
            &Reading::default(),
            &filters_matching("x"),
            false,
            &mut out,
            &mut warnings,
        );

        let (lines, summary, failed) = emitted(exit, &out);
        assert_eq!(
            warnings_of(&warnings),
            format!(
                "recon: cannot read {}: binary file\nrecon: cannot read {}: is a directory\n",
                lexical_absolute(&binary).display(),
                lexical_absolute(&dir).display(),
            )
        );
        assert!(lines.is_empty(), "{lines:?}");
        assert_eq!(summary, "recon: emitted 0 lines of 0 files, hide mode");
        assert_eq!(failed, 2);
    }

    // ---- cwd ---------------------------------------------------------------

    #[test]
    fn cwd_is_the_path_directory_or_the_first_input_s_parent() {
        let dir = fixture_dir("batch_cwd");
        let dir = lexical_absolute(&dir);

        let from_dir = Inputs {
            files: Vec::new(),
            from: Source::Directory(dir.clone()),
            index_bytes: document::INDEX_BYTES,
        };
        let mut out = Vec::new();
        let (lines, summary, failed) = emitted(collect_cwd(&from_dir, &mut out), &out);
        assert_eq!(lines, [dir.display().to_string()]);
        assert_eq!(summary, format!("recon: emitted {}", dir.display()));
        assert_eq!(failed, 0);

        let from_stdin = Inputs {
            files: vec![dir.join("a.log"), dir.join("b.log")],
            from: Source::List,
            index_bytes: document::INDEX_BYTES,
        };
        let mut out = Vec::new();
        let (lines, _, _) = emitted(collect_cwd(&from_stdin, &mut out), &out);
        assert_eq!(
            lines,
            [dir.display().to_string()],
            "the first input's directory"
        );

        let from_file = Inputs {
            files: vec![dir.join("a.log")],
            from: Source::File,
            index_bytes: document::INDEX_BYTES,
        };
        let mut out = Vec::new();
        let (lines, _, _) = emitted(collect_cwd(&from_file, &mut out), &out);
        assert_eq!(lines, [dir.display().to_string()]);
    }

    // ---- files -------------------------------------------------------------

    fn three_logs(name: &str) -> Inputs {
        from_stdin(
            name,
            &[
                ("a.log", "hit\n"),
                ("b.log", "miss\n"),
                ("c.log", "x\nhit\n"),
            ],
        )
    }

    fn displayed(inputs: &Inputs) -> Vec<String> {
        inputs
            .files
            .iter()
            .map(|path| path.display().to_string())
            .collect()
    }

    #[test]
    fn files_lists_the_inputs_the_matcher_selects() {
        let inputs = three_logs("batch_files_selected");
        let mut warnings = Vec::new();

        let mut out = Vec::new();
        let exit = collect_files(
            &inputs,
            &Reading::default(),
            &filters_matching("hit"),
            &mut out,
            &mut warnings,
        );

        let (lines, summary, failed) = emitted(exit, &out);
        let all = displayed(&inputs);
        assert_eq!(lines, [all[0].clone(), all[2].clone()]);
        assert_eq!(summary, "recon: emitted 2 files of 3 inputs, hide mode");
        assert_eq!(failed, 0);
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    // ---- require (#547) ----------------------------------------------------

    /// Three logs with a hit; `a.log` and `c.log` are from `Zeus`.
    fn hosts(name: &str) -> Inputs {
        from_stdin(
            name,
            &[
                ("a.log", "Host: Zeus\nhit a\n"),
                ("b.log", "Host: Hera\nhit b\n"),
                ("c.log", "hit c\nHost: Zeus\n"),
            ],
        )
    }

    fn hit_from_zeus() -> ActiveFilters {
        let mut filters = filters_matching("hit");
        filters
            .add_as(
                "^Host: Zeus",
                crate::filter::Sense::Require,
                crate::filter::Engine::Standard,
            )
            .expect("valid pattern");
        filters
    }

    #[test]
    fn files_leaves_out_a_file_that_fails_a_require_filter() {
        let inputs = hosts("batch_files_require");

        let mut out = Vec::new();
        let exit = collect_files(
            &inputs,
            &Reading::default(),
            &hit_from_zeus(),
            &mut out,
            &mut Vec::new(),
        );

        let (lines, summary, _) = emitted(exit, &out);
        let all = displayed(&inputs);
        assert_eq!(lines, [all[0].clone(), all[2].clone()]);
        assert_eq!(summary, "recon: emitted 2 files of 3 inputs, hide mode");
    }

    /// A file that passes keeps the lines it would have without the
    /// require filter, plus its require lines, which show as context.
    #[test]
    fn lines_leaves_out_the_lines_of_a_file_that_fails_a_require_filter() {
        let inputs = hosts("batch_lines_require");

        let mut out = Vec::new();
        let exit = collect_lines(
            &inputs,
            &Reading::default(),
            &hit_from_zeus(),
            false,
            &mut out,
            &mut Vec::new(),
        );

        let (lines, summary, _) = emitted(exit, &out);
        let all = displayed(&inputs);
        assert_eq!(
            lines,
            [
                format!("{}\tHost: Zeus", all[0]),
                format!("{}\thit a", all[0]),
                format!("{}\thit c", all[2]),
                format!("{}\tHost: Zeus", all[2]),
            ]
        );
        assert_eq!(summary, "recon: emitted 4 lines of 3 files, hide mode");
    }

    #[test]
    fn files_from_a_path_directory_says_from() {
        let mut inputs = three_logs("batch_files_from_dir");
        let dir = lexical_absolute(&fixture_path("batch_files_from_dir"));
        inputs.from = Source::Directory(dir.clone());

        let mut out = Vec::new();
        let exit = collect_files(
            &inputs,
            &Reading::default(),
            &filters_matching("hit"),
            &mut out,
            &mut Vec::new(),
        );

        let (_, summary, _) = emitted(exit, &out);
        assert_eq!(
            summary,
            format!("recon: emitted 2 files from {}, hide mode", dir.display())
        );
    }

    /// #306: an include filter asked for matching and the set is past the
    /// limit, so no file can match. That is said on the warnings channel,
    /// not left for a script to take as a real answer. "Nothing selects" is
    /// not a failure and says nothing.
    #[test]
    fn files_warns_when_file_matching_is_off() {
        let inputs = three_logs("batch_files_scan_off");
        let mut filters = ActiveFilters::new();
        for i in 0..=crate::filter::MAX_PATTERNS {
            filters.add(&format!("p{i}")).expect("valid pattern");
        }
        let mut warnings = Vec::new();
        let mut out = Vec::new();
        collect_files(
            &inputs,
            &Reading::default(),
            &filters,
            &mut out,
            &mut warnings,
        );
        let text = String::from_utf8(warnings).expect("utf-8");
        assert!(
            text.contains("recon: file matching off: ") && text.contains("no file is matched"),
            "no warning: {text}"
        );

        let mut exclude_only = ActiveFilters::new();
        exclude_only.add_excluding("x").expect("valid pattern");
        let mut warnings = Vec::new();
        let mut out = Vec::new();
        collect_files(
            &inputs,
            &Reading::default(),
            &exclude_only,
            &mut out,
            &mut warnings,
        );
        assert!(warnings.is_empty(), "nothing selects is not a failure");
    }

    #[test]
    fn files_with_no_matcher_lists_everything() {
        let inputs = three_logs("batch_files_no_matcher");
        let mut exclude_only = ActiveFilters::new();
        exclude_only.add_excluding("x").expect("valid pattern");
        assert!(exclude_only.matcher().is_none(), "sanity: nothing selects");

        let mut out = Vec::new();
        let exit = collect_files(
            &inputs,
            &Reading::default(),
            &exclude_only,
            &mut out,
            &mut Vec::new(),
        );
        let (lines, summary, _) = emitted(exit, &out);
        assert_eq!(lines, displayed(&inputs), "nothing to hide against");
        assert_eq!(
            summary,
            "recon: emitted 3 files of 3 inputs, hide mode, no filter"
        );

        let mut out = Vec::new();
        let exit = collect_files(
            &inputs,
            &Reading::default(),
            &ActiveFilters::new(),
            &mut out,
            &mut Vec::new(),
        );
        let (lines, summary, _) = emitted(exit, &out);
        assert_eq!(lines, displayed(&inputs));
        assert_eq!(
            summary,
            "recon: emitted 3 files of 3 inputs, hide mode, no filter"
        );
    }

    /// `--fail-fast` (#651) applies to `--emit files` too: a file that
    /// cannot be read ends the run.
    #[test]
    fn files_with_fail_fast_stop_at_an_unreadable_input() {
        let mut inputs = three_logs("batch_files_fail_fast");
        let missing = lexical_absolute(&fixture_path("batch_files_fail_fast").join("missing.log"));
        inputs.files.insert(1, missing);
        let reading = Reading {
            fail_fast: true,
            ..Reading::default()
        };

        let mut out = Vec::new();
        let exit = collect_files(
            &inputs,
            &reading,
            &filters_matching("hit"),
            &mut out,
            &mut Vec::new(),
        );
        let (lines, _, failed) = emitted(exit, &out);
        assert_eq!(lines, [inputs.files[0].display().to_string()]);
        assert_eq!(failed, 1);
    }

    #[test]
    fn files_warns_about_and_skips_an_unreadable_input_with_or_without_a_filter() {
        let mut inputs = three_logs("batch_files_unreadable");
        let dir = lexical_absolute(&fixture_path("batch_files_unreadable"));
        let missing = dir.join("missing.log");
        inputs.files.insert(1, missing.clone());
        inputs.files.push(dir.clone());
        let expected_warnings = format!(
            "recon: cannot read {}: no such file\nrecon: cannot read {}: is a directory\n",
            missing.display(),
            dir.display(),
        );

        let mut warnings = Vec::new();
        let mut out = Vec::new();
        let exit = collect_files(
            &inputs,
            &Reading::default(),
            &filters_matching("hit"),
            &mut out,
            &mut warnings,
        );
        let (lines, summary, failed) = emitted(exit, &out);
        assert_eq!(warnings_of(&warnings), expected_warnings);
        assert_eq!(lines.len(), 2, "the two readable matches: {lines:?}");
        assert_eq!(summary, "recon: emitted 2 files of 5 inputs, hide mode");
        assert_eq!(failed, 2);

        let mut warnings = Vec::new();
        let mut out = Vec::new();
        let exit = collect_files(
            &inputs,
            &Reading::default(),
            &ActiveFilters::new(),
            &mut out,
            &mut warnings,
        );
        let (lines, summary, failed) = emitted(exit, &out);
        assert_eq!(
            warnings_of(&warnings),
            expected_warnings,
            "checked even with nothing to scan"
        );
        assert_eq!(
            lines.len(),
            3,
            "all readable files in hide mode with no filter"
        );
        assert_eq!(
            summary,
            "recon: emitted 3 files of 5 inputs, hide mode, no filter"
        );
        assert_eq!(failed, 2);
    }

    /// A UTF-16 log is decoded before it is matched, as the explorer's scan
    /// decodes it: matched as bytes, `E\0R\0R\0O\0R\0` never hits (#357).
    #[test]
    fn a_utf16_input_that_matches_is_listed_by_files() {
        let dir = fixture_dir("batch_files_utf16");
        let log = lexical_absolute(&dir.join("app.log"));
        let bytes: Vec<u8> = std::iter::once(0xfeff_u16)
            .chain("ok\r\nhit here\r\n".encode_utf16())
            .flat_map(u16::to_le_bytes)
            .collect();
        fs::write(&log, bytes).expect("write");
        let inputs = Inputs {
            files: vec![log.clone()],
            from: Source::List,
            index_bytes: document::INDEX_BYTES,
        };

        let mut warnings = Vec::new();
        let mut out = Vec::new();
        let (lines, _, failed) = emitted(
            collect_files(
                &inputs,
                &Reading::default(),
                &filters_matching("hit"),
                &mut out,
                &mut warnings,
            ),
            &out,
        );

        assert_eq!(lines, [log.display().to_string()]);
        assert_eq!(failed, 0);
    }

    /// A NUL-bearing file is a read failure for `lines` (`Document::read`
    /// sniffs it) but an ordinary input for `files` (`scan` reads bytes, as
    /// the explorer's scan does). Pinned so the asymmetry is a decision on
    /// record, not an accident.
    #[test]
    fn a_binary_input_is_listed_by_files_but_refused_by_lines() {
        let dir = fixture_dir("batch_files_binary");
        let binary = lexical_absolute(&dir.join("core.bin"));
        fs::write(&binary, b"hit\0\n").expect("write");
        let inputs = Inputs {
            files: vec![binary.clone()],
            from: Source::List,
            index_bytes: document::INDEX_BYTES,
        };
        let filters = filters_matching("hit");

        let mut warnings = Vec::new();
        let mut out = Vec::new();
        let (lines, _, failed) = emitted(
            collect_files(
                &inputs,
                &Reading::default(),
                &filters,
                &mut out,
                &mut warnings,
            ),
            &out,
        );
        assert_eq!(lines, [binary.display().to_string()], "files lists it");
        assert_eq!(failed, 0);
        assert!(warnings.is_empty(), "{warnings:?}");

        let mut warnings = Vec::new();
        let mut out = Vec::new();
        let (lines, _, failed) = emitted(
            collect_lines(
                &inputs,
                &Reading::default(),
                &filters,
                false,
                &mut out,
                &mut warnings,
            ),
            &out,
        );
        assert!(lines.is_empty(), "lines refuses it");
        assert_eq!(failed, 1);
        assert_eq!(
            warnings_of(&warnings),
            format!("recon: cannot read {}: binary file\n", binary.display())
        );
    }

    // ---- files, answered by a parse (#224) ---------------------------------

    /// The built-in `code` set enabled with only `functions` on —
    /// what `--set code:functions` gives a run.
    fn functions_only(mut filters: ActiveFilters) -> ActiveFilters {
        let builtin = filters
            .sets()
            .iter()
            .position(|meta| meta.origin == crate::filter::Origin::BuiltIn)
            .expect("the built-in set is always present");
        let functions = filters
            .filters_in(builtin)
            .find(|(_, filter)| filter.display_name() == "functions")
            .map(|(index, _)| index)
            .expect("a functions filter");
        filters.set_enabled(functions, true);
        filters.set_enabled_set(builtin, true);
        assert!(filters.needs_kinds());
        filters
    }

    /// A Rust file that defines a function, one that does not, and a log.
    fn sources(name: &str) -> Inputs {
        from_stdin(
            name,
            &[
                ("a.rs", "fn main() {}\n"),
                ("b.rs", "// only a comment\n"),
                ("c.log", "fn main() {}\nhit\n"),
            ],
        )
    }

    #[test]
    fn files_lists_only_the_inputs_that_define_a_function() {
        let inputs = sources("batch_files_defs");
        let mut out = Vec::new();

        let exit = collect_files(
            &inputs,
            &Reading::default(),
            &functions_only(ActiveFilters::new()),
            &mut out,
            &mut Vec::new(),
        );

        let (lines, summary, failed) = emitted(exit, &out);
        assert_eq!(
            lines,
            [displayed(&inputs)[0].clone()],
            "a log has no grammar"
        );
        assert_eq!(summary, "recon: emitted 1 files of 3 inputs, hide mode");
        assert_eq!(failed, 0);
    }

    /// A regex filter beside a code filter is answered by the same
    /// parse, so a file the regex alone selects is still listed.
    #[test]
    fn files_answers_a_regex_and_a_code_filter_together() {
        let inputs = sources("batch_files_defs_regex");
        let mut out = Vec::new();

        let exit = collect_files(
            &inputs,
            &Reading::default(),
            &functions_only(filters_matching("hit")),
            &mut out,
            &mut Vec::new(),
        );

        let (lines, _, _) = emitted(exit, &out);
        let all = displayed(&inputs);
        assert_eq!(lines, [all[0].clone(), all[2].clone()]);
    }

    /// `Document::read` refuses a NUL-bearing file. On the parse path that
    /// is "no code items", not a read failure: not listed, no warning, no
    /// exit 2.
    #[test]
    fn files_takes_a_binary_input_as_defining_nothing() {
        let dir = fixture_dir("batch_files_defs_binary");
        let binary = lexical_absolute(&dir.join("core.rs"));
        fs::write(&binary, b"fn main() {}\0\n").expect("write");
        let inputs = Inputs {
            files: vec![binary.clone()],
            from: Source::List,
            index_bytes: document::INDEX_BYTES,
        };

        let mut out = Vec::new();
        let mut warnings = Vec::new();
        let exit = collect_files(
            &inputs,
            &Reading::default(),
            &functions_only(ActiveFilters::new()),
            &mut out,
            &mut warnings,
        );

        let (lines, _, failed) = emitted(exit, &out);
        assert!(lines.is_empty(), "{lines:?}");
        assert_eq!(failed, 0);
        assert!(warnings.is_empty(), "{}", warnings_of(&warnings));
    }

    // ---- streaming ---------------------------------------------------------

    /// A consumer that has closed its end: every write fails as
    /// `recon … | head` sees once `head` exits.
    struct ClosedPipe;

    impl Write for ClosedPipe {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::ErrorKind::BrokenPipe.into())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    /// The parts of an `Exit::Streamed` whose writing failed.
    fn stopped(exit: Exit) -> (String, usize, io::ErrorKind) {
        match exit {
            Exit::Streamed {
                summary,
                failed,
                written: Err(err),
            } => (summary, failed, err.kind()),
            other => panic!("a stopped run, not {other:?}"),
        }
    }

    /// #219: the first failed write ends the run. The second input does not
    /// exist, so a run that went on to read it would warn about it.
    #[test]
    fn a_closed_pipe_stops_lines_before_the_next_input_is_read() {
        let mut inputs = from_stdin("batch_stream_lines", &[("a.log", "hit\nhit\n")]);
        inputs
            .files
            .push(inputs.files[0].with_file_name("missing.log"));
        let mut warnings = Vec::new();

        let exit = collect_lines(
            &inputs,
            &Reading::default(),
            &filters_matching("hit"),
            false,
            &mut ClosedPipe,
            &mut warnings,
        );

        let (summary, failed, kind) = stopped(exit);
        assert_eq!(kind, io::ErrorKind::BrokenPipe);
        assert!(warnings.is_empty(), "{}", warnings_of(&warnings));
        assert_eq!(failed, 0);
        assert_eq!(summary, "recon: emitted 0 lines of 1 file, hide mode");
    }

    #[test]
    fn a_closed_pipe_stops_files_before_the_next_input_is_read() {
        let mut inputs = three_logs("batch_stream_files");
        inputs
            .files
            .insert(1, inputs.files[0].with_file_name("missing.log"));
        let mut warnings = Vec::new();

        let exit = collect_files(
            &inputs,
            &Reading::default(),
            &filters_matching("hit"),
            &mut ClosedPipe,
            &mut warnings,
        );

        let (summary, failed, kind) = stopped(exit);
        assert_eq!(kind, io::ErrorKind::BrokenPipe);
        assert!(warnings.is_empty(), "{}", warnings_of(&warnings));
        assert_eq!(failed, 0);
        assert!(
            summary.starts_with("recon: emitted 0 files of 4 inputs"),
            "{summary}"
        );
    }

    // ---- neighbor lines (#587, ADR 0016) -----------------------------------

    use crate::filter::test_support::with_count as near;

    /// What `--emit lines -n` writes for `-` with `body` on stdin.
    fn stdin_lines(body: &str, filters: &ActiveFilters) -> Vec<String> {
        let mut out = Vec::new();
        let exit = collect_stdin(
            io::BufReader::new(body.as_bytes()),
            &Reading::default(),
            filters,
            true,
            &mut out,
            &mut Vec::new(),
        );
        emitted(exit, &out).0
    }

    /// Stdin read a line at a time still writes a line before a match,
    /// once and in order — the `w` after the written `x` too, though `y`
    /// between them is out of reach.
    #[test]
    fn streamed_stdin_writes_the_neighbor_lines_on_both_sides() {
        let filters = near("hit", 2, 1);
        assert_eq!(
            stdin_lines("hit\nx\ny\nz\nw\nhit\nv\nu\n", &filters),
            ["1\thit", "2\tx", "4\tz", "5\tw", "6\thit", "7\tv"]
        );
        assert_eq!(
            stdin_lines("a\nhit\nb\nhit\nc\n", &filters),
            ["1\ta", "2\thit", "3\tb", "4\thit", "5\tc"]
        );
    }

    /// Streamed stdin and a file read whole write the same lines: the view's.
    #[test]
    fn streamed_stdin_agrees_with_a_file() {
        let filters = near("hit", 2, 1);
        let body = "a\nb\nc\nhit\nd\ne\nf\ng\nhit\nhit\nh\n";
        let inputs = one_file("batch_neighbors_agree.log", body.as_bytes());
        let mut out = Vec::new();
        let exit = collect(
            Emit::Lines,
            &inputs,
            &Reading::default(),
            &filters,
            true,
            &mut out,
            &mut Vec::new(),
        );
        assert_eq!(stdin_lines(body, &filters), emitted(exit, &out).0);
    }

    /// A match that comes in a later look at the file still gets the line
    /// before it, from the look before, and the line after it.
    #[test]
    fn follow_writes_the_neighbor_lines_across_looks() {
        let inputs = one_file("batch_follow_neighbors.log", b"hit\na\nb\n");
        let path = inputs.files[0].clone();
        let mut out = Vec::new();
        let mut step = 0;
        let exit = follow_lines(
            &inputs,
            &Table::default(),
            &near("hit", 1, 1),
            true,
            &mut out,
            &mut Vec::new(),
            || {
                step += 1;
                match step {
                    1 => append(&path, b"hit\n"),
                    2 => append(&path, b"c\nd\n"),
                    _ => return false,
                }
                true
            },
        )
        .expect("one file");
        assert_eq!(
            emitted(exit, &out).0,
            ["1\thit", "2\ta", "3\tb", "4\thit", "5\tc"]
        );
    }

    // ---- collect -----------------------------------------------------------

    #[test]
    fn collect_dispatches_on_the_emit_kind() {
        let inputs = one_file("batch_collect.log", b"hit\n");
        let filters = filters_matching("hit");
        let mut warnings = Vec::new();

        let mut out = Vec::new();
        let (lines, _, _) = emitted(
            collect(
                Emit::Lines,
                &inputs,
                &Reading::default(),
                &filters,
                false,
                &mut out,
                &mut warnings,
            ),
            &out,
        );
        assert_eq!(lines, ["hit"]);

        let mut out = Vec::new();
        let (lines, _, _) = emitted(
            collect(
                Emit::Files,
                &inputs,
                &Reading::default(),
                &filters,
                false,
                &mut out,
                &mut warnings,
            ),
            &out,
        );
        assert_eq!(lines, [inputs.files[0].display().to_string()]);

        let mut out = Vec::new();
        let (lines, _, _) = emitted(
            collect(
                Emit::Cwd,
                &inputs,
                &Reading::default(),
                &filters,
                false,
                &mut out,
                &mut warnings,
            ),
            &out,
        );
        assert_eq!(
            lines,
            [inputs.files[0]
                .parent()
                .expect("has a parent")
                .display()
                .to_string()]
        );
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    /// `run` reads real stdin, so its wiring is exercised by
    /// `tests/batch.rs`; the filter construction it delegates to is
    /// checked here.
    #[test]
    fn filters_for_enables_each_set_and_refuses_an_unknown_one() {
        let mut set = crate::filter::test_support::loaded("Bugs", 50, false, &["hit"]);
        set.profiles
            .insert("p".to_string(), vec!["hit".to_string()]);
        let config = Startup {
            filter_sets: vec![set],
            ..Startup::from(crate::config::Config {
                set: vec!["Bugs:p".to_string()],
                ..crate::config::Config::default()
            })
        };

        let filters = filters_for(&config).expect("known set");
        assert!(filters.sets()[1].enabled);
        assert!(filters.matcher().is_some(), "the profile enabled `hit`");

        let config = Startup::from(crate::config::Config {
            set: vec!["Nope".to_string()],
            ..crate::config::Config::default()
        });
        let err = filters_for(&config).expect_err("unknown set");
        assert!(err.to_string().contains("unknown set \"Nope\""), "{err}");
    }

    /// `--emit` follows the same rules as the pane (#282): an unlisted set
    /// decides nothing, even with `autoload`, and `--set` lists it.
    #[test]
    fn filters_for_skips_an_unlisted_set_unless_it_is_named() {
        let mut set = crate::filter::test_support::loaded("Bugs", 50, true, &["hit"]);
        set.listed = false;
        set.profiles
            .insert("default".to_string(), vec!["hit".to_string()]);
        let config = Startup {
            filter_sets: vec![set.clone()],
            ..Startup::from(crate::config::Config {
                ..crate::config::Config::default()
            })
        };
        let filters = filters_for(&config).expect("loads");
        assert!(!filters.sets()[1].enabled);
        assert!(
            filters.matcher().is_none(),
            "the unlisted set selects nothing"
        );

        let config = Startup {
            filter_sets: vec![set],
            ..Startup::from(crate::config::Config {
                set: vec!["Bugs".to_string()],
                ..crate::config::Config::default()
            })
        };
        let filters = filters_for(&config).expect("known set");
        assert!(filters.sets()[1].listed);
        assert!(filters.sets()[1].enabled);
        assert!(filters.matcher().is_some());
    }

    /// `--unlist` wins over `listed = true` and `autoload = true` (#283):
    /// the set is out of the filters that decide the output.
    #[test]
    fn filters_for_drops_an_unlisted_autoload_set() {
        let mut set = crate::filter::test_support::loaded("Bugs", 50, true, &["hit"]);
        set.profiles
            .insert("default".to_string(), vec!["hit".to_string()]);
        let config = Startup {
            filter_sets: vec![set.clone()],
            ..Startup::from(crate::config::Config {
                ..crate::config::Config::default()
            })
        };
        assert!(filters_for(&config).expect("loads").matcher().is_some());

        let config = Startup {
            filter_sets: vec![set],
            ..Startup::from(crate::config::Config {
                unlist: vec!["Bugs".to_string()],
                ..crate::config::Config::default()
            })
        };
        let filters = filters_for(&config).expect("known set");
        assert!(!filters.sets()[1].listed);
        assert!(!filters.sets()[1].enabled);
        assert!(filters.matcher().is_none(), "the set selects nothing");
    }
}
