# recon

<p align="center">
  <a href="https://github.com/PeteRichardson/recon/actions/workflows/ci.yml"><img src="https://github.com/PeteRichardson/recon/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="https://github.com/PeteRichardson/recon/blob/main/LICENSE"><img src="https://img.shields.io/github/license/PeteRichardson/recon" alt="License"></a>
  <a href="https://peterichardson.github.io/recon/"><img src="https://img.shields.io/badge/docs-user%20guide-blue" alt="User guide"></a>
  <a href="https://github.com/PeteRichardson/recon/releases/latest"><img src="https://img.shields.io/github/v/release/PeteRichardson/recon" alt="Latest release"></a>
</p>

> _Read a log the way you read it in your head: one filter at a time._

<p align="center">
  <img src="docs/images/demo.gif" alt="recon: browse files, open a log, add include and context filters, then step through the matches and the files" width="900">
</p>

`recon` is a terminal file viewer built around a **stack of regex filters** you
build up interactively. Matching lines get colour; everything else dims — and
`u` removes the unmatched lines entirely, keeping the original line
numbers in the gutter so a gap tells you something was left out.
Filters are individually toggled, disabled en masse with `!`, and survive
loading a different file. It's for the moment when `grep -v` has become four 
chained `grep -v`s and you've lost track of what you're excluding.

Three panes: a file explorer, the file view, and the filter list. Vim-style
motions throughout.

