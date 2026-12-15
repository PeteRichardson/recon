# Logging

recon can write a log of what it does. Use the log when recon does not do
what you expect, and attach it to a bug report.

## Which records

`RUST_LOG` sets which records recon writes. It uses the
[`env_logger`](https://docs.rs/env_logger) syntax. `RUST_LOG=recon=debug`
gives the records on this page.

Without `RUST_LOG`, recon writes only warnings and errors. A normal run and
a batch run then write nothing new to stderr.

## Where the log goes

When `RUST_LOG` is set, the TUI writes the log to a file:
`$XDG_STATE_HOME/recon/recon.log`, or `~/.local/state/recon/recon.log` when
`$XDG_STATE_HOME` is not set. recon makes the directory.

Batch mode writes the log to stderr, because a script reads it there.
Without `RUST_LOG`, recon writes no file.

To use a different file, set one of these. The first one that is set wins:

1. `--log-file PATH`
2. `RECON_LOG=PATH`
3. `file = "PATH"` in the `[log]` table of `config.toml`

A file that you name applies in batch mode too, and without `RUST_LOG`.

A path that starts with `~/` is in your home directory, in each of the
three: for example `~/logs/recon.log`. recon does not change `~user/` or
`$HOME` in a path.

When the log goes to stderr in the TUI, recon drops each record that comes
while the screen is open, because recon draws its screen on stderr. Only
the records from before the screen opens and after it closes stay.

In a file, each record has the time, the process ID and the module that
wrote it. If recon cannot open the file, it tells you and writes the log
to stderr.

## The size of the log

recon adds to the file. It does not empty it at the start, so the file
keeps many sessions.

When the file gets to its limit, recon renames it to `recon.log.1`
(`recon.log.1` becomes `recon.log.2`, and so on), deletes the oldest file,
and starts a new `recon.log`. Two keys in the `[log]` table of
`config.toml` set the limits:

| Key | What it sets | Default |
| --- | --- | --- |
| `max_mb` | The size of one file, in megabytes. | 50 |
| `files` | The number of files to keep, with the live file. With 1, recon empties the file at the limit. | 2 |

```toml
[log]
file = "~/logs/recon.log"
max_mb = 50
files = 2
```

With the defaults, the log uses a maximum of about 100 MB. Each value must
be a whole number of 1 or more. If it is not, recon does not start, and the
error gives the line in `config.toml`.

Two recon processes can write to the same file. Their records can mix: use
the process ID in each record to separate them.

## The levels

| Level | When recon uses it |
| --- | --- |
| `error` | A worker thread stopped with a panic. |
| `warn` | Something went wrong: a file that recon cannot read, a command view, an editor or a clipboard copy that failed, a slow frame. |
| `info` | A fact that you must see without a setting. |
| `debug` | One time for each session, or one time for each thing that you do. |
| `trace` | One time for each file, each key or each frame. |

## What a `debug` log shows

- **The first record:** `session started:`, with the path of the recon
  program, the full version and the process ID. Use `grep 'session
  started: '` to find the start of each session.
- **At the start:** the version (`version:`, the same text as `recon -V`,
  with the commit), the arguments, TUI or batch mode and
  the reason, each config file, each `RECON_*` variable that is set (the
  API key shows only its last 4 characters), each
  entry of the config path, each filter set (listed or not, enabled or not), the number of
  keymap overrides, the syntax theme and the background (each with `set`
  or `default`), the image protocol and the reason, the screen (stderr or
  `/dev/tty`), and the terminal size. Also the time to read the config and
  the filter sets. A set that another file shadows has its own record.
- **Each change to the filters:** add, edit, delete, toggle, `!`, list,
  unlist, a set picker change, a profile, a solo, a reset, the peek and the
  hide mode. Each record gives the new state.
- **Each external program:** the arguments of each command view and each
  editor hand-off, how long it ran and its exit status. A command view that
  fails, or that recon stops at its timeout, is a `warn` record with the
  first line of its stderr. An editor's stderr goes nowhere, so its record
  has only the exit status.
- **Each file that recon loads into the file view:** a `view job` record
  with the path, the view, the extent (`preview` or `full`), and if the view
  cache had it. When recon reads the file, the record gives the bytes read
  and the time. For a picture, the record gives the decode time, and the
  scale when recon decoded a large JPEG at ½, ¼ or ⅛ of its size. For a
  picture file, the read and the decode are one step, so the read time
  includes the decode.
- **Each scan pass:** at the start, the directory, the number of files, the
  number that the scan cache answered and the number that recon must scan.
  At the end, the number of files scanned and the time. A pass that a new
  pass stops says `stopped`.
- **Navigation:** each change of directory, each file opened (with `n`, `N`,
  `.` and `,` too), each reload with `r`, and each file that changed on disk
  (it grew, or something wrote it again).
- **Each copy to the clipboard:** the number of lines and bytes that `y`
  copied. A copy that fails is a `warn` record with the reason.
- **At the end:** how long the session was, how it ended (`q`, `Q`, Ctrl-c,
  SIGTERM, or an error), the `--emit` mode, the number of files opened and
  scanned, and the view cache hits and misses.

## What a `trace` log adds

- **Each prefetch:** a `view job` record, as for a file that you open, with
  `prefetch` in it. recon prefetches the files near the selection.
- **Each file in a scan pass:** the path, the answer (`yes`, `no`, or `not
  known yet` when a pass stopped before the end of the file) and the time.
  Use `RUST_LOG=recon=debug,recon::scan=trace` to add these records and no
  other `trace` records.

- **Each key:** the key, and the action that it did, for example `key j:
  view.down`. A key that does nothing says `no action`. A character that
  you type into a prompt or the filter editor is not in the log: its
  record says `typed into a text field`.
- **Each frame:** the time that recon took to draw the screen.

## A slow frame

A frame that takes more than 50 ms to draw gives a `warn` record, `slow
frame`. You do not need `RUST_LOG` for it: name a log file with
`RECON_LOG`. recon does not show it on the screen.

The log contains paths and filter patterns. It does not contain the
contents of your files or the text of a search.

## For a bug report

```sh
RECON_LOG=/tmp/recon.log RUST_LOG=recon=debug recon app.log
```

Do the steps that show the problem, quit, and attach `/tmp/recon.log`.
A file that you name keeps your other sessions too, so you can delete it
first.

{{#include glossary-links.md}}
