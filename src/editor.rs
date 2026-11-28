//! Handing the selected file off to an editor.
//!
//! Four separable pieces, in the order a keypress travels through them:
//!
//! 1. [`project_root`] — walk up from the file to the enclosing project.
//! 2. [`split_template`] — turn the user's command template into argv, **once**.
//! 3. [`substitute`] — fill `{project}` / `{file}` / `{line}` / `{column}` into
//!    whole argv entries.
//! 4. [`Launcher`] — spawn the result, detached, and report how it went.
//!
//! Steps 2 and 3 are separate on purpose, and their order is the whole security
//! story. Splitting happens before any path is in the string, so a path
//! containing a space, a quote or a `$` cannot influence how the command is
//! split — there is nothing left to split by the time it arrives. Nothing is
//! ever handed to `sh -c`, so there is no second parser to get this wrong
//! either. See `docs/specs/2026-08-22-opening-an-editor.md`.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;

use crate::toml_fmt::toml_string;

/// Files and directories that mark the root of a project.
///
/// `.git` is listed as a name rather than a directory: in a linked worktree it
/// is a *file* holding a `gitdir:` pointer, and a check for a directory alone
/// would walk straight past every worktree this repo's own `/work-issue` flow
/// creates.
///
/// Ordered cheapest-and-commonest first, though the walk tests every marker at
/// each level before climbing, so the order is presentation only.
const PROJECT_MARKERS: [&str; 6] = [
    ".git",
    "Cargo.toml",
    "package.json",
    "pyproject.toml",
    "setup.py",
    "go.mod",
];

/// The compiled-in bottom of the `O` ladder.
pub const DEFAULT_PROJECT_TEMPLATE: &str = "zed {project} {file}:{line}:{column}";

/// Find the project enclosing `path`.
///
/// Walks up from `path`'s directory — or from `path` itself when it is one —
/// and stops at the first ancestor holding any of [`PROJECT_MARKERS`]. Falls
/// back to that starting directory, so `O` always has somewhere to point: a
/// stray log in `/var/log` opens `/var/log`, which is a worse answer than a
/// project root and a much better one than nothing happening.
///
/// Deliberately hand-rolled rather than delegating to `git2::Repository::discover`.
/// That pulls libgit2 in for one function and only ever finds `.git`, which
/// misses every non-git project in the table above.
#[must_use]
pub fn project_root(path: &Path) -> PathBuf {
    // Absolutised first, and that is a correctness step rather than a tidying
    // one. `Path::parent` walks a *relative* path down to `""` and stops, and
    // `"".join("Cargo.toml")` tests the **current working directory** — so a
    // relative argument would silently climb out of its own path and into
    // whatever project recon happened to be launched from. `open_in_editor`
    // already passes an absolute path; this makes the function safe for anyone
    // who does not.
    //
    // `lexical_absolute` rather than `canonicalize`: no filesystem access, no
    // symlink resolution, and the project reported is the one on the path the
    // user navigated. Falls back to the path as given if the cwd is
    // unreadable, which is the only way it can fail.
    //
    // Shared with `Explorer::set_dir` and `App::open_in_editor` since #78 —
    // this is the codebase's one path-resolution rule. It also collapses `..`,
    // which plain `absolute` leaves in place: the loop below climbs with
    // `Path::parent`, and a literal `..` segment would make it walk back down
    // into the directory it had just left.
    let absolute = crate::path::lexical_absolute(path);
    let start = if absolute.is_dir() {
        absolute.as_path()
    } else {
        absolute.parent().unwrap_or(absolute.as_path())
    };

    let mut dir = start;
    loop {
        if PROJECT_MARKERS
            .iter()
            .any(|marker| dir.join(marker).exists())
        {
            return dir.to_path_buf();
        }
        match dir.parent() {
            Some(parent) => dir = parent,
            // The filesystem root, with no marker anywhere on the way up.
            None => return start.to_path_buf(),
        }
    }
}

/// Why a command template could not be turned into argv.
#[derive(Debug, PartialEq, Eq)]
pub enum TemplateError {
    /// A `'` or `"` was opened and never closed.
    UnterminatedQuote { quote: char },
    /// The template is empty, or is nothing but whitespace, so there is no
    /// program to run.
    Empty,
}

impl fmt::Display for TemplateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnterminatedQuote { quote } => {
                write!(f, "editor template has an unclosed {quote} quote")
            }
            Self::Empty => write!(f, "editor template is empty"),
        }
    }
}

impl std::error::Error for TemplateError {}