> 📖 **New to recon? Start with the [user guide](https://peterichardson.github.io/recon/).**
> It explains filters, filter sets, views and the command palette one topic at
> a time. This README is the full technical reference.

> **Status:** Active development — pre-1.0. Tagged releases exist; see
> [releases](https://github.com/PeteRichardson/recon/releases). Keybindings and
> behaviour may change between commits.

---

## Table of Contents

- [Features](#features)
- [Prerequisites](#prerequisites)
- [Installation](#installation)
- [Quick Start](#quick-start)
- [Usage](#usage)
- [Keybindings](#keybindings)
- [Peeking at the plain file](#peeking-at-the-plain-file)
- [Emitting the result](#emitting-the-result)
- [Opening an editor](#opening-an-editor)
- [Copying text](#copying-text)
- [Syntax colouring](#syntax-colouring)
- [Known Limitations](#known-limitations)
- [Vendored dependency](#vendored-dependency)
- [Development](#development)
- [License](#license)

---

## Features

- **A filter stack, not a single pattern** — `f` focuses the filter pane, then
  `i` adds an include filter and `x` an exclude; each one is listed, numbered,
  independently toggled with `Enter`, and editable in place with `c` — a
  near-miss regex is corrected where it stands rather than deleted and retyped
  into a different slot. The filter pane is a full-height column on the right
  of the file view, so a large set — seventy filters, say — is easy to read.
  It shows `press f i to add` until you define your first filter.
- **Show only the panes you need** — three columns, `[explorer | file view |
  filter pane]`, and any of them can be hidden. `E` hides the explorer to
  triage one file; `F` hides the filter pane to use recon as a plain file
  manager. `e`, `t` and `f` show a hidden pane again and focus it, and `z`
  hides every pane but the focused one. See [Show and hide the panes](#show-and-hide-the-panes).
- **The file at a glance** — the title of the file view shows the path at the
  left, and the date of the last change, the size and the MIME type at the
  right: `2026-10-16 14:02 · 4.7K · text/x-rust`. A
  directory shows its date and `inode/directory`. In a narrow pane the type
  goes first, then the size, then the date, then the start of the path. A
  `[[filetype]] mime =` row matches the type that the title shows.
- **Dim or hide, on one keystroke** — `u` toggles unmatched lines between
  dimmed-but-present and removed. Toggling back returns you to the exact line
  you were on. Dimming marks unmatched lines whenever an *including* filter
  is enabled.
- **A search is a motion, not a filter** — `/` finds a pattern among the
  visible lines, the way `/` works in a vim buffer: the cursor moves to the
  first hit from the line you are on, the hits in the window are
  highlighted, and `n`/`N` step between hit lines. A search never changes
  which lines are visible — in hide mode it finds nothing among the lines
  the filters removed — and does not dim, mark files in the explorer, or
  answer to `!` or `u`. `Esc` clears it; `p` promotes it into the numbered
  set with its own colour, so a filter set gets built by trying patterns
  rather than by retyping them.
- **Line numbers stay honest** — the gutter shows original file line numbers
  even while filtered, so gaps in the numbering mark what was hidden. While
  hiding, the last number of each run of consecutive lines is underlined, so
  the boundaries are visible without reading the numbers to find them.
- **Filters outlive the file** — load another log and the filter set stays put,
  along with the `u` hide toggle. `!` disables everything at once and
  remembers what was on, so it's one keystroke back to an unfiltered view
  without discarding your work.
- **Saved sets and profiles** — `~/.config/recon/filters.toml` holds named
  sets of filters, defined once and loaded at startup; `S` in the filter pane
  saves the ones you typed as a new set. A set's profiles turn on a chosen
  few of its filters in one step. See [Saved filter sets](#saved-filter-sets).
- **Choose which sets are listed** — `P` opens the set picker: every known
  set on one screen, searchable by name or description, to list or unlist
  without quitting. See [The set picker](#the-set-picker).
- **Build a pattern against the file** — `f I` opens the filter editor, which
  highlights every line the pattern matches as you type and counts them.
  Mark lines the pattern must or must not match, and it checks them on every
  key. See [The filter editor](#the-filter-editor).
- **Ask for a pattern in plain language** — name a language model in
  `config.toml`, a local server or a cloud provider, and the filter editor
  asks it for a pattern and tests the pattern it writes against your marked
  lines before it shows it. See
  [A pattern from a request](#a-pattern-from-a-request) and
  [Generated filters](#generated-filters).
- **Skim a directory for hits** — with a filter set and `u` hiding, move
  down the explorer and each file draws only its matching lines. A file that
  comes up blank has none, which makes a directory of logs answerable by
  arrow key rather than by four chained `grep`s.
- **One key per pane, and you can see which has it** — `e`, `t` and `f` jump
  straight to the explorer, the file view and the filter pane, so focus is
  something you set rather than something you hunt for with `Tab`. The focused
  pane draws its border green *and* heavy, so it reads at a glance on a theme
  with weak colour and in a terminal with none.
- **Regex everywhere** — filters and searches are both regular expressions. An
  invalid pattern reports `E486: invalid pattern` and leaves the prompt open. An
  empty filter, which would match every line, reports `a filter needs a pattern`
  the same way.
- **Vim motions** — `hjkl`, `w`, `^`/`$`, `{`/`}`, `g`/`G`, `Ctrl-D`/`Ctrl-U`,
  `/` then `n`/`N` to step between matches.
- **Directories are obvious** — bright blue, bold and slash-suffixed, with
  executables in green, following yazi. `..` is the exception: it is dimmed
  grey, because it is the one row that is never what you are looking for.
- **Look before you enter** — selecting a directory lists its contents in the
  view pane, with size and modification time, so you can see what is inside
  without going in. `l` on that selection makes the listing the explorer's.
- **Views** — a file with a NUL byte in its first 8 KiB opens as a hex dump,
  and `-` steps any file to its next view: text, then hex. A `[[filetype]]`
  row in the config sets the views and their order for each file type, and a
  **command view** shows a file as the output of a program such as `jq` or
  `exiftool`. See [Views](#views).
- **Cheap navigation** — moving through the explorer renders a bounded preview
  (50,000 lines / 10 MiB), so scrolling a directory of very large logs doesn't
  stutter. Files are read on background threads, never on the thread that
  reads your keys, and the files near the selection are read before you get
  to them.
- **Copy what you found** — `v` or `V` starts a selection in the file view,
  the motions grow it, `y` puts it on the system clipboard. Or drag with the
  mouse, or double-click a word. A yank copies the lines you can *see*, so a
  selection made while unmatched lines are hidden copies only the matches.
  See [Copying text](#copying-text).
- **Mouse** — click a file to open it, a directory to look inside it (twice to
  enter it), a filter to switch it, a row of the look-ahead listing to go
  straight to it, the status row to add a filter, or the file's text to put the
  cursor there. Drag either pane divider
  to resize: one sets the explorer's width, the other the filter pane's.
  Double-click either to return it to auto-sizing.
- **Code is coloured** — keywords, strings and comments in around 150
  languages, Swift and TOML included, using your terminal's own palette by
  default so it matches whatever theme you already run. Pick a bundled theme
  (`Dracula`, `Nord`, `gruvbox-dark`, …) or point at any `.tmTheme` file with
  `--theme` or `[syntax] theme`; `none` turns it off. Filter colours and search
  hits stay on top, and a multi-megabyte file colours only what is on screen,
  so opening one costs nothing extra.
- **Straight into the right app** — `o` hands the selected file to the app for
  its type: Marked 2 for Markdown, Preview for a photo, or your editor at the
  line under the cursor for a text file. `O` opens the file's enclosing
  *project* in your editor. The editor is a command template rather than
  a hard-coded list, so zed, VS Code, Sublime, IntelliJ and even
  `nvim`-in-a-new-terminal-window are all one line of config; run
  `recon --print-editor-config` for a ready-made one.
- **Send the result down a pipe** — `--emit lines`, `files` or `cwd` prints
  what you found on stdout when you quit. With `-b`, recon skips the TUI
  and applies `--set` filters straight to the input. See
  [Emitting the result](#emitting-the-result) and [Batch mode](#batch-mode).
- **The tool teaches itself** — `recon --demo filter-stack` runs a guided
  tour: recon acts out each step of the filter stack on its own sample data,
  then freezes and waits for your key. `recon --list-demos` names the tours
  this build ships. A tour carries its own data and its own filters, so it
  never reads your config, and `q` leaves it without emitting anything.
- **Your keys, not ours** — any key can be rebound in a `[keymap]` stanza of
  `config.toml`, and `--print-keymap` prints the keymap in force, ready to
  edit. See [Configuring the keymap](#configuring-the-keymap).

---

## Prerequisites

- **Rust 1.88.0 or later** — required by the vendored `tui-textarea-2` fork.
  Both it and `recon` are edition 2024, which itself needs only 1.85; the
  fork's own floor is what sets 1.88. `Cargo.toml` declares the same
  `rust-version`, so an older toolchain is refused with an error that names
  `recon` rather than one that fails inside the fork.
- **A terminal.** `recon` enters raw mode and the alternate screen, on
  stderr. When stderr is not a terminal (`2>/dev/null`, `2>log`), it draws on
  `/dev/tty` instead, as `fzf` does. With no terminal at all (cron, `ssh`
  without `-t`), it refuses with a message and exits 1. stdout may be a pipe or a capture — see [Emitting the result](#emitting-the-result).

Developed and tested on macOS.

---

## Installation

### From source

```sh
git clone git@github.com:PeteRichardson/recon.git
cd recon
cargo build --release
# Binary: ./target/release/recon
```

To let the filter editor write patterns with a language model you name, add
a `[model]` table to `config.toml` (see
[A pattern from a request](#a-pattern-from-a-request)). The request line is
in every build, and works on every OS: any OpenAI-compatible server, local
or cloud, or any Anthropic endpoint.

### Install to your PATH

```sh
cargo install --locked --path .
```

`--locked` builds with the versions in `Cargo.lock`, the versions CI tests.

`recon` is not published to crates.io, so `cargo install recon` will not work.

### Verify

```sh
recon --version
```
```
recon 0.1.0+5.g1a2b3c4.dirty (my-branch)
checkout: /Users/me/projects/recon
built: 2026-10-13T11:32:07-07:00
model: openai protocol at http://localhost:8000/v1, asking for qwen-test
```

The first line is the build stamp. `recon -V` prints it alone, and the
keymap overlay (`?`) shows the build lines at the bottom. The `model:` line
comes after them and names what `--version` would ask: see below the table.

| Part | Meaning |
|---|---|
| `0.1.0` | The version in `Cargo.toml` |
| `+5.g1a2b3c4` | 5 commits after the last `vX.Y.Z` tag, at commit `1a2b3c4`. With no tag before it: `+g1a2b3c4` |
| `.dirty` | Tracked files have changes that are not committed |
| `(my-branch)` | The branch, or `(detached)` |
| `checkout:` | The directory the build came from |
| `built:` | Local time of the last real rebuild |
| `model:` | What the filter editor would ask: the protocol, the server, and the model — or `none`, with no `[model]` table |

A release build — clean, and exactly on a `vX.Y.Z` tag — shows only
`recon 0.1.0`. So does a build with no git, which also has no `checkout:`
line. If `-V` shows a `+` or a branch, the build is not a release. Two
dirty builds of the same commit have the same first line; the `built:`
time tells them apart.

The stamp changes at the next `cargo build` after an edit, a commit, a
checkout, a `git add` or a new tag. A `cargo build` with no changes stays
instant.

The `model:` line is the provider backend:
`model: openai protocol at <base_url>, asking for <model>` when
`config.toml` names a server in its `[model]`
table, `model: none` when it does not, and the load error when the file
cannot be read — `--version` is the command to reach for when recon refuses
your config, so it never stops on it. It reads the file `-c` names, like
the running app. With `model: none`, the filter editor has no request line.

---

## Quick Start

```sh
recon /var/log/system.log
```

The file opens in the centre pane with its directory listed on the left. Then:

| Press | To |
| --- | --- |
| `f` `i` `ERROR` `Enter` | Colour every line matching `ERROR`, dim the rest |
| `i` `WARN` `Enter` | Add a second filter, in its own colour — `f` already moved focus, so `i` alone is enough |
| `x` `healthcheck` `Enter` | Drop `healthcheck` lines from view entirely |
| `u` | Hide the dimmed lines — only `ERROR` and `WARN` remain |
| `Enter` | Toggle the selected filter off and on — or, on a set's header row, the whole set |
| `!` | Disable all filters — the whole file returns |
| `q` | Quit |
| `Q` | Quit without emitting — the same as `q` unless `--emit` was given |

No log at hand? Run `recon --demo filter-stack`. A guided tour acts the
filter stack out on sample data, and the screen waits as long as you need.
`recon --list-demos` names the tours this build ships.

---

## Usage

```
Usage: recon [OPTIONS] [PATH]

Arguments:
  [PATH]  File or directory to open. A directory is listed with its first entry
          selected; a file is opened with its own directory listed alongside.
          With none, the current directory

Options:
      --editor <TEMPLATE>
          Command template `O` runs, e.g. `zed {project} {file}:{line}:{column}`
          [env: RECON_EDITOR]
      --file-editor <TEMPLATE>
          Command template `o` runs for a text file that no `[[filetype]]` row
          hands off. Defaults to `--editor` with the `{project}` argument
          dropped, unless `config.toml` sets `[editor] file` [env:
          RECON_FILE_EDITOR]
      --clipboard <COMMAND>
          Command `y` pipes a selection to, e.g. `pbcopy` or `xclip -selection
          clipboard`. Falls back to `[clipboard] command` in `config.toml`, then
          to the platform's own tool [env: RECON_CLIPBOARD]
      --print-editor-config [<FLAVOUR>]
          Print a ready-to-paste `[editor]` stanza and exit. Takes a flavour —
          `zed`, `vscode`, `wezterm-nvim`, … — or `auto` to guess from
          `$TERM_PROGRAM` and `$LC_TERMINAL` [possible values: auto, zed,
          vscode, sublime, idea, terminal-nvim, iterm-nvim, wezterm-nvim,
          kitty-nvim, ghostty-nvim]
      --print-keymap [<WHICH>]
          Print the keymap as a ready-to-paste `[keymap]` stanza and exit
          [possible values: effective, defaults]
      --print-startup [<WHICH>]
          Print how recon built its configuration at startup, and exit [possible
          values: changes, all]
      --demo <NAME>
          Run a bundled tour: a walkthrough this build ships, with its own
          sample data and its own filters
      --list-demos
          Name the tours this build ships, and exit
      --background <BACKGROUND>
          Whether the terminal background is dark or light: picks the built-in
          filter palette and the grey of dimmed lines. Falls back to a top-level
          `background` in `config.toml`, then to `dark` [env: RECON_BACKGROUND]
          [possible values: dark, light]
      --config-path <PATHS>
          Where recon reads its configuration: files and directories,
          colon-separated, e.g. `~/.config/recon:~/team-filters`. The default is
          `$XDG_CONFIG_HOME/recon`, else `~/.config/recon`. A value replaces the
          default; to add to it, name the default too, as for `PATH` [env:
          RECON_CONFIG_PATH]
      --filter-path <DIRS>
          Old name: directories to add after the config path, colon-separated.
          recon warns at each start; use `--config-path` instead [env:
          RECON_FILTER_PATH]
      --icons <WHICH>
          Whether directory listings lead each row with a filetype icon, which
          needs a Nerd Font. `auto` — the default — draws them when the terminal
          is known to be able to; `on` always does; `off` never does. Falls back
          to `[view] icons` in `config.toml`, then to `auto` [env: RECON_ICONS]
          [possible values: auto, on, off]
      --theme <THEME>
          Colours for the file view's syntax colouring: a bundled theme name, a
          path to a `.tmTheme` file, or `none` to turn colouring off [env:
          RECON_THEME]
  -e, --emit <WHAT>
          Print the session's result to stdout on `q`; `Q` quits without it
          [possible values: lines, files, cwd]
  -b, --batch
          Batch mode: no TUI. Print the result of `--emit` (`lines` if not
          given) for PATH, the `--files-from` list, or the lines on stdin with
          `-` as PATH, then exit
  -n, --line-numbers
          With `--emit lines`: prefix each line with its line number and a tab
      --files-from <FILE>
          The files listed in FILE, one per line, or on stdin when FILE is `-`.
          Relative paths are from the current directory
  -f, --follow
          Follow a file that grows, as `tail -f` does
      --neighbors
          With `--emit lines`: keep the neighbor lines around each match, as
          hide mode shows them. On unless `--no-neighbors`
      --no-neighbors
          With `--emit lines`: leave out the neighbor lines around each match,
          and the end lines of a code filter. The opposite of `--neighbors`, and
          wins over it
      --comment-lines <N|all>
          How many lead comment lines a code filter keeps above each code item:
          a count, or `all` (or -1) for the whole comment with its attributes
          (#783). Wins over `[view] comment_lines`; 0 by default
      --raw
          Ignore the views: read the raw lines of each file
      --view <NAME>
          Show each file in the view NAME, not the first view of its cycle
      --type <TYPE>
          Read PATH, one file or `-`, as a file of type TYPE
  -x, --fail-fast
          In batch mode, stop at the first file that fails: a file that cannot
          be read, or whose view fails. The exit status is 2
      --no-fail-fast
          Go on past a failed file. The opposite of `--fail-fast`, and wins over
          it and over `[batch] fail_fast`
  -s, --set <[+]NAME[:LIST]>
          Enable a saved filter set at startup, as `NAME` for its `default`
          profile or `NAME:LIST` for the filters a comma-separated list of
          profiles and filter names turns on. Repeatable
  -u, --unlist <NAME>
          Unlist a saved filter set at startup: no row in the filter pane and no
          effect on the view or on `--emit`. Repeatable
  -l, --list <NAME>
          List a saved filter set at startup and leave it disabled: a header row
          in the filter pane, and no effect on the view or on `--emit` until you
          turn it on. Repeatable
      --clear
          Unlist every saved filter set at startup, before `--set` and `--list`:
          only the sets they name are listed. It wins over `listed` and
          `autoload` in `filters.toml`, so a run starts from no sets and adds
          what it wants [env: RECON_CLEAR]
      --hide
          Start in hide mode: only matching lines and files. Batch mode hides
          unless `--no-hide`, so there it changes nothing
      --no-hide
          Do not hide. In batch mode, `--emit files` writes every readable input
          and `--emit lines` every line, as if no filter were on, so you can see
          what a run reads. The filters are still loaded and checked. The TUI
          starts in dim mode anyway, so there it changes nothing
      --hide-pane <PANES>
          Panes to hide at startup, comma-separated: `explorer`, `view`,
          `filters`. Replaces `[layout] hide_panes` in `config.toml`. At least
          one pane stays shown [possible values: explorer, view, filters]
  -q, --quiet
          Suppress the summary line on stderr; warnings still print
  -w, --warnings
          Show startup warnings (keymap, views). On unless something turns them
          off
      --no-warnings
          Hide the startup warnings for this run. The opposite of `--warnings`
      --log-file <PATH>
          A file for the log. Falls back to `[log] file` in `config.toml`. With
          neither, the TUI writes to `~/.local/state/recon/recon.log` when
          `RUST_LOG` is set, and batch mode writes to stderr [env: RECON_LOG]
  -c, --config <PATH>
          One config file that is the whole config path: recon reads only this
          file, and no file in the config directory [env: RECON_CONFIG]
  -h, --help
          Print help (see more with '--help')
  -V, --version
          Print version
```

This block is checked against the binary: `readme_usage_block_matches_the_real_help`
in `src/config.rs` renders `recon -h` at 80 columns and fails if it has drifted.
Regenerate by running the test and pasting what it prints.

The argument is optional, and takes either a file or a directory:

| Command | Explorer lists | Cursor starts on | View shows |
| --- | --- | --- | --- |
| `recon app.log` | the file's parent | `app.log` | the file, read in full |
| `recon /var/log` | `/var/log` | its first entry | that entry, previewed |
| `recon` | the current directory | its first entry | that entry, previewed |

A directory *selects* its first entry rather than being handed one, so that
entry is previewed — bounded, like arrowing onto it — rather than read whole.
Starting in a directory of large logs does not read one of them in full.

A file argument that does not exist still reports itself in the view pane,
rather than silently opening whichever file happens to sort first.

### Logging

`recon` is quiet by default: nothing is written unless something actually goes
wrong, and warnings are the only level that reaches you unasked.

`RUST_LOG` selects what is recorded, using the usual
[`env_logger`](https://docs.rs/env_logger) syntax:

```sh
RUST_LOG=recon=debug recon app.log
```

`RUST_LOG=recon::config=debug` records only how recon reads its
configuration at startup: `config.toml`, the set files, and the keymap.

With `RUST_LOG` set, the TUI writes its log to
`$XDG_STATE_HOME/recon/recon.log` (or `~/.local/state/recon/recon.log`).
`recon` draws its interface on stderr, so a record sent there while the TUI
holds the screen would be dropped. Batch mode logs to **stderr**, where a
script reads it.

`--log-file PATH`, then `RECON_LOG`, then `[log] file` in `config.toml` name
a different file, in batch mode too:

```sh
RECON_LOG=/tmp/recon.log RUST_LOG=recon=debug recon app.log
```

A path that starts with `~/` is in your home directory, even in
`config.toml` or a quoted `RECON_LOG`, where no shell expands it.

The file is appended to, so it keeps many sessions. At `max_mb` (50) it
rotates to `recon.log.1`, and `recon` keeps `files` (2) files with the live
one: about 100 MB. Both are keys of `[log]` in `config.toml`, and a value
that is not a whole number of 1 or more stops `recon` with an error. If the
file cannot be opened, `recon` says so and carries on logging to stderr —
which, once the TUI is up, means the in-session records are dropped.

What gets recorded:

| Level | What |
| --- | --- |
| `error` | a panic on one of recon's worker threads |
| `warn` | a file or directory that could not be read, previewed or listed, and why |
| `warn` | an editor that could not start, exited badly or could not be waited on |
| `warn` | a command view that could not start, ran past its timeout or failed, with the first line of its stderr |
| `warn` | the scan that marks files in the explorer: its thread could not start or panicked, a file it could not read or resume in, a scan that stopped early, a worker that went away; and the same for the check that watches for changes on disk |
| `warn` | filter patterns that do not compile together, so the explorer stops marking files until they change |
| `warn` | a search highlight that could not be applied, or a search that could not become a filter |
| `warn` | a `config.toml` warning, a reserved key in `[keymap]`, or a `--set` or `--unlist` that could not be applied |
| `debug` | which `config.toml` and `filters.toml` were read, or where `recon` looked and found none |
| `debug` | `session started:` with the program path, the full version and the process ID, as the first record |
| `debug` | the startup snapshot: version (as `recon -V` gives it), arguments, mode and why, config file, `RECON_*` variables, filter sets, keymap overrides, image protocol, screen and terminal size |
| `debug` | each change to the filters, with the state after it |
| `debug` | each command view and editor hand-off: arguments, duration and exit status |
| `debug` | the shutdown summary: duration, how the session ended, emit mode, files opened and scanned, view cache hits and misses |

In a file, each record has a timestamp, the process ID and the module that
wrote it.
The levels follow one rule: `info` is for a fact you must see without a
setting, `debug` is once per session or per action, and `trace` is once per
file, key or frame. The book's "Logging" page has the details.

### Status in Rex

In a Rex pane, `recon` reports its status to the
terminal, and Rex shows it in its Activity popup: the file on screen, the
filter count, and the shown and total lines, as in
`app.log · 3 filters · 1204/88k lines`. While `recon` is busy, Rex shows
the work: `filtering app.log` with the percent done, `loading app.log`,
`running gen · 52k lines`, `reading stdin · 52k lines`,
`scanning 412 files` or `finishing`. With more than one, the work that
blocks you comes first. When work that took 2 seconds or more ends,
`recon` reports `done` with the result, as in
`filtered app.log: 1204 of 88k lines`, and Rex marks the tab until you
look at it. The next key goes back to the file status. `recon` removes
its status when it exits.

`[terminal] status` in `config.toml` controls this:

```toml
[terminal]
status = "auto"   # "auto" (the default), "on" or "off"
```

`auto` reports only in Rex and iTerm2: when `TERM_PROGRAM` is `rex` or
`iTerm.app`, or `LC_TERMINAL` is `iTerm2`. Use `on` in a Rex pane that does
not set it, as inside tmux, and `off` to stop the reports.

### Status in iTerm2

In iTerm2, `recon` gives the same status, and iTerm2 shows it under the tab
title and in View > Toolbelt > Session Status and Window > Cockpit. The
title line says `Idle`, `Working` or `Done`, and the Session Status tool
gives the message, as in `app.log · 3 filters · 1204/88k lines`. While
`recon` is busy, the tab has an orange dot and a progress bar: the percent
done of a filter pass, or a moving bar for other work. Open stdin has no
bar, as it can stay open for hours. When work that took 2 seconds or more
ends, the dot is green until the next key. `recon` removes its status and
the bar when it exits. The same `[terminal] status` setting controls this.

---

## Keybindings

Press `?` in the app for this list on screen — with your own keys in it, since
the overlay reads the keymap in force while this section lists the defaults
(`--print-keymap defaults` prints those too; plain `--print-keymap` prints
the keymap in force). The defaults live in one place,
`keymap::DEFAULT` in `src/keymap/mod.rs`, a table of `(Scope, key, action)` rows —
but the table in force for a given run is that base layer with a
`[keymap]` from `config.toml` folded in, see
[Configuring the keymap](#configuring-the-keymap). Every key starts at `App::handle_event`
in `src/app/events.rs`, which resolves it against the scope ladder in precedence
order — an open prompt or picker first, then the global keys, then whichever
pane has focus — and hands whatever action it found to `perform`, one match
arm per action.

`g`, `G`, `{` and `}` still answer to the *whole* document rather than only
the window the file view has loaded, because only `App` can see it: the arm
for those four actions in `perform` calls `long_range_target`
(`src/app/viewport.rs`) to find the target row before moving the cursor there.
That is a call one arm makes, not a second place the four keys are bound (#7).

This section and the in-app overlay both describe that table. They would
drift silently from it otherwise, so they don't have to be checked by hand:
`the_table_and_the_documentation_agree` (`src/keymap/mod.rs`) compares `DEFAULT`
against `KEYMAP` in `src/help.rs` — the table the overlay draws — by action
name, in both directions, and checks that each name sits on a row whose keys
actually contain that label. Adding a binding without documenting it, or
documenting one that no longer exists, breaks the build. The test says
nothing about *this* section, which is still hand-maintained — so a new key
needs a row here too.

Every key lives in one of four layers, checked in this order, and the tables
below follow them. A **prompt**, while open, takes every key. **Global** keys
mean one thing everywhere and are handled before any pane sees them.
**Chains** are a focus key followed by a pane key — `f i` adds a filter from
anywhere, and costs nothing extra from inside the pane, where `f` is a no-op.
**Pane** keys are either *shared motions*, bound in every pane where the idea
exists with the same meaning, or *pane verbs* that only make sense in one place
and are reached from elsewhere by a chain. Two rules hold across all of it: a
key with a direction has a partner, and where vim has an opinion recon follows
it unless a paragraph here says why not.

Global (`src/app/events.rs`), handled before the focused pane sees the key:

| Key(s) | Action | Name(s) |
| --- | --- | --- |
| `?` | Show the keymap overlay — every binding on one screen. Any key closes it, and that key does nothing else | `global.help` |
| `q` | Quit. When a named set has changes that are not saved, the first `q` warns and the second quits | `global.quit` |
| `Q` | Quit without emitting — the same as `q` unless `--emit` was given | `global.quit.silent` |
| `Ctrl-c` | Quit from anywhere — an open prompt, a picker or the help included — emitting nothing: `recon: cancelled` on stderr, exit 130. A SIGTERM also restores the terminal, then exits 143 with `recon: terminated`. While a spooled command view runs, `Ctrl-c` stops the command and keeps its lines (see [Large output](#large-output)); the next one quits | `global.interrupt` |
| `Tab` / `Shift-Tab` | Move focus to the next / previous shown pane, left to right — explorer, file view, filter pane. A hidden pane is skipped | `global.focus.next` / `global.focus.prev` |
| `/` | Search as you type. In the file view or the filter pane, set the search: the cursor moves to the first hit at or after the line you started on, wrapping once to the top and saying so, and the hits in the window are highlighted. In the explorer, search filenames: the selection moves to the first name that matches at or after the row you started on, the matching names light up, and the view pane previews the file under the selection as it would for `j`. Each keystroke re-runs from where `/` opened, so a narrowed pattern never walks away from where you started. Esc puts the cursor and the scroll, or the selected row and its preview, back there; Enter keeps the position. Only the visible lines are searched, and none of them changes | `global.search` |
| `p` | Promote the search into a numbered include filter and clear it; the filter's colour replaces the highlight | `global.search.promote` |
| `Esc` | In the explorer with a filename search active, clear it; otherwise clear the search and its highlight. An open prompt takes this key first: in a search prompt it returns you to where `/` opened — the cursor and the scroll, or the explorer's row and its preview — with the search you had before, and in a filter prompt it just cancels | `global.escape` |
| `e` | Show the explorer if it is hidden, then focus it | `explorer.focus` |
| `t` | Show the file view if it is hidden, then focus it | `global.focus.view` |
| `f` | Show the filter pane if it is hidden, then focus it. `f i`, `f x` and `f c` are chains: the pair works from anywhere, and when the prompt commits, focus returns to where you were and the app steps as if you had pressed `n`. A chain that showed a hidden filter pane hides it again when focus returns. `f f` stays in the pane | `global.focus.filters` |
| `space` | **Peek at the plain file** — drop every filter and flip the hide mode, so the code reads normally. Press again to put the filtered view back exactly as it was. See [Peeking at the plain file](#peeking-at-the-plain-file) | `global.peek` |
| `.` / `,` | Skip to the next / previous file the filters match, landing on its first / last interesting line. With no filter on, every file matches, so the keys step through all the files. Works from every pane; focus stays put. The keycaps say `>` and `<` | `global.file.next` / `global.file.prev` |
| `[` / `]` | Page the file view up / down, whichever pane has focus — so a peeked file can be skimmed from the explorer | `global.page.up` / `global.page.down` |
| `H` / `L` | Page the file view left / right, whichever pane has focus. A page is the text's width less 8 columns, so the last 8 columns stay on screen. Only the view moves: the cursor stays where it was | `global.page.left` / `global.page.right` |
| `0` – `9` | Two digits, `01` to `99`, toggle the filter the pane numbers that way, from any pane. The status line shows the first digit while it waits; `Esc` cancels it, and any other key cancels it and then does its own work. Built-in filters and set headers have no number; `Enter` in the filter pane toggles those | `global.filters.toggle` |
| `u` / `Ctrl-H` | Toggle between dimming unmatched lines and hiding them — `u` for **u**nmatched; `Ctrl-H` is an alias for terminals and habits that already use it | `global.toggle.hide` |
| `!` | Disable every filter, remembering which were on; restores exactly that (or enables all, if none were on to remember) | `global.filters.disable` |
| `P` | Open the set picker — choose which filter sets the filter pane lists. See [The set picker](#the-set-picker) | `global.sets` |
| `E` | Hide the explorer | `global.hide.explorer` |
| `T` | Hide the file view | `global.hide.view` |
| `F` | Hide the filter pane | `global.hide.filters` |
| `z` | Zoom: if more than one pane is shown, hide all but the focused pane; if only one is shown, show the panes the last zoom hid, or all three | `global.zoom.focused` |
| `b` | The same as `t`, then `z`: zoom the file view, or — pressed again — show the others and keep focus in the file view | `global.zoom.view` |
| `o` | **Hand off** the selected file: to the app that its `[[filetype]]` row names, else a text file to your editor at the line the cursor is on, else to the system's default app — see [Opening an editor](#opening-an-editor) | `global.handoff` |
| `O` | Open the selected file's enclosing **project** in your editor, at the line the cursor is on | `global.editor.project` |
| `r` | **Refresh from disk** — re-list, re-stat and rescan the explorer's listing (so a file created since the listing was built appears), and reload the file in the view with the cursor kept on its line. The status row shows `changed on disk · r` when the open file's size or mtime has moved | `global.reload` |
| `-` | Show the file in its **next view** — text, then a hex dump, then text again — see [Views](#views). A binary file opens as hex | `global.view.next` |
| `Ctrl-n` | Show [neighbor lines](#filter-sets) bright, or dim them. The state lasts for the session, and `NEIGHBORS DIM` on the status row says when a count is dim | `global.toggle.neighbors` |
| `Ctrl-t` | **Follow** the file in the view as it grows, or stop — see [Following a growing file](#following-a-growing-file) | `global.follow` |
| `:` | Open the **command palette**: type a command by name, such as `e ~/projects/app` or `goto 120` — see [The command palette](#the-command-palette) | `global.palette` |

`?` used to search backward. `n`/`N` cover both directions now, which is what
freed it for the overlay — it is the conventional help key in the pagers and
file managers recon borrows the rest of its bindings from.

The overlay is a centred panel rather than a fourth pane: the three panes are
permanent and `Tab` walks between them, while help is something you glance at
and put away. Joining that cycle would mean tabbing past it forever after using
it once. It flows into as many columns as the terminal can hold, so the whole
keymap fits one screen with nothing to scroll — which is what lets *any* key
close it, rather than reserving some keys for scrolling. The status row stays
visible underneath, so the HIDE badge still tells the truth while you are
reading about `u`. On a terminal too small for the whole table, the bottom
border says how many rows were cut.

The overlay shows every binding, not just the focused pane's. Context-sensitive
help is a genuine improvement and deliberately deferred; see issue #25.

Chains — a focus key, then a pane key. Documented as commands because they
are how a pane verb is reached from anywhere:

| Keys | Action | Name(s) |
| --- | --- | --- |
| `f i` / `f x` | Add an including / excluding filter. When the prompt commits, focus returns to where you were and `n` runs there | — |
| `f c` | Change the selected filter's pattern; returns on commit the same way | — |
| `f I` | Write a new filter in the filter editor; `Enter` adds it and returns the same way | — |
| `f C` | Change the selected filter's pattern in the filter editor; returns on commit the same way | — |
| `f d` / `f Enter` | Delete / toggle the selected filter; focus stays in the pane, since one delete is often the first of several | — |
| `f f` | Stay in the filter pane — the second `f` ends the chain | — |
| `e n` | Move the explorer to its next `n`: the next filename-search hit if one is active, else the next file the filters match. Unlike `.`, focus moves to the explorer | — |
| `t *` | Search for the word under the file view's cursor, from the explorer or the filter pane | — |

Shared motions — the same key, the same meaning, in every pane where the idea
exists:

| Key(s) | Explorer | File view | Filter pane | Name(s) |
| --- | --- | --- | --- | --- |
| `j` / `k`, `Down` / `Up` | next / previous entry | cursor down / up | next / previous row | `explorer.up` / `explorer.down` / `view.up` / `view.down` / `filters.up` / `filters.down` |
| `g` / `G`, `Home` / `End` | first / last entry | top / bottom of the file | first / last row | `explorer.goto.start` / `explorer.goto.end` / `view.goto.start` / `view.goto.end` / `filters.goto.start` / `filters.goto.end` |
| `Ctrl-d` / `Ctrl-u` | half a page | scroll half a page | half a page | `explorer.halfpage.down` / `explorer.halfpage.up` / `view.halfpage.down` / `view.halfpage.up` / `filters.halfpage.down` / `filters.halfpage.up` |
| `J` / `K`, `PageDown` / `PageUp` | a page | scroll a page (also `Ctrl-f` / `Ctrl-b`) | a page | `explorer.page.down` / `explorer.page.up` / `view.page.down` / `view.page.up` / `filters.page.down` / `filters.page.up` |
| `n` / `N` | next / previous filename-search match, or file the filters match | with a search set, next / previous hit line, wrapping within the file; otherwise next / previous interesting line, crossing files | acts on the file view | `hit.next` / `hit.prev` / `explorer.hit.next` / `explorer.hit.prev` |
| `Enter` | open the entry — a file also takes the focus | in a directory listing, open the entry under the cursor, as a click on its row does; otherwise nothing | toggle the filter or the set | `explorer.open` / `view.open` / `filters.toggle` |

`[` and `]` page the file view from every pane and so live in the Global table.
`H` and `L` do too: sideways means only the file view. Shift and a motion key
moves one page: `J`/`K` down and up in the focused pane, `H`/`L` left and right
in the file view.

Mouse: a click does what the cursor keys and `Enter` would do to the row under
it, and focuses the pane it lands in — which is why a click on a file in the
explorer, unlike `Enter`, leaves the focus there. In the explorer, one click
on a file opens it and one click on a directory looks inside it; a second click
on the same directory (or on `..`) enters it, the way `Enter` does. In the
filter pane a click toggles the filter or the set header on that row. In the file view, a click on a row of a directory's look-ahead
listing takes the explorer into that directory and opens the entry clicked —
one click instead of `l`, a cursor motion and `Enter`. `Enter` on a listing
row in the file view does the same from the keyboard. A click on a *file's*
text puts the cursor on the character under the pointer; dragging from there
selects, and double-clicking selects the word, both ready for `y` — see
[Copying text](#copying-text). A click on the status row opens the
include prompt, exactly as `f i` does, and committing it returns focus to the
pane you clicked from. The wheel moves the pane under the pointer, whichever
pane has focus, and leaves focus where it is: a notch down does what `j` does in
that pane, and a notch up what `k` does.

Drag the divider on the explorer's right to set its width; double-click it to
return to auto-sizing the explorer to its longest entry.

The divider on the filter pane's left — between it and the file view — drags
the same way, and sets the filter pane's width. The pane is anchored to the
right edge, so dragging *left* makes it wider. Double-click it to go back to
automatic sizing. Neither drag can squeeze the file view below its floor, or
a side pane out of existence: each keeps three columns whatever you ask for.

### Show and hide the panes

The window has three panes in one row: `[explorer | file view | filter
pane]`. The explorer is beside the file view because it selects what the file
view shows; the filter pane is on the other side because it changes what the
file view shows. Any pane can be hidden:

- `E` hides the explorer — to triage one file, where the explorer is not
  used and the file view and the filter pane get its width.
- `F` hides the filter pane — to move around the file system with no
  filters, where recon looks like a plain TUI file manager.
- `T` hides the file view.
- `e`, `t` and `f` show their pane if it is hidden, and focus it. The
  lowercase key shows a pane, and the uppercase key hides it.

At least one pane is always shown: a hide of the last one does nothing, and
the status line says so. If you hide the focused pane, focus goes to the file
view, or to the next shown pane if the file view is hidden too. A hidden pane
keeps its cursor, scroll and selection, and its global keys still work — `.`
and `,`, `1`–`9`, `!`, `p` and `P` act on it while you cannot see it.
With the filter pane hidden and a filter on, the status line shows
`filters: 3 on`, so you know why lines are coloured or gone.

**Zoom** is a short way to hide panes, not a separate mode. `z` with more than
one pane shown hides all but the focused pane, and remembers which were shown;
`z` with only one shown shows them again, or all three if nothing is
remembered. What `z` does comes from what is on the screen now: `z` in the
file view, then `f`, then `z` zooms the filter pane, because two panes were
shown at the second `z`.

To start with panes hidden, name them in `config.toml` or with
`--hide-pane explorer,filters`, which replaces the file's list. The names are
`explorer`, `view` and `filters`. Hiding all three stops recon with an error.

```toml
[layout]
hide_panes = ["explorer", "filters"]
```

When the terminal is narrow, the filter pane gets narrower first, then the
explorer; the file view keeps its minimum width. recon never hides a pane by
itself.

### Configuring the keymap

Any key in the tables above can be rebound. A `[keymap]` stanza in
`config.toml` takes an action's name — the tables' **Name(s)** column — and
one key or, for an action several keys reach today, a list:

```toml
[keymap]
'global.reload' = 'F5'
'explorer.up' = ['k', 'Up']
```

An entry replaces that action's keys entirely; any action the stanza does not
mention keeps its default. An empty list, `'global.quit' = []`, unbinds the
action: no key reaches it, and the `?` overlay shows it as `unbound`.
`--print-keymap` prints the keymap **in force** — your `config.toml` folded
in, and any key an override took away from another action — in exactly this
syntax, ready to copy from and edit. A line that still matches its default
carries no comment; a line that doesn't says what changed. The keymap
warnings a normal start shows in its panel go to stderr, so stdout stays a
stanza you can paste (`--no-warnings` silences them):

```console
$ recon --print-keymap
# recon's keymap in effect
# Paste into ~/.config/recon/config.toml — recon never writes it for you.
# Keep only the lines you want to change; anything absent keeps its default.
# A line with no comment matches recon's built-in default.
[keymap]

'global.quit' = 'q'
'global.quit.silent' = 'Q'
'global.focus.next' = 'Tab'
'global.focus.prev' = 'Shift-Tab'
…
```

`--print-keymap defaults` prints recon's built-in table instead, ignoring any
`config.toml` — the way to see what a binding was before you changed it.

recon never writes `config.toml` — paste the line yourself, the same as
`[editor]` and `[clipboard]`.

A name the tables don't list, or a key spelling recon can't parse, refuses to
start and names the offender, rather than surfacing the first time you press
the key.

A key is spelled as one of:

- a single character, such as `q` or `?`, optionally with a `Ctrl-` or
  `Alt-` prefix — `Ctrl-q`, `Alt-j`
- `space`, or `Shift-Tab` — spelled exactly that way, with no prefix
- one of the named keys — `Backspace`, `Enter`, `Left`, `Right`, `Up`,
  `Down`, `Home`, `End`, `PageUp`, `PageDown`, `Tab`, `BackTab`, `Delete`,
  `Insert`, `Esc` — optionally with a `Ctrl-` or `Alt-` prefix
- `F` followed by a number, such as `F5`, optionally with a `Ctrl-` or
  `Alt-` prefix. Each one is a different key: `F5` binds `F5` alone, and
  `F6` stays free
- a character range such as `1-9`, which binds every key in it. Both ends
  must be printable characters: a range that starts or ends on a control
  character is refused by name, because no terminal sends one as a
  character. A range of other printable characters, such as `à-ÿ`, is
  valid. A `Ctrl-` or
  `Alt-` prefix covers the whole range, so `Ctrl-1-9` is `Ctrl-1` through
  `Ctrl-9`. A prefixed range that would reach the space bar is refused by
  name, because recon has no spelling for a modified space bar and so could
  not name that key back to you

Before the command palette, `:` was reserved rather than bound: a promise to
the later release that has the palette, so the key that release wants was
one the earlier release already said was taken. `-` was reserved the same way, and the hex
view has it now. No key is reserved now. If a key is reserved again, binding
it anyway is allowed — it's your keyboard — and recon warns once, on startup,
and then obeys.

Giving an action a key can therefore take that key away from a different
action. recon works out what your file costs before it starts, and it either
refuses or tells you.

`config.toml` is a layer over the built-in defaults, and the later layer wins.
A line you write beats a default you did not touch. Two lines in your own file
are in the same layer, and nothing puts them in an order, so recon refuses the
file rather than pick one.

recon **refuses to start** when a key you wrote could never be reached:

- two of your lines claim one key in one scope, so nothing chooses between
  them;
- one of your pane lines claims a key the global scope also binds. The global
  scope is read first, so that line would never fire. Give the global action
  another key, or take its key away with `[]`.

Every fault is reported together, so one run tells you everything to correct.

recon **warns and carries on** when your line is obeyed and a default you never
mentioned pays for it — say `'global.quit' = 'j'`, which costs `explorer.down`,
`view.down` and `filters.down` their `j`. The warnings appear in a panel when
recon starts, and any key closes it. Each one names the action that lost a key
and says what it still answers to. Write a line for that action, with another
key or `[]`, and the warning goes.

Another warning costs you your own typing: bind a plain character in the
`prompt` or `filtereditor` scope, and that character can no longer be typed
into a prompt or a pattern. `'prompt.history.prev' = 'k'` obeys as written,
and `k` becomes impossible to type in every pattern; recon cannot know which
character you meant to give up, so it says what the line costs and carries on.

Turn the panel off with `--no-warnings`, `RECON_WARNINGS=false`, or
`warnings = false` at the top level of `config.toml`; `--warnings` turns it
back on for one run. The same three switches also silence the reserved-key
notice above. None of these hides an error: a keymap recon cannot obey always
stops it. `--quiet` is a different switch — it suppresses the `--emit` summary
line and leaves warnings alone.

Filters colour the lines they match and dim the rest; they are regular
expressions, like search. A filter set describes a log format rather than one
file, so it survives loading another file — `!` is the single keystroke back to
an unfiltered view without discarding the set. Nothing is hidden: filters only
change how lines are presented.

#### Saved filter sets

The filters that find a bug are three or four regexes, and typing them every
session is the part recon could not help with. `~/.config/recon/filters.toml`
holds **sets**: named groups of filters, defined once and loaded at startup.

```toml
# ~/.config/recon/filters.toml

[sets.WiFi_debug]
priority = 10                            # lower is nearer the top; default 50
autoload = true                          # start with this set enabled
description = "Wi-Fi association and roaming"  # one line, for the set picker

[sets.WiFi_debug.profiles]
default = ["assoc", "deauth"]            # applied whenever the set is enabled
WiFi_bug_32 = ["deauth", "beacon-loss", "retry"]

[[sets.WiFi_debug.filters]]
name    = "assoc"
pattern = 'wlan\d+: associated'

[[sets.WiFi_debug.filters]]
name        = "deauth"
description = "The AP dropped us (bug #57)"   # one line, for people
prompt      = "Deauthentication, in either direction"  # one line, what matches
pattern     = 'deauthenticat(ed|ing)'
colour      = "red"                      # instead of the next palette colour
must_match = [                           # examples: lines the pattern must match
    'wlan0: deauthenticated from 0a:1b:2c:3d:4e:5f (reason: 7)',
]
must_not_match = [                       # and lines it must not match
    'wlan0: deauthentication frame ignored',
]

[[sets.WiFi_debug.filters]]
name    = "beacon-loss"
pattern = 'beacon loss'
sense   = "context"                      # include (default) | context | require | exclude

[[sets.WiFi_debug.filters]]
pattern = 'firmware crash'
before  = 1                              # an include filter's neighbor count:
after   = 5                              # grep's -B and -A; each defaults to 0

[[sets.WiFi_debug.filters]]
pattern = '${beacon-loss}'               # a require row (#548): the base…
also    = 'wlan1'                        # …and the text, both on one line
sense   = "require"

[[sets.WiFi_debug.filters]]
name    = "retry"
pattern = 'retry|backoff'
sense   = "exclude"
```

A neighbor count shows the lines around each line an include filter matches,
as grep's `-B` and `-A` do: hide mode keeps them, and they show in the default
foreground, in no filter's colour, in both modes; `Ctrl-n` dims them. `n` and `N` step over them,
and an exclude filter still removes one. `--emit lines` and `:w` write them with the matches;
`--no-neighbors` leaves them out.

To read the lines around a match without a change to the filters or the
mode, push `>` in hide mode: it **reveals** every hidden line from the
cursor's line to the next visible line, with no limit. On a line that starts
or ends a code item with an end line (see
[code filters](#code-filters)), `>` reveals that code item
instead: the whole function, impl or type. The extents come from the grammar
pass that a code filter or `D` runs, so a file that neither has read
uses the gap rule. A revealed line shows
as it would with no filter on, in full syntax colour, unless a filter
matches it, and an exclude filter still removes it. `<` hides the lines again
and puts the cursor on the first line of the reveal. A reveal can be inside
another: `>` on a revealed line makes a smaller one, which stays when you
close the outer one with `<`. When `D` goes to a definition that the
filters hide, it reveals that one line. `view.reveal.close.all` in the
[command palette](#the-command-palette) closes them all. A change to the
filters keeps the reveals, as does a visit to another file; a reload of a
file that changed removes them. `:w` and `q` write the revealed lines; batch
mode has no reveals. In dim mode every line shows already, so `>` and `<` do
nothing.

Single-quoted TOML strings do no escape processing, so a regex goes in
verbatim — no doubled backslashes.

**A set is enabled or disabled as a unit, and enabling it does not decide
which of its filters are on.** The set's flag means "these filters count";
each filter's own flag means "this one is on". A filter takes effect only when
both are. The filters you type with `i` and `x` live in an unnamed *scratch
set* that is always present and always first — with no `filters.toml` at all,
recon is exactly this model with one set.

- **`autoload`** — the set starts enabled, with its `default` profile
  applied if it has one. `autoload` says which sets are live at startup;
  `default` says which of their filters. A set with `autoload` and no
  `default` therefore starts enabled with every filter off — an enabled
  header and nothing filtering until you toggle a row or apply a profile.
  Without `autoload` a set is known and listed, but off until you enable it.
- **`listed`** — whether the set has a row in the pane at startup; the
  default is `true`. With `listed = false` the set is known but has no row
  and no effect: it changes no visible line, highlight, count or `--emit`
  output, and its patterns do not count toward the explorer's pattern limit
  (see [Known Limitations](#known-limitations)). It wins over `autoload = true` — the file is not refused, so to put
  a set away you change one key. An unlisted set is never enabled; `--set`
  lists it and enables it, `--list` lists it and leaves it off, and
  `--unlist` unlists a listed one for one run.
  The scratch set is always listed. `P` changes it during a session; see
  [the set picker](#the-set-picker).
- **`description`** — one line of plain text that the set picker shows
  beside the set's name. It is optional; a set without one shows a blank. A
  description of more than one line is refused.
- **Profiles** — named permutations of a set's filters. Applying one enables
  exactly those and disables the set's others. `default` is applied whenever
  the set is enabled; without a `default`, enabling a set keeps whatever
  flags its filters had, so a re-enabled set shows the toggles you left.
- **`priority`** — where the set sits in the pane, lower first, ties by name.
  The pane is short, so the top rows are a setting rather than an accident of
  naming.
- **`name`** — what the pane calls a filter, and what profiles refer to. It
  defaults to the pattern itself. Only a filter with a `name` can be given
  to `--set` (see below), so a pattern never has to go on a command line. A
  `name` must not contain a comma, and must not be the name of a profile of
  the same set.
- **`description`** (of a filter) — one line of plain text that says why the
  filter exists. It is for people only. The status row shows it while the
  filter pane's selection is on the filter.
- **`prompt`** — one line of plain text that says what the filter's lines
  look like. With a model, the filter editor gives it to the model that
  writes the pattern (see [A pattern from a request](#a-pattern-from-a-request)).
  Without one, it is only text that you keep with the filter. Both keys are
  optional, and a description or a prompt of more than one line is refused.
- **`generated_from`** — recon writes this key when the model wrote the
  pattern from the prompt: a hash of the prompt and the pattern. The filter
  shows as generated only while the hash agrees with the two. When you
  change the prompt or the pattern, here or in recon, the filter is an
  ordinary filter again. recon never changes a pattern when it loads this
  file.
- **`engine`** — `"advanced"` makes the filter an
  [advanced filter](#advanced-filters): Oniguruma reads its pattern, so it
  can use lookahead and lookbehind. Without the key, or with `"standard"`,
  the `regex` crate reads it. Any other value is refused.
- **`colour`** — a colour for this filter instead of the next palette entry,
  in the same spellings as the palette: a name, `#RRGGBB`, or a 256-colour
  index as a string. A palette position is a poor way to say "errors are
  red".
- **`must_match`** and **`must_not_match`** — the filter's
  [examples](#examples): whole lines that the pattern must match, or must
  not match. Each is an array of strings, one log line to a string. Both
  keys are optional. recon writes each line of the log on a line of the file
  of its own, so a long line stays readable. A line of more than one line,
  or a line in both arrays, is refused. A pattern that fails its examples
  still loads; the filter editor shows which examples fail.

The file is validated before the terminal is taken, with the same
refuse-to-start policy as `config.toml`: a pattern that does not compile, a
colour that does not parse, two filters answering to one name, a profile
naming a filter the set lacks, a name that is both a profile and a filter of
one set, a comma in a profile or filter name, a set with no filters, or a key the schema does
not know each stop recon with a message naming the file, the set and the
filter. A `description` or a `prompt` that is not a string, or an example that
is not a string, stops recon in the same way. A missing file is not an error. recon writes this file in exactly one
case, `S`, and only ever appends to it — see below.

The filter pane has two levels. The scratch set's filters come first with no
header; each named set is a header row with its filters indented beneath it
while the set is enabled, and a bare `[ ]` row while it is not:

```
Filters
 1[x] inc ERROR                  ← scratch, no header
 2[ ] exc DEBUG
[x] WiFi_debug *                 ← a set with profiles
   3[x] inc assoc
   4[x] inc deauth
   5[ ] ctx beacon-loss
   6[ ] exc retry
[ ] bug-57                       ← disabled: header only
```

`Enter` on a header enables or disables the set; on a filter row it toggles
the filter, as before. Numbers run top to bottom over what is shown — they are
labels, not addresses — so enabling a set renumbers the rows below it, the
same way deleting a filter does. `d`, `c` and `m` on a header do nothing to the
set and say so on the status row: sets are edited in `filters.toml`. `!` and
`space` act on filter flags across every set and never on a set's own flag.

Sets can also be switched on from the command line: `--set WiFi_debug`
lists and enables the set at startup with its `default` profile, whatever its
`listed` and `autoload` say, `--set
WiFi_debug:WiFi_bug_32` applies that profile instead, and the flag repeats
for several sets; for one set, the last `--set` wins. After the colon goes a
comma-separated list of profiles and filter names, and the filters it turns
on are the union: `--set WiFi_debug:retry` turns on one filter with no
profile for it, and `--set WiFi_debug:default,retry` adds `retry` to the
`default` profile's filters. The set's other filters are off, as with a
profile. Each filter in the list must have a `name`; a filter that has only
a pattern is reached through a profile. An unknown item is refused at
startup, and the message lists the set's profiles and its named filters.

The items apply from left to right, and `-` before an item turns its
filters off: `--set WiFi_debug:default,-retry` is the `default` profile
without `retry`, and `--set WiFi_debug:@all,-retry` is every filter but
`retry`. `@none` turns every filter of the set off: `--set
+WiFi_debug:@none,retry` turns on only `retry`, whatever the earlier
`--set` flags gave the set. `-` before a profile turns off all its members. A `+` before an
item only marks it as one that turns on, so `+-x` reaches a filter named
`-x`. `+` before the set's name keeps the state that the earlier `--set`
flags gave the set, and changes it: `--set WiFi_debug:triage --set
+WiFi_debug:retry` adds `retry` to `triage`. A `+NAME` for a set that is not
on yet starts from its `default` profile. A list that starts with a `-` item
and has no `+` changes nothing, so recon shows a startup warning that names
the two forms you probably meant. A set name cannot start with `+` or `@`: `+`
would read as a change after `--set`, and a `@` at the start is kept for
`@all` — every set after `unlist`, and every filter of a set after
`set NAME:`. No profile or filter can be named `@all` or `@none` either. `--hide`
alongside it starts the session in hide mode. A
set without a `default` profile comes on with every filter off, exactly as
`Enter` on its header would leave it — give it a `default` if it is meant to
be used this way. `--unlist WiFi_debug` does the opposite for one run: the
set has no row and no effect, whatever its `listed` and `autoload` say. It
repeats too, and `--set` and `--unlist` on the same set are refused.
`--list WiFi_debug` lists the set and leaves it disabled: a header row only,
the state that `listed = true` without `autoload` gives, until `Enter` on the
header turns it on with its `default` profile. It wins over `listed = false`
and `autoload = true`, and repeats. `--set` on the same set wins, because an
enabled set is also listed; `--list` and `--unlist` on the same set are
refused. `--clear` unlists every set before `--list` and `--set` run, so
`recon --clear --set WiFi_debug` lists only `WiFi_debug`, and `recon --clear
--set Bugs --list WiFi_debug` opens with `Bugs` on and `WiFi_debug` as a
header row: start from no sets and add the ones you want, rather than take
away the ones you do not. `RECON_CLEAR=true` does the same in the environment.
Inside the window, `:unlist @all` takes away every set the same way, at any
time. The same
flags drive a run with no TUI at all; see [Batch mode](#batch-mode).

A header carries `*` when its set has profiles. `a` on that row opens a small
picker over the panes listing the set's profile names, then, below a line,
its named filters — the same names `--set NAME:LIST` takes. `j`/`k` move,
`Enter` applies the chosen profile — exactly its members on, the set's other
filters off — or turns on the chosen filter alone, as `--set NAME:FILTER`
does, and `Esc` closes without touching a flag. Thus one filter of a set
needs no profile of its own. A list taller than the window scrolls to keep
the selection in view, and the borders count the rows hidden above and
below. The picker takes every key while it is open, as a prompt does. A profile is an action, not a live binding: after applying one
you can toggle rows freely and nothing fights you. `a` on a set with no
profiles and no named filters says so on the status row.

**Solo**, from audio mixers: `s` on a set's header enables that set alone and
suspends every other set — the scratch set included — remembering what was on.
The pane shows only the soloed set, marked `solo`; `s` on it again puts
everything back. `s` on a different set while soloed moves the solo there and
keeps the original memory, so un-soloing later returns to the world before the
first `s`. Un-solo does not bring back a set that was unlisted in the
meantime. A dozen sets loaded at startup, one `s`, one profile, and you are
working in one set's world. Solo and `!` are independent: `!` acts on filter
flags, solo on set flags, and each restores its own.

**Reset**: `R` returns every set to its startup state — enabled if and only if
it has `autoload` and is listed now (`R` does not change which sets are listed), each listed set's filters as its file has them — a
filter removed with `d` or changed with `c` comes back, as unlist and then
list gives it — each from its set's `default` profile, or off when the set
has no `default` (the same state an `autoload` set without one starts in),
no solo, no `!` memory. Filters you typed are kept, flags and all. It is one
key to redo, so it asks no confirmation. `R` is uppercase because `r` is the global refresh-from-disk.

**Saving**: `S` in the filter pane saves the scratch filters as a named set.
A prompt asks for the name; `Enter` appends a `[sets.<name>]` table to
`filters.toml` with one entry per scratch filter — its pattern, single-quoted,
its sense when not include, its neighbor count when not `0 0`, and its name, description, prompt and examples
when [the filter editor](#the-filter-editor) gave it them — and a `default` profile of the
filters that are on right now, so the set opens the way it was saved. Comments and every
existing table survive untouched; the file is created if it does not exist.
Then the scratch set becomes that set in place, enabled, with the same flags,
and the other sets keep whatever state they are in. A name already in use, an
empty name, an empty scratch set, or two scratch filters sharing one pattern or
one name is refused with a message and nothing is written. "In use" means the file as it is
now, not only what was loaded at startup: a table added by hand since is
refused rather than replaced. The file is written beside itself as
`filters.toml.tmp` and renamed over, so an interrupted save leaves the old file
rather than a truncated one. Priority, `autoload`, `listed`, the set's
`description` and colours are not written:
each is a one-line hand edit to a file `S` has just shown you the shape of.
`S` writes to `filters.toml` in the first directory on the
[config path](#the-config-path), which is `~/.config/recon` by default. When
the config path has no directory, `S` refuses and writes nothing.

**Changes to a named set are not saved.** `c`, `d` and the filter editor
change a named set's filters in memory only, and `S` writes only the scratch
set. When a change leaves a set different from its file, `Enter` says so on
the status row (`in memory only: set "web" is not saved`). The first `q`
after such a change does not quit: it names the sets
(`set "web" has changes that are not saved: q again to quit`), and a second
`q` quits. Any other key cancels the warning. `Q` quits at once. To keep a
change, edit the set's file.

#### Pattern references

A pattern can use the pattern of another filter, so that two filters cannot
become different. `${set:name}` stands for the current pattern of the filter
`name` in the set `set`, and `${name}` stands for a filter in the same set.
The name is the filter's `name` key, as profiles use it, so a filter with no
`name` cannot be a target. To write the characters `${` in a pattern, write
`\$\{`.

```toml
[[sets.team.filters]]
name = "Update summaries"
pattern = '${org:Summary}.*Updates'
```

recon puts the target's pattern in `(?:…)` in place of the reference. It uses
only the pattern, never the target's sense, colour or switch, so `org:Summary`
can be off, and its set can be unlisted. recon expands the reference again
each time a pattern changes, so the reference always means the target's
pattern now. To keep a pattern as it is, copy it. The filter pane shows the
pattern as you wrote it. The filter editor also shows the expanded pattern,
and its matches use it.

A reference is broken when its target does not exist, is a code
filter, or has references of its own. A broken reference does not stop recon.
Only its filter matches nothing, and its row in the filter pane shows `⚠` and
the reason (`org:Summary not found`). In batch mode, a broken reference in a
filter that is on stops the run before any output, with exit status 1, and
names each broken reference on stderr. A broken reference in a filter or a
set that is off does not stop the run.

A reference in an [advanced filter](#advanced-filters) can go in a
lookahead, so a team filter can ask for the org's pattern and a word of its
own, in either order: `^(?=.*${org:Summary})(?=.*Updates)`.

#### The config path

The config path is the list of files and directories that recon reads its
configuration from. By default it is one directory, `~/.config/recon` (or
`$XDG_CONFIG_HOME/recon`). `RECON_CONFIG_PATH` (or `--config-path`) replaces
it, colon-separated like `PATH`. To add to the default, name the default too:

```sh
export RECON_CONFIG_PATH=~/.config/recon:~/work/team-filters:./.recon
```

```
~/work/team-filters/
├── deploylog.filters.toml
├── errors.filters.toml
└── triage.filters.toml
```

Each entry is a directory or a file:

- A directory gives its `config.toml`, then `filters.toml`, then every
  `<name>.filters.toml` in name order. A directory can keep one set file or
  one file for each group of sets. All set files have the same format.
- A file named `filters.toml` or `<name>.filters.toml` is a set file.
- Any other file is a config file, in the format of `config.toml`, whatever
  its name.

recon reads the entries in path order. Each config file applies, and the
first file that sets a key wins it. Inside a table, this is key by key: when
your `config.toml` binds `global.help` and a team file binds `global.help` and
`global.quit`, your key for `global.help` and the team's key for
`global.quit` are both in force. `[[filetype]]` rows add up, in path order.
When two set files define a set with the same name, the earlier file wins
and the later set is hidden, not merged, so a personal set replaces a team
set of the same name. A table for the built-in `code` set follows the same
rule.

`S` writes `filters.toml` in the first directory on the path, so a set you
save is never hidden by a set in another file. A directory that does not
exist is skipped, and an entry named two times is read one time. A config
file that you name must exist. A file that recon reads must be valid, even
when its sets are all hidden: an error in any file stops recon before it
starts.

recon never reads `./.recon` or any other directory unless you name it. An
empty entry does not mean the current directory, as it does in `PATH`. So a
repository can supply filter sets for its logs, but only for a developer who
adds its directory to the path. A leading `~` in an entry is your home
directory. With debug logging on (see [Logging](#logging)), recon logs each
file that it reads and each set that is hidden.

`RECON_FILTER_PATH` (or `--filter-path`) is the old name. recon still reads
its directories, after the config path, and shows a warning at each start.

#### Select the files in a directory

A shared repository of set files can sit on the path, and recon reads only
the files that you want. Put a `.include` file, a `.ignore` file, or both, in
the directory. Each line is one glob, in the format of a `[[filetype]]` glob
(`*`, `?`, `{a,b}`), and it matches the file name. A line that starts with
`#` is a comment.

```
~/src/recon-community/
├── .include          # bingrep.filters.toml
├── bingrep.filters.toml
├── … 2000 more files
```

- With a `.include` file, recon reads only the set files that a line
  matches. An empty `.include` file reads no file.
- With a `.ignore` file, recon does not read the set files that a line
  matches. When a file matches a line in both files, the ignore wins.
- recon does not open a file that is not selected, so a large repository
  costs nothing at startup, and an error in an ignored file does not stop
  recon.

The files travel with the repository. To change the lists for yourself, add
a `[filter_dirs]` table to `config.toml`. Its patterns are added to the
directory's own lists:

```toml
[filter_dirs."~/src/recon-community"]
include = ["mpeg.filters.toml"]   # read this one too
ignore = ["broken*"]              # and never these
```

The lists apply in `~/.config/recon` too, but never to the
`filters.toml` that `S` writes. The lists select
files at startup. The set picker (`P`) then selects the sets of the files
that recon read.

#### Packs: views and aliases in a set file

A set file can also have `[commands]` and `[[filetype]]` rows, in the
format that `config.toml` uses (see [Command views](#command-views)). The
file is then a *pack*: one file that tells recon all it must know about a
tool. A team adds the tool with one file on the path.

```toml
# ~/work/team-filters/mpegpack.filters.toml
[sets.mpeg]
filters = [{ pattern = "frame" }]

[commands.beautiful]
argv = ["mpegdump", "{file}"]

[[filetype]]
glob  = "*.mpg"
views = ["beautiful", "hex"]
```

The pack's name is the file name without `.filters.toml`, here `mpegpack`.

- **Order.** A pack row goes after the rows of `config.toml`. When your
  `config.toml` has a row with the same `glob` and `mime`, the pack's views
  go into your row, after your own views and before the built-in views at
  its end (`raw`, `hex`). A pack never changes the first view of your row.
  If your row has no `handoff`, it gets the pack's.
- **Your order wins.** Name a pack view as `pack:view` in your own row
  (`views = ["mpegpack:beautiful", "raw"]`) to put it where you want it.
- **Same names.** recon reads the files in the order above. The first
  definition of a command keeps its name, and `config.toml` comes before
  every pack. A later command of the same name is named `pack:name`, and
  recon shows a warning that names both files. When two packs have a row for the same files, the
  first row is used and recon shows a warning for the other.
- **Names in a row.** In a pack's row, a bare name means that pack's own
  command first. `pack:view` always means that pack's view.
- **No program.** When the program is not on `PATH`, the pack still loads,
  and recon shows the same warning as for a command in `config.toml`.

A pack can also have `[aliases]`, in the format that `config.toml` uses
(see [Aliases](#aliases)). Then the file carries the workflow of the tool
too:

```toml
# ~/work/team-filters/deploylogs.filters.toml
[aliases]
dlogs = "e $1 ; set DeployLogs:outcome ; unlist code"
```

- **Same names.** The first definition of an alias keeps its name, and
  `config.toml` comes before every pack. So your own `dlogs` in
  `config.toml` wins, and the pack's alias is named `deploylogs:dlogs`, with
  a warning.
- **Checks.** recon checks a pack's alias as it checks one in `config.toml`,
  and the message names the file.
- **A key.** A `[keymap]` line in `config.toml` can give a pack's alias a
  key, by its name in force (`dlogs`, or `deploylogs:dlogs`). Because the
  keymap then depends on the set files, a set file that recon cannot read
  stops `--print-keymap`. `--print-keymap defaults` and
  `--print-editor-config` read no file, so they still run.
- **Paths.** An alias in a shared pack must not use a path that only one
  machine has. Use an argument (`e $1`), or keep your own version in
  `config.toml`.

A command name or an alias name cannot contain `:`. When two directories
each have a pack of one name (for example two `filters.toml`), recon uses
the first and shows a warning for the other. Commands, rows and aliases are
not listed or unlisted in the set picker: they are in force while their file
is on the path.

`recon --print-startup` shows the result of all of this in one place, and
exits. It names the config files, the `RECON_*` variables (with the API
key masked) and the config path,
the set files that recon read, and each set file that it skipped, with the
reason. Then it gives the file of each alias, command, `[[filetype]]` row
and changed key, with what it hides or what hides it, and every startup
warning:

```text
[aliases]
deploylogs:dlogs  ~/work/team-filters/deploylogs.filters.toml  loses `dlogs` to ~/.config/recon/config.toml
dlogs             ~/.config/recon/config.toml                  hides `deploylogs:dlogs`
```

`--print-startup all` also lists the built-in views and every key.

When a set file, a pack alias, a `[[filetype]]` row or a `[keymap]` line
has an error, recon does not stop at the first one. It reads the rest, then
shows every error together and refuses to start, so you can repair them all
at once. `--print-startup` shows the part that loaded, then the errors in an
`[errors]` section, and exits with status 1. Any other error in `config.toml`,
such as a TOML syntax error, still stops recon at once.

#### The set picker

`P` shows every known set on one screen, so you can choose which sets the
filter pane lists without quitting recon. It opens from the explorer, the
file view and the filter pane — not from inside a prompt, where `P` is typed —
and covers the panes, because the filter pane under it would not change while
you toggle.

It has one row for each known set except the scratch set, in alphabetical
order: `[x]` or `[ ]`, the name, and the set's `description` (blank if it has
none, and cut with `…` when it is too long for the row). The list scrolls. The
checkbox means **listed**, not enabled: a listed set that is disabled is also
checked.
A set that references point into shows `↗ N` after its name, where N is the
number of references (see [Pattern references](#pattern-references)).

| Key(s) | Action | Name(s) |
| --- | --- | --- |
| `j` / `k`, `Down` / `Up` | Move the selection | `sets.down` / `sets.up` |
| `Enter`, `space` | List or unlist the selected set | `sets.toggle` |
| `/` | Search the names and the descriptions | `sets.search` |
| `n` / `N` | Next / previous row the search matches, wrapping | `sets.hit.next` / `sets.hit.prev` |
| `P` | Apply every change and close | `sets.apply` |
| `Esc` | Discard every change and close | `sets.cancel` |

Changes are staged: nothing moves until `P`, the key that opened the picker.
Then a set you unlisted loses its row and is disabled, so the view, the
highlights and the counts change at once, and its patterns leave the
explorer's file matching. A set you listed again comes back as its file describes it — disabled, every filter off — in
its `priority` position; the flags it had before you unlisted it are not
kept, and `autoload` is a startup value and does not apply. A list or an
unlist starts the explorer's file matching again from the beginning, and ends
a peek first. After the picker closes you are where you
were before `P`: the same pane, the same cursor, the same scroll. The picker
takes every key while it is open, so `q` does not quit from inside it.

`/` finds a set when you remember only a word of its description. The pattern
is a regex, as in every other `/`, and it matches the name or the description.
As in the explorer, the search moves the selection as you type — to the first
matching row at or after the row where `/` opened — and colours the matching
rows; it hides no row. Esc in the prompt goes back to that row, and Enter
keeps the row the search reached; the next `Enter` toggles that row. The
picker keeps its own history for `Up` and `Down`.

#### The filter editor

`f I` opens the filter editor on a new, empty pattern. It covers the panes,
as the set picker does, and shows the open file with every line the pattern
matches drawn in the colour the new filter will take, each match in reverse
video. A line the pattern misses is dimmed, as the file view dims it. The
highlight changes on each key you type, and the status row counts the
matches: `312 of 50,000 lines match`. A file that is only previewed is read
in full first, so the count is for the whole file.

A pattern that does not compile shows its error under the pattern — `error:
unclosed group` — and the highlight and the count stay as the last pattern
that compiled left them, so a half-typed `(` does not clear the screen.
An [advanced](#advanced-filters) pattern that needs a `^` to be fast on long
lines shows a hint in the same place.

| Key(s) | Action | Name(s) |
| --- | --- | --- |
| characters | Type into the field with the focus; the prompt's editing keys work the same way | `prompt.*` |
| `Up` / `Down` | Scroll the file a line | `filtereditor.scroll.up` / `filtereditor.scroll.down` |
| `PageUp` / `PageDown` | Scroll the file a page | `filtereditor.page.up` / `filtereditor.page.down` |
| `Enter` | Add the pattern as an including filter, or change the selected filter, and close | `filtereditor.commit` |
| `Esc` | Close and change nothing; with a range open, close the range first; with a request running, cancel it first | `filtereditor.cancel` |
| `Tab` / `Shift-Tab` | Move the keys to the next / previous of the name, description, prompt, sense, neighbor count, pattern, request and lines | `filtereditor.focus` / `filtereditor.focus.prev` |
| `Space` / `Left` / `Right` | On the sense: the next / previous sense | — |
| `i` / `c` / `r` / `x` | On the sense: include / context / require / exclude | — |
| `0`-`9` / `Backspace` | On the neighbor count, on an include filter: type or erase a digit | — |
| `b` or `Left` / `a` or `Right` / `c` | On the neighbor count: the digits set before, after, or both, as grep's `-B`, `-A` and `-C` | — |
| `+` | On the lines: the pattern must match the cursor line | `filtereditor.mark.match` |
| `-` | On the lines: the pattern must not match the cursor line | `filtereditor.mark.nomatch` |
| `=` | On the lines: remove the cursor line's mark | `filtereditor.mark.clear` |
| `V` | On the lines: open a range, so the next mark key marks each line in it | `filtereditor.visual.line` |
| `f` / `F` | On the lines: go to the next / previous failed check | `filtereditor.failure.next` / `filtereditor.failure.prev` |
| `n` / `N` | On the lines: go to the next / previous line the pattern matches that has no mark | `filtereditor.unmarked.next` / `filtereditor.unmarked.prev` |
| `u` | On the lines: show only the lines the pattern matches and the marked lines, or every line again | `filtereditor.toggle.matchesonly` |
| `Ctrl-z` / `Ctrl-y` | Go back / forward one version of the pattern | `filtereditor.undo` / `filtereditor.redo` |
| `Ctrl-g` | With a model: move the keys to the request line | `filtereditor.request` |
| `Ctrl-r` | With a model: write the pattern again from the prompt | `filtereditor.regenerate` |
| `Ctrl-e` | Make the filter [advanced](#advanced-filters), with lookaround, or standard again. The sense row shows which | `filtereditor.engine` |
| mouse drag | On a line of the file: mark a phrase, a hint to the model | — |

##### The name, description, prompt and sense

Above the pattern, the panel shows four more fields: the filter's name, its
description, its prompt and its sense, as `filters.toml` has them. `Tab` and
`Shift-Tab` move the keys round the ring *name, description, prompt, sense,
pattern, lines*; the editor opens on the pattern.

The sense row shows `include  context  require  exclude`, with the filter's
sense in bold. A new filter includes, as `f i` gives. On the sense, `Space`
and `Right` choose the next sense and `Left` the previous; `i`, `c`, `r` and
`x` choose include, context, require and exclude. Other keys do nothing there. `Enter`
with *exclude* adds the filter as `f x` does: with no colour, and its lines
leave the view. An excluding filter that becomes including or context takes
the next palette colour.

The name, description and prompt are plain
text: what you type in them does not change the highlight, and `Ctrl-z`
does nothing there, as the versions are the pattern's. `Enter` gives the
filter what each field holds, with the spaces at the two ends removed. An
empty field is a key the filter does not have: an empty name gives the
filter its pattern as its name again. A name that another filter in the same
set has keeps the editor open, with the reason under the pattern. A filter
with no name answers to its pattern, so this is also true for a pattern that
another filter has as its name. When a filter in a named set gets a new name,
the set's profiles use the new name. For a filter with no name, a new
pattern is a new name too, and the profiles use it.
`Esc` discards the changes to all five fields.

These changes are in memory, as a changed pattern is. `S` writes them for
the scratch set. For a filter of a named set, `Enter` tells you that the
change is in memory only, and the first `q` warns you before the change is
lost (see [Changes to a named set](#saved-filter-sets)). To keep the change,
edit the set's file.

##### Marking lines

`Tab` moves the keys from the pattern to the file's lines, and the thick
green frame of a focused pane moves with them. A `>` shows the
cursor line, and `Up`, `Down`, `PageUp` and `PageDown` move it. `+` marks it
as a line the pattern must match, and `-` as a line the pattern must not
match. `=` removes the mark. `V` opens a range, and the next of those three
keys marks each line in it. `Shift-Tab` goes back to the pattern, where `+`
and `-` are typed as usual.

Each marked line is a check, and it passes or fails on each key you type in
the pattern. A passed check shows its `+` or `-` in green. A failed check
fills its row with red, the loudest style in the editor; a failed
must-not-match line still shows its matches in reverse video, so you can see
what the pattern matched by mistake. The status row adds the number of
failed checks to the count: `312 of 50,000 lines match · 1 check fails`.

The status row also warns when the pattern matches your marked lines and no
other line: `1 of 4 lines match · 0 checks fail · matches only your 1 marked
line (1 of 4)`. It warns and does not refuse: one line can be the evidence
you wanted, so the pattern stays available. Read the warning as the sign that
the pattern is a marked line copied as it is — it matches nothing else in the
file, and it passes every check anyway.

If you open the editor from the file view (`f` pressed there), the file
view's cursor line is already marked must-match, unless an example already
marks it, or the line holds a carriage return and could never be an
example. From any other pane, no line is marked. `Enter` keeps the marks
on the filter as its examples, and `Esc` discards them.

##### Examples

An example is a check that `Enter` keeps with the filter: a line the pattern
must match (`+`) or must not match (`-`). It is a regression test. A later
pattern that fails it does not replace the pattern that passes it.

- `Enter` gives the filter one example for each marked line, with the text
  of the line. A line that the file has more than once is one example.
- `+` and `-` refuse a line that holds a carriage return in the middle
  (progress output such as `50%\r100%`): an example must be one line of
  text, and such a mark would block the save of the whole scratch set. The
  panel names the refused line.
- `Enter` refuses a pattern while a check fails. The panel says how many
  checks fail and shows the first one's line: `a check fails; fix the
  pattern or clear the mark: "ERROR disk"`. `f` goes to each failed check.
  To save, change the pattern or remove the mark with `=`.
- `f C` shows the filter's examples as marks, on each line of the file that
  has the example's text. An example that is not a line of the open file is
  drawn after the file's last line, as `example, not in the file: <line>`.
  It is a check as any other: it counts in the failed checks, `f` goes to
  it, and `=` removes it. The status row counts these:
  `2 of 4 lines match · 1 example not in the file · 0 checks fail`.
- `f c` refuses a pattern that fails an example of the filter, with the
  first one's line in the prompt. `f C` shows all of them.
- `S` writes the examples of the scratch filters as `must_match` and
  `must_not_match`. A filter without examples works as before.

##### Going through the lines

On the lines, `f` goes to the next failed check and `F` to the previous one.
`n` goes to the next line the pattern matches that has no mark, and `N` to
the previous one, so you can examine each match and mark it. As `n` and `N`
do in the file view, these keys wrap at the end of the file, and the status
row says `wrapped to the top` or `wrapped to the bottom`. When there is none
to go to, it says `no failed check` or `no unmarked match`.

`u` shows only the lines the pattern matches and the marked lines — a marked
line stays, also when its check fails. It is hide mode for the editor alone,
on the key hide mode has in the main window, and the status row adds
`matches only` while it is on. With no pattern, every line shows. The arrows
and the page keys move over the lines that show, and a range marks only
them. The main window's hide mode does not change: when you close the
editor, the main window is as it was.

##### Undo and redo

`Ctrl-z` goes back to the previous version of the pattern, and `Ctrl-y`
goes forward again. Both work in the pattern and on the lines. The
highlight, the match count and the failed-check count change to agree with
the version. At the first or the last version, the status row says so.

A version is not made on each key. The pattern as it stands becomes a
version when it compiles, is not empty, and:

- you stop typing for 1 second or more and then edit it again,
- `Tab` or `Shift-Tab` moves the keys away from the pattern, or
- you press `Ctrl-z` or `Ctrl-y`, so that `Ctrl-y` can come back to it.

A pattern that does not compile is never a version: `Ctrl-z` from it goes
back to the last pattern that did. `f C` starts with the filter's pattern as
the first version. An edit after `Ctrl-z` removes the versions ahead of it.
The versions last only while the editor is open.

`Enter` does exactly what `f i` with the same pattern does — or `f x`, with
*exclude* in the sense field: one filter in the scratch set, and focus
returns to where `f` was pressed.

`f C` opens the editor on the selected filter instead, with its pattern,
name, description, prompt and sense in the fields and its matches already drawn in
its own colour. A filter you typed has no name, so its name field is empty; a
filter from a file without a `name` shows its pattern as its name.
`Enter` then does what `f c` does: it replaces the pattern and keeps the
filter's slot, colour and enabled state; the sense is the one in the sense
field. On a set's header row or a built-in filter, `C`
says why it cannot, as `c` does. A code filter has no pattern to show,
so `C` says so; `c` is the way to turn one into a pattern. On an
empty pattern, one that does not compile, or one that fails a check,
`Enter` keeps the editor open.
Unlike a prompt, `Backspace` on an empty pattern does not close it. The
editor takes every key while it is open, so `q` is typed rather than quitting.
The scope is `filtereditor`, not `editor`, because `[editor]` is the external
editor's.

##### A pattern from a request

The filter editor can write the pattern for you, with a language model you
name. Add a `[model]` table to `config.toml` — recon never writes it:

```toml
[model]
protocol = "openai"                  # or "anthropic"; "openai" is the default
base_url = "http://localhost:8000/v1"
model = ""                           # optional: the server's first listed model
timeout_s = 300                      # optional; 300 when absent
api_key_env = "RECON_LLM_API_KEY"    # optional; a variable name, never a key
```

`base_url` is the only required key. `protocol` picks the wire protocol:
recon speaks OpenAI Chat Completions and Anthropic Messages, so any
OpenAI-compatible server works — Ollama, LM Studio, vLLM, most cloud
providers, and Gemini through its compatibility endpoint — and any
Anthropic endpoint works. A server that speaks neither can be fronted by
LiteLLM or OpenRouter, which normalize their protocols to OpenAI's. The API
key lives in the environment, in the variable `api_key_env` names; a local
server needs none. `--print-startup` and the log show that variable with
only the last 4 characters of the key (`****wxyz`), and no characters of a
key shorter than 12.

The panel then has a **request** line under the pattern. `Ctrl-g` moves the
keys to it, and it is also in the `Tab` ring between the pattern and the
lines. Type what you want, in plain language — `the timeout errors, but not
the DEMO runs` — and press `Enter`.

- The request runs in the background. The editor keeps working, and the
  status row shows `asking the model, try 1 of 3, 2 s · Esc cancels`. `Esc`
  cancels the request at any try; a reply that comes after the cancel
  changes nothing, and the pattern stays as it was.
- The model receives the rules of the pattern language, the filter's
  prompt, the pattern as it is now (when it compiles), the marked lines, a
  few other lines of the file, your earlier requests and your new request.
  It never receives the description.
- recon tests each pattern from the model before it shows it. When the
  pattern does not compile, or fails a marked line, recon sends the error
  or the failed lines back to the model and asks again, up to 3 tries in
  all. You see only a pattern that compiles and passes all of your marks.
  The checks are the authority: the model is a help, not an authority.
  When all 3 tries fail, the pattern does not change, and the panel shows
  the last pattern and why it failed. An error from the model itself stops
  at once.
- The model's pattern goes in the pattern field as a new version, and its
  explanation shows under the request line. `Ctrl-z` goes back to the
  pattern from before, also an empty one, and works on the request line
  too. The request line is cleared for the next request.
- Each request the model answered is kept while the editor is open, and
  goes to the model again with every later request. So you can improve the
  pattern in steps: `the timeout errors`, then `not the DEMO runs`. A
  request that you cancel, or that fails, is not kept. The prompt does not
  change until you save.

**Privacy.** The lines a request sends leave with the request. A local
server keeps them on your machine; a remote endpoint sends them to that
provider. These logs carry IPs, hostnames, robot IDs, so which endpoint you
name is a privacy decision, made per configuration: the `[model]` table is
the opt-in, and a build with neither model feature has no request line at
all.

##### One prompt for the session

When you press `Enter` to save after one or more requests, the model first
writes one prompt from all of them — for example `the timeout errors, but
not the DEMO runs` in place of `the timeout errors` and `not the DEMO
runs`. The prompt field shows it, the status row shows `the model's prompt
for the filter`, and the keys edit only the prompt.

- `Enter` saves the filter with the prompt as it is in the field, also after
  you edit it. A pattern that the model wrote, and that you did not change
  by hand, is generated from this prompt.
- `Esc` saves the filter with the prompt from before. It works at any
  time, also while the model writes. `Esc` does not stop the save: the
  checks passed already. To change more, open the filter again with `f C`.
- When the model gives no prompt, the prompt stays as it was, and the panel
  says why. `Enter` or `Esc` saves.
- The requests are spent after this step: a second `Enter` does not ask the
  model again. When the new prompt makes the filter generated and a
  must-match or a must-not-match line is missing, the editor stays open
  and says so.
- A session with no request, or one after `Ctrl-r`, saves at once and does
  not ask the model.

##### Phrase marks

Drag the mouse along part of a line to mark a phrase: the part of the line
that is important, for example `timeout` in `ERROR timeout`. A phrase mark
is underlined in bold, and the line shows `~` before it when it has no line
mark. The phrase stays on the line where the drag started.

Phrase marks go to the model with each request, with `Ctrl-r` and with the
consolidation, as hints. recon does not check them: only the `+` and `-`
line marks are checks, and a phrase mark does not change the count of
failed checks. `=` on a line removes its line mark and its phrase marks.
Phrase marks last only while the editor is open; `Enter` does not keep
them as examples. A drag over a phrase mark replaces it.

Without a `[model]` table there is no request line, no error, and
everything else in the editor works as before.

##### Generated filters

A filter is **generated** when the model wrote its pattern from its prompt.
The filter pane shows `✦` after its name, and the editor shows `generated
from the prompt` after the prompt.

- When you press `Enter` on a pattern that the model wrote from the prompt
  in the prompt field, the filter becomes generated, and `S` writes
  `generated_from` with it. A pattern that the model wrote while the prompt
  field was empty is an ordinary filter: there is no prompt to write it
  again from.
- A generated filter must have at least one must-match line and one
  must-not-match line. Without them, `Enter` does not save it and says why:
  the model needs both to write the pattern again, and they test what it
  writes.
- When you edit a generated pattern by hand, the filter is an ordinary
  filter again. The editor shows `pattern changed by hand: change the
  prompt to agree, or delete it`.
- You can edit the prompt also without a model. The pattern does not change,
  and the filter is an ordinary filter until the model writes the pattern
  again. The editor says so after the prompt.
- `Ctrl-r` writes the pattern again from the prompt. The model receives the
  prompt, the marked lines and a few other lines of the file, but not the
  pattern and not the earlier requests. Its pattern goes through the same 3
  tries and the same tests against the marked lines and the examples as a
  request, and `Ctrl-z` goes back to the pattern from before.
- recon changes a pattern only when you send a request or press `Ctrl-r`.
  It never writes a pattern again when it loads `filters.toml`, and never
  because the server's model changed.

#### Code filters

One set is built in: `code`, with twelve filters — `functions`, `methods`,
`classes`, `structs`, `enums`, `types`, `interfaces`, `modules`, `impls`,
`constants`, `macros` and `sections` — that select the lines *starting* a
code item of that kind. `methods` is the functions whose nearest enclosing
code item is a class, a struct, an enum, an impl or an interface; a function
inside a function or a module stays in `functions`. `interfaces` covers traits, interfaces and
protocols (it was called `traits` in v0.16 and before);
`modules` covers modules, namespaces and packages; `impls` covers Rust `impl`
blocks and Swift extensions; `sections` is the headings of a Markdown or
AsciiDoc file, an outline from the same mechanism for free. A Markdown
heading needs a space or a tab after its 1 to 6 `#` characters, as in
CommonMark and on GitHub: `#520 adds the palette` is a line of text, not a
heading. The filters are not regexes over the text. For a Rust, C, C++,
Python, Go, Java, JavaScript, TypeScript or Swift file, a parser ([tree-sitter](https://tree-sitter.github.io/)) reads the file
into a syntax tree, and the tree says which lines begin a code item. For the other
languages, the same syntect grammar pass that colours the file says it
(syntect calls these items "definitions"). So `fn` in a comment or a string
does not count, and nor does a Rust closure in a `let`. In Rust, a code item starts on the line of its name,
not on the line of an attribute; `constants` holds `static` items too, but
not a `const fn`, which is a function; and `structs` holds a `union`.

In C and C++, a code item also starts on the line of its name: not on the
line of a GNU-style return type, and not on a `template` line. These are the
other rules:

- Only a definition is a code item. A prototype with no body is not, and an
  `extern` one is not. In a C++ class, a function with no body is a method.
- `macros` holds each `#define`. A `#define` with arguments is a macro, not a
  function.
- `structs` holds a `struct` and a `union`. A `struct`, `union`, `enum` or
  C++ `class` with no name is a code item with no name. So
  `typedef struct {…} Point;` gives a struct and the type `Point`, and
  `typedef struct point {…} point_t;` gives the struct `point` and the type
  `point_t`.
- `types` holds each `typedef`, a function-pointer `typedef` too, and a C++
  `using X = …`.
- `constants` holds a `const` or `constexpr` with a value at file or
  namespace level. One in a function is local and is not a constant.
- `modules` holds a C++ `namespace`. A function with a qualified name, such
  as `Db::open`, is a method. The tree does not show if `Db` is a class or a
  namespace, so a function defined as `ns::f` is a method too.
- Code in an `#if 0` branch is not a code item, and nor is code in the
  `#elif` or `#else` branch after `#if 1`. recon reads only a bare `0` or
  `1`: `#if (0)`, `#if FOO && 0` and `#ifdef` are live code.
- An Objective-C `.h` file keeps the colour grammar's code items.

In Python, a code item starts on the line of its name, not on the line of a
decorator. These are the other rules:

- A `def` is a function, and a `def` in a class is a method. A `def` in a
  `def` is a function.
- A `lambda` with a name, such as `square = lambda x: x * x`, is a function
  at each level, and a method in a class. It is not a constant.
- `constants` holds an assignment to one name at module level, such as
  `LIMIT = 10` or `NAMES: list[str] = []`. An assignment in a class or a
  function is not a constant. Nor is an assignment to more than one name
  (`a, b = 1, 2`), to an attribute or to an item, or a name with no value
  (`total: int`). `x = y = 3` gives only the constant `x`.

In Go, these are the rules:

- `modules` holds the `package` line.
- A function with a receiver, such as `func (d *Db) Close()`, is a method,
  and so is each method of an interface type.
- A struct type is only a struct, and an interface type is only an
  interface. Each other type, an alias too, is a type. A `struct` with no
  type name, such as `[]struct{…}` or `chan struct{}`, is not a code item.
- `constants` holds each constant: also each one in a `const (…)` block,
  and each one in a function. In `const C, D = 5, 6`, `C` and `D` are two
  constants. The `const (` line is not one. A `var` is not a code item.

In Java, a code item starts on the line of its name, not on the line of an
annotation. These are the other rules:

- `modules` holds the `package` line, and the `module` of a
  `module-info.java` file. Each is named by its last part:
  `package com.example.store` is `store`.
- A class, a record and an enum are each only that kind, and an interface
  and an `@interface` are only interfaces. A class in a method is a class.
- Each method and each constructor is a method, also in an anonymous
  class, and so is the compact constructor of a record and each element of
  an `@interface`.
- `constants` holds each `static final` field, and each field of an
  interface. In `static final int A = 1, B = 2;`, `A` and `B` are two
  constants. An enum constant is not a code item.

In JavaScript and TypeScript, a code item starts on the line of its name,
not on the line of a decorator. These are the other rules:

- A function value with a name is a function at each level: in
  `const add = (x, y) => x + y`, in `exports.load = function () {}` (the
  function `load`), as a key of an object, such as `get: () => …`, and
  `function wrap() {}` that is returned, in an array or passed to a
  function. A function value of a function with a name is that one code
  item: `var f = function g() {}` gives only `f`.
- In a class, each method is a method, and so is a field with a function
  value, such as `handle = () => {}`.
- A class with a name in an expression, such as `new (class Mock {})`, is
  a class. A class with no name in an expression is not a code item, but
  its methods are methods.
- `export default function () {}` and `export default class {}` are code
  items with no name.
- `constants` holds a `const` at file level with one name and a value,
  also an `export const`. A `const` with a function value is only a
  function. A `const` in a function, a `const` that destructures, a `let`
  and a `var` are not constants.

TypeScript and TSX have these rules too:

- `interfaces` holds each `interface`, `types` each `type`, and `enums`
  each `enum`. An `abstract class` is a class.
- `modules` holds each `namespace` and each `declare module`:
  `namespace A.B` is `B`, and `declare module "store"` is `store`.
  `declare global` is not a code item. A `const` at the top level of a
  namespace is a constant.
- In an interface, a method signature and a property with a function type,
  such as `run: (i: number) => void`, are methods. In a class, a method
  signature and an `abstract` method are methods. In a type literal, they
  are not code items.
- An overload with no body and a `declare function` are not code items.

In Swift, a code item starts on the line of its name, not on the line of an
attribute such as `@MainActor`. These are the other rules:

- A `class` and an `actor` are classes. A `struct`, an `enum` and a
  `protocol` are each only a struct, an enum and an interface. A
  `typealias` is a type.
- An `extension` is an impl, named by the last part of the type it
  extends, with no arguments: `extension Grid.Row` is `Row`, and
  `extension Array where Element == Int` is `Array`.
- A `func` is a function, and a `func` in a type or an extension is a
  method. A `func` in a `func` is a function. An operator `func` is named
  by its operator: `static func +` is the method `+`.
- `init`, `deinit` and `subscript` are methods named by their keyword, and
  so is each `func`, `init` and `subscript` signature in a protocol.
- A `let` or a `var` with a closure value, such as `let paint = { … }`, is
  a function at each level, and a method in a type.
- `constants` holds a `let` at file level with one name and a value:
  `let x = 1, y = 2` gives two constants. A `static let`, a `var`, a `let`
  in a type or a function, and a `let (a, b) = …` that destructures are not
  constants.
- A property, a computed property such as `var body: some View { … }`, an
  `associatedtype` and an enum `case` are not code items.

A file over 10 MiB keeps the colour grammar's code items, also in a
language that a parser reads, because a syntax tree takes 17 to 50 times
the size of the file in memory.
In each language, a line over 10,000 bytes starts no code item.
Rust, Python, C, C++, Go, Java, JavaScript, TypeScript and Swift are
covered; a kind a language has no notion of simply matches nothing there.

A code filter also keeps the *end line* of each code item it matches
(usually its closing brace), so that hide mode reads as an outline:

```
impl ProcessClipboard {
    pub fn new(template: &str) -> Self {
    }
    fn argv(&self) -> Result<Vec<String>, TemplateError> {
    }
}
```

An end line is kept the way a [neighbor line](#filter-sets) is: in the
default foreground, `n` and `N` step over it, `Ctrl-n` dims it, and an
exclude filter still removes it. `--emit lines` writes it, and
`--no-neighbors` leaves it out with the neighbor lines. A code item with
no body, such as a function signature in a trait, has no end line. In Rust,
C, C++, Go, Java, JavaScript, TypeScript and Swift the syntax tree gives the
end line, after a signature on more than one line too, and a `const`, a
`static`, a `#define` or a Swift `let` on more than one line has one.
Python has none. `>` on a start
or end line reveals the whole code item, and `<` hides it again (see
[reveals](#filter-sets)).

A code filter can also keep the *lead comment* of each code item it
matches: the comment lines directly above it, such as a Rust `///` doc
comment. A blank line or a code line above the item stops the lead
comment. By default it keeps none. Set a count in `config.toml`, or with
`--comment-lines`:

```toml
[view]
comment_lines = 2   # the first 2 comment lines; "all" (or -1) for all
```

With a count, recon keeps the first lines of the comment, and no
attribute lines (`#[derive(..)]`, `@Override`). With `all`, it keeps the
whole comment and the attribute lines between it and the item. A lead
comment line is kept as an end line is: `n` and `N` step over it, and
`--no-neighbors` leaves it out. `:comments <n>|all` sets the count for the
session. The actions `global.comments.more`, `global.comments.less` and
`global.comments.toggle` change it by one, or turn it off and on again.
They have no default key: give them keys in `[keymap]`. `more` at `all`
does nothing, `less` from `all` goes to the last count, and the toggle from
0 goes back to the last value (1 at first). In a language with no
tree-sitter grammar, the lead comment is only the comment lines: an
attribute line there is a code line, so it stops the lead comment.

In Python, the same count also keeps the *docstring* of each `def` and
`class`, under its first line. The docstring gets a full count of its own,
separate from the `#` comment above. A line with only the opening `"""`
shows but does not count, so a count of 1 shows it and the first text
line. The closing `"""` line shows only with `all`. A module docstring is
not kept.

The set starts collapsed as a single `[ ] code` row. `Enter` expands it;
`Enter` on `functions` narrows a source file to its function lines, coloured,
with their real line numbers, and every sense works — `m` for "functions with
context", or an excluding code filter for "everything except functions". Its
rows carry no number and no palette colour, so your own filters keep theirs;
`d` and `c` refuse them, since they are recon's. Solo, reset, `!` and the peek
treat the set as any other. Recon gives it a description for the set
picker. Position it, start it expanded, describe it your own way, or give it
profiles from `filters.toml`, with a table that may carry `priority`,
`autoload`, `listed`, `description` and `profiles` — never `filters`, which
are recon's:

```toml
[sets.code]
priority = 80
autoload = true

[sets.code.profiles]
default = ["functions"]
typedefs = ["types", "structs", "enums"]
```

A profile's members are the twelve filter names above — `functions`,
`methods`, `classes`, `structs`, `enums`, `types`, `interfaces`, `modules`,
`impls`, `constants`, `macros`, `sections` — and naming anything else is
refused at startup, as a file set's profile naming a missing filter is. A
profile that still names `traits` gets the new name in the message. A profile must
not take one of these names. With `autoload`
and a `default` the set starts with that subset on; `--set code:typedefs`
applies a profile from the command line, the same as for any set, and
`--set code:functions,structs` turns on those kinds with no profile. The set is
always known to `--set`, table or no table: without one, `--set code`
enables it with every filter off, like any set with no `default`.

On a log file the rows exist and are inert. The explorer's file matching does
not evaluate code filters — it reads text it never parses — so they
affect only the viewed file, and `q` with `--emit files` follows the explorer.
A [batch](#batch-mode) `--emit files` does parse: with a code filter
on, each file is read whole and answered by every filter, regex ones too. Turning one on costs one whole-file grammar pass,
about ten microseconds a line, paid once per file; a file with no grammar
never pays it.

#### The filter palette

Successive filters take successive colours, wrapping once the list runs out.
The built-in list is thirteen fixed 256-colour shades — gold, cyan, green,
magenta, periwinkle and red first, then seven more — rather than
`Color::Yellow` and friends, because the named variants are ANSI slots whose
actual appearance your terminal theme decides, and recon cannot promise
contrast between two colours it doesn't choose. The first six are at least
150 apart in RGB from each other; the rest are at least 90 apart from every
other entry, which is less distinct than the first six and far better than
wrapping to a repeat. Every entry also keeps its distance from black, from
white, and from the grey of dimmed lines, so no filter is ever mistaken for
plain text or a dimmed line.

**Light backgrounds.** That list is chosen for a dark terminal; on white,
gold and cyan all but vanish, and the grey dimmed lines wear is near-black.
Say so and recon uses a second list of thirteen chosen against white, and a
lighter grey for dimming:

```toml
background = "light"    # top level, not under [filters]; "dark" is the default
```

or `--background light`, or `RECON_BACKGROUND=light`. recon cannot ask the
terminal which it is — there is no portable answer, and the one query that
exists is a round-trip before the interface starts — so this is a setting
like the syntax theme, and lives at the top of the file because it governs
more than the palette. `[filters] palette` below still replaces the list
wholesale whichever background is set; only the dim grey keeps following the
background.

Override the whole list in `config.toml`:

```toml
[filters]
palette = ['#ffd700', '#00d7ff', '46', '201']
```

Each entry is a string, in one of three forms:

| Form | Example | Note |
|---|---|---|
| Hex triple | `'#00d7ff'` | Exactly `#RRGGBB`; the shade you asked for |
| 256-colour index | `'46'` | Quoted — TOML `46` unquoted is a number, not a colour |
| Colour name | `'magenta'` | One of the sixteen ANSI slots, so **your theme decides how it looks** |

The names are `black`, `red`, `green`, `yellow`, `blue`, `magenta`, `cyan`,
`gray`, `dark-gray`, and `light-` variants of the six chromatic ones plus
`white`. `bright-` works as a synonym for `light-`, and spaces, dashes and
underscores are interchangeable. Prefer hex or an index unless you *want* the
colour to follow your theme — a name is the theme dependency this palette was
changed to avoid.

The list replaces the built-in palette **wholesale**, not slot by slot: its
length is part of the setting, since that's what decides when colours start
repeating. Four colours means the fifth filter reuses the first. A new filter
takes the first colour that no filter has, so the colour of a filter you
delete goes to the next filter you add. Omit the key to keep recon's own;
`palette = []` is refused at startup, and so is a value that isn't a colour —
both errors name the file and the line.

The search set by `/` takes no colour from the palette, because it colours
no line: a search is a motion, not a filter. Only the hit text is painted,
black on yellow, on top of syntax colour, and the line keeps whatever the
filters gave it — its filter colour, dim grey, or nothing. A search dims
nothing, and `u` has nothing to collapse to until `p` promotes the pattern
into the numbered set, where it takes the next palette colour like any
filter typed with `i`.

Excluding filters (`x`) are different: their matches are removed from view
outright, in both modes.

`u` is the primary key, and `Ctrl-H` is an alias. Either one toggles the
remaining lines between dimmed and hidden. On a terminal configured with
`stty erase ^H`, the Backspace *key* sends `0x08`, the same byte crossterm
reports as `Ctrl-H`, so Backspace toggles hiding there. Use `u` on such a
terminal, and give `global.toggle.hide` only `u` in `[keymap]` if Backspace
must do nothing. The gutter
keeps the original line numbers either way, so a gap in the numbering is how
you tell something was left out — and while hiding, the last number before
each gap is underlined, since ten matched lines, a hundred hidden ones and ten
more matched lines otherwise read as twenty consecutive lines unless you stop
to compare the numbers. Toggling back returns you to the exact line
you were on, which is the point: the hidden view is for finding a line, not
for living in.

#### Advanced filters

Including filters are combined with **OR**: a line is coloured if *any*
enabled one matches it. A filter that needs two things in one line, in
either order, is an **advanced filter**. Its pattern is read by Oniguruma,
which can test what is ahead of a point in the line:

```toml
[[sets.team.filters]]
name = "Update summaries"
pattern = '^(?=.*Summary)(?=.*Updates)'
engine = "advanced"
```

Each `(?=.*…)` is a lookahead: it looks for its text from the start of the
line and does not move on. So the line matches when both are in it, in any
order. `(?!.*…)` at the start leaves out the lines that contain the text,
and `(?<=…)` and `(?<!…)` look behind.

A filter is advanced only when you mark it: `engine = "advanced"` in the set
file, or `Ctrl-e` in the [filter editor](#the-filter-editor). recon never
makes a filter advanced because the standard engine refused its pattern. An
advanced filter's row in the filter pane shows `[adv]`. Every other filter
stays on the standard engine, which tests all of them in one pass.

Oniguruma can backtrack, so some patterns take a very long time on some
lines. To prevent this, an advanced filter has a step limit: a line that
takes more steps than the limit counts as no match for that filter. The row
then shows how many lines of the open file did that, for example
`⚠ 3 lines over the step limit`. The limit is for the whole line, not for
each position where a match can start. The limit is a count of steps, not a
time, so a line gives the same result on every computer.

A step is one backtrack. Oniguruma does not count the characters it reads
forward. Thus a pattern with no `^` that starts with `(?=.*`, for example
`(?=.*a)(?=.*b)`, is slow on a very long line that has no `b`: each start
position reads to the end of the line, and no step is counted. When a `^`
does not change which lines such a pattern matches, recon tests the lines as
if the pattern had one, so the filter is fast. Your pattern stays as you
wrote it.

The preview in the filter editor uses your own pattern to find the text to
highlight, so it can still be slow on a very long line that matches. The
editor shows `⚠ slow on long lines: add ^ at the start` while you write such
a pattern. In a pattern with `|`, start each branch with `^`. recon finds the
usual shape, not every slow pattern: for example, not a pattern that also has
a back-reference such as `\1`. Start those with `^` yourself, if that is what
you mean.

To change the limit:

```toml
# ~/.config/recon/config.toml
[filters]
advanced_step_limit = 10000000   # the default; 0 is refused
```

The explorer marks the files that an advanced filter matches, as for any
including filter. With a model, the model may write lookaround only for a
filter that is already advanced, and it is told to write patterns that do
not backtrack too much.

**Known limit.** A [reference](#pattern-references) in an advanced filter
puts a pattern written for the standard engine into Oniguruma. Simple
patterns mean the same in both. These may not: the Unicode rules of `\d` and
`\w`, `\z`, class operations such as `[a&&b]`, and backreferences.

There was a global `&` key that changed every include filter to AND. An
advanced filter replaces it, and `&` does nothing now.

The hide toggle survives loading another file, exactly as the filter set does
— it describes how you are reading, not which file you are reading. That is
what makes skimming work: set a filter, press `u`, then walk the
explorer with `j`. Each file is drawn hidden, so the ones with no matches
come up blank and the ones worth opening are the ones with anything in them.

Because the toggle survives file loads, it is easy to forget it is on — so
while hiding, the bottom row carries a reverse-video **HIDE** badge. It tracks
the mode and only the mode: it is there the instant you press `u` and gone
the instant you press it again, whether or not any filter is currently removing
lines. The `▼` funnel beside it answers the other question — whether lines are
actually missing from the pane right now — which is why the two do not always
appear together. Hide mode with every filter disabled shows the badge without
the funnel, because nothing is being hidden yet; an excluding filter while
dimming shows the funnel without the badge, because lines are gone without hide
mode having anything to do with it.

Behaviour change: `Ctrl-h` no longer moves the cursor left in the file view.
It used to — the file view matches `h` regardless of modifiers — but the
global `Ctrl-H` binding is now handled first and returns before the view ever
sees the key. Plain `h` is unaffected.

While a search or filter prompt is open it consumes every key, so `q` and
`Tab` are typed into the pattern rather than acted on:

| Key(s) | Action | Name(s) |
| --- | --- | --- |
| printable characters | Insert at the cursor | — |
| `Left` / `Right` | Move the cursor one character | `prompt.left` / `prompt.right` |
| `Home` / `End`, `Ctrl-a` / `Ctrl-e` | Jump to the start / end of the pattern | `prompt.start` / `prompt.end` |
| `Backspace` | Delete the character before the cursor; on an empty pattern, cancel | `prompt.delete.back` |
| `Delete` | Delete the character under the cursor | `prompt.delete.forward` |
| `Ctrl-w` | Delete the word before the cursor — a run of letters, digits and `_`, or a run of punctuation, plus any blanks between it and the cursor | `prompt.delete.word` |
| `Ctrl-u` | Delete everything before the cursor | `prompt.delete.start` |
| `Up` / `Ctrl-p` | In a `/` prompt, recall the newest committed pattern, then the one before it | `prompt.history.prev` |
| `Down` / `Ctrl-n` | In a `/` prompt, walk back towards the newest pattern, then to an empty prompt | `prompt.history.next` |
| `Enter` | Run the search, or add the filter — or, for a prompt opened with `c`, overwrite the filter being edited | `prompt.commit` |
| `Esc` | Cancel — a search prompt also returns the cursor and the scroll to where `/` opened | `prompt.cancel` |

The cursor is the reversed cell on the prompt row; the terminal's own cursor
stays hidden. The editing keys are vim's command-line set, with `Ctrl-a` and
`Ctrl-e` added for hands that reach for the shell's. To turn a `load_file`
filter into `print_file`: `f c`, `Left` five times, `Backspace` four times,
type `print`, `Enter`.

A prompt opened with `c` starts pre-filled with the pattern being edited, with
the cursor at the end; every other prompt starts empty. That is the tell for
which one you are in: text already there means you are changing something, an
empty prompt means you are making something new.

Searching is by regular expression in both panes — the file view matches line
contents, the explorer matches entry names, so `^foo` anchors to the start of
a filename. Both move as you type, from the row where `/` opened. A pattern
that does not compile yet, such as `foo(`, is silent while you type: nothing
moves and nothing is highlighted. Enter on it reports `E486: invalid pattern`
and leaves the prompt open to correct.

A `/` prompt remembers what Enter committed. `Up` brings back the last
pattern to edit, `Up` again the one before it, and `Down` walks back towards
the newest and then to an empty prompt; `Ctrl-p` and `Ctrl-n` do the same.
Each recall moves as typing the pattern would, and Esc still returns to
where `/` opened. The file search, the filename search and the set picker's
search keep separate histories, each of the last 50 patterns for the session, newest first — a
pattern committed again moves to the front rather than appearing twice. A
cancelled prompt adds nothing, and the filter prompts (`i`, `x`, `c`) keep
no history at all.

File view pane (`src/widgets/fileview.rs`) — its own verbs; the shared motions are tabled above:

| Key(s) | Action | Name(s) |
| --- | --- | --- |
| `h` / `Left` | Move cursor back | `view.left` |
| `Ctrl-h` | Nothing here — the global `Ctrl-H` hide toggle handles it first. Plain `h` still moves the cursor back. | — |
| `l` / `Right` | Move cursor forward | `view.right` |
| `w` | Move to the next word | `view.word.forward` |
| `^` | Move to the start of the line | `view.line.start` |
| `$` | Move to the end of the line | `view.line.end` |
| `{` / `}` | Move by paragraph, back / forward | `view.paragraph.prev` / `view.paragraph.next` |
| `#` | Toggle the line-number gutter | `view.toggle.linenumbers` |
| `M` | Hide / show the minimap | `view.toggle.minimap` |
| `>` / `<` | In hide mode, **reveal** the extent of the code item that the cursor's line starts or ends, or else the hidden lines from the cursor's line to the next visible line / hide them again: `<` closes the smallest reveal that holds the cursor and puts the cursor on its first line — see [reveals](#filter-sets) | `view.reveal` / `view.reveal.close` |
| `*` | Set the search to the word under the cursor — a run of letters, digits and `_`, so a mangled symbol stays whole — and move to its next hit, as `n` would. `* p` makes it a numbered filter | `global.search.word` |
| `D` | Go to the **definition** of the word under the cursor, by the rule of `*`: the code item of that name, with the cursor on its name. With a project index (`:index`, see [the command palette](#the-command-palette)), the other files of the project count too. With more than one in the same file only, the nearest above the cursor first, then each `D` goes to the next, round the file; the status line counts them (`definition 2/5`). With one in another file, `D` opens that file, and the explorer goes to its folder and selects it. With more, a list above the prompt `definition NAME:` shows each one's kind, place and line: those of this file first, then the files of nearer folders. When one of them is in a type or another code item, the list also shows each name with its parent, such as `App::draw`, `<App as Widget>::draw` or `AppStore.perform` (only in the languages that recon reads with tree-sitter). Type words to filter the list (each must be in the place, the name or the line, in any case), `Up`/`Down`, `Shift-Tab`/`Tab` or `Ctrl-p`/`Ctrl-n` to choose, `Enter` to go, `Esc` to stay. While the first scan of the index runs, `D` uses what it found so far and says `(index not complete)`. With no index, a `D` that finds nothing in the file starts the scan of the project, as `index` does, and says `no definition in this file; indexing project…`. The cursor does not move by itself: at the end of the scan the status line says `NAME found in the project index: press D again`, or `no definition of NAME in the project` (see `index` in [the command palette](#the-command-palette) for when it does not start). In hide mode `D` reveals the definition's line when the filters hide it | `view.definition` |
| `Ctrl-o` / `Ctrl-p` | Go back / forward through the **jump list**: the places that `D`, and an `e` that opens another file, left — the file, the line and the column. A place in another file opens that file, and the explorer goes to its folder and selects it. A new jump after a back step drops the places after the step. A place whose file is gone is skipped, with a message; a file that is now shorter opens on its last line. The list keeps the newest 100 places, for the session only | `view.jump.back` / `view.jump.forward` |
| `v` / `V` | Start a selection by character / by whole lines; press the same key again to end it, or the other to switch between them. The motions grow it | `global.visual.char` / `global.visual.line` |
| `y` | Copy the selection to the clipboard and end the selection. `Ctrl-y` still scrolls | `global.yank` |
| `Esc` | End the selection. With none, this is the global `Esc` and clears the search instead | `global.escape` |
| `Ctrl-e` / `Ctrl-y` | Scroll one line down / up | `view.scroll.down` / `view.scroll.up` |
| `Ctrl-f` / `Ctrl-b` | Page down / up — aliases for `PageDown` / `PageUp` | `view.page.down` / `view.page.up` |

`*` is the two-key version of "where else does this symbol appear?": the word
under the cursor — letters, digits and `_`, so a mangled `_ZN…E` stays whole
and `foo::bar` stops at the colons — becomes the search, literally, and the
cursor moves to its next hit exactly as `n` would. `* p` then keeps it as a
numbered filter. There is no backward twin: `#` is the gutter, and `N`
covers the direction. The prompt it fills is single-line: a pasted line feed
is not typed into it, and a pasted carriage return commits it, exactly as
`Enter` does.

`b` and `e` are global window commands rather than vim word motions: the
trade was deliberate, since returning to the explorer from a zoomed file
view is exactly when you need `e`. `w` still moves forward by word.

`n` and `N` are handled globally, the same as `u`, so — like that key — they
act on the file view from the filter pane as well; the explorer keeps its
own `n`/`N`, described in the Shared motions table above. While a search is
set, they step between its *hit* lines — the visible lines the pattern
matches — one stop per line however many times it matches, wrapping within
the file and saying so, and reporting `no hit for /pattern` without moving
when the file has none. With no search set, they step between *interesting*
lines, the ones an enabled including filter matches, and wrap at the ends of
the file only as the fallback taken when no other file the filters match
exists.

`n` crosses file boundaries because recon's central workflow is a loop over
every interesting line in every interesting file, and running it as two loops
cost two focus keys per file (`e n t`). With the crossing, the whole loop is
`u`, then `n n n …`, with `space` to peek — focus never leaves the file view.
This is vim's quickfix model (`:cnext`) and the shape of `grep -n` output. `j`/`k`
stay bounded to the file, so "walk this file's hits" and "walk every hit
everywhere" are both available. The crossing uses the filters' answer for each
file and ignores the explorer's filename search: a filename hit with no
interesting lines has nowhere to land.

The cursor keeps five rows of context between itself and the pane's top or
bottom edge — vim's `scrolloff`. A held `j` at the bottom of the pane scrolls
the file up a line at a time with five lines still visible below the cursor,
rather than pinning the cursor to the last row with nothing below it; `k` at
the top is the mirror. The margin is waived where there is nothing beyond it:
the first line of a file sits on the first row and the last on the last. The
scroll keys — `Ctrl-e`, `Ctrl-y`, a half page, a page — move the view and
let the cursor give way instead, as vim does, so `Ctrl-e` with the cursor on
the top row still scrolls. A pane too short for five rows each side keeps a
smaller margin.

A jump — `n`, `N`, `g`, `G`, `{`, `}`, a crossing into another file — puts a
line the pane was not showing in the middle of it, with context on both
sides; a line already on screen is selected where it is and nothing scrolls.
Off-screen jumps can instead scroll in by the minimum, landing on the
margin's edge like a held `j` would, in `config.toml`:

```toml
[view]
center_jumps = false
```

In a source file, the top border shows the **code item that holds the cursor**
after the path, such as `src/app.rs › App::draw`. It is the innermost code item
whose lines hold the cursor's line, with its parent in the languages that recon
reads with tree-sitter (see [code filters](#code-filters)). Between two methods
it is the type or the impl around them, and between two items at the top of the
file there is no name.

- The lines of an item go from its first line to its end line. The lead comment
  and the attribute lines above it are not part of it. A Markdown heading has no
  end line, so it gives no name.
- recon finds the code items in the background, so the file shows first and the
  name can come a moment later. A file that you only preview from the explorer
  gets no name: it starts when the file view gets the focus.
- In a narrow pane the date, the size and the type go first, then the start of
  the path, then the parent, then the end of the name. The file's name stays.
- A file that you follow (`Ctrl-t`) and a file over 10 MiB are not scanned for
  the name. They have one only when a code filter or `D` found their code items.

To turn it off:

```toml
[view]
code_item = false
```

A file longer than the pane gets a **minimap** at the right of its text, inside
the border: the whole file in the height of the pane. From the left, it is a
grey rule, a column of search hits and a column of filter matches.

- The rule is thick on the rows of the file that are on screen, like a
  scroll bar's thumb, and those rows have a grey background.
- The search column shows each `/` hit as a braille dot, at 4 dots to a row.
  A dot row with many hits has 2 dots.
- The filter column is a bar, `▏` to `█`. It is as wide as the group of lines
  has interesting lines, compared with the busiest group, in the colour of the
  filter with the most matches there.

The map groups the lines of the file, not the visible lines. So in hide mode it
still shows where in the file the matches are. A click on the map, or a drag
that starts on it, jumps to that part of the file, to the nearest visible line.
`M` hides or shows the map. It is not drawn for a hex dump, a directory listing
or an image, when every visible line is already on screen, or when the pane has
fewer than 40 columns inside its border. To start with it off:

```toml
[view]
minimap = false
```

A file whose visible lines run past the right edge gets a **horizontal
scroll bar** on the row just above the bottom border: a `▁` track with a `█`
thumb. The thumb is as wide as the window is of the file, and sits as far
along as you have scrolled.

- A click on the bar jumps to that column; a drag scrubs. The thumb's centre
  stays under the pointer within about a column.
- The drag does not move the cursor: what you yank, the word under the
  cursor, and search-from-cursor are untouched by looking sideways. A column
  motion — `h`, `l`, a word motion, `0`, `$` — hands the view back to the
  cursor, and clicking text moves the cursor and the view with it. `j`, `k`
  and the wheel keep your column: scrolling down a file leaves the sideways
  position alone.
- The bar speaks of what is *visible*: hide or filter away the long lines and
  it shrinks or vanishes with them. A file that fits the width gets no bar
  and loses no row; hex dumps, directory listings and images never have one.

To start with it off:

```toml
[view]
scrollbar = false
```

Explorer pane (`src/widgets/explorer.rs`) — its own verbs; the shared motions are tabled above:

| Key(s) | Action | Name(s) |
| --- | --- | --- |
| `h` / `Left` | Go to the parent directory, landing on the directory just left | `explorer.parent` |
| `l` / `Right` | Open the selected entry — descend into a directory, or load a file and move the focus to the file view (`Enter` does the same) | `explorer.open` |

`h` and `l` act on the pane rather than on the row: `h` climbs out whatever is
selected, and `l` is `Enter` in every case, including on a file. They mean
here what they mean in a file manager, which is why they differ from the file
view, where they are vim character motions — the same deliberate trade as `b`
and `e`.

`l` on a file also moves the focus to the file view. `l` thus keeps one meaning
in this pane: go one level deeper. For a directory, deeper is its contents; for
a file, deeper is the file's own contents, which the file view draws. You can
therefore find a file and read it with `h`, `j`, `k` and `l` alone. The
explorer previews each entry as the cursor passes over it, so without the
focus moving, `l` on a file changed almost nothing on the screen.

The two directions are not symmetrical. `h` in the file view scrolls the text
left; it does not send the focus back. The file view needs `h` and `l` for long
lines, and a key whose job changes at column 0 is both hard to learn and easy to
trip. `Tab`, `Shift-Tab` and `e` are the ways back to the explorer.

A **mouse** click is the exception: one click on a file loads it and leaves the
focus in the explorer. A click already moves the focus to the pane it lands in,
so a click that then threw the focus out again would be a click that lands
somewhere else.

The cursor lands somewhere useful rather than on `..`. Entering a directory
selects its first entry and previews it, since you went in to get at something
inside; climbing out selects the directory you just left, so going up and into
a sibling is not a scroll through the whole parent listing. "First entry"
means the first one of any kind, not the first *file* — skipping over
directories would put the cursor somewhere different in every directory,
depending on where its files happened to sort.

Entries are coloured by what they are, following
[yazi](https://github.com/sxyazi/yazi): directories are bright blue and bold
and wear a trailing `/`, files with the executable bit set are green, and
everything else takes the terminal's own foreground. Three cues on a
directory rather than one is deliberate — the colour is caught first, the
bold survives a theme with weak colour contrast, and the slash survives no
colour at all.

Entries are *ordered* the same way `yazi`, `ls` and Finder order them:
directories first, then case-insensitively by name. A listing sorted by raw
bytes instead puts every capitalised name in a block above every lowercase one
— `Cargo.toml`, `README.md`, `app.log` — which is the half that makes a
directory hard to scan.

Colour reports the file's *mode*, not whether it can be viewed: plenty of
executable scripts are readable text. What can be viewed is answered by the
view pane, which reads the actual bytes. Moving the selection onto a
directory lists that directory there — it used to keep the previous file on
screen, which read as though the directory contained that text. The
executable bit is Unix-only, so nothing is green on Windows, and a FAT or
network mount that reports every file as executable will turn the pane green.

A symlink is drawn as what it points at: a link to a directory wears the
`/` and descends, and a link to a script is green. A link to nothing is
listed but dimmed, like `..`, with no size beside it, and `l` does nothing:
the bytes it would report are not there, so the scanner and `--emit files`
skip it too. Previewing it — moving the cursor onto the row — says where it
pointed and then the OS's own words, on two lines: `broken symlink to
nowhere.log`, then `No such file or directory (os error 2)`.

A FIFO, socket or device is listed but dimmed, like `..`, and never opened:
it has no end to read to, and opening a FIFO would block until something
wrote to it. The scanner, the preview, `--emit files` and a batch run over
a directory all skip it, and naming one directly is refused with
`not a regular file`.

### Views

A **view** is one way the file view shows a file: `raw` (the file's text),
`table` (a CSV file as aligned columns — see [The table view](#the-table-view)),
`hex` (a hex dump), `image` (the file as a picture — see
[The image view](#the-image-view)), or a **command view** (the output of a
program that you name in the config — see [Command views](#command-views)). Each file has a **view cycle**: an ordered list of views.
The first one is the default, and `-` steps to the next one. After the last
view, `-` goes back to the first.

| File | Views |
| --- | --- |
| a picture: `.png`, `.jpg`, `.jpeg`, `.gif`, `.webp`, `.bmp`, `.tif`, `.tiff`, `.ico`, in any case | `image`, `hex` |
| on macOS, a file of a type that Quick Look shows: `.pdf`, `.psd`, `.heic`, `.heif`, `.avif`, `.ai`, `.key`, `.pages`, `.numbers`, camera RAW (`.dng`, `.cr2`, `.nef`, `.arw` and others), `.mov`, `.mp4` | `quicklook`, `hex` |
| any other binary file (a NUL byte in its first 8 KiB) | `hex` |
| every other file | `raw`, `hex` |

A step with `-` holds for every file of the same type until you step again
or recon stops. Press `-` once on a log, and the next logs that you move to
open as hex too. A binary file has one view, so `-` on it says
`this file has one view`. `-` on a directory, or on a file that recon cannot
read, says `no file to show in another view` and changes nothing.

The status line shows the name of the view when it is not `raw`, as a badge
at its left end: ` hex `.

#### Setting the views for a file type

A `[[filetype]]` row in `config.toml` sets the cycle for the files that its
`glob` matches:

```toml
[[filetype]]
glob  = "*.{bin,dat}"
views = ["hex", "raw"]

[[filetype]]
glob  = "**/captures/*.log"
views = ["hex"]
```

The first row that matches a file and has `views` gives its whole cycle;
two cycles do not merge. Your rows go before the built-in rows in the table
above. `views` names one or more of `raw`, `table`, `hex`, `image`, `quicklook` and
the names in `[commands]`, in the order that `-` steps through them, and a view that is
not in the list is never shown.

A row can also name a **hand-off**: the app that `o` sends the file to.
`handoff` is an argv, the program first, with `{file}`, `{line}` and
`{column}` filled in. It is not given to a shell, so a space in an app's name stays in its own
entry:

```toml
[[filetype]]
glob    = "*.md"
handoff = ["open", "-a", "Marked 2", "{file}"]

[[filetype]]
glob    = "*.{jpg,png,heic}"
handoff = ["open", "-a", "Preview", "{file}"]
```

A row sets `views`, `handoff` or both, and must set one of them. Each one
comes from the first row that matches and sets it, so the `*.md` row above
leaves the cycle of a Markdown file as it was. See
[Opening an editor](#opening-an-editor) for what `o` does with no hand-off.

A glob with no `/` matches the file's name, wherever the file is. A glob with
a `/` matches the whole path. `*` and `?` match inside one name, `**` matches
across directories, and `{a,b}` matches either. Every other character is
itself.

A row can match a file by its type in place of its name. `mime` is a
MIME type. recon finds the type of a file from the magic bytes at its
start. If the magic bytes give no type, recon uses the file extension
(`.rs` is `text/x-rust`). If neither gives a type, a text file is
`text/plain` and a binary file is `application/octet-stream`. The title of
the file view shows this type, so you can copy it into a row. Use `mime`
for a file that has no extension, for example an executable:

```toml
[commands]
macho = ["otool", "-hvL", "{file}"]

[[filetype]]
mime  = "application/x-mach-binary"
views = ["macho", "hex"]
```

`application/x-mach-binary` matches a thin or a universal (fat) Mach-O
file, and not a Java `.class` file, which starts with the same bytes. Other
types include `application/x-executable` (ELF), `application/vnd.microsoft.portable-executable`
(Windows), `application/zip` and `application/pdf`. If recon cannot give
the type to a file, the config gives an error at startup. This includes a
wildcard (`text/*`), a type in a different case, and a second name for an
extension: `.gz` is `application/gzip`, so `application/x-gzip` matches no
file. A `text/plain` row matches each text file that has no other type.

A row sets `glob`, `mime` or both. With both, a file must match both:
`glob = "*.dylib"` and the Mach-O type match a library but not an
executable. To find the type, recon reads the start of the file, as it does
to find a binary file.

If a view cannot run on a file, recon shows raw at once (hex for a binary
file) and the status line says why: `raw failed → hex: binary file` for a
row that asks for `raw` on a binary file, or `jq failed → raw: parse error`
with the first line of the command's stderr.

#### Command views

A `[commands]` table names programs whose output recon shows as a view. A
row then names the command in its `views`:

```toml
[commands]
jq      = ["jq", "."]
exif    = ["exiftool", "{file}"]
summary = { argv = ["incident-summary", "{file}"], output = "text/markdown", timeout = 30, prefetch = false }

[[filetype]]
glob  = "*.json"
views = ["jq", "raw", "hex"]

[[filetype]]
glob  = "*.{jpg,png,heic}"
views = ["exif", "hex"]
```

A command is an argv array, or a table with these keys:

| Key | Default | What it does |
| --- | --- | --- |
| `argv` | — | The program and its arguments. It is not given to a shell. |
| `output` | `text/plain` | The MIME type of the output. recon colours the output with the grammar for that type (`application/json` gets JSON colours). With no `output`, the grammar comes from the file's name, as for `raw`. |
| `timeout` | `2` | Seconds. After this time, recon stops the command and the view fails. For a spooled command (see [Large output](#large-output)), the most time with no output: a command that continues to write output continues to run. |
| `prefetch` | `true` | `false` runs the command only for the file that you are on, never for the files near it. Use it for a command that is slow or that has side effects. |
| `align` | `false` | Reads the output as CSV and shows it with its columns lined up, one line for each record. The delimiter comes from `output`: `text/tab-separated-values` aligns on tabs, anything else on commas. See [The table view](#the-table-view). |
| `spool` | `false` | `true` writes all the output to a spool file, and shows the lines while the command runs. See [Large output](#large-output). |

These placeholders are filled in, in any argument:

- `{file}` — the path of the file. With no `{file}`, recon writes the file to
  the command's standard input, so `["jq", "."]` works.
- `{out}` — a new temporary path. recon reads the file the command writes
  there (or the one file in it, if the command makes a directory) in place
  of standard output, then deletes it.
- `{px}` — the width of the view pane in pixels.

recon keeps a command's output, and its failure, as it keeps any view: it
runs the command again only when the file changes on disk.

Filters and `/` run on the lines of the command's output: a filter on a key
of pretty-printed JSON matches that one line, not the whole file. The
explorer's marks come from the same lines: when you add a filter, recon
runs the command view of each file in the directory, several at a time,
and keeps the output, so a file opens at once after its mark. If the
command fails, the mark comes from the file on disk, as the view does. A
command with `prefetch = false` or `spool = true`, or one that makes a
picture, does not run for a mark: its file has no mark until you open it,
and hide mode keeps it in the list.

#### Large output

recon keeps up to 10 MiB of a command's output in memory. When the output
goes past 10 MiB, or the command has `spool = true`, recon writes the output
to a *spool* file, and shows it as a file that grows:

- **The lines come while the command runs.** Filters and `/` work on them.
  The status line shows `RUNNING` and the number of lines so far.
- **`timeout` is the most time with no output.** A command that writes
  output all the time continues to run, for minutes if necessary.
- **`Ctrl-c` stops the command** and keeps the lines that it wrote. The next
  `Ctrl-c` quits recon.
- **When the command stops**, recon reads the spool again. A spool of 256 MiB
  or more is read as an index, as a large file is, so its lines are not kept
  in memory. If the command failed, or a write to the spool failed (for
  example, the disk is full), the status line shows the reason.
- **There is no size limit** other than the free space on the disk.
- **recon deletes the spool** when you go to another file or view, and when
  recon quits. A spooled command never runs as a prefetch.

The spool is in the system's temporary directory, or in the directory that
you set:

```toml
[spool]
dir = "~/scratch/recon"
```

A command with `align = true` shows a spool as the lines that the command
writes, not aligned. A command with an `image/*` output, or one that writes
to `{out}`, never spools: recon reads its first 10 MiB.

A command with an `image/*` output shows in the image view. recon decodes
what the command writes:

```toml
[commands]
mmd = { argv = ["mmdc", "-i", "{file}", "-o", "{out}", "-e", "png"], output = "image/png" }

[[filetype]]
glob  = "*.mmd"
views = ["mmd", "raw"]
```

`raw`, `table`, `hex`, `image` and `quicklook` are the names of built-in views, and a
command cannot use one. A command whose program is not on `PATH` gives one
warning at startup, and the cycles skip it. So does `quicklook` on a system
with no Quick Look.

To try a new command or row and not change your own `config.toml`, copy it,
edit the copy, and give the copy to `-c` (or `--config`, or `RECON_CONFIG`):

```sh
cp ~/.config/recon/config.toml ./try-views.toml
recon -c ./try-views.toml app.json
```

recon then reads only that file: the file is the whole
[config path](#the-config-path). It is not a layer on top of `config.toml`, so
the copy must hold all the settings you want, and recon reads no set file in
`~/.config/recon`. A file that `-c` names must exist; recon does not start
without it. To add a file to your own configuration instead, put it on the
config path after `~/.config/recon`.

#### The image view

`image` shows the file as a picture in the view pane, scaled to fill the
pane in its own shape. A small picture grows to at most three times its own
size, so that an icon does not become large blocks. recon asks the terminal
at startup how it draws pictures: kitty and Ghostty use the kitty protocol,
iTerm2 its own protocol (it reports kitty support, but cannot show recon's
kitty pictures), and a terminal with sixel support shows the picture in
sixels. Every other terminal, and recon inside tmux,
shows the picture in half-block characters, two pixels to a cell.

A picture has no lines. There is no cursor, no line numbers and no visual
mode. In the view pane, `/`, `*`, `n`, `N`, `v`, `V`, `y` and the filter
keys say `this view has no lines` and do nothing; in the explorer they work
as before. `z`, `b` and the other pane keys work. A file that does not
decode as a picture shows raw (hex for a binary file), with the reason on
the status line.

recon keeps a picture no larger than 2048 pixels on its longest side, so a
large photo costs the cache about 8 MiB. A decoder may use no more than
512 MiB for one picture. A large JPEG, such as a 600 DPI scan, is decoded
at ½, ¼ or ⅛ scale, so it shows inside that limit. A very large picture in
another format, or a very large progressive JPEG, can still go past it.

`quicklook` (macOS only) shows the file's Quick Look thumbnail, which
`qlmanage` makes: a PDF's first page, a PSD, a HEIC photo, a frame of a
film. It is a built-in command:

```toml
quicklook = { argv = ["qlmanage", "-t", "-s", "{px}", "-o", "{out}", "{file}"], output = "image/png", timeout = 10 }
```

recon makes the `{out}` directory first, which `qlmanage` needs. The
timeout is longer than the default, because the first `qlmanage` after a
cold start can be slow. Only the
types in the table above get `quicklook` by default, by their extension:
`qlmanage` does not stop for a file that it has no thumbnail for, so the
view would wait for its timeout. A row can name `quicklook` for any other type:

```toml
[[filetype]]
glob  = "*.{md,docx}"
views = ["quicklook", "raw"]
```

#### Reading in the background

recon reads every view on background threads (the number of cores less two,
and at least one). After it asks for a file, it waits up to 30 ms. A file
read in that time shows at once, as before. A slower read shows
`<loading…>` and a spinner on the status line, and the file when it is
ready: the explorer never waits for a file. When you move the selection,
recon also reads the next 8 files in the direction that you move and the 2
behind, and keeps up to 256 MiB of what it read. A file that changes on disk
is read again.

#### The hex view

`hex` shows the file sixteen bytes a line:

```
00000000: 7f 45 4c 46 02 01 01 00  00 00 00 00 00 00 00 00  .ELF............
00000010: 03 00 3e 00 01 00 00 00  40 10 00 00 00 00 00 00  ..>.....@.......
```

The offset leads each line, in hex, so the gutter is off while a dump is
shown. Only printable ASCII shows as itself in the right-hand column; every
other byte is a `.`. A UTF-16 file shows its raw bytes, byte-order mark
included. There is no syntax colour.

A dump is ordinary lines, so everything that works on lines works on it:
filters, `/` and `*`, dim and hide, visual mode and `y`, `--emit lines`, and
the mouse. What they see is the **formatted line**, not the bytes. A filter
for `ERROR` finds it in the ASCII column, but it can also match hex digits
that happen to spell it, and it cannot see a match split across two lines.
The explorer's marks come from the file's raw bytes, so a binary file can be
marked for a match the dump shows split in two, or not at all. `y` copies
the dump's text, not the bytes.

A dump costs about six times the file's own size in memory, so a hex view
reads at most the first 16 MiB of a file and ends with a line that says how
many bytes it left out. The explorer's preview reads 50,000 lines of dump —
800 KB — and the rest when you use the view, as it does for text.

#### The table view

`table` shows a CSV file as aligned columns, so you can read a table row by
row:

```
name      qty  when
widget    3    2023-10-22
abacus,x  120  2023-10-23
```

recon reads the file as CSV — not by splitting on commas — so a quoted
field with a comma in it stays one cell, as does a quoted field with a new
line in it. Each record becomes one line: a new line inside a quoted field
becomes a space. Blank lines are not records and do not show. The output is
plain text — no borders, no wrapped cells — so filters, `/`, yank and `:w`
work on it as on any other view, and the CSV grammar still colours the
fields.

Column widths come from the cells. They are computed from the first 1,000
records, so a preview and a full read of the same file agree on them. A
cell wider than its column goes past it rather than being cut — a cut cell
hides data from the filters — but the padding stops at 64 columns, so one
enormous cell cannot push every column after it off screen.

This is opt-in: with no config, recon shows CSV as plain text. A
`[[filetype]]` row puts the table view in the cycle. `.tsv` and `.tab`
files align on tabs; every other name on commas. `:view table` works on
any file without a row:

```toml
[[filetype]]
glob  = "*.{csv,tsv}"
views = ["table", "raw"]
```

A record that spans several lines of the file is one line here, so the
gutter shows the position in the aligned view, not the line in the file.
`raw` stays the view for the file's own line numbers.

A command view whose output is CSV aligns the same way, with the command's
`align` key:

```toml
[commands]
mcap = { argv = ["transmcap", "{file}"], output = "text/csv", align = true }

[[filetype]]
glob  = "*.mcap"
views = ["mcap", "hex"]
```

### The directory listing in the view

Selecting a directory renders its contents in the view pane rather than a
placeholder — name, size and last-modified time, one row per entry:

```
src/                    -  2026-08-20 14:32
Cargo.toml           1.2K  2026-08-19 09:14
README.md           18.4K  2026-08-20 11:02
```

It is a look-ahead, not a pane you act in. `l` (or `Enter`) on the selected
directory makes that listing the explorer's own, which is the one keystroke
between seeing and being there. `..` is deliberately absent — it is the
explorer's way back out and nothing here could act on it.

A directory reports `-` for size: the number `stat` gives is the size of the
directory file, not of what is in it. Times are local, resolved from the
system time zone. Line numbers are suppressed while a listing is shown, since
numbering filenames says nothing; your `#` preference is untouched and applies
again as soon as a file is selected. An empty directory reads
`<empty directory>`, and one that cannot be read reports why.

The metadata sits to the right of the name on purpose: when the explorer is
wide the view narrows, and a clipped row loses the time first, the size next,
and the name last.

There is no selection marker; the selected row is drawn in reverse video.
A `>>` marker used to sit in the gutter, and it is coming back as an opt-in
setting once there is somewhere to configure it.

#### Filetype icons

With a Nerd Font, the explorer and the file view's directory listing lead
each row with an icon for what the entry is, coloured by type as Yazi draws
them: orange for Rust, rust-red for TOML, grey for a lock file, a blue folder
for a directory. The icons and colours come from the
[devicons](https://crates.io/crates/devicons) table (about 600 names and
extensions), in its light colours when `background = "light"`. A file no rule
knows gets a plain file icon; a directory, `..`, an executable and a special
file wear the colour their name already has. A row a filter or a search has
coloured draws its icon in that colour too.

No terminal tells recon which font it draws with, so `auto`, the default,
decides from what the terminal is, and draws nothing until it is sure:

| Terminal | `auto` draws icons when |
| --- | --- |
| Ghostty, WezTerm, kitty 0.36+ | always: each ships the Nerd Font symbols |
| iTerm2 | a profile names a Nerd Font, or one is installed in `~/Library/Fonts` or `/Library/Fonts` |
| Terminal.app | a profile names a Nerd Font (it draws no glyph from any other font) |
| anything else | never: set `icons = "on"` |

Inside tmux, the variables the outer terminal set still name it. `auto` reads
environment variables and the terminal's preferences file, once, and asks
the terminal nothing, so it adds nothing to startup. The log says when it
leaves icons off. `on` draws them anywhere (a font without the glyphs shows
boxes, in column); `off` never does:

```toml
[view]
icons = "on"     # auto | on | off
```

or `--icons on`, or `RECON_ICONS=on`.

Filter pane (`src/widgets/filterlist.rs`), reached with `f` or `Tab` — the
pane sizes to its contents, and with no filters defined it holds a single
dimmed row reading `press f i to add` (shortened to `press f i`, then to
`f i`, or dropped entirely, if the column is too narrow for it). It is on
screen whenever the explorer is — its own verbs; the shared motions are
tabled above:

| Key(s) | Action |
| --- | --- |
| `i` | Add an include filter — opens the prompt at the bottom row |
| `x` | Add an exclude filter — its matches leave the view entirely |
| `d` | Delete the selected filter |
| `c` | Change the selected filter's pattern — reopens the prompt over it |
| `m` | Toggle the selected filter between *include* and *context* — see below |
| `&` | Require the selected filter and a text: add a row to the *Require section* and ask for the text — see below |
| `a` | On a set's header row, open the profile picker; `Enter` applies the chosen profile to that set, or turns on the chosen named filter alone |
| `s` | On a set's header row, solo that set — every other set, the scratch set included, is suspended and the pane shows only this one; `s` again restores |
| `R` | Reset every set to its startup state; filters you typed are kept |
| `S` | Save the scratch filters as a named set in `filters.toml` — the one thing recon ever writes |
| `I` | Open the filter editor on a new filter — see *The filter editor* below |
| `C` | Open the filter editor on the selected filter's pattern |

`c` edits in place: the filter keeps its slot, and so keeps its colour, its
sense and whether it is enabled. That matters because a slot is a precedence —
the *first* matching filter decides a line's colour — so the only way to change
a pattern before this existed, `d` followed by a full retype, put the
replacement at the end and silently reordered the set. `Esc` abandons the edit;
backspacing past the start does the same. An edit can never leave an empty
pattern behind: `Enter` on one (after `Ctrl-u`, say) reports `a filter needs a
pattern`. A pattern that will not compile reports `E486: invalid pattern`. Both
leave the prompt open over the intact filter, exactly as `i` does.

### Four senses, and which files the explorer marks

Every numbered filter has a sense, shown in its row as `inc`, `ctx`, `req` or `exc`:

| Sense | In the view | A stop for `n`? | Effect in the explorer |
| --- | --- | --- | --- |
| `inc` — include | shows the line, in the filter's colour | **yes** | **marks the file** |
| `ctx` — context | shows the line, in the filter's colour | no | none |
| `req` — require | shows the line, in the filter's colour | no | **a file is marked only if this filter matches one of its lines** |
| `exc` — exclude | removes the line | no | none |

A context line is there to be read *around* a hit, not to be one: `n`/`N` step over it,
`j`/`k` still walk it, and hide mode keeps it. That is the same rule the explorer uses to
mark files, so the two panes agree on what "interesting" means. Where an include filter and
a context filter both match a line, the include filter's colour wins, which is again the
explorer's colour for the file.

With at least one include or require filter enabled, the explorer marks
each file: a name drawn in a filter's colour has at least one line that filter
selected; a dimmed name has none; a plain name has not been scanned yet. In hide
mode (`u`), non-matching files leave the listing the way non-matching lines
leave the view. The scan runs in the background and stops each file as soon as
it is marked, and toggling a filter on or off usually re-answers the whole
folder without reading anything.

*Require* is for the next question about the files an include filter found:
"of these logs, which ran on host `Zeus`?". Give `^Host: Zeus` the sense
require, and the explorer marks only the logs that have an include line **and**
a `Host: Zeus` line, anywhere in the file. With two require filters, a log
needs a line for each. With no include filter enabled, the require filters
alone decide, so `^Host: Zeus` alone marks every log from `Zeus`. A line that
an exclude filter removes does not count. `.` / `,` and hide mode then see only
the files that are left. In batch mode, a file that fails a require filter is
left out, and the lines of the other files do not change. Set the sense in the
filter editor or in `filters.toml` (`sense = "require"`); `m` does not change
it. See ADR 0013.

#### The Require section

The quick way to make a require filter is from a filter you already have.
Select a named filter of any sense, for example `robot_name` (`^Robot name: `),
and press `&` (or type `:require Zeus` in the palette). recon adds a row to the
**Require section** at the top of the filter pane and asks for the text:

```text
Require  12 of 40 files
  01[x] req ${DeployLogs:robot_name} & Zeus
02[x] inc panic
[x] DeployLogs *
  03[x] ctx robot_name
```

The row keeps two parts: the **base**, a reference to the filter
(`${DeployLogs:robot_name}`), and the **text** (`Zeus`). A line passes the
row when it matches both, in either order. To change to host `Hera`, press `c`
on the row: the prompt shows the text only, so you change the host and nothing
else. With no text, the row requires the base alone. The base filter does not
change, because a reference takes only its pattern.

The head of the section counts the explorer's files that are marked, of all
its files. `Enter` on the head switches every require row off, or on again.
The rows are in the scratch set, so they go when recon stops, unless you save
the set with `S`. A filter with no name cannot be a base: name it first in the
filter editor (`C`). A require filter in a named set stays in its set.

*Context* is for the patterns every log carries — the build's commit, the host —
that you want to see in the view but that say nothing about which logs are
interesting. Which sense a pattern has is your call, per set: `^host:
production-.*` is an include when the question is "which production logs have
errors" and context when it is "which logs have bug 57, and where did they run".
New filters are include; `m` flips the selected one between include and
context, and leaves a require or exclude filter alone.

`Enter` took the toggle over from `space`, which is now the global peek. A key
that toggled a filter in this pane and flipped hide mode in the other two is
exactly the pane-dependent meaning that change removed — and recovering from the
wrong one cost a few seconds every time it happened.

`Enter` is also the key that *commits* the prompt `i`, `x` and `c` open, one
keystroke earlier. So the `Enter` immediately after a commit is **swallowed**: a
doubled press finishes the pattern and does nothing else, rather than quietly
switching a filter off. Any other key in between and the next `Enter` toggles as
normal, so the guard costs at most one extra press when you really did mean two.

`space` stays the peek rather than becoming the filter pane's toggle: peek is
the key interleaved most often with `n`, `j` and `k`, and the thumb is the only
key that alternates hands against a right-hand vim vocabulary without leaving
the home position. Toggling a filter is a setup action, and `Enter` already
does it.

Hide mode moved to `u` because it is toggled constantly during a review and lived
behind Shift (`H`) or behind a key many terminals deliver as Backspace (`Ctrl-H`).
`u` is "toggle **u**nmatched lines", which is what the mode does; vim's `u` is undo,
and recon has no undo, so no habit collides. `Ctrl-H` stays as an alias. `H` now
pages the file view left, so that Shift and each motion key moves one page. The
list motions (`g`/`G`, `Ctrl-d`/`Ctrl-u`, `PageUp`/`PageDown`) are the same in every
list pane for the same reason `n` is: a key with one meaning is one you stop
thinking about. `Esc` clears the focused pane's own search before the file search, so a
explorer search you thought you had dismissed cannot keep driving `n`. And the
digits toggle the filter the pane numbers, from anywhere, because switching a filter
off to see what it was hiding is a loop action, not a setup one.

`i`, `x` and `c` work only while this pane has focus, which is what `f` is for —
`f i`, `f x` and `f c` reach them from anywhere, and `f` is a no-op when the pane
already has focus, so the pair is always correct. They are deliberately not
global: bound app-wide they would swallow a keystroke from every other pane,
which is exactly what `f` and `F` used to do and the reason they moved.

A chain that commits a prompt returns. `f i fn Enter` from the file view adds
the filter, puts focus back in the view, and lands on the first `fn`, as if you
had pressed `n`; from the explorer, focus returns and `n` runs there too —
which repeats a filename search if one is active, or otherwise steps to the
next file the filters match once the scan has answered. Until it has, the
status row says `scanning…` and the marks land on their own; if nothing
matches, it says `no matching file`. Neither lands anywhere. Only a commit returns — `f d`, `f Enter`, `f m`, `f a`, `f s` and a
plain `f` leave focus in the pane, because a toggle or a delete is often one
of several. `f f` is the way to say "I am staying": the second `f` ends the
chain. So does any other focus key, `Tab`, or cancelling the prompt. The
return shows the origin pane if it was hidden since, because it has to be
visible to take focus; and if `f` had to show the filter pane to start the
chain, the return hides it again, so a chain does not change the layout.

A pane's verb pressed in the wrong pane is not silent. `i`, `x`, `c`, `d`, `m`,
`a`, `s`, `I` or `C` in the explorer or the file view puts a one-line hint on the status
row — `i adds a filter · f i` — for one keypress; `h` and `l` in the filter pane
do the same for the explorer. It is a hint rather than a redirect on purpose:
making `i` global would make `f i` and `i` the same key, and the chain is the
thing worth learning.

Each row shows the filter's number, whether it is enabled, whether it
includes or excludes, and its pattern — e.g. `1[x] inc foo`. Including
filters are drawn in their own colour so the pane and the file view agree at
a glance; excluding filters have no colour, which is why the sense is
spelled out. A disabled filter is dimmed. Toggling or deleting re-evaluates
the whole document but holds the line under the cursor on the same screen
row, so lines appear and disappear around a fixed point rather than the view
lurching. Deleting the last filter returns the pane to its `press f i to add`
row and leaves focus where it was — the pane is still on screen, so there is
nothing to move focus off.

The search has no row here: it is a motion, not a filter, and the pane lists
only filters. While a search is set, the status row shows its pattern as
`/pattern`, beside the `HIDE` and `AND` badges, so you can see what `n` will
step by. `p` is what moves the pattern into the numbered set, where it gets a
row like any other filter.

The pane sizes its width to its longest row, from 20 columns up to 40, as the
explorer does. A longer pattern is cut at the pane's edge; drag the divider
to see all of it. With no filters defined it opens at 20 columns, which holds
its whole hint; when a drag or a narrow terminal leaves less, the hint gives
way instead, which is why it has a short form and can be dropped altogether.

The explorer has a floor when it sizes itself automatically, so entering a
directory of one short name no longer shrinks it to a few columns and moves
every pane on screen. It still widens for longer names, up to its cap. The
floor applies to automatic sizing only — dragging the divider is a decision
and may still take the column narrower, and `b` or `z` give the file view the
whole width outright.

---

## Peeking at the plain file

Filters answer "where is it?". Once you have landed on the line, the next
question is "what does this code *do*?" — and for that the filtering is in the
way. Hiding shows you the match and nothing around it; dimming leaves the
surroundings on screen but hard to read.

`space` handles that in one key. It drops every filter and flips the hide mode,
so the file reads as an ordinary file. Press it again and the filtered view
comes back **exactly** as it was — same filters, same colours, same hide mode,
same line under the cursor.

`n`, `N`, `.` and `,` also end the peek before they move, because a jump that
leaves the peeked file has nothing to come back to.

It replaces a four-key round trip you would otherwise repeat at every match:
leave hide mode, clear the filters, read, restore the filters, restore hide
mode. It works from any pane, and it always means the same thing — which is why
the filter pane's toggle moved to `Enter`.

Two neighbors it is easy to confuse:

| Key | Does |
| --- | --- |
| `space` | Filters off **and** hide mode flipped, for reading. One key back to exactly where you were |
| `!` | Filters off, hide mode untouched. Its own independent memory of what was on |
| `u` | Hide mode only, filters untouched |

`space` and `!` keep separate memories, so using one never disturbs what the
other would restore.

### Why the ` HIDE ` badge can appear over a plain file

Peeking from the dimmed view flips hiding **on** while showing you the whole
unfiltered file, so the badge lights up over a file where nothing is hidden.
That is not a contradiction, because hide mode does not mean "hide every
unmatched line". It means:

> if an including filter is enabled, hide unmatched lines; if none is, show
> everything.

So it is a standing preference, armed or not, rather than a description of what
is currently on screen. `space` turns every filter off, which leaves hiding
nothing to bite on; the badge reports that hiding is *armed*, and it will take
effect the moment the filters come back.

This is also why the flip is safe at all. Flipping into hide mode with no
filters left enabled would blank the pane, were it not for the rule above —
which is enforced in `Document::recompute_visible` and predates this key.

## Emitting the result

recon is good at finding things; `--emit` is how the result leaves with the
process. The TUI draws on stderr, so stdout is free for it — pipe it, capture
it, or read it off the terminal. With stderr redirected too, the TUI draws on
`/dev/tty`.

```sh
recon --emit lines app.log | sort | uniq -c      # the visible lines
recon --emit files /var/log | xargs wc -l        # the listed files
dir="$(recon --emit cwd)" && cd "$dir"           # where you ended up
```

| `--emit` | Prints, on `q` | Summary on stderr |
| --- | --- | --- |
| `lines` | the file view's visible lines, verbatim, in the current mode — what the filters chose; a search does not affect it | `recon: emitted 812 lines of app.log, dim mode (27 match) — u to emit matches only` |
| `files` | the explorer's listed files, one absolute path per line, in explorer order | `recon: emitted 14 files from /var/log, dim mode (3 match) — u to emit matches only` |
| `cwd` | the directory the explorer is showing | `recon: emitted /var/log` |

**`q` emits, `Q` doesn't.** `Q` quits without printing and exits 1 when
`--emit` was given, so an aborted browse never `cd`s anywhere and a pipeline
under `set -e` stops. Without `--emit`, `Q` is `q`. `Ctrl-c` quits like `Q`
and exits 130, with `recon: cancelled` on stderr.

**The mode is the trap.** Dim mode emits everything on screen — every line of
the file, every file in the listing; hide mode emits only the matches. The
output cannot say which, so every emit prints one summary line to stderr
naming the mode and the counts, and it reaches the terminal even when stdout is
piped or captured. `dim mode (3 match)` when you wanted the three is the cue to
press `u` and quit again. Empty output is legitimate — hide mode with no
matches emits nothing and exits 0. Batch mode has no keys to press, so it
always emits in hide mode (see [Batch mode](#batch-mode)).

**`q` finishes the work first.** The view holds only a preview of a large
file, and the explorer's scan may not have answered every file yet. After `q`,
recon reads the rest of the file, or waits for the scan, before it emits —
the output is never the part it happened to have. The status row shows the
progress (`finishing app.log: 4.1 of 20.0 GB — Ctrl-c to cancel`).
`Ctrl-c` or `Esc` (`finishing.cancel`) cancels: nothing on stdout, `recon: cancelled` on stderr,
exit 130. The rest of a large file is read one line at a time into a
temporary file that is deleted as it is opened, so memory stays flat; the
disk holds the emitted lines until they are written to stdout.

**`-n` numbers the lines.** With `--emit lines`, `-n` (or `--line-numbers`)
prefixes each line with its line number in the file and a tab, so hide mode
gives the real numbers rather than 1..N of the output:

```sh
recon --emit lines -n app.log | cut -f1          # the matching line numbers
recon --emit lines -n app.log | cut -f2-         # the text again
```

A tab rather than `grep -n`'s colon: a line can contain colons, a tab never
appears in a line number, and the text after it is byte-for-byte the file's.
`-n` with anything but `--emit lines` is refused at startup.

**Neighbor lines come too.** In hide mode, `--emit lines` writes the
[neighbor lines](#filter-sets) around each match, as the view shows them, in
batch mode and on `q` alike, and on stdin and under `--follow` too. A
neighbor line that comes before a match is written when the match comes.
`--no-neighbors` writes the matches without them, as `grep` without `-A`
and `-B` does, and without the end lines of a
[code filter](#code-filters). `Ctrl-n` changes only how the view draws
them, not what `--emit` writes.

The shell function the `cwd` output exists for:

```sh
rcn() {
  local dir
  dir="$(recon --emit cwd "$@")" && cd "$dir"
}
```

Filenames are written as the bytes the filesystem holds, so a name that is
not valid UTF-8 comes out unchanged. Line *content* from `--emit lines` is
decoded as UTF-8 with the replacement character standing in for anything
that isn't, and a trailing carriage return is stripped — paths are the only
part of the output that is byte-for-byte verbatim. Not emitted yet: the
filter set itself, and a structured format that carries the mode and each
file's matching filter in the output — both are follow-ups to #143.

### Following a growing file

`Ctrl-t` turns **follow mode** on or off for the file in the view, from any
pane. A followed file is read whole, and then every 250 ms recon reads only
the bytes added to its end — as `tail -F` does. The new lines get the same
filter colours, dimming or hiding, and search highlight as the others, and
the file's mark in the explorer updates as they come. `recon --follow
app.log` starts with follow mode on for `app.log`.

- **Autoscroll.** While the cursor is on the last line — in hide mode, the
  last visible line — the view scrolls so that the end stays on screen.
  Move the cursor up and autoscroll pauses: follow mode stays on, and the
  ` FOLLOW ` badge counts the new lines (` FOLLOW · 3 new lines `). `G`
  resumes it.
- **Per file.** Follow mode belongs to the file, for the session. Go to
  another file and back, and it is on again; several files can be followed,
  and the explorer draws `↓` after each one. Nothing is saved.
- **Rotation.** recon follows the path, not the open file. A file that
  becomes shorter, or another file moved to its path (logrotate), is read
  again from the start, still followed, with a message on the status row. A
  deleted file stays followed and is read when it comes back.
- **No badge.** A followed file never shows ` changed on disk · r `: the view
  is always current.
- **Text view only.** In the hex, image or a command view, `Ctrl-t` says that
  follow mode works in the text view.

### The command palette

`:` opens the **command palette** on the bottom row, from any of the three
panes. You type a command and its argument, and Enter runs it. Above the line,
a list shows the commands that match what you typed, each with the key that
also runs it and its line of help. Esc closes the palette and changes nothing.
`:` does nothing in the filter editor, the set picker or a `/` prompt, where
you may be typing a regular expression: push Esc first.

| Command | What it does |
| --- | --- |
| `e <path>`, `cd <path>` | Set the explorer's folder. A directory lists with its first entry selected; a file sets its folder, selects it and opens it, as a path on the command line does. `~` and relative paths resolve against the explorer's folder. Alone, it goes to your home folder; `-` goes back to the last folder |
| `explorer.set <path>` | Set the explorer's folder, as `e` does, but the focus stays where it is and a hidden explorer stays hidden. `e` is `explorer.set` and then `explorer.focus` |
| `goto <n>`, `:<n>` | Go to line n of the file — the number the line numbers show. If a filter hides it, the cursor goes to the next visible line and the status row says so |
| `set <set>[:<list>]` | List the set if it is unlisted and enable it, as `--set` does: `set DeployLogs` applies its `default` profile, and `set DeployLogs:triage,timeouts` turns on the profiles and named filters of the list and turns off the set's other filters |
| `list <set>` | List the set if it is unlisted and leave it off, as `--list` does. A listed set does not change, so a set that is on stays on |
| `unlist <set>\|@all` | Unlist the set, as `--unlist` does. `unlist @all` unlists every set at one time, as `--clear` does at startup; the set you build by hand stays |
| `view <view>` | Show the open file in the view of that name. A view of the file type's cycle steps the cycle there, as `-` does. Any other view, such as a command view that no `[[filetype]]` row names, shows only the open file, until you open another file or push `-` |
| `include <pattern>`, `exclude <pattern>`, `context <pattern>` | Add a filter of that sense to the scratch set, as `i` or `x` and Enter do in the filter pane, but from any pane. The focus stays where it is |
| `w <path>`, `w! <path>` | Write the file view's visible lines to the file, as `--emit lines` prints them on quit, and go on working. A relative path resolves against the explorer's folder. `w` refuses a file that exists; `w!` replaces it. Over a preview of a large file, recon reads the whole file in the background first: the status row shows the progress, and Esc stops it with nothing written |
| `comments <n>\|all` | Keep this many [lead comment](#code-filters) lines above each code item a code filter matches, or `all` with the attribute lines. 0 keeps none |
| `view.reveal.close.all` | Close every [reveal](#filter-sets) of the open file, so hide mode shows only what the filters keep |
| `index` | Scan the **project index**: the code items of each source file of the project of the open file, or of the explorer's folder when no file is open. The project is the one `O` finds by the [walk-up](#opening-an-editor). The scan skips what `.gitignore`, `.ignore` and hidden names hide, files that no grammar reads, binary files and files over 10 MiB. `D` uses the index to go to a definition in another file of the project. It runs on threads at low priority, so the view stays quick. The status row shows the progress (`index 1,204/3,880 files`), then the result (`index: 3,880 files (3,880 read), 41,200 code items, 2.1 s`): the files and the code items in the index, and the files that the scan read. A file that no grammar reads counts as read but not as a file of the index, so the files read can be more. `index` during the scan shows the progress. Each project has its own index. recon keeps it for the session, and saves it on disk for the next sessions, in `$XDG_CACHE_HOME/recon/index`, else in `~/Library/Caches/recon/index` on macOS and `~/.cache/recon/index` on other systems. `index` after a scan, or in a new session, starts from that index: `D` can use it at once, and the scan reads only the files that are new or changed since (`index: 3,880 files (12 read), …`) and drops the files that are gone. recon does not use an index that another version of recon saved, and deletes an index that no session saved for 30 days. One scan runs at a time. recon that starts on the root folder of a project — the folder that itself holds the marker, not a folder in it — starts this scan on its own: the status row shows the progress, but no result (`index` during that scan shows the result too). It does not start on a file, on a `--files-from` list or on your home folder. On a project of more than 20,000 files with no saved index, it stops and says `project is large: use :index to scan it`; `index` scans it all. A `D` that finds no definition in the file starts the same scan, by the same rules, when the project of the file has no index and no scan runs. It does not start in a folder with no project marker at or above it. At its end the status row says whether the index has the name, in place of the result. `[index] auto = false` in `config.toml` turns both automatic starts off |
| `index.clear` | Delete the project index of the project of the open file, in the session and on disk, and stop its scan. The next `index` reads every file again |
| `q` | Quit, as `global.quit` |
| any action name | Run a keymap action by the name a `[keymap]` line uses, such as `global.follow` or `explorer.down`. A pane's action works on its own pane, which shows and takes the focus. `global.filters.toggle <n>` takes the filter number |

- **The list** matches the start of a name first, then the letters of a name
  in order (`gfol` finds `global.follow`), then the help text (`folder` finds
  `e`). An empty line lists every command.
- **Tab** and **Shift-Tab** choose the next or previous row and write its name
  into the line. On a path, Tab completes the name of an entry in the folder.
  After `set`, `list` and `unlist`, Tab completes the name of a known set, and
  after `unlist` it offers `@all` beside the names; after
  `set <set>:` and after each `,`, a profile or a named filter of that set.
  After `view`, Tab completes a view name, the file's cycle first.
- **Up** and **Down** recall the command lines that ran, newest first. The
  palette keeps its own history, for the session only.
- **An error** — an unknown command, a path that does not exist, a set or a
  list item or a view that recon does not know, a pattern that is not a
  valid regular expression — keeps the
  palette open with your line, and shows the error in place of it until the
  next key.
- `e` never changes recon's working directory, so `O` and the paths on the
  command line mean what they meant before.

#### Aliases

An `[aliases]` table in `config.toml`, or in a set file (see
[Packs](#packs-views-and-aliases-in-a-set-file)), gives a name to a chain of
command lines, with `;` between them. You type the name in the palette, and recon runs
each line in order, as if you typed it:

```toml
# ~/.config/recon/config.toml
[aliases]
proj = "e ~/projects/recon ; explorer.focus"
errs = "set +errors:-WARNING"
go = "explorer.set $1 ; explorer.focus"
```

- **Each line is a palette line.** All of the line after the command name is
  its argument, so `include mission auth` adds the filter `mission auth`.
  Because `;` ends a line, a line cannot have a `;` in its argument.
- **Arguments.** `$1` to `$9` in the chain are the words you type after the
  alias's name, so `:go ~/projects` runs `explorer.set ~/projects`, then
  `explorer.focus`. The last argument gets all of the rest of the line, so a
  value with a blank in it stays one argument: `$*` when the chain has it,
  else the highest `$<n>`. `$*` can be empty. A `;` in a value you type stays
  in the value. Write `$$` for a `$`. Too few arguments is an error that names
  the one that is missing, and text after an alias with no arguments is an
  error.
- **Tab** completes the last argument as the command that takes it completes
  its own: a path for `explorer.set $1`.
- **The list** shows each alias on a row of its own, after the built-in
  commands, with its chain as the help.
- **A line that fails stops the chain.** The lines before it stay done, and
  the palette shows the error with the alias and the line that failed.
- **recon refuses to start** when an alias has a line that names no command,
  an empty line, or the name of another alias (an alias cannot run another
  alias yet), or that uses `$2` but not `$1`. It also refuses an alias with the name of a command, such as `e`
  or `global.follow`, a number, or a name with a blank, a `;` or a `:`. The
  message names the alias.
- **A key.** A `[keymap]` line with the alias's name gives it a key, as a
  line with an action's name does:

  ```toml
  [keymap]
  proj = 'F6'
  ```

  The key works in every pane, and runs the chain as `:proj` does. If the
  chain fails, the palette opens with the error. A key cannot give
  arguments, so the key of an alias that takes them opens the palette with
  the alias's name typed. The `?` overlay shows the key in an **Aliases**
  section, and `--print-keymap` prints the line. The key takes a default
  key from an action, with a warning, as an action's line does. recon
  refuses to start when another `[keymap]` line also binds the key, and when
  the line names no action and no alias.

### Reading a command's output

`-` as the file reads the lines on stdin, so you can filter what a command
prints without saving it first:

```sh
sudo sfltool dumpbtm | recon --set btm -
log stream | recon -
```

recon copies stdin into `recon-stdin-<YYYYMMDD-HHMMSS>-<pid>.txt` in
`$TMPDIR`, readable by you only, and opens that file with follow mode on: a
command that keeps writing keeps adding lines, and everything that works on
a file — `r`, `-` for hex, `o` and `O` — works on it. The title says
`<stdin> (open)` while the command may still write, and `<stdin> (closed)`
once it has finished. `Ctrl-t` stops the new lines coming into the view, not
the copy.

- **The explorer starts hidden**, since the lines are what you came for.
  `e` shows it on `$TMPDIR`, with the file selected. `--hide-pane` or
  `[layout] hide_panes` chooses the panes instead.
- **Size.** There is no limit. The log, and the status line, say when the
  file passes 1 MB, 10 MB, 100 MB, 1 GB and on. If a write fails — a full
  disk — the copy stops, the title says `<stdin> (stopped: disk full)`, and
  stdin is closed, so the command gets SIGPIPE. The lines copied so far stay.
- **The file stays** after recon quits, for the OS to clean up with the rest
  of `$TMPDIR`, so you can open it again. To delete it when recon quits:

  ```toml
  [stdin]
  delete_temp_file = true
  ```

- **`sudo`.** Run `sudo -v` first: sudo's password prompt and recon both
  want the terminal.
- **A terminal on stdin** is refused, since the read would wait for Ctrl-D.

### Opening a list of files

`--files-from FILE` opens the files that FILE lists, one path per line —
what `ls -1`, `find` and `git ls-files` print. With `-` as `FILE`, the list
comes from stdin:

```sh
find . -name '*.log' -mtime -1 | recon --files-from -
git diff --name-only main | recon --files-from - --set code
recon --files-from todo.txt
```

- **The explorer lists the files in the order of the list**, not by name.
  The first one is selected and shown.
- **A list from a pipe streams.** Each file comes into the explorer when
  its line comes, so a slow `find` shows its first files at once.
- **A folder of links.** recon makes a folder in `$TMPDIR`
  (`recon-files-<date>-<time>-<pid>`) with a link to each file, and the
  explorer lists that folder. A file's link has the file's own name. Files
  with the same name get the folders that make them different:
  `a/log.txt` and `b/log.txt` are `a__log.txt` and `b__log.txt`. When a
  later file takes the name of an earlier one, recon renames the earlier
  link, and the selection and the view stay on that file.
- **A path that does not exist** gets no link. When the list ends, one
  warning names those paths. The log names each one.
- **The folder stays** after recon quits, as the stdin copy does. With
  `[stdin] delete_temp_file = true`, recon deletes it when it quits. The
  links only: the files stay.
- **`--files-from -` with a terminal on stdin** is refused: the list and
  the keys would both read the terminal.
- **`--emit files`** prints the paths of the links, not of the files.

### Batch mode

`-b` (or `--batch`) skips the TUI altogether: the input is the argument, a
list from `--files-from`, or the lines on stdin with `-`, the filters come
from `--set`, and the result goes to stdout exactly
as `q` would have sent it. Without `--emit`, it emits `lines`; `--emit files`
and `--emit cwd` ask for the other two.

```sh
recon -b --set errors server.log                 # the matching lines
ls -1 *.log | recon -b --emit files --files-from - --set BugFilters:Bug57
find . -name '*.log' | recon -b -n --files-from - --set BugFilters | cut -f1,2
recon -b --emit files /var/log
log stream | recon -b --set errors -             # a command's output, as it comes
```

**When it starts.** `-b` starts batch mode, from a terminal too. `--emit`
with stdin that is not a terminal starts it with no flag: a pipe on stdin, a
cron job and a script with stdin closed all get it. `recon --emit lines
app.log` from a terminal still opens the TUI, because the terminal is where
its keys come from. `< /dev/null` from a terminal also forces batch mode.

**Inputs.** A `PATH` directory means its files, non-recursive, in the
explorer's order, and a `PATH` file means itself. With no `PATH`, the
current directory is the input. `--files-from FILE` reads a list instead:
each non-blank line is a path — what `ls -1` and `find` print — and `-` as
`FILE` reads the list from stdin. Stdin is read for nothing else, pipe or
not, so `while read f; do recon --emit lines "$f"; done < list` works, and
`ssh host recon --emit files /var/log` does not wait. `--emit cwd` never
reads stdin.

**Lines from stdin.** `-` as `PATH` is the input itself, as for `grep`:
the lines a command writes into the pipe are filtered as they come, each
match written and flushed at once, so an output that never ends — `log
stream` — works as well as one that does, and `--follow` changes nothing.
`--emit lines` only: `--emit files -` is refused with a pointer to
`--files-from -`, and a terminal on stdin is refused, since the read would
wait for Ctrl-D. With a code
filter on, stdin is read to its end first, because the filter parses the
whole input. It needs `--type` to know the language: `git show HEAD:a.rs |
recon -b --type rs --set code:functions -`. With a `--view` other than `raw`, as in
`cat dump.bin | recon -b --view hex -`, stdin is also read to its end first,
and then the view runs on all of it. So an input that never ends gives no
output with a view. The view reads the input from a file in `$TMPDIR` that
only you can read, and recon deletes the file when the run ends. Until #517,
`-` was the file list that `--files-from -` reads now. With `sudo cmd | recon -b -`, run `sudo -v` first: sudo's
password prompt and recon both want the terminal.

**Views.** `--emit lines` filters the same lines the TUI shows (ADR 0006).
A file that your own `[[filetype]]` row names is read in the first view of
its cycle that has lines — an `image` view is passed over — so with a
`*.log` row that starts at `rexlog3`, `recon -b -s rex *.log` filters and
emits `rexlog3`'s output. A file that no row of yours names reads raw, as
before. `--view NAME` reads every file in one view: a built-in view (`raw`,
`table`, `hex`) or a name in `[commands]`. `--raw` reads the raw lines, as
`--view raw` does, and with any other `--view` it is refused. An unknown
name is refused before anything is read, and the error lists the views. So
is a view with no lines (`--view image`), and a `--view` other than `raw`
with `--follow` or `--emit cwd`: those read the raw lines. With `-` as
`PATH`, no `[[filetype]]` row applies, unless `--type` says what type stdin
is; `--view` gives it a view too.
`--emit files` matches each file on the same view as `--emit lines`, as
the explorer's marks do.

A view that fails on a file skips the file:
`recon: rexlog3 failed on app.log: <reason>` goes to stderr, no line of
that file is emitted, and the run goes on and exits 2. Batch mode does not
fall back to the raw lines as the TUI does: raw lines are not what you
asked for, and a batch run gives you no way to see that and fix it in the
same run. `-x` (`--fail-fast`) stops the run at the first file that fails —
a failed view or a file that cannot be read — and `[batch] fail_fast = true`
in `config.toml` makes that the default; `--no-fail-fast` turns it off again
for one run.

In the TUI, `--view NAME` puts the view first in every file's cycle: each
file opens in it, and `-` steps on through the rest.

**The type of the input.** `--type TYPE` says what type `PATH` is, for stdin
(`curl … | recon --type json -`) and for a file whose name does not say it
(`recon --type json response.tmp`). `TYPE` is an extension; a value with a `/`
is a MIME type. The type wins over the file's name and its first bytes, and it
applies to everything that uses a type: the view cycle, the syntax colours, the
code filters, the code items, and the delimiter of the `table` view. `o` still
hands off the file by its real type.

- An extension acts as the file `stdin.EXT`, in no folder. So `--type json`
  gets the `[[filetype]]` rows for `*.json` and for `mime = "application/json"`,
  but not a row for `logs/*.json`.
- A MIME type gets only the rows with that `mime`: it is not a file name, so no
  `glob` matches it.
- `--type` needs one file, or `-`. With a directory, no `PATH`, or
  `--files-from`, it is refused. In the TUI, the other files that you open from
  the explorer keep their own type.
- In batch mode, stdin with a type is read in the first view with lines of your
  own row for that type, as a file is. If there is such a view, recon reads
  stdin to its end first. If not, the lines are filtered as they come. With
  `--follow`, recon reads raw lines and uses no view.
- In the TUI, a view of stdin shows what has come so far, and runs again on the
  whole input when stdin closes.

**Flags.** `--set NAME` enables a saved set with its `default` profile;
`--set NAME:LIST` turns on the filters of a comma-separated list of profiles
and filter names instead — `--set errors:default,INFO`. Repeat it for several
sets. `--unlist NAME` takes a set out of the filters that decide the output
— your usual sets without one of them — and repeats the same way.
`--list NAME` lists a set and leaves it off, so here it changes nothing in
the output. `-n`
numbers lines as in the TUI. `-q` drops the summary; warnings still print.
All of them work in the TUI too.

**Always hide mode.** A batch run emits only the matches: the lines the
filters keep, and the files they select. There is no grey on stdout and no
`u` to press, so dim mode would only hide the matches among the rest. `--hide`
is still accepted, so scripts that pass it keep working, but it changes
nothing here (#511, ADR 0009). There is no `--dim`: to emit what the
excludes leave, enable no include filters.

**`--no-hide`** turns hiding off for one run (#724): `--emit files` lists
every readable input and `--emit lines` writes every line, as if no filter
were on. Add it to a command whose answer you do not expect, to see whether
the run reads the files you think it reads. The filters are still loaded
and checked, and the summary ends in `no hide`, not `hide mode`. An unknown set, profile or
filter name is refused before anything is read, and the error lists the names the set
files define, with the built-in `code` set named apart. So is
`--set` or `--list` together with `--unlist` on the same set.

**Code filters.** `--emit files` with a code filter on —
`--set code:structs` — parses each file and lists those that define the
kinds asked for. That is one whole read and one grammar pass per file, which
the navigator cannot afford for its marks, so `q` from a session lists every
file. A file with no grammar, such as a log, defines nothing and drops out.

**Several files.** With more than one input, `--emit lines` prefixes each
line with its path and a tab, and `-n` puts the line number and a tab after
that — `path<TAB>N<TAB>line` — so `cut -f1` is the paths and `cut -f3-` the
text. One input is exactly the TUI's output.

**Streaming.** Output is written as each file is answered, not held until
the end, so memory holds one file at a time. When the reader stops —
`recon --emit lines big.log | head -2` — recon stops reading too: no later
file is opened, and the summary counts the lines recon produced before the pipe
closed. A closed pipe is not an error; the exit code is unchanged.

**Following.** `--follow` (`-f`) with `--emit lines` and one file prints the
matching lines, then each new matching line as it is written, flushed at
once, until SIGINT or SIGTERM — `tail -F | grep` with your filter sets.
`-n` works with it. A last line with no line end yet is held until its end
comes, so it is printed once. A file that becomes shorter or is replaced is
read again from the start, with a message on stderr. A directory, more than
one file, or an `--emit` other than `lines` is refused.

```sh
recon -b -f -n --set errors /var/log/app.log | tee errors.txt
```

**Summaries and exit codes.** The summary names the mode as it does in the
TUI, and in batch mode that is always hide mode:

| Run | Summary |
| --- | --- |
| `lines`, one file | `recon: emitted 27 lines of app.log, hide mode` |
| `lines`, several files | `recon: emitted 27 lines of 3 files, hide mode` |
| `files` from a `PATH` directory | `recon: emitted 3 files from /var/log, hide mode` |
| `files` from `--files-from` | `recon: emitted 3 files of 14 inputs, hide mode` |
| `lines` from stdin (`-`) | `recon: emitted 27 lines of <stdin>, hide mode` |
| `files` with no include filter enabled | `recon: emitted 14 files from /var/log, hide mode, no filter` |
| `cwd` | `recon: emitted /var/log` |

A file that cannot be read is reported as it is met — `recon: cannot read
/var/log/secure: permission denied`, `… is a directory`, and for `--emit
lines` `… binary file` (`--emit files` scans a binary like any other file, as
the explorer does; with a code filter on it parses instead, and a
binary file defines nothing, with no warning) — and skipped: not emitted, not
counted. So is a file whose view fails (see **Views** above). The run
continues and exits **2**, grep's convention for an input that failed; with
`-x` it stops at that file and exits 2. Exit 0
otherwise, empty output included; exit 1 for a refused flag or an unreadable
`filters.toml`.

Not in the first version: ad-hoc patterns (`-i PATTERN`) and a search —
`grep` covers the one-off case, and saved sets are what batch is for.

## Opening an editor

`o` does the **hand-off**: it sends the selected file to another app, and
recon stays open. The app comes from the first of these that applies:

1. the `handoff` of the file's `[[filetype]]` row — see
   [Setting the views for a file type](#setting-the-views-for-a-file-type);
2. for a text file, your editor's **file** template, opened at the line the
   cursor is on, with no project;
3. for any other file, the system's default app: `open {file}` on macOS,
   `xdg-open {file}` on Linux.

The hand-off always sends the file on disk, in every view: `o` on a hex dump
sends the file, not the dump.

`O` opens the file in your editor at the line the cursor is on, with the
**enclosing project** alongside it. The project is found by walking up from
the file until a marker turns up: `.git` (a directory, or the file a linked
worktree uses), `Cargo.toml`, `package.json`, `pyproject.toml`, `setup.py` or
`go.mod`. With no marker anywhere above, `O` opens the file's own directory,
so it always does something.

Both keys work from any pane — the file they mean is whatever the view is
showing, which already follows the explorer's selection.

| Key | Hands the editor | Walk-up? | For |
| --- | --- | --- | --- |
| `O` | project root + file + line | yes | a file in a codebase, where the surrounding context matters |
| `o` (a text file with no hand-off) | file + line | no | `.zshrc`, `.ssh/config`, any one-off file you want open *fast* |

There is deliberately no single auto-detecting key. It would break on exactly
the case the file template exists for — dotfiles kept in a git repo, where
`~/.zshrc` *does* have a marker above it, so auto-detect would fling open the
whole dotfiles repo. Two explicit keys never lie about which one you asked for.

In v0.1.1 and before, `o` opened the project and `O` the file alone. The keymap action
`global.editor.file` is now `global.handoff`.

### Configuring it

The editor is a **command template**, not a list of supported editors. recon
fills in four placeholders and runs the result:

| Placeholder | Meaning |
| --- | --- |
| `{project}` | the project root found by the walk-up |
| `{file}` | absolute path of the selected file |
| `{line}` | 1-based cursor line |
| `{column}` | 1-based cursor column, in characters; past the end of the line it is the last character |

The default is `zed {project} {file}:{line}:{column}`. To change it, put a stanza in
`config.toml` — `--print-editor-config` writes one for you, on stdout:

```console
$ recon --print-editor-config vscode
# recon editor templates (vscode)
# Paste into ~/.config/recon/config.toml — recon never writes it for you.
# {project} = project root, {file} = the file, {line} = the cursor's line,
# {column} = the cursor's column (1-based, in characters).
# `O` runs `project`. `o` runs `file` for a text file that no [[filetype]] row hands off.
[editor]
project = 'code {project} -g {file}:{line}:{column}'
file = 'code -g {file}:{line}:{column}'
```

`{column}` counts characters, as Zed, VS Code and Sublime Text do: a tab, `é`
and `→` are one column each. The `idea` flavour sends the line only, as its
`--column` unit is not yet confirmed. The `-nvim` flavours send the line only
too: nvim counts its columns in bytes.

Bare `--print-editor-config` guesses a flavour from `$TERM_PROGRAM`, and from
`LC_TERMINAL=iTerm2` for iTerm2 inside tmux. The known
ones are `zed`, `vscode`, `sublime`, `idea`, `terminal-nvim`, `iterm-nvim`,
`wezterm-nvim`, `kitty-nvim` and `ghostty-nvim`. It only ever **prints** — recon
writes neither `config.toml` nor your shell rc.

`editor.file` is the template for `o` on a text file with no hand-off, and
`{project}` is not substituted there — there is no project. Leave it out and it
is derived from the `O` template by dropping the `{project}` argument, so one
line normally configures both. Write both when you want them to differ — `-n` on
just the file one, say.

New window versus reusing an existing one is a word in the template, not a
separate key: `zed -n {file}:{line}` always gets a fresh window, `zed
{file}:{line}` lets Zed decide. Because the two templates are separate settings,
each key carries its own window habit with no extra machinery.

Resolution order, following recon's usual chain with one deliberate exception:

```text
--editor flag                                --file-editor flag
RECON_EDITOR             recon-specific      RECON_FILE_EDITOR
config.toml              [editor] project    [editor] file
                                             derive from project, dropping {project}
$VISUAL / $EDITOR        generic, so it ranks BELOW the config file
zed {project} {file}:{line}:{column}         zed {file}:{line}:{column}
```

The columns resolve separately, so `[editor] file` beats a `--editor` or
`RECON_EDITOR` that has no file part. This is deliberate: `RECON_EDITOR` usually
comes from a shell profile, and a `file` template such as `zed -n {file}:{line}`
is written on purpose. To override `o` too, use `--file-editor` or
`RECON_FILE_EDITOR`.

`$VISUAL`/`$EDITOR` sit below the file on purpose: they are not recon's
variables, and someone with a global `EDITOR=vim` who has *also* written a recon
editor template plainly meant the template to win. A bare command name found
there gains a `{file}`, so `EDITOR=code` still opens the file.

A terminal editor found there (`vi`, `vim`, `nvim`, `nano`, `hx`, `micro`,
`kak` and a few more) is not started. recon starts every editor with no
terminal (its stdin, stdout and stderr go to `/dev/null`), where `vim` exits
at once and `nvim` runs on, hidden. The status row says
`nvim needs a terminal window: see recon --print-editor-config` instead.
Give it its own window, as below. A terminal editor in a recon template is
started as written.

### Terminal editors

There is no special support for `vim`/`nvim`, and none is needed: open them in a
**new terminal window** and recon's own screen is never touched. A new window is
just another command, so it is the same template with a different string in it:

```toml
[editor]
project = 'wezterm cli spawn --cwd {project} -- nvim +{line} {file}'
file = 'wezterm cli spawn -- nvim +{line} {file}'
```

The `osascript` forms (`terminal-nvim`, `iterm-nvim`) hand a command string to
the new window's shell, which re-parses it. They never put a path into that
string: the paths and the line follow the script as plain arguments, and
AppleScript's `quoted form of` quotes each one for the shell. Prefer the native
forms (`wezterm`, `kitty`, `ghostty`) where the terminal offers them — there is
no shell in the middle at all. Note that `kitty @` needs `allow_remote_control
yes` and `wezterm cli spawn` needs a running mux, so either can fail on a
default install.

### Safety

The template is split into arguments **once**, before any path is put into it,
and nothing is ever handed to `sh -c`. A file path containing a space, a quote
or a `$` therefore cannot change how the command is split — there is nothing
left to split by the time it arrives. That holds for the printed `osascript`
templates too: the shell in the new window re-parses the command AppleScript
gives it, so those templates pass the path as an argument for AppleScript to
quote rather than splicing it into the script. Paths travel as the bytes the
filesystem holds, so a filename that is not valid UTF-8 opens the file it names.

The editor is started detached, with stdin/stdout/stderr nulled so it cannot
draw over the TUI, and reaped so no zombie is left behind. A missing or failing
command is reported on the status row; recon keeps running either way.

Full reasoning: `docs/specs/2026-08-22-opening-an-editor.md`.

---

## Copying text

`v` starts a selection at the cursor and `y` copies it. In between, every
motion the file view has grows the selection: `j`, `k`, `w`, `$`, `G`, even `n`
and `/`. `V` selects whole lines instead of characters, which is what a run of
log lines wants; pressing `v` or `V` again ends the selection, and pressing the
other switches between the two without losing where you started. The status row
carries a ` VISUAL ` or ` V-LINE ` badge for as long as one is live. `/` in a
selection grows it to the hit as you type, so "from here to the next `ERROR`"
is one search and one `y`; `Esc` in the prompt puts the selection back as it
was.

The mouse does the same job with no keys: drag across the text to select it,
or double-click to select the word under the pointer — by the same rule `*`
uses, so a mangled `_ZN…E` comes whole. Releasing the button leaves the
selection up; `y` copies it. A plain click just moves the cursor, and ends any
selection.

Two things the selection is deliberately *not*:

- **It is not a screen rectangle.** Both ends are lines of the document, so
  `u`, `!`, `space`, `1`–`9` and the rest keep working while you are selecting,
  and none of them can invalidate what you have picked out. They change only
  what a `y` would copy.
- **It does not survive leaving the file.** Moving focus to another pane, or
  loading another file, ends it. The anchor is a line of *this* document, and a
  selection you cannot see or act on is worse than none.

### What a yank actually copies

**The lines you can see, between the two ends.** That one rule covers both
modes:

- **Hiding** (`u`) — hidden lines between the ends are skipped. Press `u`
  mid-selection and the revealed lines join the selection, because the ends
  never moved; press `y` again for the whole range instead.
- **Dimming** — dimmed lines are on screen, so they are copied. A yank over a
  dimmed region gets the file as it reads, unmatched lines and all.

`V` copies whole lines with a trailing newline, so the text pastes into a file
as lines. `v` copies exactly the characters between the ends, inclusive of the
one under the cursor as vim's is, and adds no newline — so a symbol selected
with `v` pastes straight into an `f i` prompt.

That is the loop the whole feature exists for: `v`, grow, `y`, then `f i`,
paste, `Enter` — the symbol you found becomes the filter you read the rest of
the log with. `*` is the two-key version when a word boundary can find the
symbol for you; `v` is for everything it cannot.

### Configuring the clipboard

recon pipes the text to a **command**, the same way it hands a file to an
editor, and for the same reasons: no shell is involved, so a template is split
into arguments once and nothing in the copied text can be interpreted as one.

The default is whatever the platform has — `pbcopy` on macOS, `clip` on
Windows, `wl-copy` under Wayland and `xclip -selection clipboard` on other
X11 desktops. To change it:

```toml
# ~/.config/recon/config.toml
[clipboard]
command = 'xsel --clipboard --input'
```

or `--clipboard` / `RECON_CLIPBOARD` for one session, under the usual
`CLI > env > file > defaults` chain. A command that is missing or exits
non-zero reports on the status row in red; nothing is silently dropped.

There is deliberately no OSC 52 escape sequence, which would copy through the
terminal itself and work over SSH. Terminal.app does not honour it and several
terminals ship it disabled, so it fails *silently* in exactly the places a
command fails loudly. On a terminal that does support it, a one-line script in
the template gets it back.

## Syntax colouring

Source files are coloured by their grammar — keywords, strings, comments,
types — using [syntect](https://crates.io/crates/syntect) with
[bat](https://github.com/sharkdp/bat)'s grammar and theme bundles via
[two-face](https://crates.io/crates/two-face). Around 150 languages are
recognised, by extension first (`.rs`, `.swift`, `.toml`), then by file name
(`Makefile`, `Dockerfile`, `.zshrc`), then by shebang. A file no grammar
claims, a `.txt`, a binary file and a directory listing all render exactly as
before.

A `.h` file can be C, C++ or Objective-C, so recon reads the code in its first
2,000 lines to choose. A line that starts with `#import`, `@interface` or
`@protocol` makes it Objective-C. Else a C++ form makes it C++: `class X {` or
`class X :`, `namespace X {`, `template <`, an access label (`public:`,
`private:`, `protected:`), or `a::b`. Else it is C. Text in comments and
strings does not count, and preprocessor lines do not count for C++, because C
headers often keep C++ there for C++ readers. Colour, code items, `D` and
`:index` all use the result.

`.log` files are deliberately plain. bat's bundle does have a `log` grammar,
but it is generic — it colours bare numbers, dates, IPv4 octets, quoted
strings, `key=value` and URLs, whatever the log's own format — and on a
free-form log that is stray yellow numbers and green quotes rather than
structure. It is a fixed list in `syntax::PLAIN_EXTENSIONS` for now; a
per-extension setting is the intended replacement once there is a config shape
for it.

### Choosing a theme

```sh
recon --theme Dracula src/         # a bundled theme
recon --theme ~/themes/Nord.tmTheme # any TextMate theme file
recon --theme none                 # off
```

The same setting lives in `config.toml`, under the CLI and `RECON_THEME`:

```toml
[syntax]
theme = "gruvbox-dark"
```

`recon --help` lists the bundled themes; names match case-insensitively. A
theme file is Sublime's older `.tmTheme` format — an XML plist — which is what
bat's `assets/themes/`, the dracula/sublime and catppuccin/sublime-text repos,
and most VS Code and TextMate themes distribute. The newer
`.sublime-color-scheme` JSON is not read.

The default is `ansi`, which names your terminal's own sixteen colours rather
than fixed RGB values: keywords take the terminal's magenta, comments its
green, and plain text its default foreground. That is the same choice the
explorer's blue and green make — the result follows your terminal theme
instead of fighting it, works on a light background as well as a dark one, and
needs no truecolor support. `base16` is the same idea with a fixed foreground.
Every other bundled theme paints 24-bit colour and expects a background it
does not paint, so pick one that suits your terminal's — and tell the filter
palette the same thing with `background = "light"` (see *The filter palette*
above), which the theme does not do for it.

### What stays on top

Colouring is the lowest layer. A line a filter has coloured or dimmed keeps
the filter's colour over its whole width — the filter colour is the
information, and colouring a dimmed line would un-dim it. A search hit is
black-on-yellow across the whole match, whatever it lands on. The cursor line
in the focused pane is the usual reversed bar.

### Large files

A grammar's state at line N depends on every line before it, so a file cannot
be coloured from the middle — and colouring a 10 MiB log whole would stall the
explorer for seconds on every arrow key. recon colours only the lines about
to be drawn, continuing from where the parser stopped when you scroll and
resyncing a short way above the target when you jump: `G` on a large file, or a
filter showing lines thousands apart, restarts the grammar 64 lines above each
landing point. A block comment or raw string opened further back than that is
coloured wrong until it closes — the same trade every editor makes on a jump.
Lines over 10,000 bytes are left plain; a minified file on one line is not
worth seconds of regex. The one whole-file parse is the code filters':
enabling one parses the whole file once — a file in a language that recon
has a tree-sitter parser for with that parser, any other file with the grammar over every line — because a filter
needs every line's answer at once — see *Code filters*.

---

## Known Limitations

- **The explorer's file matching covers at most 128 patterns.** The limit
  affects only how the explorer marks files; the view filters with every
  pattern. The count includes every filter in every listed set, enabled or
  disabled, and the built-in `code` set's eleven slots, so 117 are
  yours. An unlisted set does not count: `--unlist` a large set you do not
  need for this run. Above the limit the explorer's marking switches off —
  never wrong, just absent. The status line then says so, with the built-in
  slots counted apart, for example
  `file matching off: 140 patterns (11 built-in), limit 128`, and `--emit files` writes the
  same words to stderr. `file matching off: patterns too large` means the
  patterns did not compile together, which the regex engine's size limit can
  cause before the count does.
- **A file under 256 MiB is read entirely into memory.** It is kept as one
  buffer and the offset of each line, about 1.1× its size on disk. From
  256 MiB, recon keeps only the offset of each line (8 bytes a line) and reads
  the text again from the file when it is needed (github issue #51). A 463 MB,
  5M-line log then needs about 140 MB, not 600 MB. The cost: a filter change,
  `n` and `:w` read the file again, and a file on a slow disk or a network
  mount can make a scroll wait for the disk. UTF-16 files are decoded whole,
  at any size.

  If such a file becomes shorter while you read it (logrotate's
  `copytruncate`), recon reads it again from the start, as follow mode does.
  A file that is truncated and then grows past its old size between two reads
  is not seen: recon then shows the new bytes at the old line offsets until
  you read the file again with `r`.
- **Previews are bounded, full loads are not.** While the explorer has focus,
  only `PREVIEW_LINES` (50,000) lines or `MAX_PREVIEW_BYTES` (10 MiB) are read,
  whichever comes first. The full read happens once you focus the view.

  The caps are set well above ordinary files on purpose. A truncated document
  is one that filters and line counts report *wrong* answers over — the status
  bar marks it `(preview)`, but the honest fix is not to truncate a file that
  costs a millisecond to read. Read, document clone and a filter pass together
  run about 1 ms/MB, so 10 MiB bounds the worst case near 10 ms. This is
  github issue #27.
- **Binary files show as hex, not as text.** A file with a NUL byte in its
  first 8 KiB opens as a hex dump — see [The hex view](#the-hex-view) — and
  batch `--emit lines` still refuses it as a `binary file`. Text
  that merely holds an undecodable byte here and there is read normally: each
  bad sequence becomes a `�` in place and every other line survives intact, so
  one corrupt byte in a log costs itself and nothing else. This is github
  issue #70. The one exception to the NUL rule is UTF-16 with a byte-order
  mark (`FF FE` or `FE FF`), which is text made of NULs: it is decoded and
  shown as text, and the explorer's file matching and `--emit files` decode
  it too. UTF-16 without a mark still reads as binary (github issue #165).
- **Almost nothing is configurable yet.** recon reads
  `$XDG_CONFIG_HOME/recon/config.toml`, falling back to
  `~/.config/recon/config.toml` on every platform including macOS (or the
  files on the [config path](#the-config-path)), under a
  `CLI > env > file > defaults` precedence chain. The settings so far are
  `background` and `warnings` at the top level, the two editor templates
  below, `[batch] fail_fast`, `[clipboard] command`, `[filters] palette`, `[index] auto`, `[layout] hide_panes`,
  `[spool] dir`, `[stdin] delete_temp_file`, `[syntax] theme`, `[view] center_jumps`, `[view] code_item`, `[view] comment_lines`, `[view] minimap`, `[view] scrollbar`, and the action names in
  `[keymap]`; every other key in the file is reported as an unknown key. Settings land one issue at a time
  against github issue #18; see
  `docs/specs/2026-08-22-configuration-mechanism.md` for the rules and the list
  of candidates.
- `n` and `N` are line-oriented: a line the search matches three times is one
  hit and one stop, not three. `recon` is a line-focused tool, and one rule
  for hit lines and interesting lines alike beats two.
- Only the search highlights the matched text within a line. Numbered
  filters colour the whole line — the vendored `TextArea` holds one search
  pattern, so extending spans to every filter needs more work in the fork.
- **Bundled themes other than `ansi` and `base16` emit 24-bit colour.** recon
  does not detect `COLORTERM` and never approximates an RGB value with the
  nearest of 256, so on a terminal without truecolor those themes render
  wrong. Stay on `ansi`, `base16` or `base16-256` there.
- **Syntax colouring resyncs on a jump** — see [Large files](#large-files).
  Colour after `G` on a big file can be wrong inside a multi-line construct
  until it closes; scrolling there from the top is always exact.

---

## Vendored dependency

`vendor/tui-textarea-2` is a patched copy of
[tui-textarea-2](https://github.com/srothgan/tui-textarea) 0.12.1, wired in
via `[patch.crates-io]`. The patch makes the changes listed in its
`PATCH.md`, chief among them setters for per-line styles and gutter number overrides, which the file view needs in
order to dim lines that do not match a filter and to show original line
numbers while filtered; a `scroll_top` getter that reports the viewport's
position so the cursor's screen row can be held steady across a buffer
rebuild; and a minimum gutter width, so the line-number column can be sized
for a file's estimated length while only a bounded preview of it is loaded
rather than widening when the rest arrives.

See `vendor/tui-textarea-2/PATCH.md` for the exact changes and how to rebase
onto a new upstream release. Verify a rebase with `cargo test --workspace`,
not plain `cargo test`: the workspace's default members are `recon` alone, so
plain `cargo test` runs only `recon`'s suite and skips this crate's own tests
entirely (including `tests/line_presentation.rs`, which pins the fork's whole
contract), which would let a broken fork look green. Note that
`--workspace` also compiles the vendored crate's dev-dependencies — making it
a workspace member pulls its whole dev-dependency graph into `Cargo.lock`,
around 20 extra packages including `termion`, `termwiz`, `serde_json`, and a
second `crossterm` (0.28.1) alongside `recon`'s own 0.29.0 — so expect a
heavier build than `cargo build`/plain `cargo test`, which never compile any
of it.

`PATCH.md` is the authoritative record of what this fork changes — every
entry names its file and its anchor, which is what a rebase or an upstream
submission actually works from.

There used to be an `upstream.patch` beside it, a `diff -ruN` against pristine
0.12.1. It was deleted, because it was never submittable and could only stay
correct if every future fork change remembered to regenerate it — which was
missed the first time it mattered. Three things made it unsubmittable as it
stood: its `Cargo.toml` hunk patched the *generated* manifest, while
upstream's pre-publish tree (`Cargo.toml.orig`) has no `[[test]]` entries and
no `autotests` key for it to apply to; the `[profile.bench]` removal is needed
only because this crate sits inside `recon`'s workspace; and its headers
referenced `/tmp/tui-pristine/...`, so it would not `git apply` against an
upstream checkout regardless.

None of that is lost. Regenerating an equivalent diff at any time is one
command, against the copy of 0.12.1 cargo has already unpacked:

```sh
rm -rf /tmp/tui-pristine
cp -R "$(ls -d ~/.cargo/registry/src/*/tui-textarea-2-0.12.1)" /tmp/tui-pristine
chmod -R u+w /tmp/tui-pristine && rm -f /tmp/tui-pristine/.cargo-ok
diff -ruN --exclude=PATCH.md --exclude=target /tmp/tui-pristine vendor/tui-textarea-2
```

If upstream submission is ever pursued, the work is rebuilding these changes
as commits against upstream's own tree and dropping the two local-only hunks —
a job that starts from `PATCH.md`, not from a checked-in diff. If a suitable
subset is ever accepted upstream, this directory and the `[patch.crates-io]`
entry can both be deleted.

---

## Development

```sh
cargo build              # debug build
cargo test               # recon's suite: unit and integration tests
cargo test --workspace   # also runs the vendored fork's tests — see above
cargo clippy
cargo fmt -p recon       # -p recon, not plain `cargo fmt` — see below
```

Use `cargo fmt -p recon` rather than plain `cargo fmt`. At the workspace root
the latter also reformats `vendor/tui-textarea-2`, which is meant to stay
verbatim from crates.io apart from the changes listed in its `PATCH.md` —
reformatting it adds diff noise against upstream and makes a rebase harder to
verify.

### CI

`.github/workflows/ci.yml` runs on pushes to `main` and on every pull request:
`cargo fmt -p recon --check`, `cargo clippy --workspace --all-targets -- -D
warnings`, `cargo test --workspace`, then `cargo build --release`. Running
those four locally reproduces CI exactly.

Clippy is a hard gate — `-D warnings` — so a new warning fails the build.
`Cargo.toml`'s `[lints.clippy]` block turns on `pedantic` and allows a short
list of its lints; each one carries its reasoning there.

**Toolchain: stable, unpinned.** There is no `rust-toolchain.toml`, so local
builds use whatever you have and CI uses current stable. The floor that matters
is the 1.88.0 in Prerequisites, set by the vendored fork and mirrored by the
root `rust-version`; stable is always past it. The trade is that a stable release can break the build on a day nobody
touched the repo — acceptable in exchange for seeing new lints as they land,
and for not forcing a toolchain download on everyone who clones the repo.

**Platform: macOS only.** Linux would very likely pass, but that is unverified
— see the note under Prerequisites.

Layout:

| Path | Contents |
| --- | --- |
| `src/main.rs` | Entry point: terminal setup, error hooks, logging |
| `src/lib.rs` | The module list, and the public `App` and `Config` |
| `src/startup.rs` | What recon reads before it starts, and in which order |
| `src/config.rs` | `config.toml` and the flags: where each setting's value comes from |
| `src/keymap/` | Keypress to named action: the default table, the `[keymap]` table, its checks |
| `src/help.rs` | The in-app keymap overlay and the table it draws |
| `src/app/mod.rs` | `App` — its state, `new` and the event loop |
| `src/app/*.rs` | One topic of `App` each: events, actions, prompt, search, filters, focus, layout… |
| `src/app/render/` | Drawing `App`: the panes and the status row |
| `src/app/tests/` | The tests of `App`, one file for each topic |
| `src/document.rs` | The loaded file and its visible-line set |
| `src/syntax.rs` | Syntax colouring for the file view |
| `src/hex.rs` | The hex view of a binary file |
| `src/scan.rs` | Which files would show a line under the active filters |
| `src/panes.rs` | Which panes are shown, and the rules that change it |
| `src/path.rs` | Turning a user-supplied path into an absolute one |
| `src/editor.rs` | Handing the selected file off to an editor |
| `src/clipboard.rs` | Putting yanked text on the system clipboard |
| `src/generate.rs` | A pattern from a request in plain language |
| `src/filtersets.rs` | `filters.toml`: its schema, validation and location |
| `src/batch.rs`, `src/emit.rs` | Batch `--emit`, and what a session hands back on quit |
| `src/toml_fmt.rs` | Quoting values for a TOML stanza recon prints |
| `src/fixtures.rs` | Fixture names shared by every test module |
| `src/filter/mod.rs` | `ActiveFilters` — the filter stack, its evaluation and the palette |
| `src/filter/sets.rs` | Filter sets: enable, solo, reset, adopt the scratch set |
| `src/filter/matcher.rs` | `Matcher` — the snapshot the explorer's scan matches with |
| `src/widgets/explorer.rs` | Directory explorer pane |
| `src/widgets/fileview.rs` | File view pane |
| `src/widgets/filterlist.rs` | Filter list pane |
| `src/widgets/setpicker.rs`, `src/widgets/picker.rs` | The set picker and the profile picker |
| `src/widgets/listmotion.rs` | Selection and paging shared by the list panes |
| `tests/` | Integration tests: render smoke tests, batch mode, logging, the scan thread, … |
| `docs/specs/`, `docs/plans/` | Design specs and implementation plans |

Design background lives in
[`docs/specs/2026-08-15-filter-based-viewing-design.md`](docs/specs/2026-08-15-filter-based-viewing-design.md).

---

## License

Licensed under the **MIT License** — see [LICENSE](LICENSE) for details.

`vendor/tui-textarea-2` is third-party code under its own MIT licence
(Copyright © 2022 rhysd), kept unmodified at
`vendor/tui-textarea-2/LICENSE`. It covers that directory only.
