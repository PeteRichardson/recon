//! Where a setting's value comes from, and what happens when the answer is
//! wrong.
//!
//! The full reasoning lives in
//! `docs/specs/2026-08-22-configuration-mechanism.md`. The short version:
//!
//! ```text
//! CLI flags  >  environment variables  >  config file  >  compiled-in defaults
//! ```
//!
//! The first two boundaries are `clap`'s job — its `env` feature makes
//! `#[arg(long, env = "RECON_FOO")]` resolve them with no code here. This
//! module owns the third: finding `config.toml`, parsing it, and folding it
//! *under* whatever the CLI and environment already decided.
//!
//! #18 delivered the mechanism with an empty schema; every actual setting lands
//! in its own issue against it. The first two are `editor.project` and
//! `editor.file` (#42, #41), which is why this module now has a nested section
//! to merge rather than nothing at all. `filters.palette` (#62) is the third,
//! and the first that is a list rather than a string — see [`FiltersConfig`]
//! for why it replaces the built-in palette wholesale, and
//! `non_empty_palette` for the one value it has to refuse. `[syntax] theme`
//! (#122) is the fourth, and the first with a CLI flag *and* a file key that
//! resolve to a non-string value: both go through `syntax::Theme`'s `FromStr`,
//! so a bad spelling fails at the same place whichever layer it came from.

use crate::editor;
use crate::filter::SetSpec;
use crate::syntax;
use clap::Parser;
use ratatui::style::Color;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

/// Directory under the config home that recon owns.
const CONFIG_DIR: &str = "recon";

/// The one file recon reads. Never written — see `Cargo.toml`.
const CONFIG_FILE: &str = "config.toml";

/// What `recon -V` prints after the name: the build stamp (#337), such as
/// `0.2.3+5.g1a2b3c4.dirty (branch)`. `build.rs` makes it; see
/// `src/stamp.rs` for the format.
pub(crate) const VERSION: &str = env!("RECON_VERSION");

/// What `recon --version` prints after the name: the `-V` line, and the
/// `checkout:` and `built:` lines of the build stamp (#337).
///
/// The model is not in these lines: [`long_version_with_model`] puts the
/// `[model]` table under them (#695), because which server recon asks is a
/// fact about the configuration and not about the build.
pub(crate) const LONG_VERSION: &str = include_str!(concat!(env!("OUT_DIR"), "/long_version.txt"));

/// The whole `--version` answer, model line included (#695): the build
/// lines, then what the `[model]` table names — the protocol, the server,
/// and the model — because the active backend is a fact about the
/// configuration, and the static line could not say it. A build without the
/// provider feature has no model line: it has no request line at all.
pub(crate) fn long_version_with_model() -> String {
    #[cfg(feature = "llm-providers")]
    {
        let args: Vec<std::ffi::OsString> = std::env::args_os().collect();
        // The same path the running app reads (#730), from the same flags
        // and variables; a file `-c` names that is not there is an error,
        // the same as for the running app (#537).
        let value = |long: &str, short: Option<&str>, var: &str| {
            version_flag(&args, long, short).or_else(|| std::env::var_os(var))
        };
        let config_file = value("--config", Some("-c"), "RECON_CONFIG").map(PathBuf::from);
        let config_path = value("--config-path", None, "RECON_CONFIG_PATH");
        let filter_path = value("--filter-path", None, "RECON_FILTER_PATH");
        let xdg_config_home = std::env::var("XDG_CONFIG_HOME").ok();
        let home = std::env::var("HOME").ok();
        let path = crate::config_path::resolve(&crate::config_path::Sources {
            config_file: config_file.as_deref(),
            config_path: config_path.as_deref().and_then(std::ffi::OsStr::to_str),
            filter_path: filter_path.as_deref().and_then(std::ffi::OsStr::to_str),
            xdg_config_home: xdg_config_home.as_deref(),
            home: home.as_deref(),
        });
        let mut config = Config::default();
        let file = config.load_path(&path).map(|_| config.model);
        format!("{LONG_VERSION}\n{}", model_line(file))
    }
    #[cfg(not(feature = "llm-providers"))]
    {
        LONG_VERSION.to_string()
    }
}

/// The value of the flag `long` (or `short`) in `args`, as `--version`
/// reads it (#695): clap does not parse the other flags when it prints the
/// version, so this reads the two spellings `--flag VALUE` and
/// `--flag=VALUE`, and `short VALUE`.
#[cfg(feature = "llm-providers")]
fn version_flag(
    args: &[std::ffi::OsString],
    long: &str,
    short: Option<&str>,
) -> Option<std::ffi::OsString> {
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let text = arg.to_string_lossy();
        if (text == long || Some(text.as_ref()) == short)
            && let Some(value) = args.next()
        {
            return Some(value.clone());
        }
        if let Some(rest) = text
            .strip_prefix(long)
            .and_then(|rest| rest.strip_prefix('='))
        {
            return Some(rest.into());
        }
    }
    None
}

/// The `model:` line of `--version` (#695), from the config file as it
/// loaded: the table's protocol, server and model, or why there is none. A
/// file recon could not read says so here rather than stopping the command:
/// `--version` is what a user reaches for when recon refuses their file.
#[cfg(feature = "llm-providers")]
fn model_line(model: Result<Option<ModelConfig>, ConfigError>) -> String {
    match model {
        Err(error) => format!("model: {error}"),
        Ok(model) => match model {
            None => {
                "model: none — no [model] table; the filter editor has no request line".to_string()
            }
            Some(model) => {
                // The same rule `ProviderSettings::from_config` resolves by:
                // anything but "anthropic" is the OpenAI protocol.
                let protocol = if model
                    .protocol
                    .as_deref()
                    .is_some_and(|p| p.eq_ignore_ascii_case("anthropic"))
                {
                    "anthropic"
                } else {
                    "openai"
                };
                match model.model.filter(|id| !id.is_empty()) {
                    Some(id) => format!(
                        "model: {protocol} protocol at {}, asking for {id}",
                        model.base_url
                    ),
                    None => format!(
                        "model: {protocol} protocol at {}, using the server's first listed model",
                        model.base_url
                    ),
                }
            }
        },
    }
}

/// The fully resolved configuration the app runs on.
///
/// This is the *result* of the precedence chain, not one layer of it. `path`
/// is CLI-only by design: a positional argument naming what to open is a
/// per-invocation fact, and a default for it in a config file would make
/// `recon` with no arguments open something other than the current directory,
/// which is a surprise no setting is worth.
// `about = None` rather than the bare `about` clap defaults to: this struct
// now carries a doc comment, and a bare `about` would promote it to the
// description line of `--help`. The prose below is for whoever maintains the
// precedence chain, not for someone running `recon --help`.
//
// `Default` is the parsed defaults for the tests and callers that build a
// `Config` directly. Derived, because every field's clap default is its
// type's default. `default_matches_the_parsed_defaults` pins it.
#[derive(Parser, Debug, Default)]
#[command(version = VERSION, long_version = LONG_VERSION, about = None, long_about = None)]
pub struct Config {
    /// File or directory to open. A directory is listed with its first entry
    /// selected; a file is opened with its own directory listed alongside.
    /// With none, the current directory.
    ///
    /// `-` as PATH is the lines on stdin, as for `grep`. Otherwise stdin is
    /// not read: a list of files comes from `--files-from`.
    /// With `sudo cmd | recon -`, run `sudo -v` first: sudo's password
    /// prompt and recon both want the terminal.
    //
    // `None` rather than a default of `.`, from when batch mode read a list
    // on stdin only with no PATH (#353, until #517). The two mean the same
    // now; [`Config::path_or_current_dir`] gives both modes their `.`.
    #[arg(value_name = "PATH")]
    pub path: Option<String>,

    /// Command template `O` runs, e.g. `zed {project} {file}:{line}:{column}`.
    ///
    /// Falls back to the `[editor]` stanza in `config.toml`, then `$VISUAL`,
    /// then `$EDITOR`, then a built-in default.
    //
    // Below the `///` line on purpose (#91): everything from here down is for
    // whoever maintains the precedence chain, and clap would print a `///` verbatim
    // into `--help`. Same split, and the same reason, as the `about = None` on the
    // struct above.
    //
    // `Option`, not a `default_value`: the compiled-in default lives at the bottom
    // of `editor::Templates::resolve`'s ladder, below `$VISUAL` and `$EDITOR`. A
    // clap default would fill this in before the file layer ever ran and win every
    // argument it was never meant to enter.
    //
    // `hide_env_values` here and on every `env =` below (#367): `--help`
    // printed the exported value (`[env: RECON_EDITOR=zed …]`), which put a
    // developer's own shell into the README check, and a user's into any
    // help text they pasted.
    #[arg(
        long,
        env = "RECON_EDITOR",
        hide_env_values = true,
        value_name = "TEMPLATE"
    )]
    pub editor: Option<String>,

    /// Command template `o` runs for a text file that no `[[filetype]]` row
    /// hands off. Defaults to `--editor` with the `{project}` argument
    /// dropped, unless `config.toml` sets `[editor] file`.
    //
    // The `[editor] file` exception is deliberate (#384); README "Resolution
    // order" gives the reason.
    #[arg(
        long = "file-editor",
        env = "RECON_FILE_EDITOR",
        hide_env_values = true,
        value_name = "TEMPLATE"
    )]
    pub file_editor: Option<String>,

    /// Command `y` pipes a selection to, e.g. `pbcopy` or `xclip -selection
    /// clipboard`. Falls back to `[clipboard] command` in `config.toml`, then
    /// to the platform's own tool
    //
    // `Option` for the same reason `editor` is: the platform default lives at
    // the bottom of the ladder, in `clipboard::default_template`, and a clap
    // default would beat the file layer.
    #[arg(
        long,
        env = "RECON_CLIPBOARD",
        hide_env_values = true,
        value_name = "COMMAND"
    )]
    pub clipboard: Option<String>,

    /// The LLM server recon asks for a pattern (#692), from `[model]` in
    /// `config.toml`. `#[arg(skip)]` because there is deliberately no flag
    /// and no `RECON_` variable for it: the table is file-only, and the API
    /// key arrives in the environment variable `api_key_env` names, read
    /// when a request is about to be sent.
    #[arg(skip)]
    pub model: Option<ModelConfig>,

    /// Print a ready-to-paste `[editor]` stanza and exit. Takes a flavour —
    /// `zed`, `vscode`, `wezterm-nvim`, … — or `auto` to guess from `$TERM_PROGRAM`
    /// and `$LC_TERMINAL`.
    ///
    /// Prints to stdout and changes nothing on disk: copy the stanza into your
    /// `config.toml` yourself.
    //
    // The user-facing half of "recon never writes `config.toml`" (#91). The
    // decision itself is enforced in `Cargo.toml`, which drops toml's `display`
    // feature so the serializer does not exist in this build — a reader of
    // `--help` needs the promise, not the mechanism.
    //
    // A closed list (#365): with any word accepted, `recon
    // --print-editor-config app.log` took the path for a flavour. The value
    // stays after a space, as the README shows it, because clap now refuses
    // a word that is not a flavour and names the ones that are.
    //
    // `conflicts_with = "set"` (#247): this command reads no set file, so a
    // `--set` beside it can have no effect. Refused by clap, before any file
    // is read, which keeps #191 intact.
    #[arg(
        long,
        value_name = "FLAVOUR",
        num_args = 0..=1,
        default_missing_value = "auto",
        value_parser = clap::builder::PossibleValuesParser::new(editor::flavour_names()),
        conflicts_with = "set",
    )]
    pub print_editor_config: Option<String>,

    /// Print the keymap as a ready-to-paste `[keymap]` stanza and exit.
    ///
    /// Prints the keymap **in force** — your `config.toml` folded in — with a
    /// comment on every line that is no longer its default, naming what
    /// changed and what took a key. `--print-keymap defaults` prints recon's
    /// built-in table instead, which is how you find what a binding was before
    /// you changed it.
    ///
    /// Prints to stdout and changes nothing on disk: copy the lines you want
    /// into your `config.toml` yourself. The sibling of
    /// `--print-editor-config`, and the other half of "recon never writes
    /// `config.toml`" (#61).
    //
    // A closed list for the reason `print_editor_config` has one (#365): the
    // typo `defaults` → `default` printed the map in force, the opposite of
    // what was asked.
    #[arg(
        long,
        value_name = "WHICH",
        num_args = 0..=1,
        default_missing_value = "effective",
        value_enum
    )]
    pub print_keymap: Option<PrintKeymap>,

    /// Print how recon built its configuration at startup, and exit.
    ///
    /// Names the config files, the `RECON_*` variables and the config path, the
    /// set files read and those skipped with the reason, then the file each
    /// alias, command, `[[filetype]]` row and changed key comes from, with
    /// what it hides or what hides it, and every startup warning.
    /// `--print-startup all` lists the built-in views and every key too.
    ///
    /// Prints to stdout and changes nothing on disk (#628).
    #[arg(
        long,
        value_name = "WHICH",
        num_args = 0..=1,
        default_missing_value = "changes",
        value_enum,
        conflicts_with = "print_keymap"
    )]
    pub print_startup: Option<PrintStartup>,

    /// Run a bundled tour: a walkthrough this build ships, with its own
    /// sample data and its own filters.
    ///
    /// A tour reads no `config.toml` and no `filters.toml`, so it shows the
    /// same thing on every machine. `--list-demos` names the tours in this
    /// build.
    //
    // Refused beside `--set`, `--emit`, `--filter-path`, `--batch`, a PATH
    // argument and the print commands, by `Config::check_demo` and not by
    // clap's `conflicts_with`: clap would exit 2 with its own usage error,
    // and a refusal that names the conflict in recon's words exits 1 like
    // every other refusal here (#143). (#674)
    #[arg(long, value_name = "NAME")]
    pub demo: Option<String>,

    /// Name the tours this build ships, and exit.
    //
    // A print command in every way that matters — stdout, no session, and
    // no file read — which is why `check_demo` refuses it beside the other
    // three. (#674)
    #[arg(long)]
    pub list_demos: bool,

    /// The colours successive filters take, or `None` to use the compiled-in
    /// palette. See [`FiltersConfig::palette`].
    ///
    /// `#[arg(skip)]` because there is deliberately no flag for this: a palette
    /// is a settled preference, not a per-invocation decision, and a six-colour
    /// list is a miserable thing to type at a shell. It still lives on `Config`
    /// rather than being read straight from the file, so that every resolved
    /// setting is reachable from one place — and so that adding a flag later is
    /// a one-line change here rather than a new path through the app.
    #[arg(skip)]
    pub filter_palette: Option<Vec<Color>>,

    /// `[filters] advanced_step_limit` (#474), or `None` for the default.
    /// No flag, for the reason `filter_palette` gives.
    #[arg(skip)]
    pub advanced_step_limit: Option<u32>,

    /// Whether the terminal background is dark or light: picks the built-in
    /// filter palette and the grey of dimmed lines. Falls back to a top-level
    /// `background` in `config.toml`, then to `dark`.
    //
    // recon cannot ask the terminal (#231): there is no portable answer, and
    // the one query that exists (OSC 11) is a round-trip with a timeout
    // before the TUI starts. A `[filters] palette` beats the background's
    // palette; the dim grey still follows the background. `Option` for the
    // usual reason: the default lives in `background()`, below the file.
    #[arg(
        long,
        env = "RECON_BACKGROUND",
        hide_env_values = true,
        value_name = "BACKGROUND",
        value_enum
    )]
    pub background: Option<crate::filter::Background>,

    /// Where recon reads its configuration: files and directories,
    /// colon-separated, e.g. `~/.config/recon:~/team-filters`. The default is
    /// `$XDG_CONFIG_HOME/recon`, else `~/.config/recon`. A value replaces the
    /// default; to add to it, name the default too, as for `PATH`.
    ///
    /// A directory gives its `config.toml`, then `filters.toml` and each
    /// `*.filters.toml` in name order. A file named `filters.toml` or
    /// `*.filters.toml` is a set file; any other file is a config file. Each
    /// file applies, in path order: the first file that sets a key wins.
    /// `S` saves to `filters.toml` in the first directory on the path.
    //
    // #730. No `config.toml` key: the path names where the config files
    // are, so a key in one of them could not change it. The flag and the
    // variable are what a project's `.envrc` or a team's shell profile would
    // set.
    #[arg(
        long,
        env = "RECON_CONFIG_PATH",
        hide_env_values = true,
        value_name = "PATHS"
    )]
    pub config_path: Option<String>,

    /// Old name: directories to add after the config path, colon-separated.
    /// recon warns at each start; use `--config-path` instead.
    //
    // #46, kept by #730 so that a team's `.envrc` does not break.
    #[arg(
        long,
        env = "RECON_FILTER_PATH",
        hide_env_values = true,
        value_name = "DIRS"
    )]
    pub filter_path: Option<String>,

    /// The config path's entries, in order, once [`Config::load`] has
    /// resolved them (#730).
    #[arg(skip)]
    pub path_entries: Vec<PathBuf>,

    /// Each config file the path gives, in path order, whether or not it
    /// is there: a directory's `config.toml` and each config file entry.
    #[arg(skip)]
    pub config_files: Vec<PathBuf>,

    /// Whether a jump to a line the pane is not showing — `n`, `N`, `G` —
    /// puts that line in the middle of the pane. Off, it scrolls in by the
    /// minimum and lands on the scroll margin's edge. `None` is unset:
    /// `center_jumps` resolves it. File-only, like the palette — a settled
    /// preference, not a per-run choice.
    #[arg(skip)]
    pub center_jumps: Option<bool>,

    /// Whether the file view's title shows the name of the code item that
    /// holds the cursor (#797). `None` is unset: `code_item` resolves it.
    /// File-only, like `center_jumps`.
    #[arg(skip)]
    pub code_item: Option<bool>,

    /// Whether the file view draws the minimap at the right of a long
    /// file's text (#523). `None` is unset: `minimap` resolves it. File-only,
    /// like `center_jumps`; `M` hides or shows it for a session.
    #[arg(skip)]
    pub minimap: Option<bool>,

    /// Whether the file view draws the horizontal scroll bar under a file
    /// whose visible lines run past the right edge (#580). `None` is unset:
    /// `scrollbar` resolves it. File-only, like `minimap`.
    #[arg(skip)]
    pub scrollbar: Option<bool>,

    /// Whether directory listings lead each row with a filetype icon, which
    /// needs a Nerd Font. `auto` — the default — draws them when the
    /// terminal is known to be able to; `on` always does; `off` never does.
    /// Falls back to `[view] icons` in `config.toml`, then to `auto`.
    #[arg(
        long,
        env = "RECON_ICONS",
        hide_env_values = true,
        value_name = "WHICH",
        value_enum
    )]
    pub icons: Option<crate::filetype::Setting>,

    /// The `[[filetype]]` rows of `config.toml`, in file order (#455).
    /// File-only: a table of globs is not something to type per run.
    #[arg(skip)]
    pub filetypes: Vec<crate::views::FileType>,

    /// `[stdin] delete_temp_file` (#517): whether the TUI deletes the file
    /// it copies `-` into when it quits. `None` is unset, which leaves it
    /// for the OS to clean up with the rest of `$TMPDIR`. File-only.
    #[arg(skip)]
    pub delete_stdin_temp_file: Option<bool>,

    /// `[batch] fail_fast` (#651): see [`Config::fail_fast`]. `None` is
    /// unset. File-only: the flags are `--fail-fast` and `--no-fail-fast`.
    #[arg(skip)]
    pub batch_fail_fast: Option<bool>,

    /// `[index] auto` (#741): see [`Config::index_auto`]. `None` is unset.
    /// File-only.
    #[arg(skip)]
    pub index_auto: Option<bool>,

    /// `[spool] dir` (#573): where a command view's output goes when it is
    /// too large to keep in memory. `None` is unset: the system's temporary
    /// directory. File-only.
    #[arg(skip)]
    pub spool_dir: Option<PathBuf>,

    /// The `[commands]` table of `config.toml`: the command views a row
    /// can name (#457).
    #[arg(skip)]
    pub commands: crate::views::command::Commands,

    /// The `[aliases]` table of `config.toml`: each name, and the command
    /// lines it runs with `;` between them (#557).
    #[arg(skip)]
    pub aliases: BTreeMap<String, String>,

    /// The `[filter_dirs]` table of `config.toml`: personal lists for each
    /// filter directory, keyed as the file writes the directory (#603).
    #[arg(skip)]
    pub filter_dirs: crate::filtersets::DirLists,

    /// The config file each `[commands]` entry, alias and `[[filetype]]`
    /// row came from (#730), for `--print-startup` and the messages.
    #[arg(skip)]
    pub config_sources: crate::views::pack::Sources,

    /// Colours for the file view's syntax colouring: a bundled theme name,
    /// a path to a `.tmTheme` file, or `none` to turn colouring off.
    ///
    /// Falls back to `[syntax] theme` in `config.toml`, then to `ansi`, which
    /// uses your terminal's own palette. `--help` lists the bundled themes.
    //
    // Resolved rather than spelt: clap's value parser runs `syntax::Theme`'s
    // `FromStr`, so a bad name fails here with clap's own "invalid value"
    // report naming the flag or the variable, before the terminal is taken.
    // `Option` for the usual reason — the compiled-in default lives in
    // `App::new`, below the file layer, and a clap default would beat the
    // file. The long help lists the bundled names because the error message
    // does too, and a user should not have to fail once to see the list.
    #[arg(
        long,
        env = "RECON_THEME",
        hide_env_values = true,
        value_name = "THEME",
        long_help = theme_long_help(),
    )]
    pub theme: Option<syntax::Theme>,

    /// Print the session's result to stdout on `q`; `Q` quits without it.
    ///
    /// The TUI draws on stderr, so stdout carries only this — pipe it or
    /// capture it. Every emit also prints one summary line to stderr naming
    /// the mode and the counts. With `--batch`, or with stdin that is not a
    /// terminal, the TUI is skipped and the result is computed in batch mode.
    #[arg(short = 'e', long, value_name = "WHAT", value_enum)]
    pub emit: Option<crate::emit::Emit>,

    /// Batch mode: no TUI. Print the result of `--emit` (`lines` if not
    /// given) for PATH, the `--files-from` list, or the lines on stdin with
    /// `-` as PATH, then exit.
    ///
    /// Batch mode also starts without this flag when `--emit` is given and
    /// stdin is not a terminal — a pipe, a cron job, or `< /dev/null`.
    #[arg(short = 'b', long)]
    pub batch: bool,

    /// With `--emit lines`: prefix each line with its line number and a tab.
    ///
    /// The number is the line's position in the file, so in hide mode the
    /// numbers are the real ones, not 1..N of the output.
    #[arg(short = 'n', long)]
    pub line_numbers: bool,

    /// The files listed in FILE, one per line, or on stdin when FILE is `-`.
    /// Relative paths are from the current directory.
    ///
    /// Batch mode reads them as its inputs. The TUI lists them in the
    /// explorer, in the order of the list, as links in a folder in
    /// `$TMPDIR`.
    // Not `-` as PATH, which was the list before #517 and is now the lines.
    #[arg(long, value_name = "FILE", conflicts_with = "path")]
    pub files_from: Option<String>,

    /// Follow a file that grows, as `tail -f` does.
    ///
    /// In the TUI, follow mode starts on PATH, as `Ctrl-t` would turn it on.
    /// In batch mode, print the matching lines of the one file PATH names,
    /// then each new matching line as it comes, until SIGINT or SIGTERM.
    #[arg(short = 'f', long)]
    pub follow: bool,

    /// With `--emit lines`: keep the neighbor lines around each match, as
    /// hide mode shows them. On unless `--no-neighbors`.
    //
    // A no-op that says the default (#587), as `--warnings` does.
    #[arg(long)]
    pub neighbors: bool,

    /// With `--emit lines`: leave out the neighbor lines around each match,
    /// and the end lines of a code filter. The opposite of `--neighbors`, and
    /// wins over it.
    #[arg(long = "no-neighbors")]
    pub no_neighbors: bool,

    /// How many lead comment lines a code filter keeps above each code
    /// item: a count, or `all` (or -1) for the whole comment with its
    /// attributes (#783). Wins over `[view] comment_lines`; 0 by default.
    #[arg(
        long = "comment-lines",
        value_name = "N|all",
        allow_hyphen_values = true
    )]
    pub comment_lines: Option<crate::filter::CommentLines>,

    /// Ignore the views: read the raw lines of each file.
    ///
    /// Batch mode filters and emits the raw lines, not the first view of
    /// the file's `[[filetype]]` row. The TUI opens each file in raw.
    #[arg(long)]
    pub raw: bool,

    /// Show each file in the view NAME, not the first view of its cycle.
    ///
    /// NAME is a built-in view (raw, table, hex, image, quicklook) or a name
    /// in `[commands]`. In batch mode, a file that the view cannot show is
    /// skipped and counts as failed. In the TUI, `-` steps on through the
    /// rest of the file's cycle.
    #[arg(long, value_name = "NAME")]
    pub view: Option<String>,

    /// Read PATH, one file or `-`, as a file of type TYPE.
    ///
    /// TYPE is an extension (`json`), or a MIME type when it contains a `/`
    /// (`application/json`). It wins over the file's name and its first
    /// bytes, for the views, the colours, the code items and the delimiter
    /// of the table view. The hand-off keeps the file's own type.
    #[arg(long = "type", value_name = "TYPE")]
    pub given_type: Option<crate::given_type::GivenType>,

    /// In batch mode, stop at the first file that fails: a file that cannot
    /// be read, or whose view fails. The exit status is 2.
    ///
    /// Without it, the run reports each failed file on stderr, goes on to
    /// the next, and exits 2 at the end. Wins over `[batch] fail_fast`.
    #[arg(short = 'x', long)]
    pub fail_fast: bool,

    /// Go on past a failed file. The opposite of `--fail-fast`, and wins
    /// over it and over `[batch] fail_fast`.
    #[arg(long = "no-fail-fast")]
    pub no_fail_fast: bool,

    /// Enable a saved filter set at startup, as `NAME` for its `default`
    /// profile or `NAME:LIST` for the filters a comma-separated list of
    /// profiles and filter names turns on. Repeatable.
    ///
    /// The list starts with all filters of the set off, and its items apply
    /// from left to right: a profile turns on its members, a filter name
    /// turns on that filter, and `-` before an item turns its filters off
    /// (`+` before an item only marks it as one that turns on). `@all` is
    /// every filter of the set, and `@none` turns every filter off, so
    /// `+NAME:@none` clears the set. `+NAME:LIST` starts from the state the
    /// earlier `--set` flags gave the set instead, and for one set without
    /// `+`, the last `--set` wins. A filter with no `name` in its file can be
    /// reached only through a profile or `@all`.
    #[arg(short = 's', long = "set", value_name = "[+]NAME[:LIST]")]
    pub set: Vec<String>,

    /// Unlist a saved filter set at startup: no row in the filter pane and
    /// no effect on the view or on `--emit`. Repeatable.
    ///
    /// It wins over `listed` and `autoload` in `filters.toml`, so a run can
    /// use your usual sets without one of them. `--set` and `--unlist` on
    /// the same set are refused.
    #[arg(short = 'u', long = "unlist", value_name = "NAME")]
    pub unlist: Vec<String>,

    /// List a saved filter set at startup and leave it disabled: a header
    /// row in the filter pane, and no effect on the view or on `--emit`
    /// until you turn it on. Repeatable.
    ///
    /// It wins over `listed` and `autoload` in `filters.toml`, and applies
    /// after `--clear`. `--set` on the same set wins, as an enabled set is
    /// also listed; `--list` and `--unlist` on the same set are refused.
    #[arg(short = 'l', long = "list", value_name = "NAME")]
    pub list: Vec<String>,

    /// Unlist every saved filter set at startup, before `--set` and
    /// `--list`: only the sets they name are listed. It wins over `listed`
    /// and `autoload` in `filters.toml`, so a run starts from no sets and
    /// adds what it wants.
    //
    // `env =` works here, unlike for `--warnings`: there is no file rung
    // under it, so a value of `false` only has to mean "not given" (#533).
    #[arg(long, env = "RECON_CLEAR", hide_env_values = true)]
    pub clear: bool,

    /// Start in hide mode: only matching lines and files. Batch mode hides
    /// unless `--no-hide`, so there it changes nothing.
    // Accepted in batch mode so scripts that pass it keep working (#511).
    #[arg(long)]
    pub hide: bool,

    /// Do not hide. In batch mode, `--emit files` writes every readable
    /// input and `--emit lines` every line, as if no filter were on, so you
    /// can see what a run reads. The filters are still loaded and checked.
    /// The TUI starts in dim mode anyway, so there it changes nothing.
    #[arg(long = "no-hide", conflicts_with = "hide")]
    pub no_hide: bool,

    /// Panes to hide at startup, comma-separated: `explorer`, `view`,
    /// `filters`. Replaces `[layout] hide_panes` in `config.toml`. At least
    /// one pane stays shown.
    //
    // Not `--hide`: that is hide mode for lines, and it keeps its name
    // (#300). `Option` for the usual reason — `None` lets the file layer
    // fill the hole, where an empty `Vec` could not say "not given".
    #[arg(
        long = "hide-pane",
        value_name = "PANES",
        value_delimiter = ',',
        value_enum
    )]
    pub hide_pane: Option<Vec<crate::panes::Pane>>,

    /// Suppress the summary line on stderr; warnings still print.
    ///
    /// `--no-warnings` is the switch that hides those. The two are
    /// independent and may be given together.
    #[arg(short = 'q', long)]
    pub quiet: bool,

    /// Show startup warnings (keymap, views). On unless something turns them off.
    ///
    /// A warning says that recon did what your `config.toml` asked and
    /// something else paid for it — an action lost a key you did not mention.
    /// Every one of them can be answered by a `[keymap]` line, which is why
    /// they keep asking until you write it. This never hides an *error*: a
    /// `[keymap]` recon cannot obey always stops it.
    ///
    /// Distinct from `--quiet`, which suppresses the `--emit` summary line
    /// and leaves warnings alone.
    ///
    /// Takes no value: `--no-warnings` is the way to turn them off for a run.
    /// `RECON_WARNINGS=true|false` sets them in the environment, below both
    /// flags and above `config.toml`.
    //
    // A plain flag (#365). It took an optional value, so `recon --warnings
    // app.log` read the path as that value and refused it. `--no-warnings` is
    // the way to say "off" on the command line, which is all the value added.
    //
    // No `env =`: clap ties a variable to the flag's own value, and a flag
    // that takes none cannot say "false". `RECON_WARNINGS` is read into
    // `warnings_setting` by `load` instead, one rung above the file.
    #[arg(short = 'w', long)]
    pub warnings: bool,

    /// `RECON_WARNINGS`, else the file's top-level `warnings`: the answer
    /// when neither flag is given. `None` is unset — `warnings()` resolves
    /// it. `#[arg(skip)]` because `load` fills it; see `warnings` above.
    #[arg(skip)]
    pub warnings_setting: Option<bool>,

    /// Hide the startup warnings for this run. The opposite of `--warnings`.
    ///
    /// Wins over `--warnings` and over `RECON_WARNINGS` when both are given.
    //
    // Not `conflicts_with = "warnings"`: an alias or a script that adds
    // `--warnings` must not stop a run that also asks for silence.
    #[arg(long = "no-warnings")]
    pub no_warnings: bool,

    /// A file for the log. Falls back to `[log] file` in `config.toml`. With
    /// neither, the TUI writes to `~/.local/state/recon/recon.log` when
    /// `RUST_LOG` is set, and batch mode writes to stderr.
    //
    // `env = "RECON_LOG"`: the variable that named the file before #500
    // is now the rung between the flag and the file, with no merge code.
    #[arg(
        long = "log-file",
        env = "RECON_LOG",
        hide_env_values = true,
        value_name = "PATH"
    )]
    pub log_file: Option<PathBuf>,

    /// One config file that is the whole config path: recon reads only
    /// this file, and no file in the config directory.
    //
    // #537, and #691: before #730, `filters.toml` and the set files in the
    // config directory were still read, so a small test config could not
    // stand alone.
    #[arg(
        short = 'c',
        long = "config",
        env = "RECON_CONFIG",
        hide_env_values = true,
        value_name = "PATH"
    )]
    pub config_file: Option<PathBuf>,

    /// `[log] max_mb` in `config.toml` (#500), or `None` for the default.
    /// No flag, for the reason `filter_palette` gives.
    #[arg(skip)]
    pub log_max_mb: Option<u64>,

    /// `[log] files` in `config.toml` (#500), or `None` for the default.
    #[arg(skip)]
    pub log_files: Option<u32>,

    /// `[terminal] status` in `config.toml` (#638), or `None` for `auto`.
    /// No flag, for the reason `filter_palette` gives.
    #[arg(skip)]
    pub terminal_status: Option<crate::program_status::Setting>,
}