/// Split a command template into argv, honouring quotes.
///
/// The rules are POSIX-shell **grouping** and nothing else — no variable
/// expansion, no globbing, no command substitution, no operators. `'`…`'` is
/// literal throughout; `"`…`"` allows `\` to escape a `"` or a `\`; a `\`
/// outside quotes escapes whatever follows it.
///
/// Grouping alone is what the `osascript -e '…'` terminal-editor templates
/// need: the whole `AppleScript` has to survive as a single argv entry, and a
/// plain whitespace split shatters it into fifteen. Everything else a shell
/// does is not merely unnecessary here but actively unwanted — see the module
/// docs on why substitution deliberately happens *after* this.
///
/// A returned error is a startup or keypress failure, not something to paper
/// over: a template with an unclosed quote is a typo, and running the
/// truncated-but-plausible command it would otherwise produce is how a
/// half-quoted path ends up as three arguments to an editor.
pub fn split_template(template: &str) -> Result<Vec<String>, TemplateError> {
    let mut argv = Vec::new();
    let mut current = String::new();
    // Distinct from `current.is_empty()`: `zed ''` is an empty *argument*, which
    // has been started and must be emitted, while the whitespace before it
    // started nothing.
    let mut started = false;
    let mut chars = template.chars();

    while let Some(c) = chars.next() {
        match c {
            c if c.is_whitespace() => {
                if started {
                    argv.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            '\'' => {
                started = true;
                loop {
                    match chars.next() {
                        Some('\'') => break,
                        Some(c) => current.push(c),
                        None => return Err(TemplateError::UnterminatedQuote { quote: '\'' }),
                    }
                }
            }
            '"' => {
                started = true;
                loop {
                    match chars.next() {
                        Some('"') => break,
                        // Only `"` and `\` are escapable inside double quotes,
                        // matching the shell. A `\n` stays two characters, so a
                        // Windows-style path in a template survives verbatim
                        // rather than growing a newline.
                        Some('\\') => match chars.next() {
                            Some(escaped @ ('"' | '\\')) => current.push(escaped),
                            Some(other) => {
                                current.push('\\');
                                current.push(other);
                            }
                            None => return Err(TemplateError::UnterminatedQuote { quote: '"' }),
                        },
                        Some(c) => current.push(c),
                        None => return Err(TemplateError::UnterminatedQuote { quote: '"' }),
                    }
                }
            }
            '\\' => {
                started = true;
                match chars.next() {
                    Some(escaped) => current.push(escaped),
                    // A trailing backslash escapes nothing. Kept literal rather
                    // than erroring: it is unambiguous, unlike an open quote.
                    None => current.push('\\'),
                }
            }
            c => {
                started = true;
                current.push(c);
            }
        }
    }

    if started {
        argv.push(current);
    }
    if argv.is_empty() {
        return Err(TemplateError::Empty);
    }
    Ok(argv)
}

/// Where the editor puts its cursor: `{line}` and `{column}`, both 1-based.
///
/// `column` counts characters, not bytes (#454): Zed, VS Code and Sublime
/// Text count `file:line:column` that way, and recon's own cursor does too.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Position {
    pub line: usize,
    pub column: usize,
}

/// Fill the placeholders in each argv entry.
///
/// Substitution is a **single left-to-right pass** rather than one
/// `str::replace` call per placeholder, and that is load-bearing twice over:
///
/// - Text that has just been substituted in is never re-scanned, so a file
///   literally named `{line}` is passed through instead of being replaced by
///   the cursor's line number.
/// - An unrecognised `{placeholder}` is copied verbatim, because only the known
///   names are ever consumed. Silently emptying it would turn
///   `code --goto {ln}` into `code --goto` and leave the user hunting for a
///   typo the tool had already noticed.
///
/// Entries are substituted whole, never re-split, so `{file}:{line}` stays one
/// argument no matter what the path contains.
///
/// The result is `OsString`, not `String` (#182): a Unix filename need not be
/// UTF-8, and the explorer can reach one (#71). The two path placeholders are
/// pushed as the `OsStr` they are, so the editor is handed the bytes the
/// filesystem holds rather than a `U+FFFD` rendering that names a file which
/// does not exist. The template itself is text and stays text.
#[must_use]
pub fn substitute(argv: &[String], project: &Path, file: &Path, at: Position) -> Vec<OsString> {
    fill_at(argv, Some(project), file, at)
}

/// The argv of a `[[filetype]]` row's `handoff` (#456), with `{file}`,
/// `{line}` and `{column}` filled in as [`substitute`] fills them. A hand-off
/// has no `{project}`; one is left as written, as any unknown placeholder is.
#[must_use]
pub fn hand_off_command(argv: &[String], file: &Path, at: Position) -> Vec<OsString> {
    fill_at(argv, None, file, at)
}

/// [`fill`] with the file, the position and, when there is one, the project.
fn fill_at(argv: &[String], project: Option<&Path>, file: &Path, at: Position) -> Vec<OsString> {
    let (line, column) = (at.line.to_string(), at.column.to_string());
    let mut values = vec![
        ("file", file.as_os_str()),
        ("line", line.as_ref()),
        ("column", column.as_ref()),
    ];
    if let Some(project) = project {
        values.push(("project", project.as_os_str()));
    }
    fill(argv, &values)
}

/// The one substitution pass behind [`substitute`], [`hand_off_command`]
/// and a command view's argv (#457): each `{name}` in `values` becomes its
/// value.
pub(crate) fn fill(argv: &[String], values: &[(&str, &OsStr)]) -> Vec<OsString> {
    argv.iter()
        .map(|entry| {
            let mut out = OsString::with_capacity(entry.len());
            let mut rest = entry.as_str();
            while let Some(open) = rest.find('{') {
                out.push(&rest[..open]);
                rest = &rest[open..];
                // An unclosed `{` is not a placeholder at all; the rest of the
                // entry is ordinary text and the loop must end rather than spin.
                let Some(close) = rest.find('}') else { break };
                let name = &rest[1..close];
                match values.iter().find(|(known, _)| *known == name) {
                    Some((_, value)) => out.push(value),
                    // Unknown: copied through braces and all.
                    None => out.push(&rest[..=close]),
                }
                rest = &rest[close + 1..];
            }
            out.push(rest);
            out
        })
        .collect()
}

/// Derive the file-only template from the project one by dropping the
/// `{project}` entry.
///
/// A filter over split argv, not string surgery: `{project}` is only ever a
/// whole argument in the templates this supports, so removing it is exact and
/// cannot disturb `{file}:{line}` sitting beside it.
///
/// ```text
/// zed {project} {file}:{line}      ->  zed {file}:{line}
/// code {project} -g {file}:{line}  ->  code -g {file}:{line}
/// idea --line {line} {file}        ->  unchanged
/// ```
///
/// **Known limit:** a template where `{project}` is the *value* of a flag —
/// `wezterm cli spawn --cwd {project} -- nvim {file}` — loses the value and
/// keeps the dangling `--cwd`. Deriving cannot know which entries are flags
/// without knowing every editor's CLI, which is exactly the enum this design
/// refuses to hard-code. Anyone writing such a template writes `editor.file`
/// explicitly; `--print-editor-config` emits both keys for that reason.
#[must_use]
pub fn drop_project(argv: &[String]) -> Vec<String> {
    argv.iter()
        .filter(|entry| entry.as_str() != "{project}")
        .cloned()
        .collect()
}

/// The whole pipeline for one keypress: split, then substitute.
///
/// This is the seam the tests aim at. It is pure — no process is spawned and no
/// filesystem is touched — so every documented editor gets a table-driven unit
/// test asserting its exact argv, which is the only way to test editor support
/// at all in CI.
///
/// Returns `Result` rather than the bare argv the issue sketched: a
/// template with an unclosed quote has no correct argv, and the alternatives
/// are a panic in the TUI or a silently truncated command.
pub fn editor_command(
    template: &str,
    project: &Path,
    file: &Path,
    at: Position,
) -> Result<Vec<OsString>, TemplateError> {
    Ok(substitute(&split_template(template)?, project, file, at))
}

/// The two templates, resolved.
///
/// Held as strings rather than pre-split argv so an error in one of them is
/// reported when the key is actually pressed, naming the key that failed.
/// Failing at startup instead would refuse to run a log viewer over a typo in a
/// setting most sessions never use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Templates {
    /// `O` — the project template.
    pub project: String,
    /// `o` — the file-only template (#41), for a text file that no
    /// `[[filetype]]` row hands off (#456).
    pub file: String,
    /// The program `$VISUAL`/`$EDITOR` named, when either template above came
    /// from it (#370). A terminal editor found there is not started, and any
    /// other program from there gets a hint when it exits non-zero: a
    /// terminal editor is the usual thing found there, and it cannot run
    /// without a terminal.
    pub fallback: Option<String>,
}

/// Nothing configured anywhere: the bottom rung of both ladders. Written
/// through `resolve` rather than restating the two strings, so the default can
/// never drift from what an unconfigured startup actually produces.
impl Default for Templates {
    fn default() -> Self {
        Self::resolve(None, None, None, None)
    }
}

impl Templates {
    /// Run both ladders.
    ///
    /// `recon_project` and `recon_file` are what `clap` already resolved from
    /// `--editor` / `RECON_EDITOR` and `--file-editor` / `RECON_FILE_EDITOR`,
    /// folded together with the config file by `Config::apply`. Everything
    /// below them is decided here:
    ///
    /// ```text
    /// O:  --editor / RECON_EDITOR / config  >  $VISUAL / $EDITOR  >  default
    /// o:  --file-editor / RECON_FILE_EDITOR / config
    ///       >  derive from the O template  >  $VISUAL / $EDITOR  >  default
    /// ```
    ///
    /// **`$VISUAL`/`$EDITOR` sit below the config file**, unlike `RECON_EDITOR`
    /// above it. They are not recon's variables: someone with a global
    /// `EDITOR=vim` who has *also* written an editor template into recon's
    /// config plainly meant the config to win.
    ///
    /// The environment arrives as arguments rather than being read here, the
    /// same rule `config_path_from` follows — `std::env::set_var` is
    /// process-global and `unsafe` in edition 2024, and these tests run in
    /// parallel.
    pub fn resolve(
        recon_project: Option<&str>,
        recon_file: Option<&str>,
        visual: Option<&str>,
        editor: Option<&str>,
    ) -> Self {
        // `$VISUAL` before `$EDITOR` is the long-standing Unix convention:
        // `$EDITOR` may name a line editor for a dumb terminal, `$VISUAL` a
        // full-screen one, and recon is unambiguously the full-screen case.
        let generic = visual
            .or(editor)
            .filter(|value| !value.trim().is_empty())
            .map(generic_editor_template);

        let project = recon_project
            .map(str::to_string)
            .or_else(|| generic.clone())
            .unwrap_or_else(|| DEFAULT_PROJECT_TEMPLATE.to_string());

        let file = recon_file
            .map(str::to_string)
            // Derived from what the user configured for `O`, not from `project`
            // above: deriving from a `$VISUAL` fallback would drop a
            // `{project}` that is not there, and deriving from the compiled-in
            // default would outrank `$VISUAL` — putting a rung of the ladder
            // out of order in the one case it was written to settle.
            .or_else(|| recon_project.and_then(derive_file_template))
            .or_else(|| generic.clone())
            .unwrap_or_else(|| {
                derive_file_template(DEFAULT_PROJECT_TEMPLATE)
                    .unwrap_or_else(|| DEFAULT_PROJECT_TEMPLATE.to_string())
            });

        // Only the program, as the launcher names it: the first word of the
        // template, which is what `editor_command` puts in `argv[0]`.
        let fallback = generic
            .filter(|generic| *generic == project || *generic == file)
            .and_then(|generic| split_template(&generic).ok()?.into_iter().next());

        Self {
            project,
            file,
            fallback,
        }
    }
}

