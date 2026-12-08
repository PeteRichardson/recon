# Guided tours — design

**Status:** proposed
**Date:** 2026-12-07
**Related issues:** the goal issue for this design and its work breakdown, filed
with it. Builds on ADR 0011 (the keymap name is the command name).

## Problem Statement

The docs teach features with animated GIFs made from VHS tapes. A GIF runs at
a fixed rate. The reader cannot stop it, step it, or go back. When the whole
screen changes — a filter commits, hide mode flips — the reader must guess
what happened in the time before the next caption. A first-time user who does
not know what to expect cannot follow the picture.

The tape scripts already name what to do, keystroke by keystroke. The format
is right; the delivery is wrong. A tape plays to a screen that cannot answer
back.

## Solution

**Tours.** A tour is a script of named commands that recon runs itself, act by
act. The reader moves through it with the keyboard: one key forward, one key
back, and the picture waits as long as the reader needs.

```sh
recon --list-demos          # the tours that ship with this build
recon --demo filter-stack   # open the tour
```

Inside the app, a tour runs in **demo mode**: the normal panes draw the tour's
file and its filters, and the status row shows

```
 DEMO filter-stack · act 3/6 · → next   ← back   q quit
```

At the end of each act the tour **freezes**. The caption of the act is drawn
where the status row was, and the screen holds. One key runs the next act.
One key back rebuilds the state before it. `q` leaves demo mode and the
session ends as a normal quit with nothing emitted.

A tour is one TOML file. It carries its own filters and its own sample data,
so it never reads the reader's `config.toml` or `filters.toml`, and it shows
the same thing on every machine:

```toml
[demo]
name    = "filter-stack"
title   = "The filter stack"
summary = "Exclude the noise, include what matters, toggle a row."

[demo.file]
path = "api.log"
text = """
09:00:14 INFO  http GET /healthz 200 1ms
09:01:05 ERROR cache get order:7968 timed out after 500ms
09:01:05 ERROR http GET /orders/1674 504 502ms
09:01:12 DEBUG worker pool size=5 idle=4
"""

[[demo.acts]]
caption = "Open the log."
steps = ["global.focus.view"]

[[demo.acts]]
caption = "Exclude the health checks."
steps = ["filters.exclude /healthz"]

[[demo.acts]]
caption = "Include the errors; the rest dims."
steps = ["filters.include ERROR"]

[[demo.acts]]
caption = "Hide the dimmed lines. The gutter keeps the real numbers."
steps = ["global.toggle.hide"]
```

## Decisions

### A step is a command, not a key

A step names a command in the palette's namespace — the keymap name for an
action a key can run (`global.toggle.hide`), the short name for a command
that takes arguments (`goto 120`, `e ~/projects/app`), as ADR 0011 fixed.
A step with a text argument (`filters.include ERROR`) commits the prompt's
value directly; it never synthesises keystrokes.

This removes the two failure modes of key-synthesised replay:

- **Focus.** A synthesised `j` depends on which pane holds focus. The GIF
  tapes hit exactly this: the explorer holds focus at startup, so an early
  `k` moved the file selection instead of the cursor. A command runs against
  the state it needs, and a tour that means the file view says so with
  `global.focus.view`.
- **Drift.** A synthesised key depends on the keymap in force. A reader's
  `[keymap]` remap would silently re-script the tour. Command names are
  stable identifiers; rebinds cannot touch them.

The loader validates every step name at load time and refuses the file with
the same error shape as the keymap loader: an unknown name stops the tour
before the first act, and names the tour, the act, and the step.

### Acts freeze; the reader drives

An act is a caption plus its steps. The player runs the act's steps at a
slow, readable pace (a per-step pause, not a typewriter effect), then stops
at the act boundary. During the run, any key skips to the end of the act. At
the boundary, the controls are the tour's own:

| Key | Action |
| --- | --- |
| `Enter`, `space`, `l`, right | the next act |
| `h`, left | the act before |
| `q` | quit the session, emitting nothing |

The keys join the keymap table as `global.demo.next`, `global.demo.prev`,
`global.demo.quit`, so `?`, the help overlay and the doc-consistency tests
cover them like every other binding. They exist only while demo mode runs;
outside it the same keys keep their normal meanings.

### Interactive acts: the reader types (#685)

The rule above — demo-mode input is the tour controls plus the skip key —
held until a feature outgrew it. An act can **ask** instead of run: two new
optional fields on `[[demo.acts]]`,

```toml
[[demo.acts]]
caption = "Your turn: hide the health checks."
ask = "Type f x, then /healthz, then Enter."
expect = ["filters.exclude /healthz"]
```