/// The `--theme` long help: the short help's two sentences, then the bundled
/// names — which are data, not prose, so they are read from the bundle rather
/// than copied into a doc comment that would drift from it.
fn theme_long_help() -> String {
    let names = syntax::bundled_names().collect::<Vec<_>>().join(", ");
    format!(
        "Colours for the file view's syntax colouring: a bundled theme name, a \
         path to a `.tmTheme` file, or `none` to turn colouring off.\n\n\
         Falls back to `[syntax] theme` in `config.toml`, then to `{default}`, \
         which uses your terminal's own palette.\n\n\
         Bundled themes: {names}.",
        default = syntax::DEFAULT_THEME,
    )
}

/// What `--print-keymap` prints.
#[derive(clap::ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrintKeymap {
    /// The keymap in force, `config.toml` folded in. The bare flag.
    Effective,
    /// recon's built-in table, whatever `config.toml` says.
    Defaults,
}

/// The log target of every record of the load (#628): `config.toml`, the
/// set files, the pack merge and the keymap. `RUST_LOG=recon::config=debug`
/// logs how recon built its configuration and nothing else. It is this
/// module's own path, so the records here need no `target:`.
pub const LOAD_LOG: &str = "recon::config";

/// The variable that holds the model's API key when `[model]` names none:
/// the key for providers that need one, `Anthropic` and some clouds that
/// speak the `OpenAI` protocol. A local server needs none.
pub const DEFAULT_API_KEY_ENV: &str = "RECON_LLM_API_KEY";

/// The `RECON_*` variables, by name, for the start-up log and
/// `--print-startup` (#628). Lossy, so a variable that is not UTF-8 is
/// still shown and never stops recon. The value of `key_env`, the API key,
/// is masked (#734): a report or a log pasted for help must not give the
/// key away.
#[must_use]
pub fn recon_env(key_env: &str) -> std::collections::BTreeMap<String, String> {
    recon_vars(std::env::vars_os(), key_env)
}

/// [`recon_env`] over `vars`, not the process environment.
fn recon_vars(
    vars: impl IntoIterator<Item = (std::ffi::OsString, std::ffi::OsString)>,
    key_env: &str,
) -> std::collections::BTreeMap<String, String> {
    vars.into_iter()
        .map(|(name, value)| {
            let name = name.to_string_lossy().into_owned();
            let value = value.to_string_lossy();
            let value = if name == key_env {
                masked(&value)
            } else {
                value.into_owned()
            };
            (name, value)
        })
        .filter(|(name, _)| name.starts_with("RECON_"))
        .collect()
}

/// `value` with all but its last 4 characters hidden, so that the user can
/// tell which key is set. A value of fewer than 12 characters shows none:
/// its last 4 would be too much of it.
fn masked(value: &str) -> String {
    let count = value.chars().count();
    if count < 12 {
        return "****".to_string();
    }
    let tail: String = value.chars().skip(count - 4).collect();
    format!("****{tail}")
}

/// What `--print-startup` lists (#628).
#[derive(clap::ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrintStartup {
    /// What the files add or change. The bare flag.
    Changes,
    /// That, and every built-in view and key.
    All,
}

/// The `[keymap]` lines of every config file on the path (#730), merged
/// line by line with the first file winning, and the file each line came
/// from, so that an error names that file.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Overlay {
    pub keymap: crate::keymap::config::KeymapConfig,
    /// By action or alias name, as in `keymap.bindings`.
    pub sources: BTreeMap<String, PathBuf>,
}

impl Overlay {
    /// `err` naming the config file that holds its `[keymap]` line, when
    /// the error is about one line; else it is left as it is.
    #[must_use]
    pub fn in_its_file(&self, err: ConfigError) -> ConfigError {
        let line = match &err {
            ConfigError::UnknownAction { name, .. } => name,
            ConfigError::BadKeyLabel { action, .. } => action,
            _ => return err,
        };
        match self.sources.get(line).cloned() {
            Some(file) => err.in_file(Some(file)),
            None => err,
        }
    }
}

/// The config file's contents, as parsed.
///
/// `Deserialize` only. Nothing serializes this — the file is hand-edited and
/// recon never writes it.
#[derive(Deserialize, Debug, Default, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct FileConfig {
    /// Top-level `background = "dark" | "light"` (#231). Top-level rather
    /// than under `[filters]` because it governs more than the palette: the
    /// dim grey too, and whatever else a light page will want to know.
    pub background: Option<crate::filter::Background>,
    /// `[editor]`. Absent when the file does not mention editors at all, which
    /// is different from present-but-empty only in that neither sets anything —
    /// both leave the ladder to the layers below.
    pub editor: Option<EditorConfig>,
    #[serde(default)]
    pub clipboard: Option<ClipboardConfig>,
    /// `[model]` (#692): the LLM server recon asks for a pattern. File-only,
    /// like the table itself — see `Config::model`.
    #[serde(default)]
    pub model: Option<ModelConfig>,
    /// `[filters]`. Same absent-vs-empty reasoning as `editor`.
    pub filters: Option<FiltersConfig>,
    /// `[syntax]`. Same again.
    pub syntax: Option<SyntaxConfig>,
    /// `[view]`. Same again.
    pub view: Option<ViewConfig>,
    /// `[layout]`. Same again.
    pub layout: Option<LayoutConfig>,
    /// `[stdin]`. Same again.
    pub stdin: Option<StdinConfig>,
    /// `[batch]`. Same again.
    pub batch: Option<BatchConfig>,
    /// `[spool]`. Same again.
    pub spool: Option<SpoolConfig>,
    /// `[index]`. Same again.
    pub index: Option<IndexConfig>,
    /// `[keymap]`. Same again. Handed to `Keymap::new` rather than
    /// merged key by key here: a rebind either names a real action and a
    /// parseable key, or the whole file is refused — there is no per-key
    /// "hole" for a lower layer to fill, unlike `editor` or `syntax`.
    pub keymap: Option<crate::keymap::config::KeymapConfig>,
    /// Top-level `warnings = true | false`. Beside `background` and not under
    /// `[keymap]`: that table's keys are action names, so a setting there
    /// would be read as an action called "warnings" and refused.
    pub warnings: Option<bool>,
    /// `[[filetype]]`: the view cycle for each file type (#455). The first
    /// row that matches a file wins, and the user's rows go before the
    /// built-in ones.
    pub filetype: Option<Vec<crate::views::FileType>>,
    /// `[commands]`: the command views a `[[filetype]]` row can name
    /// (#457).
    pub commands: Option<crate::views::command::Commands>,
    /// `[aliases]`: palette commands that run a chain of command lines
    /// (#557).
    pub aliases: Option<BTreeMap<String, String>>,
    /// `[filter_dirs]`: which set files of a filter directory recon reads
    /// (#603).
    pub filter_dirs: Option<crate::filtersets::DirLists>,
    /// `[log]`: the log file and its size (#500, #504). Same absent-vs-empty
    /// reasoning as `editor`.
    pub log: Option<LogConfig>,
    /// `[terminal]`: what recon tells the terminal (#638). Same again.
    pub terminal: Option<TerminalConfig>,
}

/// The `[terminal]` table.
#[derive(Deserialize, Debug, Default, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TerminalConfig {
    /// Whether recon reports its status to the terminal. See
    /// [`Config::terminal_status`].
    pub status: Option<crate::program_status::Setting>,
}

/// The `[log]` table.
///
/// Non-zero sizes, so that `max_mb = 0` or `files = "two"` is a parse error
/// that names the line, as each other setting is (#504). A log file that
/// recon cannot *open* stays a warning: see `choose_log_target`.
#[derive(Deserialize, Debug, Default, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct LogConfig {
    /// The log file. See [`Config::log_file`].
    pub file: Option<PathBuf>,
    /// The size of one log file, in megabytes.
    pub max_mb: Option<std::num::NonZeroU64>,
    /// How many log files to keep, with the live one.
    pub files: Option<std::num::NonZeroU32>,
}

/// The `[view]` table: how the file view moves.
#[derive(Deserialize, Debug, Default, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ViewConfig {
    /// See [`Config::center_jumps`].
    pub center_jumps: Option<bool>,
    /// See [`Config::code_item`].
    pub code_item: Option<bool>,
    /// See [`Config::comment_lines`].
    pub comment_lines: Option<crate::filter::CommentLines>,
    /// See [`Config::minimap`].
    pub minimap: Option<bool>,
    /// See [`Config::scrollbar`].
    pub scrollbar: Option<bool>,
    /// See [`Config::icons`].
    pub icons: Option<crate::filetype::Setting>,
}

/// The `[layout]` table: which panes are on the screen (#300).
#[derive(Deserialize, Debug, Default, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct LayoutConfig {
    /// See [`Config::hide_pane`]. The names are `explorer`, `view` and
    /// `filters`; anything else is a parse error that names the line.
    pub hide_panes: Option<Vec<crate::panes::Pane>>,
}

/// The `[stdin]` table: the file `-` is copied into in the TUI (#517).
#[derive(Deserialize, Debug, Default, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct StdinConfig {
    /// See [`Config::delete_stdin_temp_file`].
    pub delete_temp_file: Option<bool>,
}

/// The `[batch]` table: how a batch run takes a failed file (#651).
#[derive(Deserialize, Debug, Default, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct BatchConfig {
    /// See [`Config::fail_fast`].
    pub fail_fast: Option<bool>,
}

/// The `[index]` table: the project index (#741).
#[derive(Deserialize, Debug, Default, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct IndexConfig {
    /// See [`Config::index_auto`].
    pub auto: Option<bool>,
}

/// The `[spool]` table: where a command view's large output goes (#573).
#[derive(Deserialize, Debug, Default, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SpoolConfig {
    /// See [`Config::spool_dir`].
    pub dir: Option<PathBuf>,
}

/// The `[syntax]` table.
#[derive(Deserialize, Debug, Default, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SyntaxConfig {
    /// The colours the file view paints code with — see [`Config::theme`]
    /// for the accepted spellings. Written as a string in the file; parsed
    /// here for the same reason the palette is, so that a typo names the
    /// file and the line rather than surfacing at the first `.rs` opened.
    #[serde(default, deserialize_with = "theme_spelling")]
    pub theme: Option<syntax::Theme>,
}

/// Parse a theme spelling, with `syntax::Theme`'s own error as the message —
/// it lists the bundled names, which is the fix for most typos.
///
/// `default` alongside `deserialize_with`, as for `non_empty_palette`.
fn theme_spelling<'de, D>(deserializer: D) -> Result<Option<syntax::Theme>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error;

    let Some(spelling) = Option::<String>::deserialize(deserializer)? else {
        return Ok(None);
    };
    spelling.parse().map(Some).map_err(D::Error::custom)
}

/// The `[filters]` table.
#[derive(Deserialize, Debug, Default, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct FiltersConfig {
    /// The colours successive filters take, replacing the built-in palette
    /// **wholesale** rather than slot by slot.
    ///
    /// Whole-list replacement because the list's *length* is a setting too: it
    /// decides when colours start repeating. A per-slot merge could not express
    /// "give me three colours and cycle them", and would leave a user who
    /// overrode two entries still guessing what the other four were.
    ///
    /// Each entry is written as a *string*, in one of three forms: a colour
    /// name (`red`, `bright-white`), a hex triple (`#00FF00`), or a 256-colour
    /// index (`'220'`). The index has to be quoted — bare `220` is a TOML
    /// integer, and this list is of strings.
    ///
    /// `Color` rather than `String` because a config file's job is to fail at
    /// *parse* time: storing the spellings would push "that isn't a colour"
    /// past startup and into the first filter the user adds. See
    /// `non_empty_palette`, which does the conversion and owns the message.
    #[serde(default, deserialize_with = "non_empty_palette")]
    pub palette: Option<Vec<Color>>,
    /// How many steps an advanced filter may take on one line before the
    /// line counts as no match (#474). A step count, not a clock, so a line
    /// gives the same answer on every machine. Non-zero: Oniguruma reads 0
    /// as no limit, which is what the setting exists to prevent.
    pub advanced_step_limit: Option<std::num::NonZeroU32>,
}

/// The colour names `Color::from_str` accepts, for the error message. Kept
/// here rather than derived because ratatui offers no way to enumerate them,
/// and a message that lists nothing is the problem this exists to fix.
///
/// `bright-` is accepted as a synonym for `light-`, and spaces, dashes and
/// underscores are all ignored, so `light red`, `light-red` and `lightred` are
/// one name. Naming any of these is a *theme-dependent* choice — see
/// `filter::DEFAULT_PALETTE` for why recon's own defaults do not.
const COLOUR_NAMES: &str = "black, red, green, yellow, blue, magenta, cyan, \
     gray, dark-gray, light-red, light-green, light-yellow, light-blue, \
     light-magenta, light-cyan, white";

/// Parse the palette, refusing an empty list and explaining a bad colour.
///
/// **Empty.** `palette = []` is the one value the renderer cannot use: filter
/// colours are picked by `index % palette.len()`, so an empty palette divides
/// by zero on the *first* filter the user adds — well after startup, with a
/// file already open and nothing on screen to connect the crash to a config
/// file. Failing here means the message names the file and recon never starts.
///
/// **Unparseable.** Entries arrive as `String` and go through
/// `Color::from_str` here rather than via ratatui's own `Deserialize`,
/// purely for the error message: ratatui's is "Failed to parse Colors", which
/// never says what a *good* value looks like. In a file the user hand-edits,
/// that is the whole difference between fixing the typo and going to read
/// ratatui's source. The accepted forms are identical either way.
///
/// `default` alongside `deserialize_with` because the latter would otherwise
/// make the key mandatory, which is the opposite of what an `Option` says.
fn non_empty_palette<'de, D>(deserializer: D) -> Result<Option<Vec<Color>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error;

    let Some(spellings) = Option::<Vec<String>>::deserialize(deserializer)? else {
        return Ok(None);
    };

    if spellings.is_empty() {
        return Err(D::Error::custom(
            "[filters] palette needs at least one colour; omit the key entirely \
             to use recon's built-in palette",
        ));
    }

    spellings
        .iter()
        .map(|spelling| parse_colour(spelling).map_err(D::Error::custom))
        .collect::<Result<Vec<_>, _>>()
        .map(Some)
}

/// Parse one colour spelling, with a message that says what a good value
/// looks like. Shared with `filtersets`, so a `colour` on a filter and an
/// entry in `[filters] palette` accept the same forms and fail the same way.
pub(crate) fn parse_colour(spelling: &str) -> Result<Color, String> {
    use std::str::FromStr;

    Color::from_str(spelling).map_err(|_| {
        format!(
            "{spelling:?} is not a colour. Use a name ({COLOUR_NAMES}), \
             a hex triple (#RRGGBB), or a 256-colour index as a string \
             (\"0-255\", e.g. \"220\")"
        )
    })
}

/// The `[clipboard]` table (#67): the command `y` pipes a selection to.
#[derive(Deserialize, Debug, Default, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ClipboardConfig {
    pub command: Option<String>,
}

/// The `[model]` table (#692): the LLM server recon asks for a pattern.
///
/// File-only: no flag and no `RECON_` variable of its own — the API key
/// arrives in the environment variable `api_key_env` names, read when a
/// request is about to be sent. `base_url` is required: a table that names
/// a server without saying which is a mistake worth a parse error, not a
/// silent default to localhost.
#[derive(Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ModelConfig {
    /// The wire protocol: `"openai"` (the default) or `"anthropic"`,
    /// case-insensitive. Anything else is refused at parse time.
    #[serde(default, deserialize_with = "protocol_spelling")]
    pub protocol: Option<String>,
    /// The server's base URL, e.g. `"http://localhost:8000/v1"`.
    pub base_url: String,
    /// The model id to ask for. Absent or empty: the server's first listed
    /// model — a hardcoded id goes stale when the server's model changes.
    pub model: Option<String>,
    /// The request timeout in seconds; 300 when absent. Non-zero: a zero
    /// timeout is refused at parse time, as `[filters]` does for its step
    /// limit (#474).
    pub timeout_s: Option<std::num::NonZeroU64>,
    /// The environment variable holding the API key; `RECON_LLM_API_KEY`
    /// when absent. The key itself is never in the file.
    pub api_key_env: Option<String>,
}

/// Parse a protocol spelling against the two protocols recon speaks,
/// case-insensitively. Anything else is a parse error naming the two — the
/// same shape as `theme_spelling`: a typo names the file and the line, not
/// the first request that fails.
fn protocol_spelling<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error;

    let Some(spelling) = Option::<String>::deserialize(deserializer)? else {
        return Ok(None);
    };
    if spelling.eq_ignore_ascii_case("openai") || spelling.eq_ignore_ascii_case("anthropic") {
        return Ok(Some(spelling));
    }
    Err(D::Error::custom(format!(
        "protocol {spelling:?} is not one recon speaks — the protocols are \"openai\" and \"anthropic\""
    )))
}

/// The `[editor]` table.
///
/// One key per binding, because `O` and `o` answer genuinely different
/// questions and a user may well want `-n` on one of them. `file` is optional
/// even so: leaving it out derives it from `project`, which is the case one
/// line of config is meant to cover.
#[derive(Deserialize, Debug, Default, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct EditorConfig {
    /// The template `O` runs.
    pub project: Option<String>,
    /// The template `o` runs for a text file with no hand-off (#456).
    pub file: Option<String>,
}

/// What `--follow` with a directory is told (#493), here and in batch mode.
pub(crate) const FOLLOW_NEEDS_ONE_FILE: &str = "--follow needs one file, not a directory";

/// `value`, or the first of `errors`: a loader that collects its errors
/// (#630), as one that stops at the first would return it.
pub(crate) fn first_error<T, E>(value: T, errors: Vec<E>) -> Result<T, E> {
    errors.into_iter().next().map_or(Ok(value), Err)
}

/// Why a config file could not be turned into a [`FileConfig`].
///
/// Both variants carry the path. An error that says "invalid config" without
/// saying *which file* is nearly useless when `$XDG_CONFIG_HOME` is in play
/// and the user is not sure which of two files recon actually found.
#[derive(Debug)]
pub enum ConfigError {
    /// The file exists but could not be read — permissions, or a directory
    /// where a file was expected. A missing file is not an error and never
    /// reaches here.
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    /// The file was read but is not valid TOML, or holds a key the schema
    /// does not define.
    Parse {
        path: PathBuf,
        source: toml::de::Error,
    },
    /// `--line-numbers` without `--emit lines`. Refused rather than ignored:
    /// a script that meant `lines` should find out (#143).
    LineNumbersNeedLines,
    /// `--follow` with an `--emit` other than `lines` (#493).
    FollowNeedsLines,
    /// `--raw` with a `--view` other than `raw` (#651): two views.
    RawWithView(String),
    /// `--view` naming no view (#651). `known` is every view, for the
    /// message.
    UnknownView { name: String, known: Vec<String> },
    /// `--view` naming a view with no lines, such as `image`, in batch
    /// mode (#651): there is nothing to filter.
    ViewWithoutLines(String),
    /// `--view`, not `raw`, on a batch run that reads the raw lines
    /// (#651): the flag that reads them.
    ViewOnRawRun(&'static str),
    /// `--follow` with a directory: follow mode follows one file (#493).
    FollowNeedsOneFile,
    /// `--type` with a directory or `--files-from` (#518): one type is for
    /// one file.
    TypeNeedsOneFile,
    /// `-` as `PATH` with an `--emit` other than `lines` (#517). `files`
    /// is told of `--files-from -`, which is what `-` meant before.
    DashNeedsLines,
    /// `-` as `PATH` with the keyboard on stdin (#517): the read would wait
    /// for Ctrl-D.
    DashNeedsAPipe,
    /// `--files-from -` in the TUI with the keyboard on stdin (#519): the
    /// list and the keys would both read it.
    FilesFromDashNeedsAPipe,
    /// `--set` naming a set `filters.toml` does not define (#143). `known`
    /// is every set it does define, for the message.
    UnknownSet { name: String, known: Vec<String> },
    /// An item of `--set SET:LIST` that is neither a profile of `set` nor
    /// one of its named filters (#143, #441). `profiles` and `filters` are
    /// what it does define, for the message.
    UnknownSetItem {
        set: String,
        name: String,
        profiles: Vec<String>,
        filters: Vec<String>,
    },
    /// `--unlist` and `flag` — `--set` (#283) or `--list` (#545) — naming
    /// the same set: one asks for it listed, the other for it gone, and
    /// neither wins silently.
    ConflictsWithUnlist { flag: &'static str, name: String },
    /// A `--demo` or `--list-demos` start beside a flag that cannot stand
    /// beside it (#674). Refused rather than dropped: a flag that would have
    /// meant something is named, with the reason it cannot mean it here.
    TourWith {
        asked: &'static str,
        flag: &'static str,
        why: &'static str,
    },
    /// `--demo` naming no tour this build ships (#674). `known` is every
    /// tour it does ship, for the message.
    UnknownTour { name: String, known: Vec<String> },
    /// `--hide-pane` or `[layout] hide_panes` naming all three panes (#300).
    /// Refused rather than corrected: a window with no pane has nothing to
    /// press, and quietly showing one would ignore what was asked.
    AllPanesHidden,
    /// `RECON_WARNINGS` set to something other than `true` or `false`.
    BadWarningsVar(String),
    /// An `[aliases]` entry the palette cannot run (#557). `problem` says
    /// why, for the message.
    BadAlias { name: String, problem: String },
    /// `[keymap]` naming an action that does not exist. `known` is every name
    /// that does: the message gives the nearest of them (#385), since a typo
    /// is the common case and the whole list is about 93 names.
    ///
    /// `path`, here and in the two variants below, is the config file, for
    /// the message (#385). `None` from `Keymap::new`, which cannot know it;
    /// `keymap::config::build` fills it in.
    UnknownAction {
        name: String,
        known: Vec<String>,
        path: Option<PathBuf>,
    },
    /// `[keymap]` giving a key spelling that cannot be parsed. Carries the
    /// action so the message names the line, not just the spelling.
    BadKeyLabel {
        action: String,
        label: String,
        path: Option<PathBuf>,
    },
    /// `[keymap]` asking for something recon cannot do: two lines claiming one
    /// key, or a pane line the global scope would always answer first. Carries
    /// every fault rather than the first, so one run is enough to correct the
    /// file.
    Inconsistent {
        problems: Vec<String>,
        path: Option<PathBuf>,
    },
}

impl ConfigError {
    /// The same error, naming `path` as the file it came from, when it is
    /// one of the `[keymap]` errors that carry one.
    #[must_use]
    pub(crate) fn in_file(mut self, file: Option<PathBuf>) -> Self {
        if let Self::UnknownAction { path, .. }
        | Self::BadKeyLabel { path, .. }
        | Self::Inconsistent { path, .. } = &mut self
        {
            *path = file;
        }
        self
    }
}

/// How a `[keymap]` error names the config file: its path, or the file name
/// alone when there is no config home to find it in.
fn config_file_name(path: Option<&PathBuf>) -> String {
    path.map_or_else(
        || "config.toml".to_string(),
        |path| path.display().to_string(),
    )
}

/// Up to three of `known` nearest to `name`, nearest first (#385): the ones
/// within three edits, or when there are none, the same action in another
/// scope — `view.up` for `global.up`. Empty when nothing is near; a far
/// guess is worse than none.
pub(crate) fn nearest<'a>(name: &str, known: &'a [String]) -> Vec<&'a str> {
    let action = |full: &str| full.rsplit('.').next().unwrap_or(full).to_string();
    let wanted = action(name);
    let scored = known
        .iter()
        .map(|candidate| (edit_distance(name, candidate), candidate.as_str()));
    let mut near: Vec<(usize, &str)> = scored
        .clone()
        .filter(|&(distance, _)| distance <= 3)
        .collect();
    if near.is_empty() {
        near = scored
            .filter(|&(_, candidate)| action(candidate) == wanted)
            .collect();
    }
    near.sort_unstable();
    near.into_iter()
        .take(3)
        .map(|(_, candidate)| candidate)
        .collect()
}