/// Turn a `$VISUAL`/`$EDITOR` value into a template.
///
/// These variables hold a *command*, not a recon template, so a bare `vim` has
/// no placeholder and would be spawned with no file at all. Appending `{file}`
/// is what makes the fallback rung actually work.
///
/// `{file}` and not `{project} {file}`: recon knows nothing about a command it
/// did not define, and handing an unknown editor a directory it did not ask for
/// opens a second buffer full of nothing in `vim`. A value that already carries
/// a placeholder is a deliberate template and is left exactly as written.
fn generic_editor_template(value: &str) -> String {
    if value.contains('{') {
        value.to_string()
    } else {
        format!("{value} {{file}}")
    }
}

/// `drop_project` at the template level, for the derive rung of the `o` ladder.
///
/// `None` when the template cannot be split — a broken template must not turn
/// into a *differently* broken derived one; the ladder falls through and the
/// user gets the error from the `O` key, once, where they can act on it.
fn derive_file_template(template: &str) -> Option<String> {
    let argv = split_template(template).ok()?;
    Some(shell_join(&drop_project(&argv)))
}

/// Re-quote argv back into a single template string.
///
/// Only ever applied to entries that came out of [`split_template`], and only
/// so a derived template can travel as a `String` like every other rung of the
/// ladder. Single quotes because they are literal throughout; an entry
/// containing one is wrapped in double quotes instead, and an entry containing
/// both is escaped the double-quoted way.
fn shell_join(argv: &[String]) -> String {
    argv.iter()
        .map(|entry| {
            if !entry.is_empty() && !entry.contains([' ', '\t', '\'', '"', '\\']) {
                entry.clone()
            } else if !entry.contains('\'') {
                format!("'{entry}'")
            } else {
                format!("\"{}\"", entry.replace('\\', "\\\\").replace('"', "\\\""))
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// How recon actually starts an editor.
///
/// A trait so the whole path above it can be tested without a process ever
/// running: a test double records the argv it *would* have executed. There is
/// no way to launch a real editor in CI, and asserting on a recorded command is
/// the entire testable surface of "spawn".
pub trait Launcher {
    /// Start `argv`, detached. `Ok(())` means the process started, not that it
    /// succeeded — an editor that exits non-zero reports that later, out of
    /// band, because recon must not block waiting for one.
    fn spawn(&self, argv: &[OsString]) -> std::io::Result<()>;
}

/// So `App` can hold a `Box<dyn Launcher>` in a `#[derive(Default)]` struct
/// without the field becoming an `Option` — a `None` launcher would mean `o`
/// silently doing nothing, which is the one failure mode this whole path exists
/// to avoid. Legal because `Box` is `#[fundamental]` and `dyn Launcher` is
/// local. The default reports nowhere; `App::new` replaces it with one wired to
/// the status row.
impl Default for Box<dyn Launcher> {
    fn default() -> Self {
        Box::new(ProcessLauncher::default())
    }
}

/// The real launcher: `std::process::Command`, detached and reaped.
#[derive(Default)]
pub struct ProcessLauncher {
    /// Where a non-zero exit is reported, once the child has actually exited.
    ///
    /// `None` in the tests that only exercise construction. When present, the
    /// reaper thread sends a ready-to-display message and `App` drains it onto
    /// the status row on its next poll.
    outcomes: Option<Sender<String>>,
    /// [`Templates::fallback`]: the program whose failure gets a hint.
    fallback: Option<String>,
}

impl ProcessLauncher {
    #[must_use]
    pub fn new(outcomes: Sender<String>, fallback: Option<String>) -> Self {
        Self {
            outcomes: Some(outcomes),
            fallback,
        }
    }
}

/// Where a hint about a terminal editor sends the user. Plain text, not a
/// code span: the status row draws it literally. Short, so the whole hint
/// fits an 80-column row.
const PRINT_EDITOR_CONFIG_HINT: &str = "see recon --print-editor-config";

/// Editors that draw in the terminal they were started from (#370).
///
/// recon starts an editor with stdin, stdout and stderr on `/dev/null`, so
/// none of these can run: `vim` exits 1 at once, and `nvim` runs on, hidden,
/// and never exits. Matched on the program's file name, so `/usr/bin/vi`
/// counts. `emacs` is not here: it opens its own window when it can.
const TERMINAL_EDITORS: &[&str] = &[
    "vi", "vim", "nvim", "view", "ex", "nano", "pico", "hx", "helix", "micro", "kak", "vis", "joe",
    "mg", "ne", "ed",
];

/// Whether `program` is one of [`TERMINAL_EDITORS`].
#[must_use]
pub fn is_terminal_editor(program: &str) -> bool {
    std::path::Path::new(program)
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| TERMINAL_EDITORS.contains(&name))
}

/// What the status row says instead of starting a terminal editor that
/// `$VISUAL`/`$EDITOR` named.
#[must_use]
pub fn terminal_editor_refusal(program: &str) -> String {
    format!("{program} needs a terminal window: {PRINT_EDITOR_CONFIG_HINT}")
}

/// What the status row says when `program` exits non-zero.
///
/// The `fallback` program gets a hint (#370). A terminal editor that
/// [`is_terminal_editor`] knows is never started from the fallback, but one
/// it does not know is, and fails the same way: recon gives it a null stdin.
pub fn exit_report(
    program: &str,
    status: impl std::fmt::Display,
    fallback: Option<&str>,
) -> String {
    if fallback == Some(program) {
        format!("{program} exited with {status}: {PRINT_EDITOR_CONFIG_HINT}")
    } else {
        format!("{program} exited with {status}")
    }
}

impl Launcher for ProcessLauncher {
    fn spawn(&self, argv: &[OsString]) -> std::io::Result<()> {
        let Some((program, args)) = argv.split_first() else {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "empty editor command",
            ));
        };

        let mut child = std::process::Command::new(program)
            .args(args)
            // All three, or the child draws over the alternate screen recon is
            // holding — a GUI editor's startup warning on stderr lands in the
            // middle of the file view and stays there until the next full
            // redraw. Null stdin as well: a terminal editor launched by mistake
            // would otherwise fight recon for the keyboard.
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()?;
        let started = std::time::Instant::now();
        // For the log (#490). The editor's stderr goes nowhere, above, so
        // its exit status is all there is to record.
        let shown = format!("{argv:?}");

        let outcomes = self.outcomes.clone();
        let fallback = self.fallback.clone();
        // Lossy is right here: this is a name for a status message, not a
        // path anything will open.
        let name = program.to_string_lossy().into_owned();
        // Reaped on a thread rather than left alone. A child that is never
        // waited on becomes a zombie for the life of the process, and recon is
        // a long-running TUI someone may press `o` in fifty times. Waiting on
        // the main thread instead would freeze the UI for as long as the editor
        // runs, which for a terminal editor is the whole session.
        //
        // Named, and so spawned through `Builder`: the panic hook decides what
        // to do by thread name (#245), and a named thread makes its log line
        // say which one died. `Builder` also returns the spawn failure that
        // `thread::spawn` would panic on.
        let reaped = std::thread::Builder::new()
            .name("recon-editor".to_string())
            .spawn(move || {
                let status = match child.wait() {
                    Ok(status) => status,
                    Err(err) => {
                        log::warn!("could not wait for {name}: {err}");
                        return;
                    }
                };
                // A failure at `Warn`, because "the editor exited badly and
                // recon said nothing" is otherwise indistinguishable from
                // "recon never launched it".
                let level = if status.success() {
                    log::Level::Debug
                } else {
                    log::Level::Warn
                };
                log::log!(
                    level,
                    "editor {shown}: {status} after {:?}",
                    started.elapsed()
                );
                if status.success() {
                    return;
                }
                if let Some(outcomes) = outcomes {
                    let report = exit_report(&name, status, fallback.as_deref());
                    if outcomes.send(report).is_err() {
                        // A closed receiver means recon is shutting down, which is
                        // not worth reporting to anyone — hence `debug!` rather
                        // than `warn!` (#83).
                        log::debug!("nothing left to report {name}'s exit to; shutting down");
                    }
                }
            });

        // The editor is already running, so a failure here costs a zombie and
        // a missing exit message, not the launch. Reported and survived rather
        // than returned: the user's editor did open.
        if let Err(err) = reaped {
            log::warn!("could not spawn a thread to wait for the editor: {err}");
        }

        Ok(())
    }
}

/// The known-good templates `--print-editor-config` can emit.
///
/// The GUI four come straight from each editor's documented "open at line" CLI.
/// Three also take `{column}`; `idea` does not yet, as no test has confirmed
/// whether its `--column` counts from 0 or 1 (#454). The `-nvim` forms stay on
/// `+{line}`: nvim's own column counts bytes, `{column}` counts characters.
/// The terminal entries open a *new window* and so need no terminal handover at
/// all: recon's own screen is never touched, which is why terminal editors need
/// no special support beyond a different string here.
const FLAVOURS: &[(&str, &str, &str)] = &[
    // (name, project template, file template)
    (
        "zed",
        "zed {project} {file}:{line}:{column}",
        "zed {file}:{line}:{column}",
    ),
    (
        "vscode",
        "code {project} -g {file}:{line}:{column}",
        "code -g {file}:{line}:{column}",
    ),
    (
        "sublime",
        "subl {project} {file}:{line}:{column}",
        "subl {file}:{line}:{column}",
    ),
    (
        "idea",
        "idea --line {line} {file}",
        "idea --line {line} {file}",
    ),
    // The two forms with a shell in the middle. The AppleScript hands a
    // command string to the new window's shell, which *does* re-parse it —
    // so no path may ever be spliced into that string (#155). Instead the
    // paths and the line follow the script as plain arguments, `on run argv`
    // receives them, and AppleScript's `quoted form of` produces the exact
    // POSIX single-quoting the inner shell needs. The script text is
    // constant; a filename holding `"`, `$(`, a backtick or `'` is one
    // argv entry to osascript and one quoted word to the shell, never
    // syntax to either.
    (
        "terminal-nvim",
        r#"osascript -e 'on run argv' -e 'tell app "Terminal" to do script "cd " & quoted form of item 1 of argv & " && nvim +" & item 2 of argv & " " & quoted form of item 3 of argv' -e 'end run' {project} {line} {file}"#,
        r#"osascript -e 'on run argv' -e 'tell app "Terminal" to do script "nvim +" & item 1 of argv & " " & quoted form of item 2 of argv' -e 'end run' {line} {file}"#,
    ),
    (
        "iterm-nvim",
        r#"osascript -e 'on run argv' -e 'tell app "iTerm2" to create window with default profile command ("nvim +" & item 1 of argv & " " & quoted form of item 2 of argv)' -e 'end run' {line} {file}"#,
        r#"osascript -e 'on run argv' -e 'tell app "iTerm2" to create window with default profile command ("nvim +" & item 1 of argv & " " & quoted form of item 2 of argv)' -e 'end run' {line} {file}"#,
    ),
    // The native forms: no shell in the middle, nothing to quote at all.
    // Prefer these where the terminal offers them — noting that `wezterm cli`
    // needs a running mux and `kitty @` needs `allow_remote_control yes`, so
    // both can fail on a default install.
    (
        "wezterm-nvim",
        "wezterm cli spawn --cwd {project} -- nvim +{line} {file}",
        "wezterm cli spawn -- nvim +{line} {file}",
    ),
    (
        "kitty-nvim",
        "kitty @ launch --type=window --cwd {project} nvim +{line} {file}",
        "kitty @ launch --type=window nvim +{line} {file}",
    ),
    (
        "ghostty-nvim",
        "ghostty -e nvim +{line} {file}",
        "ghostty -e nvim +{line} {file}",
    ),
];

/// A `--print-editor-config` argument naming no known flavour.
#[derive(Debug, PartialEq, Eq)]
pub struct UnknownFlavour(pub String);

impl fmt::Display for UnknownFlavour {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let known = FLAVOURS
            .iter()
            .map(|(name, _, _)| *name)
            .collect::<Vec<_>>()
            .join(", ");
        write!(
            f,
            "unknown editor flavour {:?}\nknown flavours: auto, {known}",
            self.0
        )
    }
}

