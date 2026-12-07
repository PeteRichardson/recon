# recon — Project Review

Generated 2026-12-07 against `463ad19`. Fourth run. The third run (2026-09-29,
`199e3a9`) minted F89–F154. The git-history scan finds F154 as the highest ID
cited anywhere, so new findings start at **F155**. 209 commits (+61k / −12k
lines) separate the two runs. In that time these landed: the view pipeline
(`src/views/`: pool, cache, spool, command views, ADR 0007/0018/0021), batch
mode replacing `headless.rs` (`src/batch.rs`), the `Lines` index for large
files (`src/lines.rs`, #51), the keymap label grammar rebuilt into
`keymap/label.rs` with one-time chord parsing (F114), `FilterId`-keyed
enabled flags (F44), scan resume and UTF-16 sniffing, the `q`-under-`--emit`
finisher (`app/finish.rs`, #351/#352), the palette, the Rex/iTerm2 status
reports, and the filter-editor test split.

**Status of the third run:**
- 57 of the 84 live findings (F31–F154) are `RESOLVED` on `main`, checked in
  the code, not only by the state of the issue. Highlights: every correctness
  finding from the last run (F89–F102) is fixed; the config tests read a
  clean environment (F110); the doc drift of F58/F59/F136/F137 is gone with
  the README rewrite.
- 27 are carried over, and 5 have changed shape (F105, F107, F117, F133,
  F134).
- One new finding: F155.
- **Corrected after this run's `/make-issues` pass** (2026-12-07): F103,
  F118 and F153 were first marked carried on residual claims that the merged
  fixes disproved — F103 by PR #421 (issue #360), F118 by #455 (issue #375),
  F153 by PR #425 (issue #409). All three are `RESOLVED`.

**Tooling at `463ad19`:**
- `cargo clippy --all-targets` (pedantic, from `[lints]`) is clean: zero
  warnings.
- `cargo test --workspace` passes: 2,841 tests, 0 failed.
- `cargo audit` and `cargo machete` are **not installed** on this machine, so
  neither figure is given this run. CI still runs neither (F80, F135).

**Method.** Serial audit with high-signal prioritisation: every carried finding
re-checked against the source (the diff since `199e3a9` touches 263 files), then
the new subsystems (`views/`, `batch.rs`, `lines.rs`, `commands.rs`,
`filter/reference.rs`, `program_status.rs`) read for the same dimensions. No
subagent dispatch was available this run.

No `/code-review` scope reports exist in `docs/reviews/`, so Phase 1.5 had
nothing to ingest.

---

## Executive summary

1. **The last run's correctness sweep landed.** All 14 of F89–F102 are fixed
   in the code: the peek-flag corruption, the mouse-in-listing index bug, the
   dead wheel, the silent partial `--emit`, the symlink-breaking `S`, the
   palette-colour reuse, the profile rename, the UTF-16 blind scan, the
   rescans-from-zero on append, and the `\r` example that bricked `S`. The
   architectural fix arrived too: `FilterId` (F44) and `EnabledFlags` keyed by
   id remove the alignment-invariant bug class F89 came from.
2. **The keymap string machinery is gone.** `keymap/label.rs` parses each
   label once into `Chord`s, keeps F-key numbers (#251/#257), restricts ranges
   to printable ends (#262), and `keymap/config.rs` owns the `[keymap]` serde.
   F114 is resolved; only F107's residual (refusing chords a legacy terminal
   cannot send) remains open.
3. **`--emit` under `q` no longer lies.** `app/finish.rs` (#351/#352)
   finishes a truncated preview and unscanned files before emitting, with
   progress and a cancel key; batch mode streams output as it is made and
   replaced `headless.rs` entirely (F94, F95, F96, F122 resolved).
4. **Structural debt now concentrates in one file that grew.**
   `widgets/fileview.rs` is 4,242 lines (was 4,074) with tests still inline
   (**F115, carried**). `config.rs` also grew to 4,977 lines, but its
   two-phase-bag problem is fixed — `Config` holds resolved settings only
   since PR #425, and the `#[arg(skip)]` fields that remain are deliberate
   no-flag fields (**F153, resolved**). Its size is an observation, not a
   finding.
5. **The new view pipeline is sound but has one silent failure path.** If
   `thread::Builder::spawn` fails for every worker, `Pool` logs a warning and
   the file on screen never loads, with nothing on screen saying why
   (**F155, new**). The 256 MiB cache limit is deliberate but worth a question
   (Open question 1).
6. **The filter editor's per-key cost is fixed** (**F103, resolved** by PR
   #421): `recompile` matches each line once per pattern and keeps a flag per
   line; the count, checks, `u` and the jumps read the flags, and
   `details()`/`mark_examples` dedup by hash. One regex pass per keystroke
   remains — the designed cost, with 200,000 marks measured under a second.
7. **The directory preview moved to the background view pipeline** (**F118,
   resolved** by #455). The explorer's own folder read stays on the UI thread,
   but #375 measures it — 29 ms cold, 3–4 ms warm on 4,588 files — and
   records it as acceptable.
8. **Two known flakes remain.** The worktree-length title test
   (`src/widgets/explorer.rs:3253`, **F112**) still asserts the whole
   absolute path at 120 columns. The generation-race tests (**F134**) were
   restructured but the double-click clock injection is unverified.
9. **Test health is good.** 2,841 passing, `RecordingClipboard` installed by
   default in the shared harness, `env_clear()` in the integration tests,
   `hide_env_values` on the clap commands. The remaining test debt is helper
   hygiene (**F138, changed**) and CI coverage gaps (**F80, F135**).
10. **Comment and doc debt shrank but did not go.** Six "fix round" history
    comments survive (**F154, changed**); `document.rs:475` still carries the
    complexity claim (**F64**); a few misplaced docs remain (**F63**).

No new categories were introduced. Every finding fits the existing vocabulary.

---

## Architectural mental model

recon is a single-binary ratatui TUI and a headless batch filter, for reading
logs through stacks of regex filters.

**The model layer** is `filter/`:
- `mod.rs` holds `ActiveFilters` (now with `FilterId`-keyed `EnabledFlags`),
  the palette, and per-line verdicts.
- `sets.rs` holds scratch, file and built-in sets, listing, profiles, solo,
  reset (now rebuilding from the file, #348), and `is_unsaved`.
- `matcher.rs` holds the scan-side `RegexSet` and masks; `prefilter.rs` skips
  lines no filter can match; `advanced.rs` wraps Oniguruma; `reference.rs`
  expands `${set:name}` pattern references, refusing `Referring` targets so no
  cycle can form.

`filtersets.rs` loads set files and is the one `toml_edit` write path, now with
canonicalise + permission-copy + fsync before the rename. `src/lines.rs` is
the new storage seam: a file's lines as one buffer, or — past `INDEX_BYTES` —
only start offsets with the text read back from an `Arc<File>` on demand
(#51), which is what finally caps memory for large files (F32 resolved).

**The view pipeline** is new (`src/views/`, ADR 0007): a `Job` is
(file, view, extent), run off the main thread on a `Pool` of `cores − 2`
workers with a shared stamp-keyed `Cache` (256 MiB LRU). `View` covers Raw,
Table (CSV), Hex, Image and Command; a command view's output spools to a
private file and is followed as it comes (`spool.rs`), so a long or huge
command streams instead of blocking. `pack.rs` lets a set file carry commands
and views; `command.rs` runs the argv without a shell.

**Batch mode** (`src/batch.rs`, replacing `headless.rs`) composes the same
pieces with no terminal: inputs from PATH, `--files-from` or stdin (`-`),
output streamed as made, `--view`/`--raw`/`--fail-fast`, and the same `Exit`
shape the TUI returns. `main.rs` decides TUI vs batch from `--batch` and
whether stdin is a terminal — the F96 stdin-eats-your-loop bug is designed
out.

**The app layer** is `src/app/`: `App` now composes an `AppState` enum
(`Finishing`, `Writing`, …) with named work slots instead of one flat bag of
interaction state (F117's shape, though the field count is still high).
Rendering is in `app/render/`, status lines in `app/render/status.rs`, and
about 40 test modules in `app/tests/` (the 3,168-line filter-editor test file
is now a `filter_editor/` directory).

**The keymap** resolves through `keymap::DEFAULT` + `[keymap]` into an
`ActionId`, parsed once by `keymap/label.rs` into `Chord`s; `keymap/check.rs`
runs the consistency and eviction check over chords, not label text.
`FileView` now takes `perform(ActionId)` like the other panes (F116).

**Async parts:** the scanner thread (now resumable from `scanned_to`, and
UTF-16-aware), the `recon-stamps` poll thread, the view `Pool`, the spool
copy/holder threads, the editor and clipboard children, and the Foundation
Models worker. `program_status.rs` reports state to Rex/iTerm2 over OSC
(ADR 0022).

The README (208 KB) was rewritten this cycle: the Features list names the new
surface, the Development counts are gone in favour of "run `cargo test`", and
a test compares the Usage block byte-for-byte against `--help`.

---

## Findings

Severity is maintenance impact, except for `IDIOM`, which has a Medium floor.
Category values come from the Phase 2 vocabulary.

| ID | Category | File:Line | Severity | Effort | Description | Recommendation |
|---|---|---|---|---|---|---|
| F1–F88 | — | — | RESOLVED | — | Closed in earlier runs. See the runs' commits. | — |
| F32, F33, F44, F54, F58, F59, F60, F61, F84, F89–F102, F104, F108–F110, F113, F114, F116, F120–F129, F131, F136, F137, F140–F142, F144–F148, F151, F152, plus F103, F118, F153 (corrected after the `/make-issues` pass) | — | — | RESOLVED | — | Checked in the code at `463ad19`. The three corrected ones: F103 closed by PR #421 (one regex pass per pattern, hash dedup; #360), F118 closed by #455 (the preview runs on the view pipeline; #375 measures the remaining explorer read as acceptable), F153 closed by PR #425 (the `#[arg(skip)]` bag fields are gone; `Config` holds resolved settings; #409). A second correction (same session, from the `/fix-order` pass): **F111 is NOT resolved** — the `RecordingClipboard`/`RecordingLauncher` doubles exist, but `App::new` still sets `save_path: filtersets::path()` and installs the real clipboard and launcher (`src/app/mod.rs:544`), so #368 stays open; F110 (clean env in the config tests) is resolved on its own. A third correction (from `/issue-triage --verify 342 388`): **F46 is NOT resolved** — the test checks action *names* in both directions, but never that a KEYMAP row's key *labels* exist in `DEFAULT`; adding `Ctrl-x` to the `global.quit` row passes the suite at `463ad19` (verified empirically, comment on #342). #342 stays open. Notes on the ones that mattered most: F32 (`src/lines.rs` index for large files, #51; the 4× UTF-16 peak is gone with the buffer redesign). F44 (`FilterId` at `src/filter/mod.rs:454`, `EnabledFlags` a `HashMap<FilterId, bool>` at `:646` — the structural fix, not just F89's local one). F89–F102 all fixed, incl. F94/F95 via `app/finish.rs:145-157` (#351/#352), F96 via batch mode (`main.rs:72-84`), F97 (canonicalize + permissions + `sync_all`, `app/filters.rs:706-733`), F98 (`5d9f882`), F100 (`scan.rs:566-583` sniffs UTF-16), F101 (resume from `scanned_to`, `scan.rs:79-98`). F114 (`keymap/label.rs`, one parse into `Chord`, F-keys kept, printable-only ranges #262). F125 (`Ctrl-c` → `GlobalInterrupt`, `keymap/mod.rs:516`). F144 (`reset` rebuilds from the file, `sets.rs:874-902`, #348). F148 (`syntax` private; `lib.rs` exports only `App` and `Config`). F145 (`463ad19`). F147 (`Kind::Broken`). F60's editor comment now matches the code (`editor.rs:663`). | — |
| F31 | Performance & resource hygiene | `src/widgets/fileview.rs:1098-1130` | Low | S | **Carried (#98).** `apply_pending_scroll` still renders the textarea into a scratch `Buffer` on every rebuild to read `cursor()`/`scroll_top()`. | Take the cursor and scroll state from the widget's own accessors, or keep a cached cursor row updated on edit, instead of a throwaway render. |
| F48 | Test debt / Consistency rot | `src/config.rs:2087`, `src/editor.rs:934` | Medium | S | **CHANGED.** The `fixtures.rs` registry now covers lib, app, explorer and fileview, but `CONFIG_FIXTURE_NAMES` and `EDITOR_FIXTURE_NAMES` survive as local case-sensitive mutexes — the `#69` flake shape. | Send config and editor fixtures through `fixtures::fixture_file`/`fixture_dir` and delete both local registries, as the last run recommended. |
| F63 | Documentation drift | `src/widgets/explorer.rs:19-25`, `src/widgets/fileview.rs`, `src/filter/mod.rs` | Low | S | **Carried (#179), partly fixed.** Several misplaced `///` sites were rewritten, but history-shaped docs survive (explorer's "used to hard-code index 0" story on a const) and the audit did not re-verify every original site this run. | Do one pass over the sites the third run listed, and move history prose to commit messages (see F154). |
| F64 | Documentation drift | `src/document.rs:475` | Low | S | **Carried (#180).** "`evaluate` is O(lines × filters)" — `evaluate` now routes through `judge` with the effective-filter sort done once (`33219e0`) and a prefilter, so the claim is stale in the other direction: it understates what one pass costs and overstates the per-line filter walk. | Restate as "one pass, one `RegexSet` query per line, plus the grammar pass only when a code filter is on". Re-check the other two sites (#180). |
| F72 | Error handling & observability | `src/app/scanning.rs:188-197`, `:272` | Low | S | **Carried.** The `Disconnected` arm still cannot be reached in production (`Scanner` holds the `Sender`); the comment now says so honestly, but the arm remains dead code that tests exercise artificially. | Delete the arm, or make the channel handle droppable so the arm means something. |
| F78 | Architectural decay | `src/widgets/fileview.rs:286-415` | Low | M | **Carried (#195).** The directory-listing model and renderer are still inside `fileview.rs` (`showing_directory`, the look-ahead path), importing the explorer's entry type. It is also the site of the now-fixed F92. | Merge the listing model and renderer into `widgets/listing.rs` as part of F115's split. |
| F80 | Dependency & config debt | `.github/workflows/ci.yml`, `src/config.rs` (syntect `dump-load`) | Low | S | **Carried (#197).** CI still runs no `cargo audit`; the `#[ignore]` real-process editor test still never runs; the syntect comment still does not name `dump-load` as the `bincode` (RUSTSEC-2025-0141) source. Neither audit tool is installed on the dev machine either, so the advisory has not been re-checked this run. | Add `cargo audit` to CI (it needs no secrets) and one comment line about `dump-load`. |
| F87 | Performance & resource hygiene | `src/widgets/filterlist.rs:394-402`, `:573` | Low | S | **Carried (#204).** `preferred_width` and `render` each rebuild every row's text (`texts`), several times per frame while dragging the pane divider. | Cache the row texts per filter-list revision, as the view cache does for file contents. |
| F105 | Correctness & memory safety / UX & CLI ergonomics | `src/generate.rs:501-530`, `:556-600` | Low (was Medium) | S | **CHANGED.** `parse_answer` now strips markdown emphasis from keys, unquotes backtick/quoted values, and errors when no pattern is present. What remains: with no must-match and no must-not mark, `verify` still returns `Ok` for any pattern that compiles, including one that matches zero lines — and an unlabelled "Sure, here is the pattern:" line is still taken as the pattern. | When no marks exist, sample the file (the editor already has `sample()`) and reject a pattern that matches none of it, feeding that back as a retry reason. Skip unlabelled lines that end in `:`. |
| F106 | Correctness & memory safety / UX & CLI ergonomics | `src/keymap/check.rs`, `src/keymap/mod.rs:78-83` | Medium | S | **Carried, needs re-check.** The keymap fell through by design ("a key it does not bind is tried as a `Prompt` editing key, and then typed" for the filter editor), which may defuse the original prompt-typing case, but `check.rs` still has no implicit claim of unmodified printables for `Scope::Prompt`, and no test was found that rebinds a prompt action to a printable key. | Write the test first: bind `prompt.history.prev` to `k`, then assert `k` is still typeable in a pattern. If the fall-through covers it, close with the test; if not, add the implicit claim. |
| F107 | UX & CLI ergonomics | `src/keymap/label.rs:95-112`, `README.md:801` | Medium | S | **CHANGED.** Ranges now require printable ends (#262) and the parser maps crossterm's named keys, so the ad-hoc expansion bugs of F114's era are gone. What remains: nothing refuses chords a legacy-mode terminal cannot send (`Ctrl-i` arrives as Tab, `Ctrl-m` as Enter), and README:801 still teaches the `Ctrl-1-9` shape the last run flagged. | Decide whether the grammar refuses the ambiguous chords (it now has the typed `Chord` to do it on), or document the legacy caveat once. Change the README example. |
| F112 | Test debt | `src/widgets/explorer.rs:3253-3267` | Medium | S | **Carried.** `title_shows_the_current_directory` still renders at 120 columns and asserts the *whole* absolute directory is on the title row; under a long worktree path the title shortens and a correct build fails. This is the known flake, third run running. | Size the area to the path width, or assert the shortened tail that is specified to stay. |
| F115 | Architectural decay | `src/widgets/fileview.rs` (4,242 lines) | Medium | M | **Carried, and grew.** The file gained the view-pipeline and picture work this cycle and is now the second-largest file, with window maths, file I/O, the directory renderer, syntax/selection painting, key decoding and ~2,500 lines of inline tests in one file. | Do the split the last run scoped: tests to `fileview/tests.rs`, window maths to `fileview/window.rs`, listing to `widgets/listing.rs` (closes F78). No logic change. |
| F117 | Architectural decay | `src/app/mod.rs:71+` | Low (was Medium) | M | **CHANGED.** `App` was restructured: an `AppState` enum and named work slots (`finishing`, `finished`, `writing`) replace the flat bag, and the mouse/scan groups moved to their topic files. The struct still declares on the order of 80 fields, but they are now mostly per-topic state with owners. | Downgraded. If it grows again, keep extracting per-topic structs rather than adding to `App` directly. |
| F119 | Performance & resource hygiene | `src/widgets/fileview.rs:1424-1465` | Medium | S | **CHANGED.** `apply_syntax` still walks buffer rows from 0, not viewport-first, so the 4,096-line `SYNTAX_BUDGET` can be spent above the screen after `G` in hide mode. The "asked for again next frame" comment implies a redraw is now scheduled for unbuilt rows — that half looks addressed, the ordering does not. | Walk the viewport rows first, then the slack. |
| F130 | Error handling & observability | `src/generate.rs:291` | Low | S | **Carried.** The Foundation Models worker still uses `std::thread::spawn`, which panics (taking down the TUI) if the OS refuses a thread — the class F72 fixed for the scanner. | Use `thread::Builder::spawn` and map the error to `Err`. |
| F132 | Security hygiene | `src/generate.rs:598-616` (`section`) | Low | S | **Carried.** Log lines still enter the model prompt raw under headings, so a log line `Request: …` is indistinguishable from the user's own. `parse_answer`'s unquoting does not help here. | Quote each untrusted line or fence the sections, and say in `INSTRUCTIONS` that quoted lines are data. |
| F133 | Correctness & memory safety | `src/app/filter_editor.rs:427-445`, `:882-900` | Low | S | **CHANGED.** `Asking` now keeps the sent prompt and the rejected patterns, and `set_mark` refuses a multi-line mark with the offending line named (that is also F102's fix). The remaining half — a pattern typed while a reply is in flight being replaced without a version — was not re-verified this run. | Re-check the replace-without-`keep_version` path at the reply site; add the empty-file `+` test if it is still open. |
| F134 | Test debt | `src/app/tests/mouse.rs`, `src/app/tests/filter_editor/` | Low | S | **CHANGED.** The 3,168-line filter-editor test file is now a `filter_editor/` directory, and the palette and views tests have their own files. The double-click tests' reliance on two real `Instant::now()` calls, and any remaining tautological assertions, were not re-verified. | Re-run the last run's list against the new layout; inject the click clock where it is still real-time. |
| F135 | Dependency & config debt | `.github/workflows/ci.yml` | Low | S | **Carried.** CI still never compiles `--features foundation-models` and still runs without `--locked`. | Add the feature clippy on the macOS job and `--locked` to build and test steps. |
| F138 | Test debt | `src/app/tests/mod.rs`, `src/app/tests/filter_editor/mod.rs` | Low | S | **CHANGED.** Helper duplication was reduced (one `app_with_two_filters`, `drawn`/`rendered_in` helpers exist) and the editor tests moved to a directory. The tautological sort test and the misplaced profile-picker tests were not re-verified. | Spot-check the remaining sites from the third run's list; delete what the split already fixed. |
| F139 | UX & CLI ergonomics | `src/filter/matcher.rs:477-490` | Low | S | **Carried.** The 128-pattern limit still counts the built-in set's slots and disabled filters; the message now says why (#306), but a user with 118 numbered filters still hits the wall before 128 of their own. | Report the user-written count, or leave `Definition` predicates out of the scan's `RegexSet`. |
| F143 | Consistency rot | `src/toml_fmt.rs:13-19`, `src/filtersets.rs:849` | Low | S | **Carried.** Two hand-written TOML quoters still coexist; `toml_string` still emits `'…'` for a value with a control character, which is invalid TOML. Latent today. | Have `toml_string` fall back to `toml_edit::value(v).to_string()`, or delete one. |
| F149 | UX & CLI ergonomics | `src/widgets/fileview.rs:412-415` | Low | S | **Carried, not re-verified.** `-` (hex) on a pane showing an error message: the `is_text`-style guards now exist (`:415` excludes listings and pictures), but no guard was found that refuses hex on an error pane. | Confirm with a test: open a missing file, press `-`; expect a refusal, not `[hex]` on the error. |
| F150 | Architectural decay | `src/widgets/picker.rs:107-122`, `src/widgets/setpicker.rs` | Low | S | **CHANGED.** The profile picker gained scrolling (`top` + `keep_in_view`, picker.rs:174), fixing F146's bug. But the pickers still hand-roll `selected ± 1` instead of taking a `ListMotion`, and `wrap_find` was never added to `listmotion.rs`. | Give both pickers a `ListMotion` and share `MATCH_STYLE`, as the last run scoped. |
| F154 | Documentation drift | `src/app/selection.rs:239`, and 5 more "fix round"/history comments | Low | S | **CHANGED.** About 26 revision-history comments were pruned; six survive (grep for "fix round"/"earlier version"). `check.rs`'s comment share is lower but its rules still hide under history. | Delete the remaining six; keep the current rule and its reason. |
| F155 | Error handling & observability | `src/views/pool.rs:158-166` | Low | S | **NEW.** `Pool::start` maps a failed `thread::Builder::spawn` to `log::warn!` and carries on. If every worker fails to spawn (thread exhaustion), the pool holds jobs forever: `submit`'s request for the file on screen is never answered, the view never loads, and nothing on screen says why — the only trace is one line in the log. The scan thread already learned this lesson (`scan_caught`); the view pool did not. | Count successful spawns; when zero, fall back to running the job on the calling thread (the `Immediate` shape already exists for tests) or surface a status-line error. At minimum, make the warn a user-visible status once. |

---

## Top 5 — if you fix nothing else, fix these

### 1. F115 + F78: split `fileview.rs` before it splits itself

The file grew 168 lines while gaining the pipeline and picture work. The
split is mechanical and the tests already pass as a set:

```text
src/widgets/fileview.rs (4,242)
  → src/widgets/fileview.rs          window maths + FileView (public face)
  → src/widgets/fileview/window.rs   window_for, window_holds, scroll margins
  → src/widgets/listing.rs           directory model + renderer (closes F78)
  → src/widgets/fileview/tests.rs    the ~2,500 test lines, as app/tests does
```

No logic change; `cargo clippy -D warnings` and the suite are the gate. Do
this before the next feature lands in the view, not after.

### 2. F112 + F134: retire the known flakes before they mask a real failure

Three runs in a row have carried the same worktree-length flake. It is a
five-line fix:

```rust
// src/widgets/explorer.rs:3253
let path = explorer.dir.display().to_string();
let area = Rect::new(0, 0, u16::try_from(path.len()).unwrap_or(120) + 8, 10);
// or assert the tail that is specified to survive shortening:
assert!(title.ends_with("test-fixtures/title_dir"));
```

Then re-walk the third run's F134 list against the new `app/tests/` layout
and inject the double-click clock. A suite with 2,841 tests and two known
liars teaches everyone to re-run instead of reading.

### 3. F106: settle the printable-key question with a test

Three runs have carried this without a verdict. Write the test first:

```rust
// a keymap that binds a prompt action to a printable key
let keymap = Keymap::with_overlays(&[
    (Scope::Prompt, "k", ActionId::PromptHistoryPrev),
]);
// then: open a prompt, press `k`, and assert `k` reaches the field —
// or that the binding was refused at load, with a message saying why.
```

If the filter-editor/prompt fall-through ("a key it does not bind is tried as
a `Prompt` editing key, and then typed", `keymap/mod.rs:78-83`) already
covers it, the test closes #363 as a documented decision. If not, add the
implicit printable claim to `check.rs`. Either way the question stops being
open.

### 4. F119: colour the viewport before the slack

```rust
// src/widgets/fileview.rs — apply_syntax
// Two passes instead of one: first the rows the screen shows
// (window_start..window_start + height), then the rest of the
// buffer with whatever budget is left. The syntax_rows cache
// makes the second pass cheap once a row is built.
let order = viewport_rows(chain(slack_rows));
for row in order { /* the existing per-row body */ }
```

With the redraw for unbuilt rows already in place (the "asked for again next
frame" comment), this is the last piece that keeps a `G` in hide mode from
leaving the screen plain.

### 5. F80: put `cargo audit` in CI

One step in `.github/workflows/ci.yml`, no secrets needed:

```yaml
      - name: audit
        run: cargo install cargo-audit --locked && cargo audit
```

`bincode`/RUSTSEC-2025-0141 already walks in through `syntect/dump-load`; an
advisory nobody sees is an advisory nobody can triage. Add the comment line
naming `dump-load` as its source in the same PR.

---

## Quick wins

Low effort (S) × Medium or higher severity:

- [ ] F105: reject a generated pattern that matches none of a sample, when no marks exist
- [ ] F106: write the rebind-a-printable-key test; close or fix on its answer
- [ ] F107: refuse (or document) the legacy-unsendable chords; fix README:801
- [ ] F112: fix the worktree-length title flake
- [ ] F119: colour the viewport rows before the slack
- [ ] F48: retire the last two local fixture registries
- [ ] F143: one TOML quoter
- [ ] F155: fall back to an inline runner when no view worker spawns
- [ ] F80: add `cargo audit` to CI; note `dump-load` as the advisory source

---

## Things that look bad but are actually fine

- **`Expander` expansion is single-level.** A `${a}` whose target itself
  contains `${b}` expands to text containing `${b}`, which then compiles as
  literal characters. But `expander()` marks every `Referring` target
  `Broken::HasReferences` (`src/filter/reference.rs:432-434`), so a chain or
  cycle can never form — the broken-reference message fires instead. No
  recursion guard is needed; adding one would be dead code.
- **`Pool` workers are not joined on `Drop`.** `pool.rs:230-236` sets
  `stopped` and notifies; a busy worker finishes its read and exits. For a
  process that is exiting anyway, joining would only add a shutdown stall.
  The `NoExecutor` default exists so a `#[derive(Default)]` `App` cannot read
  files on the main thread by accident — it is documented at the type.
- **The 256 MiB view cache (`views/cache.rs:19`).** Large, but it is an LRU
  with a byte limit, entries expire on stamp, and images and text share the
  budget. It is a deliberate trade for `,`/`.` instant navigation (#455,
  #659). Raised as Open question 1, not a finding.
- **`App` still declares ~80 fields.** After the `AppState` restructure
  they are per-topic state with owners in their topic files (F117 downgraded
  rather than carried at Medium).
- **`describe` follows symlinks with `fs::metadata`.** It costs a second stat
  per symlink row, but it is what distinguishes `Kind::Broken` from a plain
  file and gets the target's size right (F147's fix). The cost only matters
  at F118's uncapped listing.
- **`#[allow(dead_code)]` on `Scope::Help`.** It exists so the discriminant
  order matches dispatch precedence, and a named test
  (`the_modal_scopes_come_before_the_pane`) asserts that order. The allow is
  the honest spelling.
- **Command views run argv without a shell** (`views/command.rs:4`). A set
  file can make recon run any program, but a set file is already user-editable
  config that recon *reads and follows* by design (ADR 0018/0021); a shell
  would widen, not narrow, the trust surface. The spool's timeout and stop
  path bound the runaway case.
- **`batch.rs` at 2,527 lines.** A third of it is tests, and it replaced a
  module plus a set of ad-hoc emit paths with one `Exit` shape shared with
  the TUI. Not a god file yet; revisit if `--view`/`--raw` grow.

---

## Open questions for the maintainer

1. **View cache limit.** 256 MiB per process is generous for a terminal log
   viewer and there is no config knob or env override. Deliberate for the
   dev machine, or should it scale with available memory / become
   `[view] cache_mb`?
2. **F106:** did the filter-editor/prompt key fall-through ("a key it does
   not bind is tried as a `Prompt` editing key, and then typed") replace the
   implicit-printable-claim idea, or is `check.rs` still expected to refuse
   such bindings?
3. **F119:** is the redraw for budget-refused rows actually scheduled now
   (the comment says "asked for again next frame")? If yes, F119 narrows to
   the viewport-first ordering alone.
4. **F91's later half:** writing one file-set filter back through `toml_edit`
   is still not built — `is_unsaved`/`unsaved_sets` warn, and `R` (#348)
   recovers. Is the write-back in scope for 1.0, or is warn-and-rebuild the
   answer?
5. **Audit tooling:** `cargo audit` and `cargo machete` are not installed on
   the dev machine, and CI runs neither (F80/F135). Install locally and add
   the CI step, or accept the gap deliberately?
6. **Carried third-run questions still unanswered here:** the `RECON_WARNINGS=0`
   refusal (old Q12), Esc-still-saves in the consolidation step (old Q9),
   and whether `S` should warn when examples hold tokens/IPs (old Q10).
   Questions 1, 2, 3 and 11 from the third run were answered by #349, batch
   mode, #351/#352 and #348 respectively.

---

Next: `/make-issues` to file the Medium+ findings as GitHub issues (`--all`
to include Low).