/// Levenshtein distance over characters, with one row of memory.
fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = (above + 1)
                .min(row[j] + 1)
                .min(diagonal + usize::from(ca != *cb));
            diagonal = above;
        }
    }
    row[b.len()]
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Read { path, source } => {
                write!(f, "could not read config file {}: {source}", path.display())
            }
            // On its own line: `toml`'s error renders as a multi-line snippet
            // with a caret under the offending span, which is the most useful
            // part of the message and reads badly jammed after a colon.
            Self::Parse { path, source } => {
                write!(f, "invalid config file {}\n{source}", path.display())
            }
            Self::LineNumbersNeedLines => write!(f, "--line-numbers applies to --emit lines"),
            Self::FollowNeedsLines => write!(f, "--follow applies to --emit lines"),
            Self::RawWithView(view) => write!(f, "--raw cannot be used with --view {view}"),
            Self::UnknownView { name, known } => {
                write!(
                    f,
                    "unknown view {name:?}; the views are: {}",
                    known.join(", ")
                )
            }
            Self::ViewWithoutLines(view) => {
                write!(f, "--view {view} shows no lines, which batch mode needs")
            }
            Self::ViewOnRawRun(run) => {
                write!(
                    f,
                    "--view does not apply to {run}, which reads the raw lines"
                )
            }
            Self::FollowNeedsOneFile => write!(f, "{FOLLOW_NEEDS_ONE_FILE}"),
            Self::TypeNeedsOneFile => write!(
                f,
                "--type needs one file, or -, not a directory or --files-from"
            ),
            Self::TourWith { asked, flag, why } => {
                write!(f, "{asked} cannot be used with {flag}: {why}")
            }
            Self::UnknownTour { name, known } => {
                if known.is_empty() {
                    write!(f, "unknown tour {name:?}; this build ships no tours")
                } else {
                    write!(
                        f,
                        "unknown tour {name:?}; this build ships: {}",
                        known_list(known)
                    )
                }
            }
            Self::DashNeedsLines => write!(
                f,
                "- is lines and applies to --emit lines; for a list of files, use --files-from -"
            ),
            Self::DashNeedsAPipe => write!(f, "- reads stdin, but stdin is a terminal"),
            Self::FilesFromDashNeedsAPipe => {
                write!(f, "--files-from - reads stdin, but stdin is a terminal")
            }
            // The built-in set is listed apart: it is among the known names
            // — `--set code` is accepted (#220) — but no set file
            // defines it, and the message says what the set files define.
            // Not "filters.toml": the sets can come from any set file (#309).
            Self::UnknownSet { name, known } => {
                let (builtin, file): (Vec<String>, Vec<String>) = known
                    .iter()
                    .cloned()
                    .partition(|set| crate::filter::is_builtin_name(set));
                write!(
                    f,
                    "unknown set {name:?}; the set files define: {}",
                    known_list(&file)
                )?;
                if !builtin.is_empty() {
                    write!(f, "; built in: {}", builtin.join(", "))?;
                }
                crate::filter::write_retired_hint(f, name)
            }
            Self::UnknownSetItem {
                set,
                name,
                profiles,
                filters,
            } => write!(
                f,
                "{name:?} is not a profile or a named filter of set {set:?}; \
                 profiles: {}; named filters: {}",
                known_list(profiles),
                known_list(filters)
            ),
            Self::AllPanesHidden => write!(
                f,
                "--hide-pane or [layout] hide_panes hides every pane; at least one must stay shown"
            ),
            Self::BadAlias { name, problem } => {
                write!(f, "[aliases] `{name}`: {problem}")
            }
            Self::BadWarningsVar(value) => {
                write!(f, "{WARNINGS_VAR} must be true or false, not {value:?}")
            }
            Self::ConflictsWithUnlist { flag, name } => {
                write!(f, "{flag} and --unlist both name the set {name:?}")
            }
            Self::UnknownAction { name, known, path } => {
                write!(
                    f,
                    "unknown action {name:?} in [keymap] of {}; ",
                    config_file_name(path.as_ref())
                )?;
                let near = nearest(name, known);
                if !near.is_empty() {
                    let quoted: Vec<String> = near.iter().map(|name| format!("{name:?}")).collect();
                    write!(f, "did you mean {}? ", quoted.join(" or "))?;
                }
                write!(f, "recon --print-keymap lists every action")
            }
            Self::BadKeyLabel {
                action,
                label,
                path,
            } => write!(
                f,
                "cannot read the key {label:?} bound to {action:?} in [keymap] of {}",
                config_file_name(path.as_ref())
            ),
            // Each fault on its own line, for the reason `Parse` renders
            // multi-line: a list jammed after a colon is unreadable, and this
            // is deliberately a list.
            Self::Inconsistent { problems, path } => {
                let file = config_file_name(path.as_ref());
                writeln!(f, "[keymap] in {file} cannot be used as written:")?;
                for problem in problems {
                    writeln!(f, "  {problem}")?;
                }
                write!(f, "Correct {file} and start recon again.")
            }
        }
    }
}

/// Deliberately no `source()`. [`fmt::Display`] already renders the underlying
/// error, and `color_eyre` prints the chain as well as the message — reporting
/// it in both places would show the same TOML snippet twice on a screen the
/// user is reading in a hurry.
impl std::error::Error for ConfigError {}

/// A list of names for an error message, or `none` for an empty one —
/// "defines: " followed by nothing reads as a truncated message.
fn known_list(known: &[String]) -> String {
    if known.is_empty() {
        "none".to_string()
    } else {
        known.join(", ")
    }
}

/// Resolve the config file's path from the two environment variables that
/// decide it.
///
/// Taking the environment as arguments rather than reading it is what keeps
/// this testable: `std::env::set_var` is process-global and `unsafe` in edition
/// 2024, and this repo's tests run in parallel. See the spec's "Testing
/// precedence" for the rule and for what to do when a test genuinely must set a
/// real variable.
fn config_path_from(xdg_config_home: Option<&str>, home: Option<&str>) -> Option<PathBuf> {
    Some(config_home_from(xdg_config_home, home)?.join(CONFIG_FILE))
}

/// The directory recon's files live in — `config.toml` and, beside it,
/// `filters.toml` — or `None` when neither variable names a home. The one
/// resolver, so the two files cannot end up in different places.
pub(crate) fn config_home_from(
    xdg_config_home: Option<&str>,
    home: Option<&str>,
) -> Option<PathBuf> {
    recon_dir_from(xdg_config_home, home, ".config")
}

/// recon's directory under an XDG base directory: `$XDG_…_HOME/recon`, else
/// `$HOME/<fallback>/recon`. Shared by the config home and the log's state
/// home (#500), so the two follow one rule.
pub(crate) fn recon_dir_from(
    xdg_home: Option<&str>,
    home: Option<&str>,
    fallback: &str,
) -> Option<PathBuf> {
    let base = xdg_home
        .filter(|dir| !dir.is_empty())
        .map(Path::new)
        // The XDG base directory specification requires an absolute path and
        // says a relative one is invalid and must be ignored. Resolving it
        // instead would make the config recon loads depend on the directory
        // the shell happened to launch it from.
        .filter(|dir| dir.is_absolute())
        .map(Path::to_path_buf)
        .or_else(|| {
            home.filter(|dir| !dir.is_empty())
                .map(|dir| Path::new(dir).join(fallback))
        })?;

    Some(base.join(CONFIG_DIR))
}

/// `path` with a leading `~` or `~/` made `home` (#505), as a shell does.
/// Each path setting goes through here, so that each one reads `~` the same
/// way.
///
/// Only that: not `~user/`, which needs the password database, and not
/// `$HOME`, which a path in TOML can mean literally. With no `home`, the
/// path stays as written. `home` is an argument for the reason
/// `config_home_from` gives.
#[must_use]
pub fn expand_tilde(path: &Path, home: Option<&str>) -> PathBuf {
    let home = home.filter(|dir| !dir.is_empty());
    match (home, path.strip_prefix("~")) {
        (Some(home), Ok(rest)) if rest.as_os_str().is_empty() => PathBuf::from(home),
        (Some(home), Ok(rest)) => Path::new(home).join(rest),
        _ => path.to_path_buf(),
    }
}

/// Where recon looks for `config.toml`, or `None` when the environment names
/// no home to look in.
#[must_use]
pub fn config_path() -> Option<PathBuf> {
    config_path_from(
        std::env::var("XDG_CONFIG_HOME").ok().as_deref(),
        std::env::var("HOME").ok().as_deref(),
    )
}