impl std::error::Error for UnknownFlavour {}

/// The flavour to print when the user asks for `auto`, guessed from the
/// terminal recon is running in.
///
/// Every name `--print-editor-config` accepts: `auto`, then each flavour.
/// The flag's closed list is read from here, so it cannot drift from
/// `FLAVOURS` (#365).
pub fn flavour_names() -> impl Iterator<Item = &'static str> {
    std::iter::once("auto").chain(FLAVOURS.iter().map(|(name, _, _)| *name))
}

/// A guess, and only ever a starting point — the printed snippet is text to
/// read and edit, not something applied. Falls back to `zed`, which is the
/// compiled-in default and so the least surprising thing to show.
fn guess_flavour(term_program: Option<&str>, lc_terminal: Option<&str>) -> &'static str {
    match term_program {
        Some("WezTerm") => "wezterm-nvim",
        Some("ghostty") => "ghostty-nvim",
        Some("Apple_Terminal") => "terminal-nvim",
        _ if crate::terminal_name::is_iterm2(term_program, lc_terminal) => "iterm-nvim",
        _ => "zed",
    }
}

/// Render the `config.toml` stanza for one flavour.
///
/// A `String` returned to the caller to print, and **nothing else**. recon
/// never writes `config.toml` — that is a decision, recorded in `Cargo.toml`,
/// which drops `toml`'s serializer so a write path cannot be added by accident
/// — and it will not write a shell rc either: silently editing `.zshrc` is a
/// surprising thing for a file viewer to do, hard to undo, and it would have to
/// guess between `.zshrc`, `.zprofile`, `.bashrc` and fish.
///
/// A stanza rather than an `export` because an editor template is a recon
/// setting, not a shell setting, and #18 has landed.
pub fn print_editor_config(
    flavour: &str,
    term_program: Option<&str>,
    lc_terminal: Option<&str>,
) -> Result<String, UnknownFlavour> {
    let wanted = if flavour == "auto" {
        guess_flavour(term_program, lc_terminal)
    } else {
        flavour
    };
    let Some((name, project, file)) = FLAVOURS.iter().find(|(name, _, _)| *name == wanted) else {
        return Err(UnknownFlavour(flavour.to_string()));
    };

    // Both keys, always. `editor.file` would otherwise be derived by dropping
    // `{project}`, which is right for the GUI editors and wrong for the
    // `--cwd {project}` forms — see `drop_project`'s known limit. Printing the
    // pair costs one line and removes the trap.
    Ok(format!(
        "# recon editor templates ({name})\n\
         # Paste into ~/.config/recon/config.toml — recon never writes it for you.\n\
         # {{project}} = project root, {{file}} = the file, {{line}} = the cursor's line,\n\
         # {{column}} = the cursor's column (1-based, in characters).\n\
         # `O` runs `project`. `o` runs `file` for a text file that no [[filetype]] row hands off.\n\
         [editor]\n\
         project = {}\n\
         file = {}\n",
        toml_string(project),
        toml_string(file),
    ))
}

