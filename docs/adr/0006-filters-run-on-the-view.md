# ADR 0006: Filters and search run on the lines of the view

**Status:** accepted
**Date:** 2026-10-14
**Spec:** [File views](../specs/2026-10-14-file-views-design.md)

## Context

A file can now have more than one **view**: raw, hex, a **command view**
(for example `jq .` or `exiftool`), or an image. A command view can change
the lines a lot: `jq .` puts one key on each line, `exiftool` makes rows
from bytes that have no lines. The filters and `/` must run on one set of
lines: the lines the user sees, or the lines on disk.

## Decision

Filters and search run on the lines of the current view. What the user sees
is what they filter. A view with no lines (an image) cannot be filtered or
searched, and the status line says so. Highlighting is a layer on a view and
does not change its lines.

The hex view already works this way: its formatted rows are the lines that
filters see.

## Consequences

- **Explorer marks do not agree with a command view.** The background scan
  that marks files in the explorer reads the raw file. A word that `jq .`
  moves to a different line, or a field that only `exiftool` shows, gives a
  mark that does not agree with the view. This is a known problem, not
  solved here. A probable solution is to take marks from the view cache of
  ADR 0007 when it has the view. A real solution can change how recon feels
  to use, so it needs its own design.

  **Partly solved (2026-11-29).** The scan does not read a file that opens
  in a command view, because its raw bytes cannot say "no" for the lines of
  the view. The explorer marks such a file as not known (`Match::InView`),
  and hide mode keeps it in the list. The file on screen gets its mark
  from the lines of its view, so hide mode does not remove the file that
  the user reads. Other command-view files have no mark until they open.

  **Solved (2026-11-29, #659).** The scan runs a file's command view and
  matches its lines, on helper threads, so the commands run side by side.
  The lines go into the view cache, so the file then opens with no second
  run. A new scan kills a command that is still running. A command that
  fails gives raw lines in the view, so the scan matches the raw text too.
  A command with `prefetch = false` or `spool = true`, or one that makes a
  picture, does not run for a scan: such a file is still not known until
  it opens. `--emit files` matches the same view as `--emit lines`.
- **Batch mode filters the view too (#651).** For the same rule, batch
  `--emit lines` filters the first view with lines in the cycle of the
  user's own `[[filetype]]` row. A file that no user row names reads raw,
  as before, so a binary file is still skipped. `--view NAME` names one
  view for every file, and `--raw` turns the views off. A view that fails
  skips its file, with exit status 2: batch mode does not fall back to raw,
  because raw lines are not what the user asked for, and in a batch run
  they cannot see the change and fix it in the same run. The TUI still
  falls back, and says so. `--emit files` reads the same view (#659). With
  `-` as `PATH`, `--view NAME` works on the whole of stdin (#802): recon
  reads it to its end, then filters the lines of the view. `--type TYPE`
  (#518) gives stdin a type, and so the view of the user's own row for that
  type, by the same rule. With no view, the lines of stdin are filtered raw,
  as they come.

## Considered options

- **Filter the raw file, show the view.** Rejected: a match would point at
  a line that the view does not have, and a filter on an EXIF field could
  never match.
