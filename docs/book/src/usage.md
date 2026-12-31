```text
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
          With `--emit lines`: leave out the neighbor lines around each match.
          The opposite of `--neighbors`, and wins over it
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