/// The test double the [`Launcher`] trait exists for.
///
/// Outside `mod tests` so `app`'s tests can reach it too — they drive the
/// `o` key end to end and need the same "what would have run?" recording, and a
/// second copy over there is the sort of duplicate that drifts.
#[cfg(test)]
pub(crate) mod double {
    use super::Launcher;
    use std::ffi::OsString;
    use std::sync::Mutex;

    /// Records the argv it would have run, and can be told to fail.
    #[derive(Default)]
    pub(crate) struct RecordingLauncher {
        pub commands: Mutex<Vec<Vec<OsString>>>,
        /// When set, `spawn` reports this instead of succeeding — the "editor
        /// is not installed" path, which is the whole reason the status row
        /// grew a message slot.
        pub fail_with: Option<String>,
    }

    impl RecordingLauncher {
        pub(crate) fn failing(message: &str) -> Self {
            Self {
                fail_with: Some(message.to_string()),
                ..Self::default()
            }
        }

        /// The single command recorded, or a panic naming what was there
        /// instead. Every test here expects exactly one. Lossy strings, for
        /// the tests that compare against text; `only_command_raw` keeps the
        /// bytes.
        pub(crate) fn only_command(&self) -> Vec<String> {
            self.only_command_raw()
                .iter()
                .map(|entry| entry.to_string_lossy().into_owned())
                .collect()
        }

        pub(crate) fn only_command_raw(&self) -> Vec<OsString> {
            let commands = self
                .commands
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            assert_eq!(commands.len(), 1, "expected one command: {commands:?}");
            commands[0].clone()
        }

        pub(crate) fn is_empty(&self) -> bool {
            self.commands
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .is_empty()
        }
    }