The player freezes at the act and waits. The reader's keys go to the normal
dispatch — keys mean what they mean, in that reader's keymap — while the
player watches. The act completes when every `expect` entry's effect holds;
the skip key — the next control — runs the act's own steps for the reader, so
an interactive act carries steps to fall back to. `ask` replaces the frozen
caption on the status line, together with the expects that do not hold yet:
the row says what the act is still waiting for.

**Verify state, not keystrokes.** `expect` names the commands whose effect
must hold — "is there an enabled exclude filter `/healthz` now?" — not the
keys that were pressed. State verification survives keymap remaps and
accepts any route to the same result: `f x /healthz` and the palette's
`exclude /healthz` both complete the act. Keystroke matching would be
brittle and would punish the reader for a better route.

**No dead ends.** A wrong guess simply does not satisfy `expect`; nothing
breaks, because the reader is driving the real app, exactly as outside a
tour. One key runs the act for the reader.

The loader validates `ask` and `expect` at load, in the error shape every
tour fault uses: an `expect` that is not a command, an `expect` naming a
command whose state no check names, an act with `expect` but no `ask`, an
`ask` with no `expect`, and an `ask` with no steps are all refused before the
first act, naming the tour, the act and the field.

At v1 `expect` may name only the three add-a-filter actions
(`filters.include`, `filters.exclude`, `filters.context`): their effect — an
enabled scratch filter of the sense with the pattern — is the one state a
check after any key can name honestly. Widening it means adding the check in
the player's `expect_holds`, never loosening the loader.

### Going back is a replay, not a snapshot

There are no state snapshots. `←` resets demo state — clears the scratch
filters, re-reads the tour's file, restores focus — and replays the steps of
every act before the target. Tours are small (a file of hundreds of lines, a
few dozen steps), the run is instant, and replay cannot desynchronise from
the script the way a snapshot can. If a future tour makes replay slow,
act-level snapshots can follow; the format does not change.

### A tour is self-contained

The `[demo.file]` text is materialised to a temporary directory when the tour
starts, and the tour opens that file. Built-in tours carry their text inside
the binary (`include_str!`), so `recon --demo <name>` works with no data
files, no config, and no network. The tour's filters are defined in the tour
file and loaded into the scratch set; the reader's sets are untouched, and
`--set`, `--filter-path` and friends are refused alongside `--demo` rather
than silently ignored.

### Demo mode is a mode of the app, not a second app

Demo mode reuses the whole render path: the panes, the filter pane, the
status row, the syntax colouring. What changes is input: `dispatch_event`
consults the demo first, and in demo mode the keys are the tour controls plus
the skip key. The one exception the feature grew (#685, "Interactive acts: the
reader types"): during an act the reader types, the controls keep their keys
only while nothing else owns the screen, and every other key falls through to
the normal dispatch — the reader drives. Emit, follow and the
editor hand-offs are disabled in demo mode: a tour must not open an editor on
a reader's machine.

### The tapes stay

VHS keeps making the passive GIFs for the README and issues; a GIF still has
its place where a picture must travel inside a page. The tour file and the
tape are siblings, not competitors: one script for the screen that answers
back, one for the page that does not. Unifying the two formats is explicitly
out of scope.

## Considered options

- **Step-through stills in a static HTML page** (one screenshot per caption,
  arrow-key paging). The cheapest fix, and skipped by decision: it teaches by
  pictures of recon, not recon. The reader never types a key that recon
  answers.
- **asciinema + asciinema-player.** Standard recording and a standard web
  player with markers. Rejected: stepping is per-marker and per-scrub, the
  player is third-party JS in the docs, and a recorded session can desync
  from the binary it demoed.
- **A wasm build of recon under xterm.js** for a fully interactive browser
  demo. Real interactivity, but a crossterm TUI does not port to wasm
  cleanly; the cost is a second platform, not a feature.
- **A container image with recon and a web terminal** (ttyd, Codespaces).
  A real environment, not a tour: the reader still has to know what to try.
  Kept as a possible "try it for real" link at the end of a tour, not as the
  tour.

## Out of scope

- Reader-authored tour directories (`--demo` reading from a path). The
  format allows it later; v1 ships built-in tours only.
- Recording a live session into a tour file.
- Tour progress persistence across runs.
- Localisation of captions.

## Testing notes

- Loader: unknown step name, unknown command argument, missing `[demo]`
  table, duplicate act captions — each refused with the file, act and step
  named. Fixture names prefixed `demo_`.
- Player: a headless harness runs a tour act by act and asserts the app
  state after each act (filters enabled, hide mode, cursor line), so the
  first tours are tested without a terminal.
- Keymap: the new `global.demo.*` rows go through the existing doc tests
  (`the_table_and_the_documentation_agree`, the help-overlay budget), and
  `readme_usage_block_matches_the_real_help` forces the README usage block
  to gain `--demo` and `--list-demos`.