/// Read and parse one config file. A file that is not there yields defaults.
fn load_from(path: &Path) -> Result<FileConfig, ConfigError> {
    match parse_file(path) {
        // Having written no config file is the overwhelmingly common case and
        // is not a failure — recon runs on compiled-in defaults. Only this one
        // `io::ErrorKind` is forgiven; a permission error or a directory in
        // the file's place is a real problem and is reported as one.
        Err(ConfigError::Read { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => {
            Ok(FileConfig::default())
        }
        result => result,
    }
}

/// Read and parse one config file. Any read error is an error, a file that
/// is not there too.
fn parse_file(path: &Path) -> Result<FileConfig, ConfigError> {
    let text = std::fs::read_to_string(path).map_err(|source| ConfigError::Read {
        path: path.to_path_buf(),
        source,
    })?;
    toml::from_str(&text).map_err(|source| ConfigError::Parse {
        path: path.to_path_buf(),
        source,
    })
}

/// The file layer from the file `-c` names (#537). Unlike [`load_from`], a
/// file that is not there is an error: the user named it.
fn load_named(path: &Path) -> Result<FileConfig, ConfigError> {
    log::debug!("reading config from {} (-c)", path.display());
    parse_file(path)
}

/// The log file defaults (#500).
const DEFAULT_LOG_MAX_MB: u64 = 50;
const DEFAULT_LOG_FILES: u32 = 2;

/// The variable that turns keymap warnings on or off, below the flags.
const WARNINGS_VAR: &str = "RECON_WARNINGS";

/// `RECON_WARNINGS`, read: `true`, `false`, or unset. A value in hand rather
/// than a read of the environment, so a test never depends on what the
/// developer exported — the same rule `config_path` follows.
///
/// The two spellings clap accepted when the variable was tied to the flag,
/// and no others: a script that exported one of them still works.
fn warnings_from_env(value: Option<&str>) -> Result<Option<bool>, ConfigError> {
    match value {
        None => Ok(None),
        Some("true") => Ok(Some(true)),
        Some("false") => Ok(Some(false)),
        Some(other) => Err(ConfigError::BadWarningsVar(other.to_string())),
    }
}

/// What no `PATH` stands for: the TUI's start, and batch mode's input
/// with no `--files-from`.
pub(crate) const CURRENT_DIR: &str = ".";

/// `-` as `PATH` (#517), and as `--files-from`'s `FILE`: stdin, as for
/// `grep`.
pub(crate) const STDIN_PATH: &str = "-";

impl Config {
    /// What `PATH` names, or [`CURRENT_DIR`] when it was not given.
    #[must_use]
    pub fn path_or_current_dir(&self) -> &str {
        self.path.as_deref().unwrap_or(CURRENT_DIR)
    }

    /// Whether a batch run stops at its first failed file (#651):
    /// `--no-fail-fast` says no, then `--fail-fast` says yes, then
    /// `[batch] fail_fast`, else no.
    #[must_use]
    pub fn fail_fast(&self) -> bool {
        !self.no_fail_fast && (self.fail_fast || self.batch_fail_fast.unwrap_or(false))
    }

    /// Whether the TUI starts the project index on its own when it starts
    /// on a project root (#741), and when `D` finds no definition in the
    /// file (#742): `[index] auto`, else yes.
    #[must_use]
    pub fn index_auto(&self) -> bool {
        self.index_auto.unwrap_or(true)
    }

    /// Whether the TUI deletes the file `-` was copied into when it quits:
    /// `[stdin] delete_temp_file`, else no (#517).
    #[must_use]
    pub fn delete_stdin_temp_file(&self) -> bool {
        self.delete_stdin_temp_file.unwrap_or(false)
    }

    /// Where a command view's spool is made (#573): `[spool] dir`, with a
    /// leading `~` as `home`, else the system's temporary directory.
    #[must_use]
    pub fn spool_dir(&self, home: Option<&str>) -> PathBuf {
        self.spool_dir
            .as_deref()
            .map_or_else(std::env::temp_dir, |dir| expand_tilde(dir, home))
    }

    /// Open `file`, which stdin is copied into, in place of `-` (#517):
    /// followed, since more may come, and with the explorer hidden, since
    /// the lines are what the user came for — unless `--hide-pane` or
    /// `[layout] hide_panes` chose the panes. After [`Config::load`], so
    /// that the file's choice is known.
    pub fn read_stdin_into(&mut self, file: &Path) {
        self.path = Some(file.display().to_string());
        self.follow = true;
        self.hide_pane
            .get_or_insert_with(|| vec![crate::panes::Pane::Explorer]);
    }

    /// Open `dir`, the links to the `--files-from` list's files, in place
    /// of `PATH` (#519).
    pub fn list_files_into(&mut self, dir: &Path) {
        self.path = Some(dir.display().to_string());
    }

    /// Whether `PATH` is `-`: the lines on stdin are the input (#517).
    #[must_use]
    pub fn path_is_stdin(&self) -> bool {
        self.path.as_deref() == Some(STDIN_PATH)
    }

    /// `--batch` with no `--emit` asks for `lines`, the common case (#439).
    /// Called before [`Config::check_flags`], so `-b -n` is accepted.
    pub fn default_batch_emit(&mut self) {
        if self.batch && self.emit.is_none() {
            self.emit = Some(crate::emit::Emit::Lines);
        }
    }

    /// Whether this run is in batch mode, with no TUI: `--batch`, or
    /// `--emit` with stdin that is not a terminal (#143, #439). A TUI needs
    /// stdin for its keys, so a pipe or `/dev/null` there is not a session
    /// that could have been driven anyway. `--emit` from a terminal still
    /// gets the TUI and prints its result on `q`.
    #[must_use]
    pub fn batch_mode(&self, stdin_is_terminal: bool) -> bool {
        self.batch_reason(stdin_is_terminal).is_some()
    }

    /// Why the session is in batch mode, or `None` for the TUI. The one
    /// decision `batch_mode` reads, so the log's reason (#490) cannot
    /// disagree with the mode.
    #[must_use]
    pub fn batch_reason(&self, stdin_is_terminal: bool) -> Option<&'static str> {
        if self.batch {
            Some("--batch")
        } else if self.emit.is_some() && !stdin_is_terminal {
            Some("--emit with no terminal on stdin")
        } else {
            None
        }
    }

    /// Refuse flag combinations clap cannot express: `-n` is meaningful only
    /// with `--emit lines`. Here rather than as a clap `requires`, because
    /// `requires` can name a flag but not a flag's *value*.
    pub fn check_flags(&self) -> Result<(), ConfigError> {
        if let Some(view) = &self.view
            && self.raw
            && view != "raw"
        {
            return Err(ConfigError::RawWithView(view.clone()));
        }
        if self.line_numbers && self.emit != Some(crate::emit::Emit::Lines) {
            return Err(ConfigError::LineNumbersNeedLines);
        }
        if self.follow
            && self
                .emit
                .is_some_and(|emit| emit != crate::emit::Emit::Lines)
        {
            return Err(ConfigError::FollowNeedsLines);
        }
        if self.path_is_stdin()
            && self
                .emit
                .is_some_and(|emit| emit != crate::emit::Emit::Lines)
        {
            return Err(ConfigError::DashNeedsLines);
        }
        // The current directory too: with no `PATH`, there is no one file.
        if self.given_type.is_some()
            && (self.files_from.is_some()
                || std::path::Path::new(self.path_or_current_dir()).is_dir())
        {
            return Err(ConfigError::TypeNeedsOneFile);
        }
        // A `PATH` that names a directory. Batch mode refuses a list from
        // `--files-from`, or the current directory, itself.
        if self.follow && std::path::Path::new(self.path_or_current_dir()).is_dir() {
            return Err(ConfigError::FollowNeedsOneFile);
        }
        Ok(())
    }

    /// Refuse a `--demo` or `--list-demos` start that cannot mean what it
    /// says (#674). Both are answered before anything is read — a tour reads
    /// no `config.toml` and no set file — so a flag that would have meant
    /// something is refused by name, in the shape every other refusal here
    /// takes, instead of being dropped in silence.
    ///
    /// Called from `startup::start`, above the first file is read.
    pub fn check_demo(&self) -> Result<(), ConfigError> {
        let asked = if self.demo.is_some() {
            "--demo"
        } else if self.list_demos {
            "--list-demos"
        } else {
            return Ok(());
        };
        let refused =
            |flag: &'static str, why: &'static str| ConfigError::TourWith { asked, flag, why };

        // One question, two answers: `--list-demos` names the tours and
        // exits, `--demo` runs one.
        if self.demo.is_some() && self.list_demos {
            return Err(refused(
                "--list-demos",
                "it names the tours and exits, and --demo runs one",
            ));
        }

        // A print command writes a report to stdout and ends the run, so a
        // tour beside one would never start.
        for (given, flag) in [
            (self.print_editor_config.is_some(), "--print-editor-config"),
            (self.print_keymap.is_some(), "--print-keymap"),
            (self.print_startup.is_some(), "--print-startup"),
        ] {
            if given {
                return Err(refused(flag, "it prints a report and ends the run"));
            }
        }

        if self.demo.is_some() {
            // `--batch` before `--emit`: `from_args` gives a batch run an
            // `--emit lines` of its own (#439), and the flag the reader
            // typed is the one worth naming.
            let conflicts = [
                (
                    !self.set.is_empty(),
                    "--set",
                    "a tour carries its own filters and reads no set file",
                ),
                (
                    self.batch,
                    "--batch",
                    "a tour runs in the terminal, which batch mode does not have",
                ),
                (
                    self.filter_path.is_some(),
                    "--filter-path",
                    "a tour reads no set files",
                ),
                (
                    self.emit.is_some(),
                    "--emit",
                    "a tour is a session on the screen and emits nothing",
                ),
                (
                    self.path.is_some(),
                    "PATH",
                    "a tour opens its own sample file",
                ),
            ];
            if let Some((_, flag, why)) = conflicts.into_iter().find(|(given, _, _)| *given) {
                return Err(refused(flag, why));
            }
        }
        Ok(())
    }

    /// The view `--view NAME` or `--raw` asks for (#651), from `table`:
    /// `None` when neither is given. After the mode is known, as
    /// `check_stdin` is: batch mode refuses a view with no lines, and a
    /// view on a run that reads the raw lines.
    pub(crate) fn view_choice(
        &self,
        table: &crate::views::cycle::Table,
        batch: bool,
    ) -> Result<Option<crate::views::View>, ConfigError> {
        let name = match (&self.view, self.raw) {
            (Some(name), _) => name.as_str(),
            (None, true) => "raw",
            (None, false) => return Ok(None),
        };
        let Some(view) = table.view_named(name) else {
            return Err(ConfigError::UnknownView {
                name: name.to_string(),
                known: table
                    .every_view()
                    .map(|view| table.view_name(view).to_string())
                    .collect(),
            });
        };
        if !batch || view == crate::views::View::Raw {
            return Ok(Some(view));
        }
        if !table.has_lines(view) {
            return Err(ConfigError::ViewWithoutLines(name.to_string()));
        }
        let raw_run = match self.emit {
            _ if self.follow => "--follow",
            Some(crate::emit::Emit::Cwd) => "--emit cwd",
            _ => return Ok(Some(view)),
        };
        Err(ConfigError::ViewOnRawRun(raw_run))
    }

    /// Refuse a read of stdin that cannot work (#517): `-` from a terminal,
    /// and `--files-from -` from a terminal in the TUI (#519), where the
    /// keys come from the terminal too. After the mode is known, unlike
    /// `check_flags`: the second depends on it.
    pub fn check_stdin(&self, stdin_is_terminal: bool, batch: bool) -> Result<(), ConfigError> {
        if self.path_is_stdin() && stdin_is_terminal {
            return Err(ConfigError::DashNeedsAPipe);
        }
        if !batch && stdin_is_terminal && self.files_from.as_deref() == Some(STDIN_PATH) {
            return Err(ConfigError::FilesFromDashNeedsAPipe);
        }
        Ok(())
    }

    /// Refuse a startup that hides every pane (#300). After the file layer,
    /// unlike `check_flags`: the list may come from either the flag or
    /// `config.toml`.
    pub fn check_panes(&self) -> Result<(), ConfigError> {
        use crate::panes::Pane;
        let hidden = self.hide_panes();
        if [Pane::Explorer, Pane::View, Pane::Filters]
            .iter()
            .all(|pane| hidden.contains(pane))
        {
            return Err(ConfigError::AllPanesHidden);
        }
        Ok(())
    }

    /// Refuse an `[aliases]` entry the palette cannot run (#557): at load,
    /// not when the alias runs.
    pub fn check_aliases(&self) -> Result<(), ConfigError> {
        for (name, chain) in &self.aliases {
            crate::commands::check_alias(name, chain, &self.aliases).map_err(|problem| {
                ConfigError::BadAlias {
                    name: name.clone(),
                    problem,
                }
            })?;
        }
        Ok(())
    }

    /// The panes to hide at startup, once the chain has run: the flag, else
    /// `[layout] hide_panes`, else none.
    #[must_use]
    pub fn hide_panes(&self) -> &[crate::panes::Pane] {
        self.hide_pane.as_deref().unwrap_or_default()
    }

    /// `--set` as the specs `App::new` and batch mode apply, in order: a
    /// `+` that keeps the set's earlier state, the set's name and, after the
    /// first colon, the comma-separated items (#441, #538). A set name
    /// holding a colon is misparsed here; the unknown-set error then lists
    /// the real names, so it is found rather than hidden. The loader
    /// refuses a comma in a profile or filter name, so the split is exact.
    #[must_use]
    pub fn sets_to_enable(&self) -> Vec<SetSpec> {
        self.set.iter().map(|text| SetSpec::parse(text)).collect()
    }

    /// One startup hint for each `--set` whose list changes nothing: no
    /// `+`, and a `-` item first (#538). See [`SetSpec::hint`].
    #[must_use]
    pub fn set_hints(&self) -> Vec<String> {
        self.set
            .iter()
            .filter_map(|text| Some(format!("--set {text}: {}", SetSpec::parse(text).hint()?)))
            .collect()
    }

    /// Refuse a `--set` naming a set `sets` does not hold, or a list item
    /// that is neither a profile nor a named filter of its set; a `--list`
    /// naming an unknown set; and an `--unlist` naming an unknown set, or one
    /// a `--set` or `--list` also names. Needs the loaded sets, so it runs in `main`
    /// right after `filtersets::load_file`, where `check_flags` did not
    /// have to wait.
    pub fn check_sets(&self, sets: &[crate::filter::LoadedSet]) -> Result<(), ConfigError> {
        for SetSpec { name, items, .. } in self.sets_to_enable() {
            let Some(set) = sets.iter().find(|set| set.name == name) else {
                return Err(ConfigError::UnknownSet {
                    name,
                    known: sets.iter().map(|set| set.name.clone()).collect(),
                });
            };
            if let Some(items) = items {
                let filters = set.item_filter_names();
                if let Some(item) = crate::filter::unknown_item(&set.profiles, &filters, &items) {
                    return Err(ConfigError::UnknownSetItem {
                        set: name,
                        name: item.clone(),
                        profiles: set.profiles.keys().cloned().collect(),
                        filters,
                    });
                }
            }
        }
        let to_enable = self.sets_to_enable();
        for name in self.list.iter().chain(&self.unlist) {
            if !sets.iter().any(|set| &set.name == name) {
                return Err(ConfigError::UnknownSet {
                    name: name.clone(),
                    known: sets.iter().map(|set| set.name.clone()).collect(),
                });
            }
        }
        for name in &self.unlist {
            let flag = if to_enable.iter().any(|spec| &spec.name == name) {
                "--set"
            } else if self.list.contains(name) {
                "--list"
            } else {
                continue;
            };
            return Err(ConfigError::ConflictsWithUnlist {
                flag,
                name: name.clone(),
            });
        }
        Ok(())
    }

    /// The first half of the precedence chain: parse the CLI, which `clap`
    /// has already resolved against the environment, and refuse a flag
    /// combination it cannot express. [`Config::load`] is the second half.
    ///
    /// Split from `load` so that `main` can answer `--print-editor-config`
    /// and `--print-keymap defaults` between the two (#366). Neither reads
    /// `config.toml`, and a file recon cannot parse must not stop them —
    /// they are what a user reaches for when recon refuses that file.
    pub fn from_args() -> Result<Self, ConfigError> {
        let mut config = Self::parse();
        // Here, so that the load, its errors and the log name one path.
        let home = std::env::var("HOME").ok();
        config.config_file = config
            .config_file
            .map(|path| expand_tilde(&path, home.as_deref()));
        config.default_batch_emit();
        config.check_flags()?;
        Ok(config)
    }

    /// The second half of the precedence chain: fold `RECON_WARNINGS` and
    /// then the config file in under what [`Config::from_args`] parsed.
    ///
    /// Fails rather than warns. recon enters raw mode and the alternate screen
    /// moments after this returns, so a warning printed and then continued is
    /// wiped off the screen before it can be read — "warn and carry on" is
    /// "carry on silently" in practice. Call this **before** the terminal is
    /// initialised.
    ///
    /// Hands back the file's `[keymap]` table, or an empty one: it is an
    /// overlay for `keymap::config::build`, not a setting, so it is not kept
    /// on `Config` (#409).
    pub fn load(&mut self) -> Result<Overlay, ConfigError> {
        self.warnings_setting = warnings_from_env(std::env::var(WARNINGS_VAR).ok().as_deref())?;
        let xdg_config_home = std::env::var("XDG_CONFIG_HOME").ok();
        let home = std::env::var("HOME").ok();
        self.path_entries = crate::config_path::resolve(&crate::config_path::Sources {
            config_file: self.config_file.as_deref(),
            config_path: self.config_path.as_deref(),
            filter_path: self.filter_path.as_deref(),
            xdg_config_home: xdg_config_home.as_deref(),
            home: home.as_deref(),
        });
        let overlay = self.load_path(&self.path_entries.clone())?;
        self.check_panes()?;
        self.check_aliases()?;
        Ok(overlay)
    }

    /// Read each config file on `path` and fold them in, in path order,
    /// under the layers already resolved (#730): a directory's
    /// `config.toml`, which need not be there, and each file entry that is
    /// not a set file, which must be. Set files are not read here.
    ///
    /// The first file that sets a key wins it, key by key inside a table,
    /// as [`Config::apply`] already folds one file under the flags.
    pub fn load_path(&mut self, path: &[PathBuf]) -> Result<Overlay, ConfigError> {
        let mut overlay = Overlay::default();
        for entry in path {
            let (file, config) = match crate::config_path::Entry::of(entry) {
                crate::config_path::Entry::Dir(dir) => {
                    let file = dir.join(CONFIG_FILE);
                    // Which file was read is the first thing anyone asks
                    // when a setting does not take effect; "no config file"
                    // and "the wrong config file" look the same from the
                    // outside (#83).
                    if file.exists() {
                        log::debug!("reading config from {}", file.display());
                    } else {
                        log::debug!("no config file at {}", file.display());
                    }
                    self.config_files.push(file.clone());
                    let config = load_from(&file)?;
                    (file, config)
                }
                crate::config_path::Entry::ConfigFile(file) => {
                    self.config_files.push(file.to_path_buf());
                    (file.to_path_buf(), load_named(file)?)
                }
                crate::config_path::Entry::SetFile(_) => continue,
            };
            self.note_sources(&config, &file);
            self.apply(&config);
            if let Some(keymap) = &config.keymap {
                for (action, keys) in &keymap.bindings {
                    if !overlay.keymap.bindings.contains_key(action) {
                        overlay.keymap.bindings.insert(action.clone(), keys.clone());
                        overlay.sources.insert(action.clone(), file.clone());
                    }
                }
            }
        }
        Ok(overlay)
    }

    /// Record `file` as the source of each definition in `config` that
    /// [`Config::apply`] will keep: each row, and each name not defined yet.
    fn note_sources(&mut self, config: &FileConfig, file: &Path) {
        let sources = &mut self.config_sources;
        for name in config.commands.iter().flat_map(|c| c.0.keys()) {
            sources
                .commands
                .entry(name.clone())
                .or_insert_with(|| file.to_path_buf());
        }
        for name in config.aliases.iter().flat_map(BTreeMap::keys) {
            sources
                .aliases
                .entry(name.clone())
                .or_insert_with(|| file.to_path_buf());
        }
        for _ in config.filetype.iter().flatten() {
            sources.rows.push(vec![file.to_path_buf()]);
        }
    }

    /// The environment variable that holds the model's API key: the one
    /// `[model] api_key_env` names, or [`DEFAULT_API_KEY_ENV`].
    #[must_use]
    pub fn api_key_env(&self) -> &str {
        self.model
            .as_ref()
            .and_then(|model| model.api_key_env.as_deref())
            .unwrap_or(DEFAULT_API_KEY_ENV)
    }

    /// The warning that `--filter-path` or `RECON_FILTER_PATH` is set: the
    /// old name, which still appends its directories (#730).
    #[must_use]
    pub fn old_name_warnings(&self) -> Vec<String> {
        if self.filter_path.is_none() {
            return Vec::new();
        }
        vec![
            "--filter-path and RECON_FILTER_PATH are old names: recon reads their \
             directories after the config path. Use --config-path or RECON_CONFIG_PATH."
                .to_string(),
        ]
    }

    /// The first config file on the config path (#730), once
    /// [`Config::load`] has read the path: the one `-c` names, else
    /// `config.toml` in the config home by default. Before that, the file
    /// `-c` names or the default `config.toml`. What a `[keymap]` error
    /// that no one line caused names.
    #[must_use]
    pub fn config_file_path(&self) -> Option<PathBuf> {
        self.config_files
            .first()
            .cloned()
            .or_else(|| self.config_file.clone())
            .or_else(config_path)
    }

    /// Fold the file layer under the layers already resolved.
    ///
    /// The exhaustive destructure is the point: add a field to [`FileConfig`]
    /// and this stops compiling until the new setting is actually merged here,
    /// so a setting cannot be added to the file format and silently never
    /// applied.
    ///
    /// `get_or_insert_with` is the direction of the whole chain in one call —
    /// the file only fills a hole the CLI and environment left. Assigning would
    /// invert it and make `config.toml` beat `--editor`.
    ///
    /// Each section merges inside its own `if let` rather than after an early
    /// `return`. One `let ... else { return }` per section would make a file
    /// that sets `[filters]` but no `[editor]` skip the filter merge entirely —
    /// a bug whose symptom is "my setting parses fine and does nothing".
    fn apply(&mut self, file: &FileConfig) {
        let FileConfig {
            background,
            editor,
            clipboard,
            model,
            filters,
            syntax,
            view,
            layout,
            stdin,
            batch,
            spool,
            index,
            keymap,
            warnings,
            filetype,
            commands,
            aliases,
            filter_dirs,
            log,
            terminal,
        } = file;

        if let Some(background) = background {
            self.background.get_or_insert(*background);
        }

        if let Some(EditorConfig { project, file }) = editor {
            if let Some(project) = project {
                self.editor.get_or_insert_with(|| project.clone());
            }
            if let Some(file) = file {
                self.file_editor.get_or_insert_with(|| file.clone());
            }
        }

        if let Some(ClipboardConfig { command }) = clipboard
            && let Some(command) = command
        {
            self.clipboard.get_or_insert_with(|| command.clone());
        }

        if let Some(model) = model {
            self.model.get_or_insert_with(|| model.clone());
        }

        if let Some(FiltersConfig {
            palette,
            advanced_step_limit,
        }) = filters
        {
            if let Some(palette) = palette {
                self.filter_palette.get_or_insert_with(|| palette.clone());
            }
            if let Some(limit) = advanced_step_limit {
                self.advanced_step_limit.get_or_insert(limit.get());
            }
        }

        if let Some(SyntaxConfig { theme }) = syntax
            && let Some(theme) = theme
        {
            self.theme.get_or_insert(*theme);
        }

        if let Some(ViewConfig {
            center_jumps,
            code_item,
            comment_lines,
            minimap,
            scrollbar,
            icons,
        }) = view
        {
            if let Some(center_jumps) = center_jumps {
                self.center_jumps.get_or_insert(*center_jumps);
            }
            if let Some(code_item) = code_item {
                self.code_item.get_or_insert(*code_item);
            }
            if let Some(comment_lines) = comment_lines {
                self.comment_lines.get_or_insert(*comment_lines);
            }
            if let Some(minimap) = minimap {
                self.minimap.get_or_insert(*minimap);
            }
            if let Some(scrollbar) = scrollbar {
                self.scrollbar.get_or_insert(*scrollbar);
            }
            if let Some(icons) = icons {
                self.icons.get_or_insert(*icons);
            }
        }

        // The flag replaces the file's list whole rather than adding to it:
        // `--hide-pane view` on a config that hides the explorer shows the
        // explorer (#300).
        if let Some(LayoutConfig { hide_panes }) = layout
            && let Some(hide_panes) = hide_panes
        {
            self.hide_pane.get_or_insert_with(|| hide_panes.clone());
        }

        if let Some(StdinConfig { delete_temp_file }) = stdin
            && let Some(delete) = delete_temp_file
        {
            self.delete_stdin_temp_file.get_or_insert(*delete);
        }

        if let Some(BatchConfig {
            fail_fast: Some(fail_fast),
        }) = batch
        {
            self.batch_fail_fast.get_or_insert(*fail_fast);
        }

        if let Some(SpoolConfig { dir: Some(dir) }) = spool {
            self.spool_dir.get_or_insert_with(|| dir.clone());
        }

        if let Some(IndexConfig { auto: Some(auto) }) = index {
            self.index_auto.get_or_insert(*auto);
        }

        // Not folded: `[keymap]` is an overlay for `keymap::config::build`,
        // not a setting on `Config`, and `load` hands it back (#409).
        let _ = keymap;

        if let Some(warnings) = warnings {
            self.warnings_setting.get_or_insert(*warnings);
        }

        // The tables of definitions merge by name, and the rows add up, so
        // that each file on the config path adds what the files before it
        // left out (#730).
        if let Some(rows) = filetype {
            self.filetypes.extend(rows.iter().cloned());
        }

        if let Some(commands) = commands {
            for (name, command) in &commands.0 {
                self.commands
                    .0
                    .entry(name.clone())
                    .or_insert_with(|| command.clone());
            }
        }

        if let Some(aliases) = aliases {
            for (name, chain) in aliases {
                self.aliases
                    .entry(name.clone())
                    .or_insert_with(|| chain.clone());
            }
        }

        if let Some(filter_dirs) = filter_dirs {
            for (dir, lists) in filter_dirs {
                self.filter_dirs
                    .entry(dir.clone())
                    .or_insert_with(|| lists.clone());
            }
        }

        if let Some(LogConfig {
            file,
            max_mb,
            files,
        }) = log
        {
            if let Some(file) = file {
                self.log_file.get_or_insert_with(|| file.clone());
            }
            if let Some(max_mb) = max_mb {
                self.log_max_mb.get_or_insert(max_mb.get());
            }
            if let Some(files) = files {
                self.log_files.get_or_insert(files.get());
            }
        }

        if let Some(TerminalConfig {
            status: Some(status),
        }) = terminal
        {
            self.terminal_status.get_or_insert(*status);
        }
    }

    /// The size at which the log file rotates: `[log] max_mb` megabytes, 50
    /// by default (#500).
    #[must_use]
    pub fn log_max_bytes(&self) -> u64 {
        self.log_max_mb
            .unwrap_or(DEFAULT_LOG_MAX_MB)
            .saturating_mul(1024 * 1024)
    }

    /// How many log files to keep with the live one: `[log] files`, 2 by
    /// default (#500). Together with the size, about 100 MB of log.
    #[must_use]
    pub fn log_files(&self) -> u32 {
        self.log_files.unwrap_or(DEFAULT_LOG_FILES)
    }

    /// Whether recon reports its status to the terminal: `[terminal]
    /// status`, `auto` by default (#638).
    #[must_use]
    pub fn terminal_status(&self) -> crate::program_status::Setting {
        self.terminal_status.unwrap_or_default()
    }

    /// The clipboard command, once the chain has run: the flag, the
    /// environment, the file, or the platform's own tool (#67). Beside the
    /// other rungs for the reason `syntax_theme` is.
    #[must_use]
    pub fn clipboard_template(&self) -> String {
        self.clipboard
            .clone()
            .unwrap_or_else(crate::clipboard::default_template)
    }

    /// Whether an off-screen jump centres its target — on unless the file
    /// says otherwise. Here beside `syntax_theme` for the same reason: the
    /// default is stated with the rest of the ladder, not in `App::new`.
    #[must_use]
    pub fn center_jumps(&self) -> bool {
        self.center_jumps.unwrap_or(true)
    }

    /// Whether the file view's title names the code item that holds the
    /// cursor — on unless the file says otherwise. Beside `center_jumps` for the same
    /// reason.
    #[must_use]
    pub fn code_item(&self) -> bool {
        self.code_item.unwrap_or(true)
    }

    /// How many lead comment lines a code filter keeps (#783): the flag,
    /// then the file, then 0.
    #[must_use]
    pub fn comment_lines(&self) -> crate::filter::CommentLines {
        self.comment_lines.unwrap_or_default()
    }

    /// Whether the file view draws the minimap — on unless the file says
    /// otherwise. Beside `center_jumps` for the same reason.
    #[must_use]
    pub fn minimap(&self) -> bool {
        self.minimap.unwrap_or(true)
    }

    /// Whether the file view draws the horizontal scroll bar — on unless the
    /// file says otherwise. Beside `minimap` for the same reason.
    #[must_use]
    pub fn scrollbar(&self) -> bool {
        self.scrollbar.unwrap_or(true)
    }

    /// Whether a keymap warning is shown — on unless a flag, the environment
    /// or the file says otherwise. Here beside `center_jumps` for the same
    /// reason: the default belongs with the rest of the ladder.
    ///
    /// `--no-warnings` is checked first because it is the plain spelling of
    /// "off for this run" and must win over `--warnings` when both are given.
    /// Then `--warnings`, then `RECON_WARNINGS` and the file, which `load`
    /// has already folded into `warnings_setting` in that order.
    #[must_use]
    pub fn warnings(&self) -> bool {
        if self.no_warnings {
            return false;
        }
        self.warnings || self.warnings_setting.unwrap_or(true)
    }

    /// The terminal background, once the chain has run: dark unless said
    /// otherwise (#231).
    #[must_use]
    pub fn background(&self) -> crate::filter::Background {
        self.background.unwrap_or_default()
    }

    /// Whether listings draw filetype icons, once the chain has run: `auto`
    /// unless said otherwise (#512).
    #[must_use]
    pub fn icons_setting(&self) -> crate::filetype::Setting {
        self.icons.unwrap_or_default()
    }

    /// The colours successive filters take: `[filters] palette` when the
    /// file sets one, else the built-in palette for the background. The
    /// one place the two settings meet, so `App::new` and batch mode
    /// cannot disagree about it.
    #[must_use]
    pub fn filter_palette(&self) -> Vec<Color> {
        self.filter_palette
            .clone()
            .unwrap_or_else(|| self.background().palette().to_vec())
    }

    /// How many steps an advanced filter may take on one line:
    /// `[filters] advanced_step_limit`, else Oniguruma's own limit.
    #[must_use]
    pub fn advanced_step_limit(&self) -> u32 {
        self.advanced_step_limit
            .unwrap_or(crate::filter::DEFAULT_STEP_LIMIT)
    }

    /// The theme the file view colours with, once the chain has run:
    /// whatever was set, else the compiled-in default.
    ///
    /// Here rather than in `App::new` so that "unset means `ansi`" is stated
    /// beside the other rungs of the ladder, and so a test of the chain can
    /// read the answer without building an `App`.
    #[must_use]
    pub fn syntax_theme(&self) -> syntax::Theme {
        self.theme.unwrap_or_else(syntax::Theme::builtin)
    }

    /// Resolve both editor templates, running the rungs below the config file.
    ///
    /// Reading `$VISUAL`/`$EDITOR` here rather than in `Config::load` keeps
    /// [`editor::Templates::resolve`] pure and testable — the same rule
    /// `config_path` follows for `$XDG_CONFIG_HOME`.
    #[must_use]
    pub fn editor_templates(&self) -> editor::Templates {
        editor::Templates::resolve(
            self.editor.as_deref(),
            self.file_editor.as_deref(),
            std::env::var("VISUAL").ok().as_deref(),
            std::env::var("EDITOR").ok().as_deref(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keymap::Keymap;
    use crate::keymap::config::{KeymapConfig, build};

    /// #734: the key variable `[model] api_key_env` names keeps its name and
    /// shows only its last 4 characters; a short key shows none; another
    /// variable, and a non-`RECON_` one, are as they were.
    #[test]
    fn recon_vars_masks_only_the_api_key() {
        let vars = [
            ("RECON_MY_KEY", "sk-0123456789-abcd"),
            ("RECON_LLM_API_KEY", "not-the-key-here"),
            ("RECON_EDITOR", "hx"),
            ("HOME", "/home/me"),
        ];
        let shown = recon_vars(
            vars.iter().map(|(n, v)| ((*n).into(), (*v).into())),
            "RECON_MY_KEY",
        );
        let expected: std::collections::BTreeMap<String, String> = [
            ("RECON_MY_KEY", "****abcd"),
            ("RECON_LLM_API_KEY", "not-the-key-here"),
            ("RECON_EDITOR", "hx"),
        ]
        .into_iter()
        .map(|(n, v)| (n.to_string(), v.to_string()))
        .collect();
        assert_eq!(shown, expected);

        let short = recon_vars(
            std::iter::once(("RECON_LLM_API_KEY".into(), "abc12345".into())),
            DEFAULT_API_KEY_ENV,
        );
        assert_eq!(short["RECON_LLM_API_KEY"], "****");
    }

    /// Parse `args` as the command line, with every `env =` switched off.
    ///
    /// Not `Config::try_parse_from`, which reads the real process environment
    /// through clap's `env =` (#367). The README tells a user to export
    /// `RECON_EDITOR` and the rest, and a developer who did saw correct code
    /// fail tests that assume nothing is set.
    fn parse_clean<I, T>(args: I) -> Result<Config, clap::Error>
    where
        I: IntoIterator<Item = T>,
        T: Into<std::ffi::OsString> + Clone,
    {
        use clap::{CommandFactory, FromArgMatches};
        let matches = Config::command()
            .mut_args(|arg| arg.env(None))
            .try_get_matches_from(args)?;
        Config::from_arg_matches(&matches)
    }

    /// #517: `-` reads the lines on stdin, which from a terminal is the
    /// keyboard: a read there waits for Ctrl-D and looks like a hang.
    #[test]
    fn a_dash_path_with_a_terminal_on_stdin_is_refused() {
        let config = parse_clean(["recon", "-b", "-"]).expect("parses");

        let err = config.check_stdin(true, true).expect_err("refused");

        assert_eq!(err.to_string(), "- reads stdin, but stdin is a terminal");
        assert!(config.check_stdin(false, true).is_ok(), "a pipe is read");
    }

    /// #519: the TUI lists `--files-from`. Only `--files-from -` with the
    /// keyboard on stdin is refused there: the list and the keys would
    /// both read it. Batch mode reads it as `cat` would.
    #[test]
    fn files_from_dash_in_the_tui_needs_a_pipe() {
        let dash = parse_clean(["recon", "--files-from", "-"]).expect("parses");
        let file = parse_clean(["recon", "--files-from", "list.txt"]).expect("parses");

        assert_eq!(
            dash.check_stdin(true, false)
                .expect_err("refused")
                .to_string(),
            "--files-from - reads stdin, but stdin is a terminal"
        );
        assert!(dash.check_stdin(false, false).is_ok(), "a pipe is read");
        assert!(dash.check_stdin(true, true).is_ok(), "batch mode reads it");
        assert!(file.check_stdin(true, false).is_ok(), "a file is read");
        let lines = parse_clean(["recon", "-"]).expect("parses");
        assert!(lines.check_stdin(false, false).is_ok(), "the TUI reads -");
    }

    /// #517: `-` is lines, so only `--emit lines` takes it. `files` is the
    /// one a script from before #517 would pass, and is told of
    /// `--files-from -`. `--follow` is accepted: stdin is always followed.
    #[test]
    fn a_dash_path_needs_emit_lines() {
        for emit in ["files", "cwd"] {
            let config = parse_clean(["recon", "--emit", emit, "-"]).expect("parses");

            let err = config.check_flags().expect_err("refused");

            assert!(
                err.to_string().contains("use --files-from -"),
                "{emit}: {err}"
            );
        }
        let follow = parse_clean(["recon", "--emit", "lines", "-f", "-"]).expect("parses");
        assert!(follow.check_flags().is_ok());
    }

    /// `--raw` with `--view NAME` asks for two views, and is refused
    /// (#651); `--raw --view raw` asks for one.
    #[test]
    fn raw_with_another_view_is_refused() {
        let both = parse_clean(["recon", "--raw", "--view", "rexlog", "a.log"]).expect("parses");
        let err = both.check_flags().expect_err("refused");
        assert_eq!(err.to_string(), "--raw cannot be used with --view rexlog");

        let raw = parse_clean(["recon", "--raw", "--view", "raw", "a.log"]).expect("parses");
        assert!(raw.check_flags().is_ok());
    }

    /// One type is for one file (#518): not for a folder, which no `PATH`
    /// means too, and not for a list.
    #[test]
    fn a_type_for_more_than_one_file_is_refused() {
        for args in [
            &["recon", "--type", "json"][..],
            &["recon", "--type", "json", "src"],
            &["recon", "--type", "json", "--files-from", "list"],
        ] {
            let err = parse_clean(args.iter().copied())
                .expect("parses")
                .check_flags()
                .expect_err("refused");
            assert_eq!(
                err.to_string(),
                "--type needs one file, or -, not a directory or --files-from"
            );
        }
        for path in ["-", "Cargo.toml"] {
            let one = parse_clean(["recon", "--type", "json", path]).expect("parses");
            assert!(one.check_flags().is_ok(), "{path}");
        }
    }

    /// `--view NAME` is checked against the view table at startup (#651):
    /// an unknown name lists the known ones; batch mode refuses a view with
    /// no lines, and a view on a run that reads raw lines. The TUI accepts
    /// all of these. `--raw` is `--view raw`.
    #[test]
    fn the_view_flag_is_checked_against_the_table() {
        use crate::views::View;
        use crate::views::command::{Command, Commands};
        use crate::views::cycle::Table;
        let commands = Commands::of([("cmd", Command::of(&["sh"]))]);
        let table = Table::build(&[], &commands).0;
        let choice = |args: &[&str], batch| {
            let mut argv = vec!["recon"];
            argv.extend_from_slice(args);
            parse_clean(argv)
                .expect("parses")
                .view_choice(&table, batch)
                .map_err(|err| err.to_string())
        };

        assert_eq!(choice(&["a.log"], true), Ok(None));
        // `--emit files` matches each file on its view (#659).
        assert_eq!(
            choice(&["--view", "cmd", "--emit", "files", "a.log"], true),
            Ok(table.view_named("cmd"))
        );
        assert_eq!(choice(&["--raw", "a.log"], true), Ok(Some(View::Raw)));
        assert_eq!(
            choice(&["--view", "cmd", "a.log"], true),
            Ok(table.view_named("cmd"))
        );
        // Stdin is read to its end, then shown in the view (#802).
        assert_eq!(
            choice(&["--view", "cmd", "-"], true),
            Ok(table.view_named("cmd"))
        );
        assert_eq!(
            choice(&["--view", "image", "-"], true),
            Err("--view image shows no lines, which batch mode needs".to_string())
        );
        let unknown = choice(&["--view", "nope", "a.log"], false).expect_err("refused");
        assert!(
            unknown.starts_with("unknown view \"nope\"; the views are: raw, table, hex, image")
                && unknown.contains(", cmd"),
            "{unknown}"
        );
        assert_eq!(
            choice(&["--view", "image", "a.log"], true),
            Err("--view image shows no lines, which batch mode needs".to_string())
        );
        assert_eq!(
            choice(&["--view", "image", "a.log"], false),
            Ok(Some(View::Image))
        );
        for (args, flag) in [
            (&["--view", "cmd", "-f", "a.log"][..], "--follow"),
            (&["--view", "cmd", "-f", "-"][..], "--follow"),
            (
                &["--view", "cmd", "--emit", "cwd", "a.log"][..],
                "--emit cwd",
            ),
        ] {
            assert_eq!(
                choice(args, true),
                Err(format!(
                    "--view does not apply to {flag}, which reads the raw lines"
                )),
            );
            assert!(choice(args, false).is_ok(), "the TUI shows views: {args:?}");
            let mut raw = vec!["--view", "raw"];
            raw.extend_from_slice(&args[2..]);
            assert!(choice(&raw, true).is_ok(), "{raw:?}");
        }
    }

    /// `--files-from` with `PATH`: two inputs, so clap refuses the pair.
    #[test]
    fn files_from_with_a_path_is_refused() {
        assert!(parse_clean(["recon", "--files-from", "-", "a.log"]).is_err());
    }

    /// Write a config fixture under the one fixture root, so tests never
    /// depend on the developer's real `~/.config/recon/config.toml` and every
    /// name is claimed case-insensitively (#343).
    fn fixture(name: &str, contents: &str) -> PathBuf {
        crate::fixtures::fixture_file(name, contents.as_bytes())
    }

    /// A name differing from a claimed one only in case is a collision, not
    /// a second name: macOS treats `zz_case_probe_config` and
    /// `ZZ_CASE_PROBE_CONFIG` as one path. The guard must say so (#343, the
    /// #69 flake's shape).
    #[test]
    #[should_panic(expected = "already in use")]
    fn a_case_differing_config_fixture_name_is_a_collision() {
        fixture("zz_case_probe_config", "a = 1\n");
        fixture("ZZ_CASE_PROBE_CONFIG", "b = 2\n");
    }

    // ---- what `--help` shows a user ------------------------------------

    /// The width the README's `## Usage` block is rendered at.
    ///
    /// clap wraps to the terminal when it has one and not at all when it does
    /// not, so a raw `recon -h` redirected to a file produces 169-column lines.
    /// Pinning a width here is what makes the block both readable on GitHub and
    /// byte-comparable in `readme_usage_block_matches_the_real_help` below. 80
    /// matches the widest fenced block already in the README.
    ///
    /// Applied only when rendering for the README, never to the command the app
    /// actually runs — a real `recon -h` should still wrap to the user's own
    /// terminal.
    const README_HELP_WIDTH: usize = 80;

    /// The README's `## Usage` block, as embedded at compile time.
    ///
    /// `include_str!` rather than reading the file at run time: the embedded
    /// text travels with the binary, so the test carries no
    /// working-directory assumption and cannot pass by silently failing to
    /// find the file.
    const README: &str = include_str!("../README.md");

    /// Pull the first fenced block after the `## Usage` heading out of `README`.
    fn readme_usage_block() -> String {
        let after_heading = README
            .split_once("\n## Usage\n")
            .expect("README has no `## Usage` heading")
            .1;
        let fenced = after_heading
            .split_once("```\n")
            .expect("no fenced block after `## Usage`")
            .1;
        fenced
            .split_once("```")
            .expect("unterminated fenced block after `## Usage`")
            .0
            .trim_end()
            .to_string()
    }

    /// The README's `## Usage` block is the CLI's contract, and it drifted three
    /// flags behind the binary (#92) — `--editor`, `--file-editor` and
    /// `--print-editor-config` were all missing, and so was `[OPTIONS]` in the
    /// usage line itself. Every one of them was documented at length further
    /// down the README, so this was drift in the one block a reader treats as
    /// authoritative rather than a gap in coverage.
    ///
    /// This test compares the CLI's actual rendered help text against the
    /// README's usage block directly, rather than checking that each flag
    /// name merely appears somewhere in it. Comparing rendered output rather
    /// than checking for flag names means a *changed* description fails too,
    /// not only an added flag.
    #[test]
    fn readme_usage_block_matches_the_real_help() {
        use clap::CommandFactory;
        let rendered = Config::command()
            .term_width(README_HELP_WIDTH)
            .render_help()
            .to_string();
        let rendered = rendered.trim_end();

        assert_eq!(
            readme_usage_block(),
            rendered,
            "\nREADME's `## Usage` block is out of date. Replace it with:\n\
             \n```\n{rendered}\n```\n"
        );
    }

    /// `--help` is end-user documentation, and rationale aimed at whoever
    /// maintains the precedence chain must not leak into it (#91).
    ///
    /// The struct itself already had this right — `about = None` is there so
    /// its doc comment stays out of `--help` — but the same split was never
    /// carried down to the fields, so `--editor` printed a paragraph about why
    /// it is an `Option` rather than a `default_value`, complete with a rustdoc
    /// intra-doc link rendered raw at a private module path.
    ///
    /// Checks the rendered text rather than the source: a `//` comment that
    /// drifts back to `///` is exactly the regression, and only clap's own
    /// output can see it. `-h` was never affected — clap takes only the first
    /// paragraph — so this asserts against the long help specifically.
    #[test]
    fn long_help_carries_no_maintainer_rationale() {
        use clap::CommandFactory;
        let help = Config::command().render_long_help().to_string();

        // A raw intra-doc link. Renders as a hyperlink in rustdoc and as
        // literal brackets-and-backticks in a terminal, always at a path the
        // reader cannot reach.
        assert!(
            !help.contains("[`"),
            "`--help` contains a rustdoc intra-doc link:\n{help}"
        );
        // Phrases that only mean anything to someone reading this file.
        for jargon in [
            "default_value",
            "clap default",
            "the file layer",
            "`Option`, not a",
        ] {
            assert!(
                !help.contains(jargon),
                "`--help` explains {jargon:?} to end users:\n{help}"
            );
        }
    }

    /// The flags still document themselves — the fix is to move the rationale
    /// out, not to strip the help text down to nothing.
    #[test]
    fn long_help_still_describes_every_flag() {
        use clap::CommandFactory;
        let help = Config::command().render_long_help().to_string();

        for expected in [
            "Command template `O` runs",
            "Command template `o` runs",
            "$VISUAL",
            "ready-to-paste",
            "Bundled themes: ",
            "Dracula",
        ] {
            assert!(
                help.contains(expected),
                "`--help` no longer mentions {expected:?}:\n{help}"
            );
        }
    }

    // ---- the CLI layer -------------------------------------------------

    /// The argument is optional and the TUI opens the current directory
    /// without it, so bare `recon` opens what `recon .` does, in batch mode
    /// too since #517.
    #[test]
    fn no_argument_opens_the_current_directory() {
        let config = parse_clean(["recon"]).expect("parses with no argument");

        assert_eq!(config.path, None);
        assert_eq!(config.path_or_current_dir(), ".");
    }

    /// `-V` is the build stamp (#337), and `--version` adds the `built:`
    /// line.
    ///
    /// The stamp depends on where the test runs, so this checks its shape
    /// only. CI makes a shallow clone with no tags and a detached `HEAD`, so
    /// nothing here may expect a tag or a branch name. `src/stamp.rs` tests
    /// the exact format.
    #[test]
    fn version_shows_the_build_stamp() {
        let short = parse_clean(["recon", "-V"])
            .expect_err("-V exits")
            .to_string();
        assert_eq!(short, format!("recon {VERSION}\n"));
        assert!(
            VERSION.starts_with(env!("CARGO_PKG_VERSION")),
            "the stamp {VERSION:?} does not start with the release version"
        );

        let long = parse_clean(["recon", "--version"])
            .expect_err("--version exits")
            .to_string();
        let lines: Vec<&str> = long.lines().collect();
        assert_eq!(lines.first(), Some(&short.trim_end()));
        assert!(
            lines.iter().any(|line| line.starts_with("built: ")),
            "no built: line in {long:?}"
        );
    }

    /// #695: `--version` reads a flag's value as clap would: `-c PATH`,
    /// `--config PATH` and `--config=PATH`; and not `--config-path`'s value
    /// as `--config`'s.
    #[cfg(feature = "llm-providers")]
    #[test]
    fn the_version_flag_follows_the_spellings() {
        fn at(args: &[&str], long: &str, short: Option<&str>) -> Option<std::ffi::OsString> {
            version_flag(
                &args
                    .iter()
                    .map(|a| std::ffi::OsString::from(*a))
                    .collect::<Vec<_>>(),
                long,
                short,
            )
        }
        let config = |args: &[&str]| at(args, "--config", Some("-c"));
        assert_eq!(
            config(&["recon", "-c", "/tmp/a.toml", "--version"]),
            Some("/tmp/a.toml".into())
        );
        assert_eq!(
            config(&["recon", "--config", "/tmp/b.toml"]),
            Some("/tmp/b.toml".into())
        );
        assert_eq!(
            config(&["recon", "--config=/tmp/c.toml"]),
            Some("/tmp/c.toml".into())
        );
        assert_eq!(config(&["recon", "--version"]), None);
        assert_eq!(config(&["recon", "--config-path=/team"]), None);
        assert_eq!(
            at(&["recon", "--config-path=/team"], "--config-path", None),
            Some("/team".into())
        );
    }

    /// #695: the `model:` line names the protocol, the server and the model,
    /// and says why there is none.
    #[cfg(feature = "llm-providers")]
    #[test]
    fn the_model_line_names_the_table() {
        let table = |protocol: Option<&str>, model: Option<&str>| {
            Some(ModelConfig {
                protocol: protocol.map(str::to_string),
                base_url: "http://h/v1".to_string(),
                model: model.map(str::to_string),
                timeout_s: None,
                api_key_env: None,
            })
        };
        assert_eq!(
            model_line(Ok(table(None, Some("m")))),
            "model: openai protocol at http://h/v1, asking for m"
        );
        assert_eq!(
            model_line(Ok(table(Some("ANTHROPIC"), None))),
            "model: anthropic protocol at http://h/v1, using the server's first listed model"
        );
        assert_eq!(
            model_line(Ok(None)),
            "model: none — no [model] table; the filter editor has no request line"
        );
        let source = toml::from_str::<FileConfig>("[keymap\n").expect_err("not valid TOML");
        let broken = ConfigError::Parse {
            path: "/tmp/x.toml".into(),
            source,
        };
        let line = model_line(Err(broken));
        assert!(
            line.starts_with("model: invalid config file /tmp/x.toml"),
            "{line}"
        );
    }

    #[test]
    fn an_explicit_argument_still_wins() {
        let config = parse_clean(["recon", "some/path.log"]).expect("parses");

        assert_eq!(config.path.as_deref(), Some("some/path.log"));
        assert_eq!(config.path_or_current_dir(), "some/path.log");
    }

    // ---- path resolution ----------------------------------------------

    #[test]
    fn xdg_config_home_wins_over_home() {
        let path = config_path_from(Some("/xdg"), Some("/home/pete"));
        assert_eq!(path, Some(PathBuf::from("/xdg/recon/config.toml")));
    }

    #[test]
    fn falls_back_to_home_dot_config() {
        let path = config_path_from(None, Some("/home/pete"));
        assert_eq!(
            path,
            Some(PathBuf::from("/home/pete/.config/recon/config.toml"))
        );
    }

    /// The macOS decision, pinned as a test rather than left to a crate.
    /// `directories` would return `~/Library/Application Support/recon` here;
    /// recon deliberately uses `~/.config` on every platform, because that is
    /// where users of a terminal tool look for a file they hand-edit.
    #[test]
    fn macos_uses_dot_config_not_application_support() {
        let path = config_path_from(None, Some("/Users/pete"))
            .expect("a home directory yields a config path");
        assert_eq!(path, PathBuf::from("/Users/pete/.config/recon/config.toml"));
        assert!(
            !path.to_string_lossy().contains("Application Support"),
            "recon must not use the macOS app-support directory: {path:?}"
        );
    }

    /// The XDG spec says a relative path in one of its variables is invalid and
    /// must be ignored. Honouring that matters because the fallback is a real,
    /// working location — silently resolving `recon/config.toml` against
    /// whatever directory recon was launched from would make the config load
    /// depend on the shell's cwd.
    #[test]
    fn relative_xdg_config_home_is_ignored() {
        let path = config_path_from(Some("relative/dir"), Some("/home/pete"));
        assert_eq!(
            path,
            Some(PathBuf::from("/home/pete/.config/recon/config.toml"))
        );
    }

    /// An exported-but-empty variable is the common shell accident
    /// (`export XDG_CONFIG_HOME=$SOMETHING_UNSET`) and reads as unset.
    #[test]
    fn empty_xdg_config_home_is_ignored() {
        let path = config_path_from(Some(""), Some("/home/pete"));
        assert_eq!(
            path,
            Some(PathBuf::from("/home/pete/.config/recon/config.toml"))
        );
    }

    #[test]
    fn empty_home_is_ignored() {
        assert_eq!(config_path_from(None, Some("")), None);
    }

    /// No home, no config file — and no error either. recon still runs on
    /// compiled-in defaults.
    #[test]
    fn no_home_yields_no_path() {
        assert_eq!(config_path_from(None, None), None);
    }

    // ---- loading -------------------------------------------------------

    /// The overwhelmingly common case: nobody has written a config file. It
    /// must not be an error, or recon would refuse to start out of the box.
    #[test]
    fn missing_file_is_not_an_error() {
        // A claimed directory, so the path lives under the fixture root and
        // no other test can create the file behind this one's back; the file
        // itself is never created — that is what the test is about.
        let dir = crate::fixtures::fixture_dir("missing-config-parent");
        let path = dir.join("definitely-not-here.toml");
        assert_eq!(
            load_from(&path).expect("missing file is fine"),
            FileConfig::default()
        );
    }

    #[test]
    fn empty_file_parses_to_defaults() {
        let path = fixture("empty.toml", "");
        assert_eq!(
            load_from(&path).expect("empty file is valid"),
            FileConfig::default()
        );
    }

    /// Comments are the entire reason TOML was chosen over JSON, so a file that
    /// is nothing but comments has to be valid.
    #[test]
    fn comments_only_file_parses_to_defaults() {
        let path = fixture("comments.toml", "# recon config\n# nothing set yet\n");
        assert_eq!(
            load_from(&path).expect("comments are valid"),
            FileConfig::default()
        );
    }

    #[test]
    fn malformed_toml_is_a_parse_error_naming_the_file() {
        let path = fixture("malformed.toml", "this is not = = toml\n");
        let err = load_from(&path).expect_err("malformed TOML must fail");
        assert!(
            matches!(err, ConfigError::Parse { .. }),
            "expected a parse error, got {err:?}"
        );
        let rendered = err.to_string();
        assert!(
            rendered.contains("malformed.toml"),
            "the error must name the file it came from: {rendered}"
        );
    }

    /// A typo'd key in otherwise valid TOML. Left to serde's default this
    /// would parse cleanly and the setting would simply never apply — the
    /// most confusing config failure there is.
    #[test]
    fn unknown_key_is_rejected_and_named() {
        let path = fixture("unknown-key.toml", "explorer_wdith = 20\n");
        let err = load_from(&path).expect_err("an unknown key must fail");
        assert!(
            matches!(err, ConfigError::Parse { .. }),
            "expected a parse error, got {err:?}"
        );
        let rendered = err.to_string();
        assert!(
            rendered.contains("explorer_wdith"),
            "the error must name the offending key: {rendered}"
        );
        assert!(
            rendered.contains("unknown-key.toml"),
            "the error must name the file: {rendered}"
        );
    }

    /// A directory where a file is expected is readable-but-not-a-file, which
    /// is the `Read` variant rather than `Parse`. Distinguishing them matters:
    /// one means "fix your TOML", the other means "fix your filesystem".
    #[test]
    fn unreadable_file_is_a_read_error_naming_the_file() {
        // A directory named like a config file, claimed like every other
        // fixture (#343).
        let dir = crate::fixtures::fixture_dir("a-directory.toml");
        let err = load_from(&dir).expect_err("a directory is not readable as a file");
        assert!(
            matches!(err, ConfigError::Read { .. }),
            "expected a read error, got {err:?}"
        );
        assert!(
            err.to_string().contains("a-directory.toml"),
            "the error must name the file: {err}"
        );
    }

    // ---- merge ---------------------------------------------------------

    /// The positional argument is CLI-only, so it must survive `apply`
    /// untouched however much the file holds.
    #[test]
    fn apply_leaves_the_cli_layer_alone() {
        let mut config = Config {
            path: Some("src/lib.rs".to_string()),
            ..Config::default()
        };
        config.apply(&FileConfig::default());
        assert_eq!(config.path.as_deref(), Some("src/lib.rs"));
    }

    // ---- the config path (#730) ---------------------------------------------

    /// Every config file on the path applies, in path order. Of two files
    /// that set one key, the first wins; a key that only a later file sets
    /// still applies. Inside a table that holds to the key: one `[keymap]`
    /// line, one `[editor]` template.
    #[test]
    fn each_config_file_on_the_path_applies_and_the_first_wins_per_key() {
        let dir = crate::fixtures::fixture_dir("config-path-merge");
        std::fs::write(
            dir.join("config.toml"),
            "[editor]\nproject = 'mine'\n[keymap]\n'global.help' = 'F1'\n",
        )
        .unwrap();
        let team = dir.join("team.toml");
        std::fs::write(
            &team,
            "background = 'light'\n[editor]\nproject = 'team'\nfile = 'team-file'\n\
             [keymap]\n'global.help' = 'F3'\n'global.quit' = 'F2'\n",
        )
        .unwrap();

        let mut config = Config::default();
        let overlay = config
            .load_path(&[dir.clone(), team.clone()])
            .expect("loads");

        assert_eq!(config.editor.as_deref(), Some("mine"));
        assert_eq!(config.file_editor.as_deref(), Some("team-file"));
        assert_eq!(config.background, Some(crate::filter::Background::Light));
        assert_eq!(overlay.keymap.bindings["global.help"], ["F1"]);
        assert_eq!(overlay.keymap.bindings["global.quit"], ["F2"]);
        assert_eq!(overlay.sources["global.help"], dir.join("config.toml"));
        assert_eq!(overlay.sources["global.quit"], team);
    }

    /// The tables of definitions merge by name too: a `[commands]` entry,
    /// an alias, a `[filter_dirs]` directory. `[[filetype]]` rows add up in
    /// path order, so the first file's row for a file type comes first and
    /// wins. Each definition keeps the file it came from.
    #[test]
    fn definitions_merge_by_name_and_rows_add_up_in_path_order() {
        let dir = crate::fixtures::fixture_dir("config-path-definitions");
        let mine = dir.join("mine.toml");
        std::fs::write(
            &mine,
            "[commands]\njq = ['jq', '.']\n[aliases]\nt = 'theme'\n\
             [filter_dirs.'/team']\nignore = ['a*']\n\
             [[filetype]]\nglob = '*.json'\nviews = ['jq']\n",
        )
        .unwrap();
        let team = dir.join("team.toml");
        std::fs::write(
            &team,
            "[commands]\njq = ['jq', '-C', '.']\nyq = ['yq', '.']\n\
             [aliases]\nt = 'quit'\nu = 'theme'\n\
             [filter_dirs.'/team']\nignore = ['b*']\n[filter_dirs.'/other']\nignore = ['c*']\n\
             [[filetype]]\nglob = '*.json'\nviews = ['yq']\n\
             [[filetype]]\nglob = '*.yaml'\nviews = ['yq']\n",
        )
        .unwrap();

        let mut config = Config::default();
        config
            .load_path(&[mine.clone(), team.clone()])
            .expect("loads");

        assert_eq!(config.commands.0["jq"].argv, ["jq", "."]);
        assert!(config.commands.0.contains_key("yq"));
        assert_eq!(config.aliases["t"], "theme");
        assert_eq!(config.aliases["u"], "theme");
        let team_lists = &config.filter_dirs[Path::new("/team")];
        assert_eq!(team_lists.ignore.len(), 1);
        assert!(team_lists.ignore[0].matches(Path::new("abc")));
        assert!(config.filter_dirs.contains_key(Path::new("/other")));
        let globs: Vec<String> = config
            .filetypes
            .iter()
            .map(|row| row.label().to_string())
            .collect();
        assert_eq!(globs, ["*.json", "*.json", "*.yaml"]);

        let sources = &config.config_sources;
        assert_eq!(sources.commands["jq"], mine);
        assert_eq!(sources.commands["yq"], team);
        assert_eq!(sources.aliases["t"], mine);
        assert_eq!(sources.aliases["u"], team);
        assert_eq!(
            sources.rows,
            [vec![mine.clone()], vec![team.clone()], vec![team.clone()]]
        );
    }

    /// The clap defaults and the derived `Default` are two statements of the
    /// same thing, and this is what stops them drifting: a `default_value`
    /// added to a field breaks their agreement.
    #[test]
    fn default_matches_the_parsed_defaults() {
        let parsed = parse_clean(["recon"]).expect("parses with no argument");
        let default = Config::default();
        assert_eq!(parsed.path, default.path);
        assert_eq!(parsed.editor, default.editor);
        assert_eq!(parsed.file_editor, default.file_editor);
        assert_eq!(parsed.print_editor_config, default.print_editor_config);
        assert_eq!(parsed.background, default.background);
        assert_eq!(parsed.theme, default.theme);
        assert_eq!(parsed.emit, default.emit);
        assert_eq!(parsed.line_numbers, default.line_numbers);
        assert_eq!(parsed.set, default.set);
        assert_eq!(parsed.hide, default.hide);
        assert_eq!(parsed.quiet, default.quiet);
    }

    // ---- --emit and --line-numbers (#143) --------------------------------

    #[test]
    fn emit_parses_its_three_values_and_is_unset_by_default() {
        use crate::emit::Emit;
        assert_eq!(parse_clean(["recon"]).unwrap().emit, None);
        for (flag, kind) in [
            ("lines", Emit::Lines),
            ("files", Emit::Files),
            ("cwd", Emit::Cwd),
        ] {
            let config = parse_clean(["recon", "--emit", flag]).unwrap();
            assert_eq!(config.emit, Some(kind), "{flag}");
        }
        assert!(parse_clean(["recon", "--emit", "filters"]).is_err());
    }

    #[test]
    fn line_numbers_has_a_short_and_a_long_spelling() {
        assert!(!parse_clean(["recon"]).unwrap().line_numbers);
        assert!(
            parse_clean(["recon", "-n", "--emit", "lines"])
                .unwrap()
                .line_numbers
        );
        assert!(
            parse_clean(["recon", "--line-numbers", "--emit", "lines"])
                .unwrap()
                .line_numbers
        );
    }

    /// `-n` with anything but `--emit lines` is a mistake worth stopping on:
    /// a script that meant `lines` should find out, not get a path list.
    #[test]
    fn line_numbers_is_refused_unless_emitting_lines() {
        use crate::emit::Emit;
        let refused = |emit: Option<Emit>| {
            let config = Config {
                line_numbers: true,
                emit,
                ..Config::default()
            };
            config.check_flags().expect_err("must be refused")
        };
        for emit in [None, Some(Emit::Files), Some(Emit::Cwd)] {
            let err = refused(emit);
            assert!(
                matches!(err, ConfigError::LineNumbersNeedLines),
                "{emit:?}: {err}"
            );
            assert_eq!(err.to_string(), "--line-numbers applies to --emit lines");
        }

        let accepted = Config {
            line_numbers: true,
            emit: Some(Emit::Lines),
            ..Config::default()
        };
        assert!(accepted.check_flags().is_ok());
        assert!(
            Config::default().check_flags().is_ok(),
            "neither flag is fine"
        );
    }

    /// `--follow` prints lines of one file: with another emit, or with a
    /// directory, it is refused (#493).
    #[test]
    fn follow_is_refused_with_an_emit_other_than_lines() {
        use crate::emit::Emit;
        for emit in [Some(Emit::Files), Some(Emit::Cwd)] {
            let config = Config {
                follow: true,
                emit,
                ..Config::default()
            };
            let err = config.check_flags().expect_err("must be refused");
            assert_eq!(err.to_string(), "--follow applies to --emit lines");
        }
        for emit in [None, Some(Emit::Lines)] {
            let config = Config {
                follow: true,
                emit,
                path: Some("Cargo.toml".to_string()),
                ..Config::default()
            };
            assert!(config.check_flags().is_ok(), "{emit:?}");
        }
        // No `PATH` is the current directory.
        for path in [None, Some("src".to_string())] {
            let config = Config {
                follow: true,
                path,
                ..Config::default()
            };
            let err = config.check_flags().expect_err("a directory is refused");
            assert_eq!(err.to_string(), "--follow needs one file, not a directory");
        }
        assert!(parse_clean(["recon", "-f"]).unwrap().follow);
        assert!(parse_clean(["recon", "--follow"]).unwrap().follow);
    }

    // ---- -e, -s, -u, -w (#440) ------------------------------------------

    /// Each short form parses to what its long form does. The fields are
    /// compared through `Debug` because `Config` has no `PartialEq`, and
    /// the whole struct is compared so a short form that set some other
    /// field too would show.
    #[test]
    fn short_flags_parse_to_the_same_config_as_their_long_forms() {
        let parsed = |args: &[&str]| {
            let mut argv = vec!["recon"];
            argv.extend_from_slice(args);
            format!("{:?}", parse_clean(argv).unwrap())
        };
        for (short, long) in [
            (&["-e", "files"][..], &["--emit", "files"][..]),
            (&["-s", "WiFi:retry"], &["--set", "WiFi:retry"]),
            (&["-s", "a", "-s", "b"], &["--set", "a", "--set", "b"]),
            (&["-u", "WiFi"], &["--unlist", "WiFi"]),
            (&["-l", "WiFi"], &["--list", "WiFi"]),
            (&["-w"], &["--warnings"]),
        ] {
            assert_eq!(parsed(short), parsed(long), "{short:?} vs {long:?}");
        }
        assert_ne!(parsed(&["-w"]), parsed(&[]), "-w must set something");
    }

    /// The issue's example line, all short forms together.
    #[test]
    fn short_flags_combine() {
        use crate::emit::Emit;
        let config =
            parse_clean(["recon", "-b", "-s", "errors", "-e", "files", "/var/log"]).unwrap();
        assert!(config.batch);
        assert_eq!(config.set, ["errors"]);
        assert_eq!(config.emit, Some(Emit::Files));
    }

    /// `--hide-pane` and `--no-warnings` deliberately have no short form.
    #[test]
    fn hide_pane_and_no_warnings_have_no_short_form() {
        use clap::CommandFactory;
        let command = Config::command();
        for id in ["hide_pane", "no_warnings"] {
            let arg = command.get_arguments().find(|a| a.get_id() == id).unwrap();
            assert_eq!(arg.get_short(), None, "{id}");
        }
    }

    // ---- the log file (#500) ---------------------------------------------

    /// `--log-file` beats `RECON_LOG`, which clap reads for it, and both
    /// beat `[log] file` in the file.
    #[test]
    fn the_log_file_flag_reads_recon_log_and_beats_the_file() {
        use clap::CommandFactory;
        let command = Config::command();
        let arg = command
            .get_arguments()
            .find(|a| a.get_id() == "log_file")
            .unwrap();
        assert_eq!(arg.get_env(), Some(std::ffi::OsStr::new("RECON_LOG")));

        let path = fixture("log-file.toml", "[log]\nfile = '/from/the/file.log'\n");
        let file = load_from(&path).expect("valid");
        let mut config = parse_clean(["recon", "--log-file", "/from/the/flag.log"]).unwrap();
        config.apply(&file);
        assert_eq!(config.log_file, Some(PathBuf::from("/from/the/flag.log")));

        let mut config = Config::default();
        config.apply(&file);
        assert_eq!(config.log_file, Some(PathBuf::from("/from/the/file.log")));
    }

    #[test]
    fn the_log_size_settings_parse_and_default() {
        let path = fixture("log-size.toml", "[log]\nmax_mb = 7\nfiles = 1\n");
        let mut config = Config::default();
        config.apply(&load_from(&path).expect("valid"));
        assert_eq!(config.log_max_bytes(), 7 * 1024 * 1024);
        assert_eq!(config.log_files(), 1);

        assert_eq!(Config::default().log_max_bytes(), 50 * 1024 * 1024);
        assert_eq!(Config::default().log_files(), 2);
    }

    /// `[terminal] status` (#638): `auto` when the file does not say, and a
    /// value that is not one of the three is refused with its line.
    #[test]
    fn the_terminal_status_setting_parses_defaults_and_refuses_a_bad_value() {
        use crate::program_status::Setting;
        assert_eq!(Config::default().terminal_status(), Setting::Auto);
        for (name, setting) in [
            ("auto", Setting::Auto),
            ("on", Setting::On),
            ("off", Setting::Off),
        ] {
            let path = fixture(
                &format!("terminal-status-{name}.toml"),
                &format!("[terminal]\nstatus = \"{name}\"\n"),
            );
            let mut config = Config::default();
            config.apply(&load_from(&path).expect(name));
            assert_eq!(config.terminal_status(), setting, "{name}");
        }
        let path = fixture(
            "terminal-status-bad.toml",
            "[terminal]\nstatus = \"maybe\"\n",
        );
        let err = load_from(&path).expect_err("maybe").to_string();
        assert!(err.contains("line 2"), "{err}");
    }

    /// A bad size is refused with the line, as each other setting is: a
    /// warning in a panel is easy to miss, and then the log is not the size
    /// the user asked for.
    #[test]
    fn a_bad_log_size_is_refused_with_its_line() {
        for (index, (key, value)) in [
            ("max_mb", "0"),
            ("files", "-1"),
            ("files", "\"two\""),
            ("max_mb", "1.5"),
        ]
        .into_iter()
        .enumerate()
        {
            let path = fixture(
                &format!("log-size-bad-{index}.toml"),
                &format!("[log]\n{key} = {value}\n"),
            );
            let err = load_from(&path).expect_err(value).to_string();
            assert!(err.contains(key), "{value}: {err}");
            assert!(err.contains("line 2"), "{value}: {err}");
        }
    }

    /// The top-level keys of #500 never shipped in a release, so they are
    /// not aliases: an old one is refused, which tells the user to move it.
    #[test]
    fn the_top_level_log_keys_are_refused() {
        for (index, (key, value)) in [
            ("log_file", "'/x.log'"),
            ("log_max_mb", "7"),
            ("log_files", "1"),
        ]
        .into_iter()
        .enumerate()
        {
            let path = fixture(
                &format!("log-top-level-{index}.toml"),
                &format!("{key} = {value}\n"),
            );
            let err = load_from(&path).expect_err(key).to_string();
            assert!(err.contains(key), "{key}: {err}");
        }
    }

    /// A leading `~` is the home directory (#505); nothing else changes.
    #[test]
    fn expand_tilde_replaces_only_a_leading_tilde() {
        let home = Some("/home/me");
        let expand = |path: &str| expand_tilde(Path::new(path), home);
        assert_eq!(
            expand("~/logs/recon.log"),
            PathBuf::from("/home/me/logs/recon.log")
        );
        assert_eq!(expand("~"), PathBuf::from("/home/me"));
        assert_eq!(expand("a/~/b"), PathBuf::from("a/~/b"));
        assert_eq!(expand("~bob/x"), PathBuf::from("~bob/x"));
        assert_eq!(expand("/abs/x"), PathBuf::from("/abs/x"));
        assert_eq!(expand("$HOME/x"), PathBuf::from("$HOME/x"));
    }

    /// With no home to go to, the path stays as the user wrote it.
    #[test]
    fn expand_tilde_without_a_home_changes_nothing() {
        for home in [None, Some("")] {
            assert_eq!(
                expand_tilde(Path::new("~/x"), home),
                PathBuf::from("~/x"),
                "{home:?}"
            );
        }
    }

    // ---- -b, --batch (#439) ----------------------------------------------

    #[test]
    fn batch_has_a_short_and_a_long_spelling_and_is_off_by_default() {
        assert!(!parse_clean(["recon"]).unwrap().batch);
        assert!(!Config::default().batch);
        assert!(parse_clean(["recon", "-b"]).unwrap().batch);
        assert!(parse_clean(["recon", "--batch"]).unwrap().batch);
    }

    /// `lines` is the common case, so `-b` alone asks for it. `-n` is
    /// accepted with it: the default is in place before `check_flags`.
    #[test]
    fn batch_without_emit_emits_lines() {
        use crate::emit::Emit;
        let mut config = parse_clean(["recon", "-b", "-n"]).unwrap();
        config.default_batch_emit();
        assert_eq!(config.emit, Some(Emit::Lines));
        assert!(config.check_flags().is_ok());
    }

    #[test]
    fn batch_keeps_an_emit_that_was_given() {
        use crate::emit::Emit;
        for (flag, kind) in [("files", Emit::Files), ("cwd", Emit::Cwd)] {
            let mut config = parse_clean(["recon", "-b", "--emit", flag]).unwrap();
            config.default_batch_emit();
            assert_eq!(config.emit, Some(kind), "{flag}");
        }
    }

    #[test]
    fn no_batch_leaves_emit_unset() {
        let mut config = parse_clean(["recon"]).unwrap();
        config.default_batch_emit();
        assert_eq!(config.emit, None);
    }

    /// Two triggers: `--batch`, or `--emit` with stdin that is not a
    /// terminal. The second is kept so a pipe or a cron job needs no flag.
    #[test]
    fn batch_mode_starts_on_the_flag_or_on_emit_without_a_terminal() {
        use crate::emit::Emit;
        let config = |batch, emit| Config {
            emit,
            batch,
            ..Config::default()
        };
        // (batch, emit, stdin is a terminal) => batch mode
        for (batch, emit, tty, expected) in [
            (false, None, true, false),
            (false, None, false, false),
            (false, Some(Emit::Lines), true, false),
            (false, Some(Emit::Lines), false, true),
            (true, Some(Emit::Lines), true, true),
            (true, Some(Emit::Files), false, true),
        ] {
            assert_eq!(
                config(batch, emit).batch_mode(tty),
                expected,
                "batch {batch}, emit {emit:?}, tty {tty}"
            );
        }
    }

    // ---- --set, --hide, -q (#143, batch) -------------------------------

    #[test]
    fn set_splits_at_the_first_colon_and_repeats() {
        let config =
            parse_clean(["recon", "--set", "Bugs", "--set", "WiFi:bug:32"]).expect("parses");

        assert_eq!(
            config.sets_to_enable(),
            vec![
                SetSpec {
                    name: "Bugs".to_string(),
                    keep: false,
                    items: None,
                },
                SetSpec {
                    name: "WiFi".to_string(),
                    keep: false,
                    items: Some(vec!["bug:32".to_string()]),
                },
            ]
        );
    }

    /// After the colon, a comma-separated list of profiles and filter
    /// names (#441).
    #[test]
    fn set_splits_its_list_at_each_comma() {
        let config = parse_clean(["recon", "--set", "errors:default,INFO"]).expect("parses");

        assert_eq!(
            config.sets_to_enable(),
            vec![SetSpec {
                name: "errors".to_string(),
                keep: false,
                items: Some(vec!["default".to_string(), "INFO".to_string()]),
            }]
        );
    }

    /// A `+` before the name keeps the set's earlier state (#538); the
    /// signs of the items are left for the set to read.
    #[test]
    fn set_reads_a_plus_before_the_name_as_keep() {
        let config =
            parse_clean(["recon", "--set", "+errors:-INFO,+-x", "--set", "+WiFi"]).expect("parses");

        assert_eq!(
            config.sets_to_enable(),
            vec![
                SetSpec {
                    name: "errors".to_string(),
                    keep: true,
                    items: Some(vec!["-INFO".to_string(), "+-x".to_string()]),
                },
                SetSpec {
                    name: "WiFi".to_string(),
                    keep: true,
                    items: None,
                },
            ]
        );
    }

    #[test]
    fn unlist_repeats_and_defaults_empty() {
        let config =
            parse_clean(["recon", "--unlist", "Bugs", "--unlist", "WiFi"]).expect("parses");
        assert_eq!(config.unlist, ["Bugs", "WiFi"]);
        let unlist = Config::default().unlist;
        assert!(unlist.is_empty(), "{unlist:?}");
    }

    #[test]
    fn list_repeats_and_defaults_empty() {
        let config = parse_clean(["recon", "--list", "Bugs", "-l", "WiFi"]).expect("parses");
        assert_eq!(config.list, ["Bugs", "WiFi"]);
        let list = Config::default().list;
        assert!(list.is_empty(), "{list:?}");
    }

    /// `--list` names a set the way `--unlist` does (#545): a known one
    /// passes, an unknown one is refused with the same message.
    #[test]
    fn check_sets_refuses_an_unknown_list_name() {
        let sets = [set_with_profile("Bugs", "p")];
        let config = Config {
            list: vec!["Bugs".to_string()],
            ..Config::default()
        };
        assert!(config.check_sets(&sets).is_ok());

        let config = Config {
            list: vec!["Foo".to_string()],
            ..Config::default()
        };
        let err = config.check_sets(&sets).expect_err("refused");
        assert_eq!(
            err.to_string(),
            "unknown set \"Foo\"; the set files define: Bugs"
        );
    }

    /// `--list X --unlist X` asks for two opposite things and is refused
    /// (#545). `--list X --set X` is not: an enabled set is also listed.
    #[test]
    fn check_sets_refuses_list_and_unlist_of_one_set() {
        let sets = [set_with_profile("Bugs", "p"), set_with_profile("WiFi", "q")];
        let config = Config {
            list: vec!["Bugs".to_string()],
            unlist: vec!["Bugs".to_string()],
            ..Config::default()
        };
        let err = config.check_sets(&sets).expect_err("refused");
        assert_eq!(
            err.to_string(),
            "--list and --unlist both name the set \"Bugs\""
        );

        let config = Config {
            list: vec!["Bugs".to_string()],
            set: vec!["Bugs".to_string()],
            unlist: vec!["WiFi".to_string()],
            ..Config::default()
        };
        assert!(config.check_sets(&sets).is_ok(), "--set wins over --list");
    }

    /// `--unlist` names a set the way `--set` does (#283): a known one,
    /// the built-in set included, passes; an unknown one is refused with
    /// the same message.
    #[test]
    fn check_sets_refuses_an_unknown_unlist_name() {
        let sets = [
            set_with_profile("Bugs", "p"),
            crate::filter::test_support::builtin_override(50, false),
        ];
        for name in ["Bugs", "code"] {
            let config = Config {
                unlist: vec![name.to_string()],
                ..Config::default()
            };
            assert!(config.check_sets(&sets).is_ok(), "{name}");
        }

        let config = Config {
            unlist: vec!["Foo".to_string()],
            ..Config::default()
        };
        let err = config.check_sets(&sets).expect_err("refused");
        assert_eq!(
            err.to_string(),
            "unknown set \"Foo\"; the set files define: Bugs; built in: code"
        );
    }

    /// A signed item, an escaped one and `@all` pass the same check a plain
    /// item does; the name after the sign must still be known (#538).
    #[test]
    fn check_sets_reads_signed_items_and_at_all() {
        let sets = [set_with_profile("Bugs", "p")];
        for spec in ["+Bugs:-x", "Bugs:p,-x,+x", "Bugs:@all,-p", "+Bugs"] {
            let config = Config {
                set: vec![spec.to_string()],
                ..Config::default()
            };
            assert!(config.check_sets(&sets).is_ok(), "{spec}");
        }

        let config = Config {
            set: vec!["Bugs:p,-nope".to_string()],
            ..Config::default()
        };
        let err = config.check_sets(&sets).expect_err("refused");
        assert!(
            matches!(
                err,
                ConfigError::UnknownSetItem { ref name, .. } if name == "-nope"
            ),
            "{err}"
        );
    }

    /// A list that starts by turning a filter off, with no `+`, turns off
    /// a filter that is already off: a hint names the two forms the user
    /// probably meant (#538). A `+`, or a first item that turns on, gets
    /// none.
    #[test]
    fn set_hints_name_a_list_that_starts_with_a_minus_item() {
        let config = parse_clean([
            "recon",
            "--set",
            "Bugs:-x",
            "--set",
            "+Bugs:-x",
            "--set",
            "Bugs:p,-x",
            "--set",
            "Bugs:+-x",
        ])
        .expect("parses");

        assert_eq!(
            config.set_hints(),
            [
                "--set Bugs:-x: the list starts with all filters off, so `-x` changes \
              nothing; for the default profile without it, write `Bugs:default,-x`; \
              to change the earlier state, write `+Bugs:-x`"
            ]
        );
    }

    /// `--set X --unlist X` asks for two opposite things; neither wins
    /// silently (#283). A profile on the `--set` does not hide the clash.
    #[test]
    fn check_sets_refuses_set_and_unlist_of_one_set() {
        let sets = [set_with_profile("Bugs", "p"), set_with_profile("WiFi", "q")];
        for spec in ["Bugs", "Bugs:p", "+Bugs:-x"] {
            let config = Config {
                set: vec![spec.to_string()],
                unlist: vec!["Bugs".to_string()],
                ..Config::default()
            };
            let err = config.check_sets(&sets).expect_err("refused");
            assert_eq!(
                err.to_string(),
                "--set and --unlist both name the set \"Bugs\"",
                "{spec}"
            );
        }

        let config = Config {
            set: vec!["WiFi".to_string()],
            unlist: vec!["Bugs".to_string()],
            ..Config::default()
        };
        assert!(config.check_sets(&sets).is_ok(), "two different sets");
    }

    #[test]
    fn hide_and_quiet_parse_and_default_off() {
        let config = parse_clean(["recon", "--hide", "-q"]).expect("parses");
        assert!(config.hide);
        assert!(config.quiet);

        let config = parse_clean(["recon", "--quiet"]).expect("parses");
        assert!(config.quiet);

        assert!(!Config::default().hide);
        assert!(!Config::default().quiet);
        let set = Config::default().set;
        assert!(set.is_empty(), "{set:?}");
    }

    #[test]
    fn warnings_are_on_when_nothing_says_otherwise() {
        assert!(Config::default().warnings());
    }

    #[test]
    fn the_file_can_turn_warnings_off() {
        let mut config = Config::default();
        config.apply(&FileConfig {
            warnings: Some(false),
            ..FileConfig::default()
        });
        assert!(!config.warnings());
    }

    #[test]
    fn a_flag_beats_the_file() {
        let mut config = Config {
            warnings: true,
            ..Config::default()
        };
        config.apply(&FileConfig {
            warnings: Some(false),
            ..FileConfig::default()
        });
        assert!(
            config.warnings(),
            "the file may only fill a hole the flag left"
        );
    }

    #[test]
    fn no_warnings_turns_them_off_whatever_the_file_says() {
        let mut config = Config {
            no_warnings: true,
            ..Config::default()
        };
        config.apply(&FileConfig {
            warnings: Some(true),
            ..FileConfig::default()
        });
        assert!(!config.warnings());
    }

    /// `--warnings` takes no value (#365). With one, `recon --warnings app.log`
    /// read the path as the value and refused it as "not a boolean".
    #[test]
    fn warnings_takes_no_value_so_a_path_after_it_is_the_path() {
        let config = parse_clean(["recon", "--warnings", "app.log"])
            .expect("a path after --warnings must parse");
        assert!(config.warnings);
        assert_eq!(config.path.as_deref(), Some("app.log"));
    }

    #[test]
    fn the_environment_turns_warnings_off_and_the_flag_beats_it() {
        let mut config = Config {
            warnings_setting: warnings_from_env(Some("false")).expect("valid"),
            ..Config::default()
        };
        assert!(!config.warnings());

        config.warnings = true;
        assert!(config.warnings(), "--warnings wins over RECON_WARNINGS");
    }

    /// The environment beats the file, as every other variable does.
    #[test]
    fn the_environment_beats_the_file() {
        let mut config = Config {
            warnings_setting: warnings_from_env(Some("true")).expect("valid"),
            ..Config::default()
        };
        config.apply(&FileConfig {
            warnings: Some(false),
            ..FileConfig::default()
        });
        assert!(config.warnings());
    }

    #[test]
    fn warnings_from_env_reads_true_false_or_nothing() {
        assert_eq!(warnings_from_env(None).unwrap(), None);
        assert_eq!(warnings_from_env(Some("true")).unwrap(), Some(true));
        assert_eq!(warnings_from_env(Some("false")).unwrap(), Some(false));
        let err = warnings_from_env(Some("off")).unwrap_err().to_string();
        assert!(
            err.contains("RECON_WARNINGS") && err.contains("\"off\""),
            "the message names the variable and the value: {err}"
        );
    }

    /// Giving both is not an error: `--no-warnings` wins. The conflict this
    /// replaces also fired on a value from `RECON_WARNINGS`, so exporting the
    /// variable made `--no-warnings` refuse to start recon at all.
    #[test]
    fn no_warnings_wins_when_both_flags_are_given() {
        let config = parse_clean(["recon", "--warnings", "--no-warnings"])
            .expect("both flags together must parse");
        assert!(!config.warnings());
    }

    /// A loaded set named `name` with one filter `x` and one profile.
    fn set_with_profile(name: &str, profile: &str) -> crate::filter::LoadedSet {
        let mut set = crate::filter::test_support::loaded(name, 50, false, &["x"]);
        set.profiles
            .insert(profile.to_string(), vec!["x".to_string()]);
        set
    }

    #[test]
    fn check_sets_accepts_a_known_set_with_and_without_a_profile() {
        let sets = [set_with_profile("Bugs", "p")];

        let plain = Config {
            set: vec!["Bugs".to_string()],
            ..Config::default()
        };
        assert!(plain.check_sets(&sets).is_ok());

        let with_profile = Config {
            set: vec!["Bugs:p".to_string()],
            ..Config::default()
        };
        assert!(with_profile.check_sets(&sets).is_ok());

        assert!(
            Config::default().check_sets(&[]).is_ok(),
            "no --set: nothing to check"
        );
    }

    /// The loader always supplies the built-in set, so `--set code`
    /// and a profile on it pass the same check a file set does (#220).
    #[test]
    fn check_sets_accepts_the_builtin_set_and_its_profiles() {
        let sets = [crate::filter::test_support::builtin_with_profiles(
            false,
            &[("typedefs", &["types"])],
        )];

        for spec in ["code", "code:typedefs", "code:types"] {
            let config = Config {
                set: vec![spec.to_string()],
                ..Config::default()
            };
            assert!(config.check_sets(&sets).is_ok(), "{spec}");
        }

        let config = Config {
            set: vec!["code:nope".to_string()],
            ..Config::default()
        };
        let err = config.check_sets(&sets).expect_err("refused");
        assert_eq!(
            err.to_string(),
            "\"nope\" is not a profile or a named filter of set \"code\"; \
             profiles: typedefs; named filters: functions, methods, classes, structs, enums, \
             types, interfaces, modules, impls, constants, macros, sections"
        );
    }

    /// #769 named two built-in filters: `methods` is new, and `traits` is
    /// now `interfaces`. `--set` takes the new names and refuses the old one.
    #[test]
    fn check_sets_takes_the_built_in_filter_names_of_769() {
        let sets = [crate::filter::test_support::builtin_with_profiles(
            false,
            &[],
        )];
        let check = |spec: &str| {
            Config {
                set: vec![spec.to_string()],
                ..Config::default()
            }
            .check_sets(&sets)
        };
        assert!(check("code:methods,interfaces").is_ok());
        let message = check("code:traits").expect_err("refused").to_string();
        assert!(
            message.starts_with("\"traits\" is not a profile or a named filter of set \"code\""),
            "{message}"
        );
        assert!(message.contains("interfaces"), "{message}");
    }

    /// The built-in set is listed apart from the file's own: the message
    /// says what `filters.toml` defines, and it does not define that one.
    #[test]
    fn an_unknown_set_lists_the_builtin_set_apart_from_the_file_s() {
        let sets = [
            set_with_profile("Bugs", "p"),
            crate::filter::test_support::builtin_override(50, false),
        ];
        let config = Config {
            set: vec!["Foo".to_string()],
            ..Config::default()
        };

        let err = config.check_sets(&sets).expect_err("refused");

        assert_eq!(
            err.to_string(),
            "unknown set \"Foo\"; the set files define: Bugs; built in: code"
        );
    }

    #[test]
    fn an_unknown_set_names_the_known_ones() {
        let sets = [set_with_profile("Bugs", "p"), set_with_profile("WiFi", "q")];
        let config = Config {
            set: vec!["Foo".to_string()],
            ..Config::default()
        };

        let err = config.check_sets(&sets).expect_err("refused");

        assert!(matches!(err, ConfigError::UnknownSet { .. }), "{err:?}");
        assert_eq!(
            err.to_string(),
            "unknown set \"Foo\"; the set files define: Bugs, WiFi"
        );
    }

    #[test]
    fn an_unknown_set_with_no_file_says_none() {
        let config = Config {
            set: vec!["Foo".to_string()],
            ..Config::default()
        };

        let err = config.check_sets(&[]).expect_err("refused");

        assert_eq!(
            err.to_string(),
            "unknown set \"Foo\"; the set files define: none"
        );
    }

    #[test]
    fn an_unknown_profile_names_the_set_s_profiles() {
        let sets = [set_with_profile("Bugs", "p")];
        let config = Config {
            set: vec!["Bugs:nope".to_string()],
            ..Config::default()
        };

        let err = config.check_sets(&sets).expect_err("refused");

        assert!(matches!(err, ConfigError::UnknownSetItem { .. }), "{err:?}");
        assert_eq!(
            err.to_string(),
            "\"nope\" is not a profile or a named filter of set \"Bugs\"; \
             profiles: p; named filters: x"
        );
    }

    /// A list item may be a profile or a named filter, in any mix (#441).
    #[test]
    fn check_sets_accepts_profiles_and_named_filters_in_a_list() {
        let sets = [set_with_profile("Bugs", "p")];
        for spec in ["Bugs:x", "Bugs:p,x", "Bugs:p,p"] {
            let config = Config {
                set: vec![spec.to_string()],
                ..Config::default()
            };
            assert!(config.check_sets(&sets).is_ok(), "{spec}");
        }
    }

    /// Only a filter with its own `name` can be a list item (#441): one
    /// named by its pattern is refused, and the message leaves it out.
    #[test]
    fn check_sets_refuses_a_filter_that_has_no_name() {
        let mut set = set_with_profile("Bugs", "p");
        set.filters[0].named = false;
        let config = Config {
            set: vec!["Bugs:x".to_string()],
            ..Config::default()
        };

        let err = config.check_sets(&[set]).expect_err("refused");

        assert_eq!(
            err.to_string(),
            "\"x\" is not a profile or a named filter of set \"Bugs\"; \
             profiles: p; named filters: none"
        );
    }

    /// The built-in set's filters are named by kind (#441).
    #[test]
    fn check_sets_accepts_a_kind_name_for_the_builtin_set() {
        let sets = [crate::filter::test_support::builtin_override(50, false)];
        let config = Config {
            set: vec!["code:functions,structs".to_string()],
            ..Config::default()
        };
        assert!(config.check_sets(&sets).is_ok());
    }

    // ---- the editor settings --------------------------------------------

    #[test]
    fn the_editor_flags_parse() {
        let config = parse_clean([
            "recon",
            "--editor",
            "code {project} -g {file}:{line}",
            "--file-editor",
            "code -g {file}:{line}",
        ])
        .expect("parses");
        assert_eq!(
            config.editor.as_deref(),
            Some("code {project} -g {file}:{line}")
        );
        assert_eq!(config.file_editor.as_deref(), Some("code -g {file}:{line}"));
    }

    #[test]
    fn an_editor_section_parses() {
        let path = fixture(
            "editor.toml",
            "[editor]\nproject = 'zed {project} {file}:{line}'\nfile = 'zed -n {file}:{line}'\n",
        );
        let parsed = load_from(&path).expect("valid");
        let editor = parsed.editor.expect("the section is present");
        assert_eq!(
            editor.project.as_deref(),
            Some("zed {project} {file}:{line}")
        );
        assert_eq!(editor.file.as_deref(), Some("zed -n {file}:{line}"));
    }

    /// One line of config is meant to configure both keys, so `file` has to be
    /// optional inside a section that sets `project`.
    #[test]
    fn an_editor_section_may_set_project_alone() {
        let path = fixture(
            "editor-project-only.toml",
            "[editor]\nproject = 'subl {file}'\n",
        );
        let editor = load_from(&path).expect("valid").editor.expect("present");
        assert_eq!(editor.project.as_deref(), Some("subl {file}"));
        assert_eq!(editor.file, None);
    }

    /// `deny_unknown_fields` applies to the nested table too — a typo inside
    /// `[editor]` is exactly as invisible as one at the top level.
    #[test]
    fn an_unknown_key_inside_editor_is_rejected_and_named() {
        let path = fixture("editor-typo.toml", "[editor]\nporject = 'zed {file}'\n");
        let err = load_from(&path).expect_err("a typo'd key must fail");
        assert!(err.to_string().contains("porject"), "{err}");
    }

    /// The direction of the whole chain, on the settings that now have all four
    /// layers. Getting this backwards would make `config.toml` beat `--editor`,
    /// which is the bug `get_or_insert_with` exists to prevent.
    #[test]
    fn the_file_only_fills_holes_the_cli_left() {
        let file = FileConfig {
            editor: Some(EditorConfig {
                project: Some("from-file {file}".to_string()),
                file: Some("from-file-solo {file}".to_string()),
            }),
            ..FileConfig::default()
        };

        let mut set_on_the_cli = Config {
            editor: Some("from-cli {file}".to_string()),
            ..Config::default()
        };
        set_on_the_cli.apply(&file);
        assert_eq!(set_on_the_cli.editor.as_deref(), Some("from-cli {file}"));
        // The hole the CLI left is still filled, and `o` runs it rather than
        // a template derived from `--editor` (#384).
        assert_eq!(
            set_on_the_cli.file_editor.as_deref(),
            Some("from-file-solo {file}")
        );
        assert_eq!(
            set_on_the_cli.editor_templates().file,
            "from-file-solo {file}"
        );

        let mut unset = Config::default();
        unset.apply(&file);
        assert_eq!(unset.editor.as_deref(), Some("from-file {file}"));
    }

    /// A file with no `[editor]` at all must leave both settings alone rather
    /// than clearing them.
    #[test]
    fn a_file_without_an_editor_section_changes_nothing() {
        let mut config = Config {
            editor: Some("from-cli {file}".to_string()),
            ..Config::default()
        };
        config.apply(&FileConfig::default());
        assert_eq!(config.editor.as_deref(), Some("from-cli {file}"));
    }

    // ---- --print-editor-config -------------------------------------------

    /// Bare, it means "guess"; with a value, it means that flavour. The bare
    /// form is the one people will actually type.
    #[test]
    fn print_editor_config_takes_an_optional_flavour() {
        let bare = parse_clean(["recon", "--print-editor-config"]).expect("parses");
        assert_eq!(bare.print_editor_config.as_deref(), Some("auto"));

        let named = parse_clean(["recon", "--print-editor-config", "vscode"]).expect("parses");
        assert_eq!(named.print_editor_config.as_deref(), Some("vscode"));

        let absent = parse_clean(["recon"]).expect("parses");
        assert_eq!(absent.print_editor_config, None);
    }

    /// The flavour is a closed list (#365), so a path after the flag is
    /// refused by name rather than taken for a flavour.
    #[test]
    fn print_editor_config_refuses_a_flavour_it_does_not_know() {
        let err = parse_clean(["recon", "--print-editor-config", "app.log"])
            .unwrap_err()
            .to_string();
        assert!(err.contains("app.log") && err.contains("vscode"), "{err}");
    }

    /// `--set` can have no effect on a command that reads no set file, so
    /// clap refuses the pair before any file is read (#247).
    #[test]
    fn print_editor_config_refuses_set() {
        let err = parse_clean(["recon", "--print-editor-config", "--set", "Bogus"]).unwrap_err();
        assert_eq!(err.kind(), clap::error::ErrorKind::ArgumentConflict);
    }

    // ---- --print-keymap ----------------------------------------------------

    #[test]
    fn print_keymap_takes_effective_or_defaults() {
        let bare = parse_clean(["recon", "--print-keymap"]).expect("parses");
        assert_eq!(bare.print_keymap, Some(PrintKeymap::Effective));

        let defaults = parse_clean(["recon", "--print-keymap", "defaults"]).expect("parses");
        assert_eq!(defaults.print_keymap, Some(PrintKeymap::Defaults));
    }

    /// #365: `default` and `app.log` are refused, not read as "the map in
    /// force", and the message lists what is accepted.
    #[test]
    fn print_keymap_refuses_anything_else() {
        for word in ["default", "app.log"] {
            let err = parse_clean(["recon", "--print-keymap", word])
                .unwrap_err()
                .to_string();
            assert!(err.contains("defaults"), "{word}: {err}");
        }
    }

    // ---- --demo and --list-demos (#674) ----------------------------------

    #[test]
    fn demo_takes_a_name_and_list_demos_takes_none() {
        let demo = parse_clean(["recon", "--demo", "filter-stack"]).expect("parses");
        assert_eq!(demo.demo.as_deref(), Some("filter-stack"));
        assert!(!demo.list_demos);

        let listed = parse_clean(["recon", "--list-demos"]).expect("parses");
        assert!(listed.list_demos);
        assert_eq!(listed.demo, None);

        let plain = parse_clean(["recon"]).expect("parses");
        assert_eq!(plain.demo, None);
        assert!(!plain.list_demos);
    }

    /// A flag that would have meant something beside a tour is refused by
    /// name, with the reason, rather than dropped in silence (#674).
    #[test]
    fn demo_refuses_every_flag_it_cannot_honour() {
        let cases: Vec<(Vec<&str>, &str)> = vec![
            (vec!["--set", "work"], "--set"),
            (vec!["--emit", "lines"], "--emit"),
            (vec!["--filter-path", "."], "--filter-path"),
            (vec!["--batch"], "--batch"),
            (vec!["app.log"], "PATH"),
        ];
        for (args, flag) in cases {
            let mut line = vec!["recon", "--demo", "filter-stack"];
            line.extend(args);
            let config = parse_clean(line.iter().copied()).expect("parses");
            let err = config.check_demo().expect_err("must refuse").to_string();
            assert!(err.contains(flag), "{flag}: {err}");
            assert!(err.contains("--demo"), "names what asked: {err}");
            assert!(err.contains(':'), "gives a reason: {err}");
        }
    }

    /// The print commands write a report and end the run, so a tour beside
    /// one never starts (#674).
    #[test]
    fn a_tour_refuses_the_print_commands() {
        for flag in ["--print-editor-config", "--print-keymap", "--print-startup"] {
            let demo = parse_clean(["recon", "--demo", "filter-stack", flag])
                .expect("parses")
                .check_demo()
                .expect_err("must refuse")
                .to_string();
            assert!(demo.contains(flag), "{flag}: {demo}");

            let listed = parse_clean(["recon", "--list-demos", flag])
                .expect("parses")
                .check_demo()
                .expect_err("must refuse")
                .to_string();
            assert!(listed.contains(flag), "{flag}: {listed}");
        }
    }

    #[test]
    fn the_two_tour_flags_refuse_each_other() {
        let config =
            parse_clean(["recon", "--demo", "filter-stack", "--list-demos"]).expect("parses");
        let err = config.check_demo().expect_err("must refuse").to_string();
        assert!(err.contains("--list-demos"), "{err}");
    }

    /// Nothing to refuse on any other start, so a broken `config.toml` and a
    /// conflict between two ordinary flags keep their own paths.
    #[test]
    fn an_ordinary_start_is_not_checked_against_the_tours() {
        let config = parse_clean(["recon", "--batch", "--set", "work", "app.log"]).expect("parses");
        config.check_demo().expect("nothing to refuse");
    }

    // ---- the filter palette ----------------------------------------------

    /// #62's second half. The list replaces the built-in palette wholesale —
    /// see [`FiltersConfig`] for why it is not a per-slot merge.
    #[test]
    fn a_filters_palette_parses() {
        let path = fixture(
            "filters-palette.toml",
            "[filters]\npalette = ['red', 'blue', 'green']\n",
        );
        let filters = load_from(&path).expect("valid").filters.expect("present");
        assert_eq!(
            filters.palette,
            Some(vec![Color::Red, Color::Blue, Color::Green])
        );
    }

    /// `advanced_step_limit` (#474) reaches the resolved config, and the
    /// default is Oniguruma's own limit.
    #[test]
    fn the_advanced_step_limit_parses_and_defaults() {
        let path = fixture(
            "filters-step-limit.toml",
            "[filters]\nadvanced_step_limit = 5000\n",
        );
        let file = load_from(&path).expect("valid");
        let mut config = Config::default();
        config.apply(&file);
        assert_eq!(config.advanced_step_limit(), 5000);
        assert_eq!(
            Config::default().advanced_step_limit(),
            crate::filter::DEFAULT_STEP_LIMIT
        );
    }

    /// Oniguruma reads a limit of 0 as no limit at all, which is the one
    /// thing the setting exists to prevent.
    #[test]
    fn an_advanced_step_limit_of_zero_is_refused() {
        let path = fixture(
            "filters-step-limit-zero.toml",
            "[filters]\nadvanced_step_limit = 0\n",
        );
        let err = load_from(&path).expect_err("0 is no limit").to_string();
        assert!(err.contains("advanced_step_limit"), "{err}");
    }

    /// All three spellings ratatui's own parser accepts, because a user who
    /// wants a colour outside the sixteen ANSI names needs one of the other
    /// two and should not have to discover which by trial and error.
    #[test]
    fn a_palette_entry_may_be_a_name_a_hex_or_an_index() {
        let path = fixture(
            "filters-palette-forms.toml",
            "[filters]\npalette = ['magenta', '#00FF00', '220']\n",
        );
        let filters = load_from(&path).expect("valid").filters.expect("present");
        assert_eq!(
            filters.palette,
            Some(vec![
                Color::Magenta,
                Color::Rgb(0, 255, 0),
                Color::Indexed(220),
            ])
        );
    }

    #[test]
    fn an_unparseable_colour_is_a_parse_error_naming_the_file() {
        let path = fixture(
            "filters-palette-bad.toml",
            "[filters]\npalette = ['red', 'octarine']\n",
        );
        let err = load_from(&path).expect_err("an unknown colour must fail");
        assert!(
            matches!(err, ConfigError::Parse { .. }),
            "expected a parse error, got {err:?}"
        );
        assert!(
            err.to_string().contains("filters-palette-bad.toml"),
            "the error must name the file: {err}"
        );
    }

    /// ratatui's own message for a bad colour is "Failed to parse Colors",
    /// which does not say what a good one looks like. In a hand-edited config
    /// file that is the difference between a one-second fix and a trip to the
    /// source, so recon replaces it.
    #[test]
    fn an_unparseable_colour_says_what_is_accepted() {
        let path = fixture(
            "filters-palette-guidance.toml",
            "[filters]\npalette = ['octarine']\n",
        );
        let rendered = load_from(&path)
            .expect_err("an unknown colour must fail")
            .to_string();

        assert!(
            rendered.contains("octarine"),
            "the error must quote the offending value: {rendered}"
        );
        for expected in ["#RRGGBB", "0-255", "magenta"] {
            assert!(
                rendered.contains(expected),
                "the error must show the {expected:?} form: {rendered}"
            );
        }
    }

    /// `palette = []` reads as "no colours at all", which is not a thing a
    /// filter list can be rendered with — `ActiveFilters` would divide by zero
    /// on the first filter added, i.e. long after startup, with the file
    /// already open. Rejecting it here trades a panic for a message that names
    /// the file.
    #[test]
    fn an_empty_palette_is_rejected() {
        let path = fixture("filters-palette-empty.toml", "[filters]\npalette = []\n");
        let err = load_from(&path).expect_err("an empty palette must fail");
        let rendered = err.to_string();
        assert!(
            rendered.contains("at least one colour"),
            "the error must say what is wrong: {rendered}"
        );
    }

    /// `deny_unknown_fields` reaches into `[filters]` too, same as `[editor]`.
    #[test]
    fn an_unknown_key_inside_filters_is_rejected_and_named() {
        let path = fixture("filters-typo.toml", "[filters]\npallete = ['red']\n");
        let err = load_from(&path).expect_err("a typo'd key must fail");
        assert!(err.to_string().contains("pallete"), "{err}");
    }

    /// `[layout] hide_panes` (#300) parses the three pane names, and the
    /// file layer fills `hide_pane` when the flag left it empty.
    #[test]
    fn layout_hide_panes_reaches_the_resolved_config() {
        use crate::panes::Pane;
        let path = fixture(
            "layout-hide.toml",
            "[layout]\nhide_panes = [\"explorer\", \"filters\"]\n",
        );
        let file = load_from(&path).expect("a valid [layout]");
        let mut config = Config::default();
        config.apply(&file);
        assert_eq!(config.hide_panes(), [Pane::Explorer, Pane::Filters]);
    }

    /// #517: `[stdin] delete_temp_file` reaches the resolved config, and
    /// with no `[stdin]` the temporary file is left for the OS.
    #[test]
    fn stdin_delete_temp_file_reaches_the_resolved_config() {
        assert!(!Config::default().delete_stdin_temp_file());

        let path = fixture("stdin-delete.toml", "[stdin]\ndelete_temp_file = true\n");
        let file = load_from(&path).expect("a valid [stdin]");
        let mut config = Config::default();
        config.apply(&file);
        assert!(config.delete_stdin_temp_file());
    }

    /// #741: `[index] auto = false` reaches the resolved config, and with
    /// no `[index]` recon starts the project index on its own.
    #[test]
    fn index_auto_reaches_the_resolved_config() {
        assert!(Config::default().index_auto());

        let path = fixture("index-auto.toml", "[index]\nauto = false\n");
        let file = load_from(&path).expect("a valid [index]");
        let mut config = Config::default();
        config.apply(&file);
        assert!(!config.index_auto());
    }

    /// #651: `-x`/`--fail-fast` stops a batch run at its first failed
    /// file. `[batch] fail_fast` sets it for every run, the flag wins over
    /// the file, and `--no-fail-fast` turns it off. Off by default.
    #[test]
    fn fail_fast_comes_from_the_flags_then_batch_config() {
        let resolved = |args: &[&str], toml: Option<&str>| {
            let mut argv = vec!["recon"];
            argv.extend_from_slice(args);
            let mut config = parse_clean(argv).expect("parses");
            if let Some(toml) = toml {
                let path = fixture(&format!("fail-fast-{}.toml", args.len()), toml);
                config.apply(&load_from(&path).expect("a valid [batch]"));
            }
            config.fail_fast()
        };
        let on = "[batch]\nfail_fast = true\n";

        assert!(!resolved(&[], None));
        assert!(resolved(&["-x"], None));
        assert!(resolved(&["--fail-fast"], None));
        assert!(resolved(&[], Some(on)));
        assert!(!resolved(&["--no-fail-fast"], Some(on)));
        assert!(!resolved(&["--fail-fast", "--no-fail-fast"], None));
    }

    /// #573: `[spool] dir` is where a command view's spool is made, with a
    /// leading `~` as the home directory. With no `[spool]`, it is the
    /// system's temporary directory.
    #[test]
    fn spool_dir_reaches_the_resolved_config() {
        assert_eq!(Config::default().spool_dir(None), std::env::temp_dir());

        let path = fixture("spool-dir.toml", "[spool]\ndir = \"~/spools\"\n");
        let file = load_from(&path).expect("a valid [spool]");
        let mut config = Config::default();
        config.apply(&file);
        assert_eq!(
            config.spool_dir(Some("/home/u")),
            Path::new("/home/u/spools")
        );

        let typo = fixture("spool-typo.toml", "[spool]\ndri = \"/x\"\n");
        let err = load_from(&typo).expect_err("a typo is refused");
        assert!(err.to_string().contains("dri"), "{err}");
    }

    /// #517: `-` in the TUI opens the file stdin is copied into, followed,
    /// with the explorer hidden — unless the flag or the file chose the
    /// panes to hide.
    #[test]
    fn reading_stdin_into_a_file_follows_it_and_hides_the_explorer() {
        use crate::panes::Pane;
        let file = Path::new("/tmp/recon-stdin.txt");
        let mut config = parse_clean(["recon", "-"]).expect("parses");

        config.read_stdin_into(file);

        assert_eq!(config.path.as_deref(), Some("/tmp/recon-stdin.txt"));
        assert!(config.follow);
        assert_eq!(config.hide_panes(), [Pane::Explorer]);

        let mut chosen = parse_clean(["recon", "--hide-pane", "filters", "-"]).expect("parses");
        chosen.read_stdin_into(file);
        assert_eq!(chosen.hide_panes(), [Pane::Filters]);
    }

    /// A name other than the three is refused, and the error names it.
    #[test]
    fn an_unknown_pane_name_is_rejected_and_named() {
        let path = fixture(
            "layout-bad.toml",
            "[layout]\nhide_panes = [\"navigator\"]\n",
        );
        let err = load_from(&path).expect_err("an unknown pane must fail");
        assert!(err.to_string().contains("navigator"), "{err}");
    }

    /// `--hide-pane` takes a comma-separated list, and it replaces the file's
    /// list whole rather than adding to it.
    #[test]
    fn the_hide_pane_flag_replaces_the_file_list() {
        use crate::panes::Pane;
        let mut config = parse_clean(["recon", "--hide-pane", "view,filters"]).expect("parses");
        assert_eq!(config.hide_panes(), [Pane::View, Pane::Filters]);
        config.apply(&FileConfig {
            layout: Some(LayoutConfig {
                hide_panes: Some(vec![Pane::Explorer]),
            }),
            ..FileConfig::default()
        });
        assert_eq!(config.hide_panes(), [Pane::View, Pane::Filters]);
    }

    /// Hiding all three panes stops recon with a config error, from either
    /// layer.
    #[test]
    fn hiding_every_pane_is_a_config_error() {
        let config =
            parse_clean(["recon", "--hide-pane", "explorer,view,filters"]).expect("parses");
        let err = config
            .check_panes()
            .expect_err("all three hidden must fail");
        assert!(matches!(err, ConfigError::AllPanesHidden), "{err:?}");

        let two = parse_clean(["recon", "--hide-pane", "explorer,view"]).expect("parses");
        assert!(two.check_panes().is_ok(), "two hidden is allowed");
    }

    /// There is no CLI flag for the palette, so the file layer is the only one
    /// that can set it — but `apply` must still fold it in, or the setting
    /// parses and then silently never applies.
    #[test]
    fn the_file_palette_reaches_the_resolved_config() {
        let file = FileConfig {
            filters: Some(FiltersConfig {
                palette: Some(vec![Color::Red, Color::Blue]),
                advanced_step_limit: None,
            }),
            ..FileConfig::default()
        };

        let mut config = Config::default();
        config.apply(&file);
        assert_eq!(config.filter_palette, Some(vec![Color::Red, Color::Blue]));
    }

    /// A file with no `[filters]` leaves the palette unset, which is what makes
    /// the compiled-in default the default.
    #[test]
    fn a_file_without_a_filters_section_leaves_the_palette_unset() {
        let mut config = Config::default();
        config.apply(&FileConfig::default());
        assert_eq!(config.filter_palette, None);
    }

    // ---- the view table -----------------------------------------------

    #[test]
    fn center_jumps_is_on_unless_the_file_turns_it_off() {
        assert!(Config::default().center_jumps(), "the default is on");

        let path = fixture("view-center-off.toml", "[view]\ncenter_jumps = false\n");
        let file = load_from(&path).expect("a valid file");
        let mut config = Config::default();
        config.apply(&file);
        assert!(!config.center_jumps(), "the file did not turn it off");
    }

    #[test]
    fn code_item_is_on_unless_the_file_turns_it_off() {
        assert!(Config::default().code_item(), "the default is on");

        let path = fixture("view-code-item-off.toml", "[view]\ncode_item = false\n");
        let file = load_from(&path).expect("a valid file");
        let mut config = Config::default();
        config.apply(&file);
        assert!(!config.code_item(), "the file did not turn it off");
    }

    #[test]
    fn comment_lines_is_a_count_or_all_and_a_flag_wins_over_the_file() {
        use crate::filter::CommentLines;
        assert_eq!(Config::default().comment_lines(), CommentLines::Count(0));

        for (text, want) in [
            ("2", CommentLines::Count(2)),
            ("-1", CommentLines::All),
            ("\"all\"", CommentLines::All),
        ] {
            let name = format!("view-comments-{}.toml", text.trim_matches('"'));
            let path = fixture(&name, &format!("[view]\ncomment_lines = {text}\n"));
            let file = load_from(&path).expect("a valid file");
            let mut config = Config::default();
            config.apply(&file);
            assert_eq!(config.comment_lines(), want, "comment_lines = {text}");
        }

        let path = fixture("view-comments-bad.toml", "[view]\ncomment_lines = -2\n");
        assert!(load_from(&path).is_err(), "-2 is not a count");

        let path = fixture("view-comments-flag.toml", "[view]\ncomment_lines = 3\n");
        let file = load_from(&path).expect("a valid file");
        let mut config = parse_clean(["recon", "--comment-lines", "all"]).expect("a valid flag");
        config.apply(&file);
        assert_eq!(config.comment_lines(), CommentLines::All, "the flag wins");
        let config = parse_clean(["recon", "--comment-lines", "-1"]).expect("-1 is a value");
        assert_eq!(config.comment_lines(), CommentLines::All);
        assert!(parse_clean(["recon", "--comment-lines", "x"]).is_err());
    }

    #[test]
    fn the_minimap_is_on_unless_the_file_turns_it_off() {
        assert!(Config::default().minimap(), "the default is on");

        let path = fixture("view-minimap-off.toml", "[view]\nminimap = false\n");
        let file = load_from(&path).expect("a valid file");
        let mut config = Config::default();
        config.apply(&file);
        assert!(!config.minimap(), "the file did not turn it off");
    }

    #[test]
    fn the_scroll_bar_is_on_unless_the_file_turns_it_off() {
        assert!(Config::default().scrollbar(), "the default is on");

        let path = fixture("view-scrollbar-off.toml", "[view]\nscrollbar = false\n");
        let file = load_from(&path).expect("a valid file");
        let mut config = Config::default();
        config.apply(&file);
        assert!(!config.scrollbar(), "the file did not turn it off");
    }

    /// `[filter_dirs]` gives personal lists for a filter directory (#603),
    /// keyed as the file writes the directory.
    #[test]
    fn filter_dirs_give_lists_by_directory() {
        let path = fixture(
            "filter-dirs.toml",
            "[filter_dirs.\"~/community/\"]\ninclude = [\"bingrep.*\"]\nignore = [\"broken*\"]\n\n\
             [filter_dirs.\"/team\"]\nignore = [\"old.*\"]\n",
        );
        let mut config = Config::default();
        config.apply(&load_from(&path).expect("a valid file"));
        let lists = &config.filter_dirs;
        let community = &lists[Path::new("~/community/")];
        let texts = |globs: &[crate::views::Glob]| -> Vec<String> {
            globs.iter().map(|glob| glob.text().to_string()).collect()
        };
        assert_eq!(
            community.include.as_deref().map(texts),
            Some(vec!["bingrep.*".to_string()])
        );
        assert_eq!(texts(&community.ignore), ["broken*"]);
        let team = &lists[Path::new("/team")];
        assert_eq!(team.include, None, "no include key is no include list");
        assert_eq!(texts(&team.ignore), ["old.*"]);
    }

    #[test]
    fn a_bad_filter_dirs_glob_or_key_is_refused() {
        let bad_glob = fixture(
            "filter-dirs-bad-glob.toml",
            "[filter_dirs.\"/team\"]\ninclude = [\"{a,b\"]\n",
        );
        let err = load_from(&bad_glob).expect_err("refused");
        assert!(err.to_string().contains("{a,b"), "{err}");
        let bad_key = fixture(
            "filter-dirs-bad-key.toml",
            "[filter_dirs.\"/team\"]\nexclude = [\"a\"]\n",
        );
        let err = load_from(&bad_key).expect_err("refused");
        assert!(err.to_string().contains("exclude"), "{err}");
    }

    #[test]
    fn filetype_rows_are_read_in_file_order() {
        let path = fixture(
            "filetype-rows.toml",
            "[[filetype]]\nglob = \"*.json\"\nviews = [\"hex\", \"raw\"]\n\n\
             [[filetype]]\nglob = \"*\"\nviews = [\"raw\"]\n",
        );
        let file = load_from(&path).expect("a valid file");
        let mut config = Config::default();
        config.apply(&file);
        let rows: Vec<_> = config.filetypes.iter().map(|row| &row.views).collect();
        let names = |names: &[&str]| Some(names.iter().map(ToString::to_string).collect());
        assert_eq!(rows, [&names(&["hex", "raw"]), &names(&["raw"])]);
        assert!(
            config.filetypes[0]
                .glob
                .as_ref()
                .is_some_and(|glob| glob.matches(std::path::Path::new("a.json")))
        );
    }

    #[test]
    fn a_filetype_row_with_an_unknown_view_or_none_is_refused() {
        let unknown = fixture(
            "filetype-unknown.toml",
            "[[filetype]]\nglob = \"*.md\"\nviews = [\"marked\"]\n",
        );
        let mut config = Config::default();
        config.apply(&load_from(&unknown).expect("a row parses before its names are checked"));
        let err = crate::views::pack::merge(
            std::path::Path::new("config.toml"),
            &config.filetypes,
            &config.commands,
            &config.aliases,
            &[],
        )
        .expect_err("an unknown view must fail");
        assert!(err.to_string().contains("`marked`"), "{err}");
        assert!(err.to_string().contains("`*.md`"), "{err}");

        let empty = fixture(
            "filetype-empty.toml",
            "[[filetype]]\nglob = \"*.md\"\nviews = []\n",
        );
        let err = load_from(&empty).expect_err("no views must fail");
        assert!(err.to_string().contains("names no view"), "{err}");
    }

    #[test]
    fn a_filetype_row_can_name_a_command_or_an_image_view() {
        let path = fixture(
            "filetype-commands.toml",
            "[commands]\njq = [\"jq\", \".\"]\n\n\
             [[filetype]]\nglob = \"*.json\"\nviews = [\"jq\", \"raw\"]\n\n\
             [[filetype]]\nglob = \"*.png\"\nviews = [\"image\", \"quicklook\", \"hex\"]\n",
        );
        let mut config = Config::default();
        config.apply(&load_from(&path).expect("a valid file"));
        crate::views::pack::merge(
            std::path::Path::new("config.toml"),
            &config.filetypes,
            &config.commands,
            &config.aliases,
            &[],
        )
        .expect("every name is known");
        assert_eq!(config.commands.0["jq"].argv, ["jq", "."]);
    }

    #[test]
    fn the_aliases_table_is_read_by_name() {
        let path = fixture(
            "aliases.toml",
            "[aliases]\nproj = \"e ~/projects/recon ; explorer.focus\"\nerrs = \"set +errors:-WARNING\"\n",
        );
        let mut config = Config::default();
        config.apply(&load_from(&path).expect("a valid file"));
        assert_eq!(
            config.aliases["proj"],
            "e ~/projects/recon ; explorer.focus"
        );
        assert_eq!(config.aliases["errs"], "set +errors:-WARNING");
        config.check_aliases().expect("every alias is valid");
    }

    /// The `[aliases]` error for `name = chain`, as `load` gives it.
    fn alias_error(name: &str, chain: &str) -> String {
        let mut config = Config::default();
        config.aliases.insert(name.to_string(), chain.to_string());
        config
            .check_aliases()
            .expect_err("the alias must be refused")
            .to_string()
    }

    #[test]
    fn an_alias_with_an_unknown_command_is_refused_by_name() {
        let err = alias_error("proj", "e ~/projects ; frobnicate now");
        assert!(err.contains("[aliases]"), "{err}");
        assert!(err.contains("`proj`"), "{err}");
        assert!(err.contains("`frobnicate`"), "{err}");
    }

    #[test]
    fn an_alias_cannot_run_another_alias_yet() {
        let mut config = Config::default();
        config.aliases.insert("home".into(), "e ~".into());
        config
            .aliases
            .insert("proj".into(), "home ; explorer.focus".into());
        let err = config
            .check_aliases()
            .expect_err("an alias in a chain must be refused")
            .to_string();
        assert!(err.contains("`proj`"), "{err}");
        assert!(err.contains("alias `home`"), "{err}");
    }

    #[test]
    fn an_alias_with_an_empty_segment_is_refused() {
        for chain in ["", "e ~ ;", "e ~ ; ; explorer.focus"] {
            let err = alias_error("proj", chain);
            assert!(err.contains("`proj`"), "{chain:?}: {err}");
            assert!(err.contains("empty"), "{chain:?}: {err}");
        }
    }

    #[test]
    fn an_alias_named_as_a_command_is_refused() {
        // A main name, a short name, and a keymap name.
        for name in ["e", "cd", "global.follow"] {
            let err = alias_error(name, "goto 1");
            assert!(err.contains(&format!("`{name}`")), "{err}");
            assert!(err.contains("already a command"), "{err}");
        }
    }

    #[test]
    fn an_alias_name_the_palette_cannot_type_is_refused() {
        // `12` is `goto 12`; the palette ends a name at a blank, and a chain
        // at a `;`.
        for name in ["12", "my proj", "a;b", ""] {
            let err = alias_error(name, "goto 1");
            assert!(err.contains("[aliases]"), "{name:?}: {err}");
            assert!(err.contains("name"), "{name:?}: {err}");
        }
    }

    /// `pack:name` names a pack's alias that lost its bare name (#627), so
    /// no file may give an alias a name with a `:`, as for a command.
    #[test]
    fn an_alias_name_with_a_colon_is_refused() {
        let err = alias_error("team:proj", "goto 1");
        assert!(err.contains("`team:proj`"), "{err}");
        assert!(err.contains("`:`"), "{err}");
    }

    #[test]
    fn a_line_number_is_a_segment_as_in_the_palette() {
        let mut config = Config::default();
        config
            .aliases
            .insert("top".into(), "1 ; global.focus.view".into());
        config.check_aliases().expect("`1` is `goto 1`");
    }

    #[test]
    fn an_alias_that_skips_an_argument_is_refused() {
        // `$2` with no `$1`: the first word typed would go nowhere.
        let err = alias_error("two", "include $2");
        assert!(err.contains("`two`"), "{err}");
        assert!(err.contains("$1"), "{err}");
        // `$*` with `$1` and `$3`, but no `$2`.
        let err = alias_error("gap", "include $1 ; context $3 ; exclude $*");
        assert!(err.contains("$2"), "{err}");
    }

    #[test]
    fn an_argument_in_the_place_of_a_command_name_is_refused() {
        for chain in ["$1", "$* now", "e ~ ; $1 x"] {
            let err = alias_error("run", chain);
            assert!(err.contains("`run`"), "{chain:?}: {err}");
            assert!(err.contains("command"), "{chain:?}: {err}");
        }
    }

    #[test]
    fn an_alias_with_arguments_is_valid() {
        let mut config = Config::default();
        config.aliases.insert(
            "go".into(),
            "explorer.set $1 ; explorer.focus ; include $*$$".into(),
        );
        config.check_aliases().expect("every alias is valid");
    }

    #[test]
    fn a_filetype_row_can_name_a_hand_off_with_no_views() {
        let path = fixture(
            "filetype-handoff.toml",
            "[[filetype]]\nglob = \"*.md\"\nhandoff = [\"open\", \"-a\", \"Marked 2\", \"{file}\"]\n",
        );
        let file = load_from(&path).expect("a valid file");
        let mut config = Config::default();
        config.apply(&file);
        let row = &config.filetypes[0];
        assert_eq!(
            row.handoff.as_deref(),
            Some(&["open", "-a", "Marked 2", "{file}"].map(String::from)[..])
        );
        assert_eq!(row.views, None);
    }

    #[test]
    fn a_filetype_row_with_no_views_and_no_hand_off_or_an_empty_one_is_refused() {
        let neither = fixture("filetype-neither.toml", "[[filetype]]\nglob = \"*.md\"\n");
        let err = load_from(&neither).expect_err("a row that sets nothing must fail");
        assert!(
            err.to_string().contains("sets no `views` and no `handoff`"),
            "{err}"
        );

        let empty = fixture(
            "filetype-handoff-empty.toml",
            "[[filetype]]\nglob = \"*.md\"\nhandoff = []\n",
        );
        let err = load_from(&empty).expect_err("an empty hand-off must fail");
        assert!(err.to_string().contains("names no program"), "{err}");
    }

    #[test]
    fn a_filetype_row_can_match_by_mime_type_with_no_glob() {
        let path = fixture(
            "filetype-mime.toml",
            "[[filetype]]\nmime = \"application/x-mach-binary\"\nviews = [\"hex\"]\n",
        );
        let mut config = Config::default();
        config.apply(&load_from(&path).expect("a valid file"));
        let row = &config.filetypes[0];
        assert_eq!(row.mime.as_deref(), Some("application/x-mach-binary"));
        assert_eq!(row.glob, None);
    }

    /// Each type the title can show loads (#467): one from an extension,
    /// and both fallbacks.
    #[test]
    fn a_filetype_row_can_name_any_type_the_title_shows() {
        for mime in ["text/x-rust", "text/plain", "application/octet-stream"] {
            let path = fixture(
                &format!("filetype-mime-{}.toml", mime.replace('/', "-")),
                &format!("[[filetype]]\nmime = \"{mime}\"\nviews = [\"hex\"]\n"),
            );
            load_from(&path).unwrap_or_else(|err| panic!("`{mime}` refused: {err}"));
        }
    }

    /// A type that no file can have is refused, not a row that never
    /// matches: a wildcard, a second name for an extension (`.gz` is
    /// `application/gzip`, so `application/x-gzip` matches nothing), another
    /// case, and the directory type, since a directory has no row.
    #[test]
    fn a_filetype_row_with_a_type_no_file_gets_is_refused() {
        for mime in [
            "text/*",
            "application/x-gzip",
            "TEXT/X-RUST",
            "inode/directory",
        ] {
            let path = fixture(
                &format!("filetype-mime-never-{}.toml", mime.replace(['/', '*'], "-")),
                &format!("[[filetype]]\nmime = \"{mime}\"\nviews = [\"hex\"]\n"),
            );
            let err = load_from(&path).expect_err(mime);
            assert!(err.to_string().contains(&format!("`{mime}`")), "{err}");
        }
    }

    #[test]
    fn a_filetype_row_with_an_unknown_mime_type_or_no_matcher_is_refused() {
        let unknown = fixture(
            "filetype-mime-unknown.toml",
            "[[filetype]]\nmime = \"application/x-macho\"\nviews = [\"hex\"]\n",
        );
        let err = load_from(&unknown).expect_err("an unknown MIME type must fail");
        assert!(err.to_string().contains("`application/x-macho`"), "{err}");

        let neither = fixture(
            "filetype-no-matcher.toml",
            "[[filetype]]\nviews = [\"hex\"]\n",
        );
        let err = load_from(&neither).expect_err("a row that matches nothing must fail");
        assert!(
            err.to_string().contains("sets no `glob` and no `mime`"),
            "{err}"
        );
    }

    #[test]
    fn an_unknown_view_in_a_mime_row_names_the_mime_type() {
        let path = fixture(
            "filetype-mime-unknown-view.toml",
            "[[filetype]]\nmime = \"application/x-mach-binary\"\nviews = [\"otool\"]\n",
        );
        let mut config = Config::default();
        config.apply(&load_from(&path).expect("a row parses before its names are checked"));
        let err = crate::views::pack::merge(
            std::path::Path::new("config.toml"),
            &config.filetypes,
            &config.commands,
            &config.aliases,
            &[],
        )
        .expect_err("an unknown view must fail");
        assert!(
            err.to_string().contains("`application/x-mach-binary`"),
            "{err}"
        );
    }

    #[test]
    fn an_unknown_key_inside_view_is_rejected_and_named() {
        let path = fixture("view-unknown-key.toml", "[view]\nscrolloff = 5\n");
        let err = load_from(&path).expect_err("unknown key must fail");
        assert!(err.to_string().contains("scrolloff"), "{err}");
    }

    // ---- the clipboard command (#67) ----------------------------------

    #[test]
    fn the_clipboard_falls_back_to_the_file_then_the_platform() {
        let default = Config::default().clipboard_template();
        assert_eq!(default, crate::clipboard::default_template());

        let path = fixture(
            "clipboard-command.toml",
            "[clipboard]\ncommand = 'wl-copy -n'\n",
        );
        let file = load_from(&path).expect("a valid file");
        let mut config = Config::default();
        config.apply(&file);
        assert_eq!(
            config.clipboard_template(),
            "wl-copy -n",
            "the file did not apply"
        );

        let mut flagged = parse_clean(["recon", "--clipboard", "pbcopy"]).unwrap();
        flagged.apply(&file);
        assert_eq!(
            flagged.clipboard_template(),
            "pbcopy",
            "the file beat the flag"
        );
    }

    #[test]
    fn an_unknown_key_inside_clipboard_is_rejected_and_named() {
        let path = fixture(
            "clipboard-unknown-key.toml",
            "[clipboard]\nprogram = 'pbcopy'\n",
        );
        let err = load_from(&path).expect_err("unknown key must fail");
        assert!(err.to_string().contains("program"), "{err}");
    }

    // ---- the syntax theme ---------------------------------------------

    #[test]
    fn the_theme_flag_parses_a_bundled_name_a_path_and_none() {
        let config = parse_clean(["recon", "--theme", "nord"]).unwrap();
        assert_eq!(
            config
                .theme
                .and_then(|t| t.name().map(str::to_string))
                .as_deref(),
            Some("Nord")
        );

        let config = parse_clean(["recon", "--theme", "none"]).unwrap();
        assert_eq!(config.theme, Some(syntax::Theme::Off));
        assert_eq!(
            config.syntax_theme(),
            syntax::Theme::Off,
            "off is a value, not a hole"
        );

        let unset = parse_clean(["recon"]).unwrap();
        assert_eq!(unset.theme, None);
        assert_eq!(unset.syntax_theme(), syntax::Theme::builtin());
    }

    #[test]
    fn a_bad_theme_flag_is_a_clap_error_that_lists_the_themes() {
        let err = parse_clean(["recon", "--theme", "octarine"]).unwrap_err();
        let message = err.to_string();
        assert!(message.contains("--theme"), "{message}");
        assert!(message.contains("Dracula"), "{message}");
    }

    #[test]
    fn a_syntax_section_parses() {
        let path = fixture("syntax-theme.toml", "[syntax]\ntheme = 'Dracula'\n");
        let syntax = load_from(&path).unwrap().syntax.expect("[syntax] parsed");
        assert_eq!(
            syntax
                .theme
                .and_then(|t| t.name().map(str::to_string))
                .as_deref(),
            Some("Dracula")
        );
    }

    // ---- the background (#231) --------------------------------------

    #[test]
    fn the_background_flag_parses_and_defaults_to_dark() {
        use crate::filter::{Background, DEFAULT_PALETTE, LIGHT_PALETTE};
        let config = parse_clean(["recon", "--background", "light"]).unwrap();
        assert_eq!(config.background, Some(Background::Light));
        assert_eq!(config.background(), Background::Light);
        assert_eq!(config.filter_palette(), LIGHT_PALETTE.to_vec());

        let unset = parse_clean(["recon"]).unwrap();
        assert_eq!(unset.background, None);
        assert_eq!(unset.background(), Background::Dark);
        assert_eq!(unset.filter_palette(), DEFAULT_PALETTE.to_vec());

        let err = parse_clean(["recon", "--background", "dim"]).unwrap_err();
        assert!(err.to_string().contains("--background"), "{err}");
    }

    #[test]
    fn a_top_level_background_key_parses_and_sits_below_the_flag() {
        use crate::filter::Background;
        let path = fixture("background-light.toml", "background = 'light'\n");
        let file = load_from(&path).unwrap();
        assert_eq!(file.background, Some(Background::Light));

        let mut config = parse_clean(["recon"]).unwrap();
        config.apply(&file);
        assert_eq!(config.background(), Background::Light);

        let mut config = parse_clean(["recon", "--background", "dark"]).unwrap();
        config.apply(&file);
        assert_eq!(config.background(), Background::Dark, "the flag wins");

        let bad = fixture("background-bad.toml", "background = 'dim'\n");
        assert!(
            load_from(&bad).is_err(),
            "a spelling that is not a background is refused"
        );
    }

    /// A configured palette beats the background's; the background still
    /// decides the dim grey, which `Config` does not resolve — that is
    /// `ActiveFilters::set_background`'s half.
    #[test]
    fn a_configured_palette_beats_the_background_s() {
        use crate::filter::Background;
        let path = fixture(
            "background-with-palette.toml",
            "background = 'light'\n[filters]\npalette = ['#010203']\n",
        );
        let mut config = parse_clean(["recon"]).unwrap();
        config.apply(&load_from(&path).unwrap());
        assert_eq!(config.background(), Background::Light);
        assert_eq!(config.filter_palette(), vec![Color::Rgb(1, 2, 3)]);
    }

    #[test]
    fn a_syntax_section_may_turn_colouring_off() {
        let path = fixture("syntax-theme-none.toml", "[syntax]\ntheme = 'none'\n");
        let syntax = load_from(&path).unwrap().syntax.expect("[syntax] parsed");
        assert_eq!(syntax.theme, Some(syntax::Theme::Off));
    }

    #[test]
    fn an_unknown_theme_is_a_parse_error_naming_the_file_and_the_themes() {
        let path = fixture("syntax-theme-bad.toml", "[syntax]\ntheme = 'octarine'\n");
        let err = load_from(&path).expect_err("an unknown theme must fail");
        let message = err.to_string();
        assert!(matches!(err, ConfigError::Parse { .. }), "{message}");
        assert!(message.contains("syntax-theme-bad.toml"), "{message}");
        assert!(message.contains("\"octarine\""), "{message}");
        assert!(message.contains("Dracula"), "{message}");
    }

    #[test]
    fn an_unknown_key_inside_syntax_is_rejected_and_named() {
        let path = fixture("syntax-unknown-key.toml", "[syntax]\ncolours = 'many'\n");
        let err = load_from(&path).expect_err("unknown key must fail");
        assert!(err.to_string().contains("colours"), "{err}");
    }

    #[test]
    fn the_file_theme_fills_the_hole_the_cli_left_and_no_more() {
        let dracula: syntax::Theme = "Dracula".parse().unwrap();
        let nord: syntax::Theme = "Nord".parse().unwrap();
        let file = FileConfig {
            syntax: Some(SyntaxConfig {
                theme: Some(dracula),
            }),
            ..FileConfig::default()
        };

        let mut unset = Config::default();
        unset.apply(&file);
        assert_eq!(unset.theme, Some(dracula));
        assert_eq!(unset.syntax_theme(), dracula);

        let mut set_on_the_cli = Config {
            theme: Some(nord),
            ..Config::default()
        };
        set_on_the_cli.apply(&file);
        assert_eq!(set_on_the_cli.theme, Some(nord));

        // `--theme none` is a decision the file must not overturn.
        let mut off = Config {
            theme: Some(syntax::Theme::Off),
            ..Config::default()
        };
        off.apply(&file);
        assert_eq!(off.syntax_theme(), syntax::Theme::Off);
    }

    #[test]
    fn a_file_without_a_syntax_section_leaves_the_default_theme() {
        let mut config = Config::default();
        config.apply(&FileConfig::default());
        assert_eq!(config.theme, None);
        assert_eq!(config.syntax_theme(), syntax::Theme::builtin());
    }

    // ---- [keymap] --------------------------------------------------------
    //
    // Parsing the stanza is this file's job; deciding whether what it holds
    // names anything real is `Keymap::new`'s, so the two tests at the end of
    // the section reach across to it.

    #[test]
    fn a_keymap_entry_takes_one_key_or_several() {
        let path = fixture(
            "keymap-one-and-many.toml",
            "[keymap]\n\
             'global.quit' = 'Ctrl-q'\n\
             'global.hide.toggle' = ['u', 'H']\n",
        );
        let file = load_from(&path).expect("a valid file");
        let keymap = file.keymap.expect("a [keymap] table");

        assert_eq!(keymap.bindings["global.quit"], vec!["Ctrl-q".to_string()]);
        assert_eq!(
            keymap.bindings["global.hide.toggle"],
            vec!["u".to_string(), "H".to_string()]
        );
    }

    /// A malformed value is named by its action, not by the private `Keys`
    /// enum, and not at the `[keymap]` header (#61). See `KeymapConfig`'s
    /// `Deserialize` doc comment for why that takes a hand-written impl.
    #[test]
    fn a_malformed_keymap_value_is_named_by_its_action() {
        let path = fixture("keymap-bad-value.toml", "[keymap]\n'global.quit' = 42\n");
        let err = load_from(&path).expect_err("a bare integer must be refused");
        let message = err.to_string();
        assert!(message.contains("global.quit"), "{message}");
        assert!(!message.contains("Keys"), "{message}");
        assert!(!message.contains("Raw"), "{message}");
    }

    /// #366: an unquoted dotted action name is a TOML table, not a key.
    /// The message says what to write, with the whole name, rather than
    /// naming the first segment as the action.
    #[test]
    fn an_unquoted_dotted_action_name_says_to_quote_it() {
        for (name, line, full) in [
            (
                "keymap-dotted-two.toml",
                "global.quit = 'q'",
                "'global.quit' =",
            ),
            (
                "keymap-dotted-three.toml",
                "global.hide.toggle = 'u'",
                "'global.hide.toggle' =",
            ),
        ] {
            let path = fixture(name, &format!("[keymap]\n{line}\n"));
            let message = load_from(&path).expect_err("refused").to_string();
            assert!(message.contains("quote"), "{message}");
            assert!(message.contains(full), "{message}");
        }
    }

    #[test]
    fn a_keymap_array_with_a_non_string_is_named_by_its_action() {
        let path = fixture(
            "keymap-bad-array-entry.toml",
            "[keymap]\n'global.hide.toggle' = ['u', 5]\n",
        );
        let err = load_from(&path).expect_err("a non-string array entry must be refused");
        let message = err.to_string();
        assert!(message.contains("global.hide.toggle"), "{message}");
        assert!(!message.contains("Keys"), "{message}");
    }

    /// A typo in an action name is the common case, and the list of names
    /// recon does define is the fix (#61).
    #[test]
    fn an_unknown_action_is_refused_and_the_known_ones_listed() {
        let path = fixture(
            "keymap-unknown-action.toml",
            "[keymap]\n'global.qiut' = 'q'\n",
        );
        let file = load_from(&path).expect("the file parses");
        let err = Keymap::new(&file.keymap.unwrap()).expect_err("a typo must be refused");

        let message = err.to_string();
        assert!(message.contains("global.qiut"), "{message}");
        assert!(
            message.contains("global.quit"),
            "the message must list what is valid: {message}"
        );
    }

    /// `startup::start` resolves the table through this, so these three pin
    /// the path a real `config.toml` takes — `Keymap::new` is proven in
    /// `keymap.rs`, but nothing there would notice `build` dropping the
    /// stanza on the floor or swallowing the error `start` propagates with `?`.
    #[test]
    fn keymap_build_folds_the_stanza_in() {
        let path = fixture("keymap-build.toml", "[keymap]\n'global.quit' = 'Ctrl-q'\n");
        let overlay = load_from(&path)
            .expect("the file parses")
            .keymap
            .unwrap_or_default();

        assert_ne!(
            build(&overlay, &BTreeMap::new(), config_path(), true)
                .expect("a valid stanza")
                .0,
            Keymap::default(),
            "the overlay never reached the table"
        );
    }

    #[test]
    fn keymap_build_refuses_what_keymap_new_refuses() {
        let path = fixture("keymap-build-bad.toml", "[keymap]\n'global.qiut' = 'q'\n");
        let overlay = load_from(&path)
            .expect("the file parses")
            .keymap
            .unwrap_or_default();

        let err = build(&overlay, &BTreeMap::new(), config_path(), true)
            .expect_err("a typo must refuse to start");
        assert!(err.to_string().contains("global.qiut"), "{err}");
    }

    /// The config file as a keymap error names it (#385).
    fn config_file() -> String {
        config_path().map_or_else(
            || "config.toml".to_string(),
            |path| path.display().to_string(),
        )
    }

    fn keymap_error(bindings: &[(&str, &str)]) -> String {
        build(
            &keymap_lines(bindings),
            &BTreeMap::new(),
            config_path(),
            true,
        )
        .expect_err("must refuse")
        .to_string()
    }

    /// A typo gets the nearest names, not every name recon has (#385).
    #[test]
    fn an_unknown_action_suggests_the_nearest_names() {
        let error = keymap_error(&[("global.qiut", "q")]);
        assert!(error.contains("did you mean \"global.quit\""), "{error}");
        assert!(error.contains("--print-keymap"), "{error}");
        assert!(!error.contains("explorer.up"), "the whole list: {error}");
    }

    #[test]
    fn an_unknown_action_with_nothing_near_points_at_the_list() {
        let error = keymap_error(&[("zzzzzzzzzzzz", "q")]);
        assert!(!error.contains("did you mean"), "{error}");
        assert!(error.contains("--print-keymap"), "{error}");
    }

    /// Every `[keymap]` error names the file to correct (#385), as a
    /// read or parse error already did.
    #[test]
    fn every_keymap_error_names_the_config_file() {
        let file = config_file();
        for error in [
            keymap_error(&[("global.qiut", "q")]),
            keymap_error(&[("global.quit", "not a key!")]),
            keymap_error(&[("global.quit", "x"), ("global.reload", "x")]),
        ] {
            assert!(error.contains(&file), "{file} is not in: {error}");
        }
    }

    #[test]
    fn nearest_names_rank_by_distance_and_stop_at_three() {
        let known: Vec<String> = [
            "view.up",
            "view.down",
            "explorer.up",
            "filters.up",
            "pane.up",
        ]
        .iter()
        .map(|name| (*name).to_string())
        .collect();
        assert_eq!(nearest("veiw.up", &known), vec!["view.up"]);
        assert_eq!(
            nearest("global.up", &known).len(),
            3,
            "same action, other scopes"
        );
        let suggestions = nearest("quit", &known);
        assert!(suggestions.is_empty(), "{suggestions:?}");
    }

    /// `[aliases]` with the one alias `proj`, for the `[keymap]` tests of
    /// #559.
    fn proj_alias() -> BTreeMap<String, String> {
        BTreeMap::from([("proj".to_string(), "e ~ ; explorer.focus".to_string())])
    }

    /// A `[keymap]` of `name = key` lines, one key each.
    fn keymap_lines(lines: &[(&str, &str)]) -> KeymapConfig {
        KeymapConfig {
            bindings: lines
                .iter()
                .map(|(name, key)| ((*name).to_string(), vec![(*key).to_string()]))
                .collect(),
        }
    }

    /// A `[keymap]` line can name a user alias (#559): its key runs the
    /// alias, in the global scope.
    #[test]
    fn a_keymap_line_binds_a_key_to_an_alias() {
        let (keymap, warnings) = build(
            &keymap_lines(&[("proj", "F6")]),
            &proj_alias(),
            config_path(),
            true,
        )
        .expect("an alias can have a key");
        let f6 = crate::keymap::Key {
            code: crossterm::event::KeyCode::F(6),
            ctrl: false,
            alt: false,
        };
        assert_eq!(keymap.alias_for(f6), Some("proj"));
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    /// A line that names neither an action nor an alias is refused by its
    /// name, and the nearest alias name is a suggestion too (#559).
    #[test]
    fn a_keymap_line_for_an_unknown_alias_is_refused_by_name() {
        let error = build(
            &keymap_lines(&[("prj", "F6")]),
            &proj_alias(),
            config_path(),
            true,
        )
        .expect_err("no alias is called prj")
        .to_string();
        assert!(error.contains("\"prj\""), "{error}");
        assert!(error.contains("did you mean \"proj\""), "{error}");
    }

    fn press(c: char) -> crate::keymap::Key {
        crate::keymap::Key {
            code: crossterm::event::KeyCode::Char(c),
            ctrl: false,
            alt: false,
        }
    }

    /// An alias's key wins over a default, in the global scope and in each
    /// pane, as an action's line does, and the warning says what it cost
    /// (#559).
    #[test]
    fn an_alias_key_takes_a_default_key_and_says_so() {
        let (keymap, warnings) = build(
            &keymap_lines(&[("proj", "q"), ("errs", "k")]),
            &BTreeMap::from([
                ("proj".to_string(), "e ~".to_string()),
                ("errs".to_string(), "set +errors".to_string()),
            ]),
            config_path(),
            true,
        )
        .expect("an alias can take a default key");
        assert_eq!(keymap.alias_for(press('q')), Some("proj"));
        assert_eq!(
            keymap.resolve(crate::keymap::Scope::Global, press('q')),
            None
        );
        assert_eq!(keymap.alias_for(press('k')), Some("errs"));
        assert_eq!(keymap.resolve(crate::keymap::Scope::View, press('k')), None);
        let said = warnings.join("\n");
        assert!(
            said.contains("'proj' takes 'q' from 'global.quit'"),
            "{said}"
        );
        assert!(
            said.contains("'errs' takes 'k' from 'explorer.up'"),
            "{said}"
        );
        assert!(said.contains("'errs' takes 'k' from 'view.up'"), "{said}");
    }

    /// An alias's key and a written action's key are one layer, so nothing
    /// chooses between them, in the global scope or in a pane (#559). Two
    /// aliases on one key are the same fault.
    #[test]
    fn an_alias_key_that_a_written_line_also_binds_is_refused() {
        let aliases = BTreeMap::from([
            ("proj".to_string(), "e ~".to_string()),
            ("errs".to_string(), "set +errors".to_string()),
        ]);
        for (lines, other) in [
            (
                &[("proj", "x"), ("global.reload", "x")][..],
                "'global.reload'",
            ),
            (&[("proj", "x"), ("explorer.up", "x")][..], "'explorer.up'"),
            (&[("proj", "x"), ("errs", "x")][..], "'errs'"),
        ] {
            let error = build(&keymap_lines(lines), &aliases, config_path(), true)
                .expect_err("one key, two lines")
                .to_string();
            assert!(error.contains("'proj'"), "{error}");
            assert!(error.contains(other), "{error}");
            assert!(error.contains("'x'"), "{error}");
        }
    }

    #[test]
    fn keymap_build_without_a_stanza_is_the_defaults() {
        let built = build(
            &KeymapConfig::default(),
            &BTreeMap::new(),
            config_path(),
            true,
        )
        .expect("saying nothing is valid");
        assert_eq!(built.0, Keymap::default());
        assert!(
            built.1.is_empty(),
            "a config with no [keymap] stanza must warn about nothing"
        );
    }

    /// Pete's decision: one run must tell you everything to correct, because a
    /// file with four faults would otherwise need four runs.
    #[test]
    fn every_consistency_error_is_reported_at_one_time() {
        let mut bindings = std::collections::BTreeMap::new();
        // Two written lines on one key.
        bindings.insert("global.quit".to_string(), vec!["x".to_string()]);
        bindings.insert("global.reload".to_string(), vec!["x".to_string()]);
        // A pane line under a default global binding.
        bindings.insert("explorer.up".to_string(), vec!["?".to_string()]);
        let err = build(
            &KeymapConfig { bindings },
            &BTreeMap::new(),
            config_path(),
            true,
        )
        .expect_err("must refuse");
        let rendered = err.to_string();

        assert!(rendered.contains("global.quit"), "{rendered}");
        assert!(rendered.contains("global.reload"), "{rendered}");
        assert!(rendered.contains("explorer.up"), "{rendered}");
        assert_eq!(
            rendered
                .lines()
                .filter(|line| line.contains("bind"))
                .count(),
            2,
            "both faults must be on the report, not just the first:\n{rendered}"
        );
    }

    #[test]
    fn an_unparseable_key_is_refused_and_names_its_action() {
        let path = fixture("keymap-bad-key.toml", "[keymap]\n'global.quit' = 'Mod-Q'\n");
        let file = load_from(&path).expect("the file parses");
        let err = Keymap::new(&file.keymap.unwrap()).expect_err("a bad spelling must be refused");

        let message = err.to_string();
        assert!(message.contains("Mod-Q"), "{message}");
        assert!(message.contains("global.quit"), "{message}");
    }

    // ---- [model] (#692) --------------------------------------------------

    /// The table that lets recon ask any server: `base_url` names it, and
    /// everything else defaults. (#692, spec §4.)
    #[test]
    fn a_model_table_with_a_base_url_parses() {
        let path = fixture(
            "model-table.toml",
            "[model]\nbase_url = \"http://localhost:8000/v1\"\n",
        );
        let file = load_from(&path).expect("a valid [model]");
        assert_eq!(
            file.model,
            Some(ModelConfig {
                protocol: None,
                base_url: "http://localhost:8000/v1".to_string(),
                model: None,
                timeout_s: None,
                api_key_env: None,
            })
        );
    }

    /// A table that names a server without saying which is a parse error,
    /// not a silent default to localhost: the mistake is named at startup.
    #[test]
    fn a_model_table_without_a_base_url_names_the_field() {
        let path = fixture("model-no-base.toml", "[model]\nprotocol = \"openai\"\n");
        let err = load_from(&path).expect_err("base_url is required");
        assert!(err.to_string().contains("base_url"), "{err}");
    }

    /// A protocol recon does not speak is refused at parse time, naming the
    /// two it does — not at the first request.
    #[test]
    fn a_model_protocol_recon_does_not_speak_is_a_parse_error() {
        let path = fixture(
            "model-bad-protocol.toml",
            "[model]\nbase_url = \"http://x/v1\"\nprotocol = \"ollama\"\n",
        );
        let err = load_from(&path).expect_err("ollama is not spoken");
        let message = err.to_string();
        assert!(message.contains("openai"), "{message}");
        assert!(message.contains("anthropic"), "{message}");
    }

    /// A zero timeout means "no limit" on some stacks and "instant death"
    /// on others; the `NonZero` type refuses it at parse time, as `[filters]`
    /// does for its step limit (#474).
    #[test]
    fn a_model_timeout_of_zero_is_a_parse_error() {
        let path = fixture(
            "model-zero-timeout.toml",
            "[model]\nbase_url = \"http://x/v1\"\ntimeout_s = 0\n",
        );
        assert!(load_from(&path).is_err(), "zero is refused");
    }

    /// A key recon does not know is refused — `deny_unknown_fields`, like
    /// the other tables, so a misspelt `baseurl` is not silently ignored.
    #[test]
    fn an_unknown_key_in_the_model_table_is_a_parse_error() {
        let path = fixture("model-typo.toml", "[model]\nbaseurl = \"http://x/v1\"\n");
        let err = load_from(&path).expect_err("a typo is refused");
        assert!(err.to_string().contains("baseurl"), "{err}");
    }

    /// #692: `[model]` reaches the resolved config. The table is file-only —
    /// no flag and no `RECON_` variable of its own — so there is no layer
    /// above the file to beat.
    #[test]
    fn a_model_table_reaches_the_resolved_config() {
        let path = fixture(
            "model-reach.toml",
            "[model]\nbase_url = \"http://localhost:8000/v1\"\nprotocol = \"anthropic\"\n",
        );
        let file = load_from(&path).expect("a valid [model]");
        let mut config = Config::default();
        config.apply(&file);
        let model = config.model.expect("the [model] table reached the config");
        assert_eq!(model.base_url, "http://localhost:8000/v1");
        assert_eq!(model.protocol.as_deref(), Some("anthropic"));
    }
}