    impl Launcher for RecordingLauncher {
        fn spawn(&self, argv: &[OsString]) -> std::io::Result<()> {
            self.commands
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(argv.to_vec());
            match &self.fail_with {
                Some(message) => Err(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    message.clone(),
                )),
                None => Ok(()),
            }
        }
    }

    /// So a test can keep a handle on the recording while `App` owns the
    /// launcher. `Launcher::spawn` takes `&self`, so the shared reference needs
    /// no interior mutability beyond the `Mutex` already there.
    impl Launcher for std::rc::Rc<RecordingLauncher> {
        fn spawn(&self, argv: &[OsString]) -> std::io::Result<()> {
            (**self).spawn(argv)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::double::RecordingLauncher;
    use super::*;
    use std::ffi::OsStr;
    use std::fs;
    use std::sync::Mutex;

    // ---- project root --------------------------------------------------

    /// Same guard, and same reasoning, as `config.rs`'s `CONFIG_FIXTURE_NAMES`:
    /// these tests write real directories under `target/` and run in parallel.
    static EDITOR_FIXTURE_NAMES: Mutex<Vec<String>> = Mutex::new(Vec::new());

    fn claim_fixture_name(name: &str) {
        let mut names = EDITOR_FIXTURE_NAMES
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        assert!(
            !names.iter().any(|used| used == name),
            "editor fixture name {name:?} is already in use by another test — pick a unique name"
        );
        names.push(name.to_string());
    }

    /// Build `target/test-editor/<name>/` with the given relative paths in it.
    /// A path ending in `/` becomes a directory; anything else an empty file.
    ///
    /// Returns an **absolute** root, because that is what `project_root`
    /// returns and comparing the two forms would fail on the shape rather than
    /// on the answer.
    fn tree(name: &str, paths: &[&str]) -> PathBuf {
        tree_under(Path::new("target/test-editor"), name, paths)
    }

    fn tree_under(parent: &Path, name: &str, paths: &[&str]) -> PathBuf {
        claim_fixture_name(name);
        let root = std::path::absolute(parent.join(name)).expect("absolute fixture root");
        // Left over from a previous run, which would otherwise leave a marker
        // in place that this test never asked for.
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("create fixture root");
        for path in paths {
            let full = root.join(path);
            if path.ends_with('/') {
                fs::create_dir_all(&full).expect("create fixture dir");
            } else {
                if let Some(parent) = full.parent() {
                    fs::create_dir_all(parent).expect("create fixture parent");
                }
                fs::write(&full, "").expect("write fixture file");
            }
        }
        root
    }

    #[test]
    fn a_cargo_project_is_found_from_a_nested_file() {
        let root = tree("cargo", &["Cargo.toml", "src/widgets/fileview.rs"]);
        assert_eq!(project_root(&root.join("src/widgets/fileview.rs")), root);
    }

    #[test]
    fn a_git_directory_marks_a_project() {
        let root = tree("git-dir", &[".git/", "notes/today.log"]);
        assert_eq!(project_root(&root.join("notes/today.log")), root);
    }

    /// In a linked worktree — which this repo's own `/work-issue` flow creates
    /// on every issue — `.git` is a *file* holding a `gitdir:` pointer. A
    /// marker check that insisted on a directory would walk straight past it
    /// and open the wrong project.
    #[test]
    fn a_git_file_in_a_linked_worktree_marks_a_project() {
        let root = tree("git-file", &["src/lib.rs"]);
        fs::write(root.join(".git"), "gitdir: /elsewhere\n").expect("write gitdir pointer");
        assert_eq!(project_root(&root.join("src/lib.rs")), root);
    }

    /// The *nearest* marker wins, not the outermost. A crate inside a workspace
    /// is the project you meant when the cursor is in one of its files.
    #[test]
    fn the_nearest_marker_wins() {
        let root = tree("nested", &["Cargo.toml", "vendor/inner/Cargo.toml"]);
        fs::write(root.join("vendor/inner/lib.rs"), "").expect("write inner file");
        assert_eq!(
            project_root(&root.join("vendor/inner/lib.rs")),
            root.join("vendor/inner")
        );
    }

    #[test]
    fn every_marker_in_the_table_is_recognised() {
        for (index, marker) in PROJECT_MARKERS.iter().enumerate() {
            // `.git` is exercised as both a file and a directory above; here it
            // rides along with the rest as an ordinary file.
            let root = tree(
                &format!("marker-{index}"),
                &[marker, "deep/nested/file.txt"],
            );
            assert_eq!(
                project_root(&root.join("deep/nested/file.txt")),
                root,
                "marker {marker} was not recognised"
            );
        }
    }

    /// No marker anywhere above: `O` still has to do something, and the file's
    /// own directory is the honest answer.
    ///
    /// Built under the system temp directory, not `target/`, and that is the
    /// point of the test rather than an inconvenience: `target/` sits inside
    /// recon's own repo, so a walk-up from there finds recon's `Cargo.toml` and
    /// the fallback is never reached. The temp directory is the nearest thing
    /// to "somewhere with no project above it" that a test can rely on — and if
    /// a marker ever does appear above it on some machine, this fails loudly
    /// rather than passing for the wrong reason.
    #[test]
    fn a_file_with_no_project_falls_back_to_its_directory() {
        let root = tree_under(
            &std::env::temp_dir(),
            "recon-no-marker",
            &["logs/today.log"],
        );
        assert_eq!(
            project_root(&root.join("logs/today.log")),
            root.join("logs")
        );
    }

    /// The bug this function's absolutising step exists for. A relative path's
    /// ancestors bottom out at `""`, and `"".join("Cargo.toml")` tests the
    /// *current working directory* — so without it, `O` on a relative path
    /// would report whatever project recon was launched from, which is very
    /// often a plausible-looking wrong answer.
    #[test]
    fn a_relative_path_does_not_climb_into_the_working_directory() {
        let root = tree("relative", &["go.mod", "logs/today.log"]);
        let relative = Path::new("target/test-editor/relative/logs/today.log");
        assert_eq!(project_root(relative), root);
    }

    /// The explorer can have a directory selected, and the file view shows its
    /// listing. Walking up from the directory itself — rather than from its
    /// parent — is what makes `O` on a project's own root open that project.
    #[test]
    fn a_directory_walks_up_from_itself() {
        let root = tree("dir-arg", &["Cargo.toml", "src/"]);
        assert_eq!(project_root(&root), root);
        assert_eq!(project_root(&root.join("src")), root);
    }

    // ---- splitting ------------------------------------------------------

    fn split(template: &str) -> Vec<String> {
        split_template(template).expect("template splits")
    }

    #[test]
    fn a_plain_template_splits_on_whitespace() {
        assert_eq!(
            split("zed {project} {file}:{line}"),
            ["zed", "{project}", "{file}:{line}"]
        );
    }

    /// The whole reason splitting is quote-aware. A whitespace split turns this
    /// `AppleScript` into fifteen arguments, and `osascript` runs the first word
    /// of it as an entire script.
    #[test]
    fn the_osascript_form_survives_as_one_argv_entry() {
        let (_, project, _) = FLAVOURS
            .iter()
            .find(|(name, _, _)| *name == "terminal-nvim")
            .expect("terminal-nvim is a known flavour");
        let argv = split(project);
        // `osascript -e 'on run argv' -e '<script>' -e 'end run' {project} {line} {file}`
        assert_eq!(
            argv.len(),
            10,
            "expected three -e lines and three arguments: {argv:?}"
        );
        assert_eq!(argv[0], "osascript");
        assert_eq!(&argv[1..3], ["-e", "on run argv"]);
        assert_eq!(argv[3], "-e");
        assert!(
            argv[4].starts_with("tell app \"Terminal\""),
            "the script lost its quoting: {:?}",
            argv[4]
        );
        assert!(
            !argv[4].contains('{'),
            "no placeholder may sit inside script text (#155): {:?}",
            argv[4]
        );
        assert_eq!(&argv[5..7], ["-e", "end run"]);
        assert_eq!(&argv[7..], ["{project}", "{line}", "{file}"]);
    }

    #[test]
    fn double_quotes_group_and_escape() {
        assert_eq!(
            split(r#"say "hello there" and \"quoted\""#),
            ["say", "hello there", "and", "\"quoted\""]
        );
    }

    /// No escapes inside single quotes, exactly as in a shell — which is what
    /// makes them the readable way to write a template full of backslashes.
    #[test]
    fn single_quotes_are_literal_throughout() {
        assert_eq!(split(r#"e 'a \b "c" '"#), ["e", r#"a \b "c" "#]);
    }

    #[test]
    fn an_unterminated_quote_is_an_error() {
        assert_eq!(
            split_template("zed 'unclosed"),
            Err(TemplateError::UnterminatedQuote { quote: '\'' })
        );
        assert_eq!(
            split_template("zed \"unclosed"),
            Err(TemplateError::UnterminatedQuote { quote: '"' })
        );
    }

    #[test]
    fn an_empty_template_is_an_error() {
        assert_eq!(split_template("   "), Err(TemplateError::Empty));
        assert_eq!(split_template(""), Err(TemplateError::Empty));
    }

    // ---- substitution ---------------------------------------------------

    fn command(template: &str, project: &str, file: &str, line: usize) -> Vec<String> {
        command_raw(template, Path::new(project), Path::new(file), line)
            .iter()
            .map(|entry| entry.to_string_lossy().into_owned())
            .collect()
    }

    fn command_raw(template: &str, project: &Path, file: &Path, line: usize) -> Vec<OsString> {
        editor_command(template, project, file, Position { line, column: 1 })
            .expect("template builds a command")
    }

    /// The reason splitting happens before substitution. A space in a path can
    /// only split the command if the path is present when splitting happens —
    /// so it never is.
    #[test]
    fn a_path_containing_a_space_stays_one_argv_entry() {
        let argv = command(
            "zed {project} {file}:{line}",
            "/My Projects/app",
            "/My Projects/app/src/main.rs",
            7,
        );
        assert_eq!(
            argv,
            ["zed", "/My Projects/app", "/My Projects/app/src/main.rs:7"]
        );
    }

    /// No shell ever sees these, so `"` and `$` are ordinary characters. This
    /// is the test that would fail the day someone reaches for `sh -c`.
    #[test]
    fn quotes_and_dollars_in_a_path_pass_through_verbatim() {
        let argv = command("zed {project} {file}", "/p", r#"/p/we"ird/$HOME.log"#, 1);
        assert_eq!(argv, ["zed", "/p", r#"/p/we"ird/$HOME.log"#]);
    }

    /// The two `osascript` flavours used to splice `{file}` into the script
    /// text, inside a double-quoted `AppleScript` string holding a shell
    /// command — two parsers a hostile filename could break out of (#155).
    /// Now the paths are plain arguments after the script and `AppleScript`'s
    /// `quoted form of` does the shell quoting, so the script text never
    /// contains a path at all.
    #[test]
    fn the_osascript_flavours_pass_paths_as_arguments_not_script_text() {
        let hostile = r#"/p/we"ird/$(touch pwned) `id` it's.log"#;
        for flavour in ["terminal-nvim", "iterm-nvim"] {
            let (_, project, file) = FLAVOURS
                .iter()
                .find(|(name, _, _)| *name == flavour)
                .expect("known flavour");
            for template in [project, file] {
                let argv = command(template, "/p", hostile, 7);
                let scripts: Vec<&String> = argv
                    .iter()
                    .filter(|entry| entry.contains("tell app"))
                    .collect();
                assert_eq!(scripts.len(), 1, "{flavour}: {argv:?}");
                let script = scripts[0];
                assert!(
                    !script.contains("we\"ird") && !script.contains("pwned"),
                    "{flavour}: the path leaked into script text: {script}"
                );
                assert!(
                    script.contains("quoted form of"),
                    "{flavour}: AppleScript must quote the path itself: {script}"
                );
                assert!(
                    argv.iter().any(|entry| entry == hostile),
                    "{flavour}: the path is its own argv entry, verbatim: {argv:?}"
                );
                assert!(
                    argv.iter().any(|entry| entry == "7"),
                    "{flavour}: the line is its own argv entry: {argv:?}"
                );
            }
        }
    }

    /// Argv is `OsString` end to end, so a filename that is not UTF-8 reaches
    /// the editor as the bytes the filesystem holds, not as U+FFFD (#182).
    #[cfg(unix)]
    #[test]
    fn a_non_utf8_path_reaches_argv_as_its_bytes() {
        use std::os::unix::ffi::{OsStrExt, OsStringExt};
        let file = Path::new(OsStr::from_bytes(b"/p/bad\xffname.log"));
        let argv = command_raw("zed {project} {file}:{line}", Path::new("/p"), file, 3);
        assert_eq!(argv[0], "zed");
        assert_eq!(argv[1], "/p");
        assert_eq!(
            argv[2].clone().into_vec(),
            b"/p/bad\xffname.log:3".to_vec(),
            "the bytes survive; a lossy path would name a file that does not exist"
        );
        assert!(
            argv[2].to_str().is_none(),
            "sanity: this is not valid UTF-8"
        );
    }

    #[test]
    fn a_template_with_no_line_placeholder_still_works() {
        assert_eq!(
            command("mate {file}", "/p", "/p/a.rs", 9),
            ["mate", "/p/a.rs"]
        );
    }

    /// Emptying an unknown placeholder would turn `--goto {ln}` into a
    /// dangling flag, and the user would go hunting for a typo recon had
    /// already spotted.
    #[test]
    fn an_unknown_placeholder_is_left_alone() {
        assert_eq!(
            command("ed --at {ln} {file}", "/p", "/p/a.rs", 3),
            ["ed", "--at", "{ln}", "/p/a.rs"]
        );
    }

    /// A single pass, not three `replace` calls: text substituted in is never
    /// re-scanned, so a file whose name looks like a placeholder survives.
    #[test]
    fn substituted_text_is_not_re_scanned() {
        assert_eq!(
            command("zed {file}", "/p", "/p/{line}.log", 5),
            ["zed", "/p/{line}.log"]
        );
    }

    /// `{column}` is the cursor's column, filled in as `{line}` is (#454).
    #[test]
    fn the_column_placeholder_is_the_cursors_column() {
        let argv = editor_command(
            "zed {file}:{line}:{column}",
            Path::new("/p"),
            Path::new("/p/a.rs"),
            Position {
                line: 3,
                column: 17,
            },
        )
        .expect("template builds a command");
        assert_eq!(argv, ["zed", "/p/a.rs:3:17"]);
    }

    /// The documented GUI flavours, both templates, asserted as exact argv.
    /// This is the whole of "editor support" that can be tested without
    /// launching anything. Zed, VS Code and Sublime Text open at the cursor's
    /// column (#454); `idea` keeps `--line` only, as its `--column` unit is
    /// not confirmed.
    #[test]
    fn every_gui_flavour_produces_its_documented_argv() {
        let at = Position {
            line: 42,
            column: 7,
        };
        let cases: &[(&str, &[&str], &[&str])] = &[
            (
                "zed",
                &["zed", "/proj", "/proj/src/lib.rs:42:7"],
                &["zed", "/proj/src/lib.rs:42:7"],
            ),
            (
                "vscode",
                &["code", "/proj", "-g", "/proj/src/lib.rs:42:7"],
                &["code", "-g", "/proj/src/lib.rs:42:7"],
            ),
            (
                "sublime",
                &["subl", "/proj", "/proj/src/lib.rs:42:7"],
                &["subl", "/proj/src/lib.rs:42:7"],
            ),
            (
                "idea",
                &["idea", "--line", "42", "/proj/src/lib.rs"],
                &["idea", "--line", "42", "/proj/src/lib.rs"],
            ),
        ];
        let (project, file) = (Path::new("/proj"), Path::new("/proj/src/lib.rs"));
        for (name, project_argv, file_argv) in cases {
            let (_, project_template, file_template) = FLAVOURS
                .iter()
                .find(|(flavour, _, _)| flavour == name)
                .expect("a known flavour");
            for (template, expected) in
                [(project_template, project_argv), (file_template, file_argv)]
            {
                let argv = editor_command(template, project, file, at).expect("builds");
                assert_eq!(argv, *expected, "{name}: {template:?}");
            }
        }
    }

    /// The compiled-in default is the zed flavour, so it opens at the column
    /// as the flavour does.
    #[test]
    fn the_default_template_is_the_zed_flavour() {
        let (_, zed, _) = FLAVOURS[0];
        assert_eq!(DEFAULT_PROJECT_TEMPLATE, zed);
    }

    #[test]
    fn an_unclosed_brace_is_ordinary_text() {
        assert_eq!(command("zed {fi", "/p", "/p/a.rs", 1), ["zed", "{fi"]);
    }

    // ---- deriving the file template -------------------------------------

    #[test]
    fn dropping_project_yields_the_documented_file_argv() {
        let cases: &[(&str, &str)] = &[
            ("zed {project} {file}:{line}", "zed {file}:{line}"),
            ("code {project} -g {file}:{line}", "code -g {file}:{line}"),
            ("subl {project} {file}:{line}", "subl {file}:{line}"),
            // Nothing to drop.
            ("idea --line {line} {file}", "idea --line {line} {file}"),
        ];
        for (project, expected) in cases {
            assert_eq!(
                derive_file_template(project).as_deref(),
                Some(*expected),
                "deriving from {project:?}"
            );
        }
    }

    // ---- the resolution ladders -----------------------------------------

    #[test]
    fn nothing_configured_yields_the_compiled_in_defaults() {
        let templates = Templates::resolve(None, None, None, None);
        assert_eq!(templates.project, "zed {project} {file}:{line}:{column}");
        assert_eq!(templates.file, "zed {file}:{line}:{column}");
    }

    #[test]
    fn recon_editor_wins_over_visual_and_editor() {
        let templates = Templates::resolve(
            Some("code {project} -g {file}:{line}"),
            None,
            Some("vim"),
            Some("ed"),
        );
        assert_eq!(templates.project, "code {project} -g {file}:{line}");
    }

    /// The one deliberate deviation from #18's ladder, pinned as a test: these
    /// are not recon's variables, so a recon-specific setting outranks them.
    /// `recon_project` here stands for the merged CLI/env/**config file** layer.
    #[test]
    fn visual_and_editor_rank_below_the_config_file() {
        let from_file = Templates::resolve(Some("subl {project} {file}"), None, Some("vim"), None);
        assert_eq!(from_file.project, "subl {project} {file}");

        let without_file = Templates::resolve(None, None, Some("vim"), None);
        assert_eq!(without_file.project, "vim {file}");
    }

    #[test]
    fn visual_outranks_editor() {
        let templates = Templates::resolve(None, None, Some("nvim"), Some("ed"));
        assert_eq!(templates.project, "nvim {file}");
    }

    /// A bare command name is not a template. Without an appended `{file}` the
    /// fallback rung spawns an editor over no file at all.
    #[test]
    fn a_placeholderless_editor_variable_gains_a_file_placeholder() {
        assert_eq!(generic_editor_template("vim"), "vim {file}");
        assert_eq!(
            generic_editor_template("emacsclient -nw"),
            "emacsclient -nw {file}"
        );
    }

    /// Someone who wrote placeholders into `$EDITOR` meant them.
    #[test]
    fn an_editor_variable_that_is_already_a_template_is_untouched() {
        assert_eq!(
            generic_editor_template("nvim +{line} {file}"),
            "nvim +{line} {file}"
        );
    }

    /// The whole point of the derive rung: one line of config makes both keys
    /// work.
    #[test]
    fn the_file_template_derives_from_the_project_one() {
        let templates =
            Templates::resolve(Some("code {project} -g {file}:{line}"), None, None, None);
        assert_eq!(templates.file, "code -g {file}:{line}");
    }

    #[test]
    fn an_explicit_file_template_wins_over_the_derive() {
        let templates = Templates::resolve(
            Some("zed {project} {file}:{line}"),
            Some("zed -n {file}:{line}"),
            None,
            None,
        );
        assert_eq!(templates.file, "zed -n {file}:{line}");
    }

    /// Ladder order, not just presence: the derive sits *above* `$VISUAL`.
    #[test]
    fn the_derive_outranks_visual_for_the_file_template() {
        let templates = Templates::resolve(Some("subl {project} {file}"), None, Some("vim"), None);
        assert_eq!(templates.file, "subl {file}");
    }

    /// An empty or whitespace-only variable is the usual shell accident
    /// (`export EDITOR=$SOMETHING_UNSET`) and reads as unset, the same way
    /// `config_path_from` treats an empty `$HOME`.
    #[test]
    fn an_empty_editor_variable_is_ignored() {
        let templates = Templates::resolve(None, None, Some(""), Some("  "));
        assert_eq!(templates.project, DEFAULT_PROJECT_TEMPLATE);
    }

    /// #370: the program `$VISUAL`/`$EDITOR` named is remembered, so its
    /// failure can say why a terminal editor fails under recon.
    #[test]
    fn the_fallback_program_is_remembered_when_a_template_uses_it() {
        let templates = Templates::resolve(None, None, None, Some("vim -u NONE"));
        assert_eq!(templates.fallback.as_deref(), Some("vim"));
    }

    /// A config template outranks the variable on both keys, so nothing that
    /// `o` or `O` runs came from it.
    #[test]
    fn no_fallback_program_when_the_config_outranks_the_variable() {
        let templates = Templates::resolve(Some("subl {project} {file}"), None, None, Some("vim"));
        assert_eq!(templates.fallback, None);
    }

    #[test]
    fn no_fallback_program_when_nothing_is_set() {
        assert_eq!(Templates::default().fallback, None);
    }

    /// #370: `vim` from `$EDITOR` reads end-of-file on its null stdin and
    /// exits 1. The report says what to do about it.
    #[test]
    fn the_fallback_program_exit_points_at_print_editor_config() {
        let report = exit_report("vim", "exit status: 1", Some("vim"));
        assert_eq!(
            report,
            "vim exited with exit status: 1: see recon --print-editor-config"
        );
        // The command is the part that matters, so it must fit 80 columns.
        assert!(report.chars().count() <= 80, "{report}");
    }

    /// Any other program is one the user configured for recon on purpose, so
    /// the hint would only be noise.
    #[test]
    fn a_configured_program_exit_gets_no_hint() {
        assert_eq!(
            exit_report("zed", "exit status: 1", Some("vim")),
            "zed exited with exit status: 1"
        );
        assert_eq!(
            exit_report("zed", "exit status: 1", None),
            "zed exited with exit status: 1"
        );
    }

    // ---- --print-editor-config -------------------------------------------

    #[test]
    fn every_flavour_prints_a_stanza_the_config_parser_accepts() {
        for (name, _, _) in FLAVOURS {
            let snippet = print_editor_config(name, None, None).expect("known flavour");
            let parsed: crate::config::FileConfig =
                toml::from_str(&snippet).unwrap_or_else(|err| {
                    panic!("the {name} snippet is not a valid config file: {err}\n{snippet}")
                });
            let editor = parsed.editor.expect("the snippet sets [editor]");
            // Round-trip: what it prints must survive the parser *and* still
            // split, or the snippet is advice that does not work.
            for template in [editor.project, editor.file] {
                let template = template.expect("both keys are printed");
                split_template(&template)
                    .unwrap_or_else(|err| panic!("{name}: {template:?} does not split: {err}"));
            }
        }
    }

    /// The `auto` guess is a starting point, keyed off the terminal recon is
    /// running in so the printed snippet matches where the user actually is.
    #[test]
    fn auto_guesses_from_term_program_and_falls_back_to_zed() {
        assert!(
            print_editor_config("auto", Some("WezTerm"), None)
                .expect("auto")
                .contains("wezterm")
        );
        assert!(
            print_editor_config("auto", Some("iTerm.app"), None)
                .expect("auto")
                .contains("iTerm2")
        );
        // tmux replaces `TERM_PROGRAM`, but keeps iTerm2's `LC_TERMINAL` (#654).
        assert!(
            print_editor_config("auto", Some("tmux"), Some("iTerm2"))
                .expect("auto")
                .contains("iTerm2")
        );
        assert!(
            print_editor_config("auto", Some("Apple_Terminal"), None)
                .expect("auto")
                .contains("Terminal")
        );
        assert!(
            print_editor_config("auto", None, None)
                .expect("auto")
                .contains("zed")
        );
    }

    #[test]
    fn an_unknown_flavour_is_reported_with_the_known_ones() {
        let err = print_editor_config("emacs", None, None).expect_err("emacs is not a flavour");
        let rendered = err.to_string();
        assert!(rendered.contains("emacs"), "{rendered}");
        assert!(
            rendered.contains("zed"),
            "the known list is missing: {rendered}"
        );
    }

    // ---- launching --------------------------------------------------------

    #[test]
    fn the_recording_launcher_captures_what_would_have_run() {
        let launcher = RecordingLauncher::default();
        launcher
            .spawn(&["zed".into(), "/p".into()])
            .expect("recording never fails");
        assert_eq!(launcher.only_command(), ["zed", "/p"]);
    }

    /// The double has to be able to fail, or the status-row error path in
    /// `app/launch.rs` has nothing to exercise it.
    #[test]
    fn the_recording_launcher_can_be_told_to_fail() {
        let launcher = RecordingLauncher::failing("no such file or directory");
        let err = launcher
            .spawn(&["nope".into()])
            .expect_err("configured to fail");
        assert!(err.to_string().contains("no such file"));
        assert_eq!(launcher.only_command(), ["nope"]);
    }

    /// The one test that really spawns, over a command every Unix has. Ignored
    /// by default: it is the only thing here that touches the process table,
    /// and CI should not depend on `/bin/true` existing at a given path.
    #[test]
    #[ignore = "spawns a real process; run with `cargo test -- --ignored`"]
    fn a_real_process_spawns_and_is_reaped() {
        let (tx, rx) = std::sync::mpsc::channel();
        let launcher = ProcessLauncher::new(tx, None);
        launcher
            .spawn(&["true".into()])
            .expect("`true` exists on every Unix");
        // A successful child reports nothing, so the channel stays empty. The
        // failing one below is where the reporting path is actually exercised.
        launcher
            .spawn(&["false".into()])
            .expect("`false` exists too");
        let message = rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("a non-zero exit is reported");
        assert!(message.contains("false"), "{message}");
    }

    /// The reaper logs how the editor ended (#490): its argv, exit status and
    /// how long it ran, at `Warn` when it failed.
    #[test]
    fn the_editor_s_exit_is_logged() {
        crate::logging::capture::install();
        let (tx, _rx) = std::sync::mpsc::channel();
        let launcher = ProcessLauncher::new(tx, None);
        launcher
            .spawn(&[
                "sh".into(),
                "-c".into(),
                "exit 3".into(),
                "reaper490".into(),
            ])
            .expect("sh exists on every Unix");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let records = loop {
            let records = crate::logging::capture::mentioning("reaper490");
            if !records.is_empty() || std::time::Instant::now() > deadline {
                break records;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        };
        assert!(
            records
                .iter()
                .any(|(level, text)| *level == log::Level::Warn
                    && text.contains("exit status: 3")
                    && text.contains(" after ")),
            "{records:?}"
        );
    }

    #[test]
    fn a_missing_program_is_an_error_rather_than_a_panic() {
        let (tx, _rx) = std::sync::mpsc::channel();
        let launcher = ProcessLauncher::new(tx, None);
        let err = launcher
            .spawn(&["recon-definitely-not-a-real-program".into()])
            .expect_err("a missing program cannot spawn");
        assert_eq!(err.kind(), std::io::ErrorKind::NotFound);
    }
}
