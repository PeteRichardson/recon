//! The directory explorer pane: the `Explorer` widget.

use super::listmotion::ListMotion;
use crate::document::Mode;
use crate::filetype::{ICON_COLUMNS, Icon, Icons};
use crate::filter::Background;
use crate::widgets::Action;
#[cfg(test)]
use crossterm::event::KeyCode;
use ratatui::prelude::{Buffer, Color, Modifier, Rect, Style, Widget};
use ratatui::text::{Line, Span};
use ratatui::widgets::{List, ListItem, StatefulWidget};
use regex::Regex;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use unicode_width::UnicodeWidthStr;

/// The entry that climbs to the parent directory.
pub(crate) const PARENT: &str = "..";

/// Where the cursor lands after the listing is rebuilt.
///
/// `set_dir` used to hard-code index 0 — `..`, the way back *out* — which is
/// rarely what was wanted. Every caller now says what it is looking for.
enum Select {
    /// The first entry after `..`, falling back to `..` in a directory that
    /// has nothing else.
    ///
    /// Deliberately the first entry of *any* kind, not the first file.
    /// Skipping over directories to find a file would land the cursor
    /// somewhere different in every directory, depending on where its files
    /// happen to sort; a directory of twenty folders and one file would put
    /// it near the bottom. Starting at the top every time lets the
    /// alphabetical order do the work.
    First,
    /// A named entry, falling back to `First` when it is not there — the
    /// file was deleted, or the climb reached the filesystem root.
    ///
    /// The name as the OS gives it, for the same reason `Entry::name` is —
    /// climbing out of a directory whose name is not valid UTF-8 has to match
    /// that directory in the parent's listing, and a lossy name matches
    /// nothing.
    Named(OsString),
}

/// Applied to entries matching the current search pattern.
///
/// Outranks the kind styles below. A search hit is the transient, task-driven
/// signal, and an entry's kind is still carried by its trailing `/` and its
/// bold — so letting the match win costs nothing that was not said twice over.
/// Columns of chrome around the listing. There is no selection marker to
/// reserve room for since #15 removed it (see #19 for its return).
const BORDERS: usize = 2;

const MATCH_STYLE: Style = Style::new().fg(Color::Yellow);

/// Directories: bright blue and bold, and `rebuild_list` adds a trailing `/`.
///
/// Three cues for one fact, deliberately. Navigating is a fast scanning task,
/// and the colour is caught first, the bold survives a theme with weak colour
/// contrast, and the slash survives no colour at all.
///
/// *Bright* blue rather than plain `Blue`, which is the classic
/// unreadable-on-a-dark-background case.
const DIR_STYLE: Style = Style::new()
    .fg(Color::LightBlue)
    .add_modifier(Modifier::BOLD);

/// Files with the executable bit set, following `yazi`'s palette.
///
/// This reports the file's *mode*, not whether it can be viewed — plenty of
/// executable scripts are perfectly readable text. Previewability is answered
/// by the view pane, which reads the actual bytes; a heuristic cue here could
/// only disagree with it.
const EXEC_STYLE: Style = Style::new().fg(Color::Green);

// The `..` row is chrome, not content, and takes the dim style — the same
// grey that already says "not what you are looking for" on unmatched lines
// and on disabled filters, rather than a second shade that would drift from
// it. Which grey that is follows the background (#231), so it is read from
// `Explorer::background` rather than held as a constant.
//
// `..` *is* a directory, and drawing it as one is defensible; but it is the
// single row in every listing that is never the thing being looked for, and
// bright blue and bold made it the loudest row on screen. Dimming leaves it
// discoverable — it is still the only visible way up, and still the escape
// hatch from a directory that would otherwise render as an empty box — while
// letting the eye skip it.

/// What an entry is, which is all the palette encodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Dir,
    Executable,
    Plain,
    /// A FIFO, socket or device (#221): listed, since it is there, but not a
    /// file with an end to read to — `File::open` on a FIFO blocks until a
    /// writer appears, which would hang the scanner, a preview and a
    /// batch run alike. Nothing that reads is ever handed one: `files`,
    /// `listed_files` and `batch::path_inputs` all skip it, and the readers
    /// refuse one named directly. Drawn dimmed, like `..`: present, not
    /// content.
    Special,
    /// A symlink whose target is gone (#404) — the follow `fs::metadata` fails
    /// `ENOENT`, the one follow failure that actually speaks about the target.
    /// The `lstat` still succeeds, so what was being reported for such a row was
    /// the link's own `0777` mode and the byte length of its *text*, and the
    /// path still went to the scanner and `--emit files`, each of which then
    /// failed on open.
    ///
    /// Listed, since the link is there, but dimmed like `Special` and with no
    /// size, and `l`, `Enter` and a click all do nothing. Nothing is hidden
    /// by that: the moment the cursor reaches the row the preview names the
    /// target it cannot find (`views::read::broken_link`), so the key would
    /// only repeat what is already on screen.
    ///
    /// A link that fails to resolve for any other reason — `EACCES` through a
    /// directory above it, a stale NFS handle, a cycle — is not broken. Those
    /// errors are about the path, not the target, so such a row stays `Plain`
    /// and the reader still names the error; only its size goes blank, since the
    /// link text's length was never an answer either.
    Broken,
    /// The `..` row. A directory, but never one you are looking *for*, so
    /// [`Entry::style`] draws it in the background's dim style, as chrome.
    ///
    /// Its own variant rather than a `name == PARENT` test inside `style()`,
    /// because a real directory genuinely called `..` cannot exist, and every
    /// place that cares about the distinction (`style`, `display`,
    /// `activate_selection`) then asks the same question the same way.
    Parent,
}

impl Kind {
    /// Whether an entry of this kind is a file something may read to its
    /// end — what the scanner, `--emit files` and a batch `PATH`
    /// directory hand on. Directories are listings, not files; `Special`
    /// has no end to read to; `Broken` has nothing behind it at all.
    pub(crate) fn is_readable(self) -> bool {
        matches!(self, Self::Plain | Self::Executable)
    }
}

/// Whether a file would show a line under the active filters — the answer the
/// explorer is *told*, never one it works out (#119).
///
/// `Yes` carries a ready style: the colour of the filter that selected the
/// file, decided by `App`, which is the only thing that can see the filters.
/// The explorer needs to know nothing about filters to draw it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Match {
    /// Not yet scanned, or the feature is off. Drawn plain, never hidden:
    /// you do not hide what you have not read.
    #[default]
    Unknown,
    /// The file opens in a command view, whose lines the scan does not read
    /// (ADR 0006): only the view can answer, when it opens. Drawn and kept
    /// as `Unknown` is, but never "not scanned yet": no scan will come.
    InView,
    No,
    Yes(Style),
}

impl Match {
    /// Whether the file matches the filters.
    pub(crate) fn is_yes(self) -> bool {
        matches!(self, Self::Yes(_))
    }
}

/// One row of the listing: its name, and what it is.
///
/// `name` stays exactly as it is on disk — the trailing `/` on a directory is
/// added when the row is drawn, never stored. Otherwise `selected_path` would
/// have to strip it back off, and a search for `dir$` would fail to match the
/// directory it names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    /// The name as the OS gives it, not as Rust would like it to be.
    ///
    /// An `OsString` rather than a `String` because on Unix a filename is
    /// bytes, and not necessarily UTF-8. Storing the lossy conversion turned
    /// every invalid byte into U+FFFD, and `selected_path` then joined *that*
    /// back onto the directory — producing a path that does not exist, so
    /// previewing, loading and opening in an editor all silently addressed
    /// nothing while the file sat listed in the pane beside them.
    ///
    /// The lossy conversion happens once, in `display()`, where a replacement
    /// character is the correct and harmless answer.
    pub(crate) name: OsString,
    pub(crate) kind: Kind,
    /// Bytes, for a file. `None` for a directory — a `stat` there reports the
    /// size of the directory *file*, not of what is in it, so showing it
    /// beside real file sizes would be a wrong answer rather than a blank.
    /// Also `None` when the entry could not be stat'd at all, and for a link
    /// that does not resolve: `lstat` there reports the length of the *link
    /// text*, which is the size of nothing the reader can reach.
    pub(crate) size: Option<u64>,
    /// Last modification time, or `None` when the entry could not be stat'd.
    ///
    /// Kept as a `SystemTime` rather than a formatted string: formatting is a
    /// rendering decision (and a width-dependent one), and doing it here would
    /// bake a format into the listing every consumer then has to live with.
    pub(crate) modified: Option<std::time::SystemTime>,
    /// See [`Match`]. Always `Unknown` for a directory and for `..`.
    pub(crate) matched: Match,
}

/// One row of the listing as `--emit files` sees it (#143).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ListedFile {
    /// Absolute.
    pub(crate) path: PathBuf,
    /// `Some(true)` for a `Yes` answer, `Some(false)` for `No`, `None` while
    /// unscanned — which hide mode keeps, since it might still match.
    pub(crate) matched: Option<bool>,
}

impl Entry {
    /// `dim` is the background's dim style, which `..`, a special entry and
    /// a broken link wear: rows that are chrome or dead ends, not places to
    /// go.
    pub(crate) fn style(&self, dim: Style) -> Style {
        match self.kind {
            Kind::Dir => DIR_STYLE,
            Kind::Executable => EXEC_STYLE,
            Kind::Parent | Kind::Special | Kind::Broken => dim,
            // The common case pays for no colour. With directories and
            // executables marked, a plain row is unambiguous by absence, and
            // the terminal's own theme governs the rows there are most of.
            Kind::Plain => Style::new(),
        }
    }

    /// The row as drawn: directories wear a trailing `/`, as `ls -F` does.
    ///
    /// `..` included. The slash is a type marker rather than emphasis — `../`
    /// is what every other tool writes — and it is the one cue that survives a
    /// terminal with no colour at all, which is exactly the case where the
    /// dimming says nothing.
    ///
    /// The one place the name is converted lossily. A name that is not valid
    /// UTF-8 cannot be drawn as it is, and U+FFFD is what every other tool
    /// shows for it — but nothing that has to *find* the file again reads this.
    pub(crate) fn display(&self) -> String {
        let name = self.name.to_string_lossy();
        match self.kind {
            Kind::Dir | Kind::Parent => format!("{name}/"),
            _ => name.into_owned(),
        }
    }

    /// The name a search pattern is matched against.
    ///
    /// Lossy like `display()`, but without the trailing `/`: the slash is a
    /// drawing decision, and a search for `dir$` has to match the directory it
    /// names. A name that is not valid UTF-8 is matched on its U+FFFD form —
    /// that is what the pane shows, and so what a user can write a pattern
    /// against.
    fn matchable(&self) -> std::borrow::Cow<'_, str> {
        self.name.to_string_lossy()
    }
}

#[derive(Debug, Default)]
pub(crate) struct Explorer<'a> {
    /// Directory currently being listed.
    dir: PathBuf,
    /// `PARENT` followed by the sorted contents of `dir`.
    ///
    /// Private because `entries[0]` must be the `..` row — `index_of` and
    /// `activate_selection` both depend on it — and because `entry_list` must stay
    /// in step with this, which only `rebuild_list` keeps true (#81).
    entries: Vec<Entry>,
    entry_list: List<'a>,
    /// The cursor over `visible`, and the page size (#194).
    list: ListMotion,
    active: bool,
    /// Terminal columns the widest row needs, measured when the listing is
    /// built rather than on every frame.
    ///
    /// `preferred_width` used to call `Entry::display()` for every entry to
    /// find the longest — a heap allocation per entry, at 60 Hz, purely to
    /// re-measure something that can only change when `entries` does (#84).
    /// Kept in step by `rebuild_list`, which is the one place the drawn rows
    /// are built, so this cannot go stale even by a path `set_dir` never takes.
    widest: usize,
    /// Current search pattern, matched against entry names.
    matcher: Option<Regex>,
    /// Direction the search was started in, so `n` repeats and `N` reverses.
    search_reverse: bool,
    /// Which grey dims a `No` row, `..` and a special entry (#231). Pushed
    /// in by `App` once at startup; dark until then, like everything else.
    background: Background,
    /// Whether rows answered `Match::No` are dimmed or removed. Pushed in by
    /// `App` so it is always the file view's mode too: one key, one meaning,
    /// both panes (#119).
    mode: Mode,
    /// Indices into `entries` of the rows currently listed, in order — the
    /// model `Document` uses for lines. `visible[0]` is always `..`, and
    /// `state.selected()` indexes *this*, not `entries`.
    visible: Vec<usize>,
    /// The files in follow mode, by absolute path (#493). Each one listed
    /// here wears `FOLLOW_MARK`, so the others can be found.
    followed: std::collections::HashSet<PathBuf>,
    /// Whether rows lead with a filetype icon, and in which colours (#512).
    /// Pushed in by `App` once at startup, as `background` is.
    icons: Icons,
    /// Each entry's icon, by index into `entries`: looked up when the
    /// directory is read, not on every rebuild a search keystroke makes.
    icon_marks: Vec<Option<Icon>>,
    /// A folder listed in an order of its own, not sorted: the links of a
    /// `--files-from` list, in the list's order (#519). Each name's place.
    order: Option<(PathBuf, std::collections::HashMap<OsString, usize>)>,
}

/// After the name of a file in follow mode (#493).
pub(crate) const FOLLOW_MARK: &str = " ↓";

impl Explorer<'_> {
    /// Open the pane on `path`, which may name either a file or a directory.
    ///
    /// A directory is listed itself, with the cursor on its first entry. A
    /// file has its parent listed, with the cursor on the file — which is
    /// already open in the view, so starting on `..` was strictly less
    /// useful.
    pub(crate) fn new(path: String) -> Self {
        let mut explorer = Self::default();
        let (dir, select) = locate(Path::new(&path));
        explorer.set_dir(dir, select);
        explorer
    }

    /// Re-list the pane at `dir`, selecting its first entry.
    ///
    /// The path is absolutised and its `.` / `..` segments collapsed, so that
    /// walking into a directory and back out again lands on the original path
    /// rather than accumulating `src/..` segments.
    ///
    /// This used to be `fs::canonicalize`, which did the same two jobs and a
    /// third nobody asked for: it resolved symlinks (#78). `editor::project_root`
    /// and `App::open_in_editor` both deliberately do not, and both say so at
    /// length — so descending into a symlinked directory left the explorer
    /// showing one path and `o` opening another. `lexical_absolute` is now the
    /// single rule all three share; see its doc comment for why the collapse is
    /// lexical rather than filesystem-truthful.
    ///
    /// Unlike canonicalization this cannot fail on a path that does not exist,
    /// so a bad path now lists empty at the path the user actually named,
    /// rather than at whatever the unresolved fallback happened to be.
    fn set_dir(&mut self, dir: PathBuf, select: Select) {
        let dir = crate::path::lexical_absolute(&dir);
        if dir != self.dir {
            log::debug!("navigation: directory {}", dir.display());
        }
        self.dir = dir;
        self.entries = read_dir_entries(&self.dir);
        if let Some((dir, places)) = &self.order
            && *dir == self.dir
        {
            // `..` stays first. A name the order does not know goes last,
            // in the sorted order it was read in.
            self.entries[1..]
                .sort_by_cached_key(|entry| places.get(&entry.name).copied().unwrap_or(usize::MAX));
        }
        self.mark_icons();
        // Fresh entries are all `Unknown`, so every row is visible whatever
        // the mode; `rebuild_visible` also rebuilds the drawn list. The
        // selection is chosen below, so whether it moved means nothing here.
        self.rebuild_visible();
        self.list.reset();
        self.select_entry(self.index_of(&select));
    }

    /// Resolve a `Select` against the listing just built.
    ///
    /// `..` is always entry 0, so "the first entry" is index 1 — and index 0
    /// only when there is nothing else, which is the empty-directory case.
    fn index_of(&self, select: &Select) -> usize {
        let first = usize::from(self.entries.len() > 1);
        match select {
            Select::Named(name) => self
                .entries
                .iter()
                .position(|entry| &entry.name == name)
                .unwrap_or(first),
            Select::First => first,
        }
    }

    /// Climb to the parent directory, landing on the directory just left.
    ///
    /// Reads the name to select from `self.dir` *before* moving, which is why
    /// this needs no bookkeeping: the directory being left is the one whose
    /// listing is on screen. (Remembering the cursor in every directory ever
    /// visited, as ranger does, would need a map; this case is free.)
    ///
    /// `None` at the filesystem root, where there is no parent to climb to
    /// and the pane stays exactly as it was.
    fn go_to_parent(&mut self) -> Option<Action> {
        let leaving = self.dir.file_name()?.to_owned();
        let parent = self.dir.parent()?.to_path_buf();
        self.set_dir(parent, Select::Named(leaving));
        self.preview_selection()
    }

    /// Rebuild the rendered list, styling entries that match the search.
    ///
    /// The selection highlight is applied over the top of this at render time,
    /// so the current match still reads as selected.
    fn rebuild_list(&mut self) {
        let matcher = self.matcher.as_ref();
        // One pass builds the rows and measures them. `display()` allocates,
        // and this is the one place it has to — doing it again per frame in
        // `preferred_width` was #84.
        let mut widest = 0;
        let items: Vec<ListItem> = self
            .visible
            .iter()
            .map(|&index| (index, &self.entries[index]))
            .map(|(index, entry)| {
                let dim = self.background.dim_style();
                // `None` while nothing but the entry's kind styles the row:
                // only then does an icon wear a colour of its own.
                let decided = match matcher {
                    // Asked for by name: the search highlight outranks the answer.
                    Some(pattern) if pattern.is_match(&entry.matchable()) => Some(MATCH_STYLE),
                    _ => match entry.matched {
                        Match::Yes(style) => Some(style),
                        Match::No => Some(dim),
                        Match::Unknown | Match::InView => None,
                    },
                };
                let style = decided.unwrap_or_else(|| entry.style(dim));
                let mut text = entry.display();
                if !self.followed.is_empty() && self.followed.contains(&self.dir.join(&entry.name))
                {
                    text.push_str(FOLLOW_MARK);
                }
                let icon = self.icon_marks.get(index).copied().flatten();
                let prefix = if icon.is_some() { ICON_COLUMNS } else { 0 };
                widest = widest.max(prefix + UnicodeWidthStr::width(text.as_str()));
                let Some(icon) = icon else {
                    return ListItem::new(text).style(style);
                };
                let icon_style = match (decided, icon.colour) {
                    (None, Some(colour)) => style.fg(colour),
                    _ => style,
                };
                let line = Line::from(vec![
                    Span::styled(icon.glyph.to_string(), icon_style),
                    Span::raw(" "),
                    Span::raw(text),
                ]);
                ListItem::new(line).style(style)
            })
            .collect();
        self.widest = widest;
        self.entry_list = List::new(items);
    }

    /// Set a search over the entry names and step to its next match: what
    /// `/` then Enter did before the search moved as it was typed (#272).
    /// `App` now sets the search with `set_search` and moves with `hit_from`
    /// and `go_to_entry`; this stays as the shortest way for a test to set
    /// up a search in a direction and exercise the step `n`/`N` still take.
    ///
    /// The pattern is a regular expression, matching how the file view
    /// searches, so `^foo` anchors to the start of a name.
    #[cfg(test)]
    pub(crate) fn search(
        &mut self,
        pattern: &str,
        reverse: bool,
    ) -> Result<Option<Action>, regex::Error> {
        self.matcher = Some(Regex::new(pattern)?);
        self.search_reverse = reverse;
        self.rebuild_list();
        Ok(self.step_search(reverse))
    }

    /// Mark the files in follow mode (#493).
    pub(crate) fn set_followed(&mut self, followed: &std::collections::HashSet<PathBuf>) {
        followed.clone_into(&mut self.followed);
        self.rebuild_list();
    }

    /// Set the filename search, or clear it with `None`, without moving the
    /// selection: the names it matches are restyled, and that is all.
    ///
    /// This is the half of `search` that a `/` typed in the explorer wants
    /// on every keystroke (#272): the pattern is set so the matching names
    /// light up, and *where* to go is a separate question, answered by
    /// `hit_from` against the origin rather than by a step from wherever
    /// the last keystroke landed. Esc puts a previous search back through
    /// here too.
    ///
    /// The direction is forward. Every `/` is; a search set by this method
    /// is a typed one, or the restore of one.
    pub(crate) fn set_search(&mut self, matcher: Option<Regex>) {
        self.matcher = matcher;
        self.search_reverse = false;
        self.rebuild_list();
    }

    /// The filename search that is set, if any, for a prompt to keep and
    /// put back on Esc. A `Regex` clones cheaply: it is a handle.
    pub(crate) fn search_matcher(&self) -> Option<Regex> {
        self.matcher.clone()
    }

    /// Drop the filename search, restoring the plain listing styles.
    /// Reports whether there was one, so `Esc` can fall through to the live
    /// search when there was not.
    pub(crate) fn clear_search(&mut self) -> bool {
        if self.matcher.take().is_none() {
            return false;
        }
        self.rebuild_list();
        true
    }

    /// Whether a filename search is active.
    pub(crate) fn has_search(&self) -> bool {
        self.matcher.is_some()
    }

    /// The first listed entry at or after entry `from`, wrapping once, whose
    /// name the filename search matches. `None` with no search set or no
    /// match in the listing.
    ///
    /// `from` itself is considered first, so a name it matches is found
    /// without a step — the difference from `n`, which considers the
    /// selection last. It names an `entries` index, not a row: a scan answer
    /// that re-lists the rows while the prompt is open cannot move it. An
    /// entry the listing has since dropped starts the walk from the
    /// selection instead.
    pub(crate) fn hit_from(&self, from: usize) -> Option<usize> {
        let matcher = self.matcher.as_ref()?;
        let count = self.visible.len();
        if count == 0 {
            return None;
        }
        let start = self
            .visible
            .iter()
            .position(|&index| index == from)
            .or_else(|| self.list.selected())
            .unwrap_or(0);
        (0..count)
            .map(|step| self.visible[(start + step) % count])
            .find(|&index| matcher.is_match(&self.entries[index].matchable()))
    }

    /// Select entry `index` and ask for its preview, exactly as `j` onto that
    /// row would. Nothing when it is already selected, or is not listed: a
    /// probe that stays put must not reload the pane it is looking at.
    pub(crate) fn go_to_entry(&mut self, index: usize) -> Option<Action> {
        if self.selected_entry() == Some(index) {
            return None;
        }
        let row = self.visible.iter().position(|&v| v == index)?;
        self.list.select(Some(row));
        self.preview_selection()
    }

    /// `n`/`N`: the next filename-search match if a search is active, else
    /// the next file the filters selected. The same "next interesting row"
    /// the file view gives these keys (#119).
    fn repeat_search(&mut self, opposite: bool) -> Option<Action> {
        if self.matcher.is_some() {
            return self.step_search(self.search_reverse != opposite);
        }
        self.step_to_match(opposite)
    }

    /// The next (or previous) entry the filters selected, wrapping, whatever
    /// the filename search says. This is the step the file view's `n` takes
    /// when it has run out of interesting lines in the current file, and the
    /// step `.`/`,` take unconditionally: the loop those keys drive is about
    /// content, so a filename hit with no interesting lines is not a stop.
    pub(crate) fn step_to_match(&mut self, reverse: bool) -> Option<Action> {
        self.step_to(reverse, |entry| entry.matched.is_yes())
    }

    /// The next (or previous) readable file, wrapping, whatever the filters
    /// and the filename search say: the step `.`/`,` take when no filter
    /// selects, where every file is a match (#471). Directories, `..` and
    /// special files are not files to read, so they are not stops.
    pub(crate) fn step_to_file(&mut self, reverse: bool) -> Option<Action> {
        self.step_to(reverse, |entry| entry.kind.is_readable())
    }

    /// Whether any file the scan could answer for is still `Unknown` (#158):
    /// what tells "not scanned yet" apart from "no file matches". Only
    /// readable entries count — a directory, `..` or a special file is
    /// never scanned and would read as unanswered for ever.
    pub(crate) fn any_unscanned(&self) -> bool {
        self.entries
            .iter()
            .any(|entry| entry.kind.is_readable() && entry.matched == Match::Unknown)
    }

    /// The selected entry's path, if it is a file the filters match.
    pub(crate) fn selected_match(&self) -> Option<PathBuf> {
        let index = self.selected_entry()?;
        self.entries[index]
            .matched
            .is_yes()
            .then(|| self.path_at(index))?
    }

    /// The selected entry's file name, for reporting.
    pub(crate) fn selected_name(&self) -> Option<String> {
        let path = self.selected_path()?;
        Some(path.file_name()?.to_string_lossy().into_owned())
    }

    fn step_search(&mut self, reverse: bool) -> Option<Action> {
        let matcher = self.matcher.clone()?;
        self.step_to(reverse, |entry| matcher.is_match(&entry.matchable()))
    }

    /// Walk the visible rows from the selection, wrapping, to the first that
    /// `wanted` accepts; select it and ask for a preview.
    fn step_to(&mut self, reverse: bool, wanted: impl Fn(&Entry) -> bool) -> Option<Action> {
        let count = self.visible.len();
        if count == 0 {
            return None;
        }
        let start = self.list.selected().unwrap_or(0);

        let found = (1..=count)
            .map(|offset| {
                if reverse {
                    (start + count - offset) % count
                } else {
                    (start + offset) % count
                }
            })
            .find(|&row| wanted(&self.entries[self.visible[row]]))?;

        self.list.select(Some(found));
        self.preview_selection()
    }

    /// Carry out a `Scope::Explorer` action, returning what it asked `App` to do,
    /// if anything.
    ///
    /// One arm per action, each holding the body its key arm held before the
    /// table resolved which action a key named (#199). `App`'s per-focus
    /// dispatch is the only caller: it resolves the key against
    /// `Scope::for_focus` and hands the result straight here.
    ///
    /// Not a `Result`: nothing in here can fail. It used to return one for
    /// symmetry with the rest of the chain, which is exactly what clippy's
    /// `unnecessary_wraps` was flagging (#80).
    pub(crate) fn perform(&mut self, action: crate::keymap::ActionId) -> Option<Action> {
        use crate::keymap::ActionId as A;
        match action {
            A::ExplorerUp => {
                self.select_previous();
                self.preview_selection()
            }
            A::ExplorerDown => {
                self.select_next();
                self.preview_selection()
            }
            // `h`/`l` act on the pane, mirroring the movement they mean in a
            // file manager. `l` is `Enter` in every case, including on a
            // file: a key that works on some rows and silently does nothing
            // on others is worse than one that always does the obvious
            // thing. The parity this note guards is `l` with `Enter`, and both
            // go through `activate_selection`, so the one row that opens
            // nothing — a broken link (#404) — is refused by the two alike.
            A::ExplorerParent => self.go_to_parent(),
            A::ExplorerOpen => self.open_selection(),
            A::ExplorerHitNext => self.repeat_search(false),
            A::ExplorerHitPrev => self.repeat_search(true),
            // Shared list motions (#120 §3): the same keys, with the same
            // meaning, as the file view. `g`/`G` and the Ctrl pair are
            // deliberately not intercepted by `App` for this pane — only the
            // file view holds a *window* of its document; the explorer
            // holds all its rows, so it can answer itself.
            A::ExplorerGotoStart => {
                self.select_first();
                self.preview_selection()
            }
            A::ExplorerGotoEnd => {
                self.select_last();
                self.preview_selection()
            }
            A::ExplorerHalfPageDown => {
                let half = (self.page_rows() / 2).max(1);
                self.move_by(isize::try_from(half).unwrap_or(isize::MAX));
                self.preview_selection()
            }
            A::ExplorerHalfPageUp => {
                let half = (self.page_rows() / 2).max(1);
                self.move_by(-isize::try_from(half).unwrap_or(isize::MAX));
                self.preview_selection()
            }
            A::ExplorerPageDown => {
                self.move_by(isize::try_from(self.page_rows()).unwrap_or(isize::MAX));
                self.preview_selection()
            }
            A::ExplorerPageUp => {
                self.move_by(-isize::try_from(self.page_rows()).unwrap_or(isize::MAX));
                self.preview_selection()
            }
            _ => None,
        }
    }

    /// Act on a click `line` rows below the pane's top border (#58).
    ///
    /// The row under the mouse is selected, as a cursor key would have, and
    /// then what happens depends on what it is and whether this is the
    /// second click of a pair: a file loads on one click, since looking at a
    /// file is the only thing to do with it; a directory (or `..`) is looked
    /// ahead into on one click and entered on two, so a click on a directory
    /// row reads as "select this" rather than moving the whole listing out
    /// from under the next click. Two clicks on a file are one click and
    /// nothing: it is already loaded. A broken link loads on neither, since
    /// there is nothing behind it to show (#404).
    ///
    /// A click below the last row is not a selection of anything, and the
    /// cursor stays where it was.
    pub(crate) fn click(&mut self, line: u16, double: bool) -> Option<Action> {
        let row = self.list.row_at(line);
        let entry = self.entries.get(*self.visible.get(row)?)?;
        let is_dir = matches!(entry.kind, Kind::Dir | Kind::Parent);
        self.list.select(Some(row));
        match (is_dir, double) {
            (true, true) | (false, false) => self.activate_selection(),
            (true, false) => self.preview_selection(),
            (false, true) => None,
        }
    }

    /// The visible row drawn `line` rows below the top border, if there is
    /// one — so `App` can tell two clicks on one row from two on neighbors.
    pub(crate) fn row_at(&self, line: u16) -> Option<usize> {
        let row = self.list.row_at(line);
        (row < self.visible.len()).then_some(row)
    }

    /// Enter `dir` and open its `index`th entry, where `index` counts the
    /// directory's own entries in `sorted_entries` order — the order the
    /// file view lists a directory in, without the `..` this pane prepends.
    /// A click on that listing lands here (#58): one click instead of `l`
    /// and then a cursor motion and `Enter`.
    ///
    /// Looked up by name rather than by adding one to the index: the two
    /// listings are built by separate reads of the directory, and a file
    /// created between them would otherwise open the entry *next to* the one
    /// clicked. A miss — the entry has gone, or the row was the message a
    /// listing shows in place of entries — leaves the pane exactly as it was.
    pub(crate) fn open_listed(&mut self, dir: &Path, index: usize) -> Option<Action> {
        let name = sorted_entries(dir).ok()?.get(index)?.name.clone();
        self.set_dir(dir.to_path_buf(), Select::Named(name));
        self.activate_selection()
    }

    /// Go to `path`, as the path on the shell command line does (#520): a
    /// directory lists with its first entry selected, as a step into it
    /// would; a file lists its folder with the file selected, and asks for
    /// the file to be loaded. `path` must exist; the caller says why not.
    pub(crate) fn go_to(&mut self, path: &Path) -> Option<Action> {
        let (dir, select) = locate(path);
        let file = matches!(select, Select::Named(_));
        self.set_dir(dir, select);
        if file {
            Some(Action::Load(self.selected_path()?))
        } else {
            self.preview_selection()
        }
    }

    /// Columns needed to show the longest entry in full.
    ///
    /// Measures the row *as drawn*, so a directory's trailing `/` is counted;
    /// sizing from the bare name would clip the slash off the longest one.
    /// Only the two borders are added — there is no selection marker to
    /// reserve room for since #15 removed it (see #19 for its return).
    ///
    /// Measured in terminal columns, not `char`s. A CJK ideograph or an emoji
    /// occupies two columns, so counting chars sized the pane to about half the
    /// width it needed and clipped every row (#97).
    ///
    /// A field read. `App::explorer_width` calls this from inside `App::render`, so
    /// the old version allocated a `String` per directory entry on every frame
    /// to re-measure a listing that had not changed (#84).
    pub(crate) fn preferred_width(&self) -> u16 {
        u16::try_from(self.widest + BORDERS).unwrap_or(u16::MAX)
    }

    /// Give or take focus. The only writer of `active` (#81).
    pub(crate) fn set_active(&mut self, active: bool) {
        self.active = active;
    }

    /// The directory currently being listed.
    pub(crate) fn dir(&self) -> &Path {
        &self.dir
    }

    /// Whether the folder lists nothing: `..` is the only row.
    pub(crate) fn is_empty(&self) -> bool {
        self.entries.len() <= 1
    }

    /// The listing, for tests that assert on what is in the pane.
    #[cfg(test)]
    pub(crate) fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// The row the cursor is on, for tests. Production asks for the *path*
    /// instead — see `selected_path`, which is the only correct way to turn a
    /// selection into something that can be opened.
    #[cfg(test)]
    pub(crate) fn selected(&self) -> Option<usize> {
        self.list.selected()
    }

    /// Put the cursor on `row`, for tests that set up a position by hand.
    #[cfg(test)]
    pub(crate) fn select(&mut self, row: usize) {
        self.list.select(Some(row));
    }

    /// The path the cursor is sitting on.
    ///
    /// `pub(crate)` for `App::new`, which builds the file view from whatever
    /// the explorer selected rather than from the command-line argument.
    pub(crate) fn selected_path(&self) -> Option<PathBuf> {
        let index = self.selected_entry()?;
        Some(self.dir.join(&self.entries.get(index)?.name))
    }

    /// Every file in the listing, as `(entries index, absolute path)`.
    /// Directories and `..` are not files and are never scanned.
    pub(crate) fn files(&self) -> Vec<(usize, PathBuf)> {
        self.entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| entry.kind.is_readable())
            .map(|(index, entry)| (index, self.dir.join(&entry.name)))
            .collect()
    }

    /// How many of the listing's files the scan has answered, and how many
    /// files there are: the progress `q` under `--emit files` shows while it
    /// waits for the rest (#352).
    pub(crate) fn answered(&self) -> (usize, usize) {
        self.count_files(|matched| !matches!(matched, Match::Unknown))
    }

    /// How many of the listing's files are marked, and how many files
    /// there are: the Require head's count (#548).
    pub(crate) fn marked(&self) -> (usize, usize) {
        self.count_files(Match::is_yes)
    }

    /// How many of the listing's files `test` holds for, by their answer,
    /// and how many files there are.
    fn count_files(&self, test: impl Fn(Match) -> bool) -> (usize, usize) {
        let files = self.entries.iter().filter(|entry| entry.kind.is_readable());
        files.fold((0, 0), |(held, total), entry| {
            (held + usize::from(test(entry.matched)), total + 1)
        })
    }

    /// The files among the rows currently on screen, in row order (#143).
    /// `files` reads every entry, because the scanner needs them all; this
    /// reads the visible rows, so hide mode has already dropped the `No`s.
    pub(crate) fn listed_files(&self) -> Vec<ListedFile> {
        self.visible
            .iter()
            .filter_map(|&index| self.entries.get(index))
            .filter(|entry| entry.kind.is_readable())
            .map(|entry| ListedFile {
                path: self.dir.join(&entry.name),
                matched: match entry.matched {
                    Match::Yes(_) => Some(true),
                    Match::No => Some(false),
                    Match::Unknown | Match::InView => None,
                },
            })
            .collect()
    }

    /// The files on the rows near the selection, for prefetch (#455): up to
    /// `ahead` files in the direction of travel, nearest first, then up to
    /// `behind` the other way. Directories, `..` and special files are not
    /// files and are skipped; the selection itself is not included.
    pub(crate) fn files_near(&self, ahead: usize, behind: usize, backwards: bool) -> Vec<PathBuf> {
        let Some(row) = self.list.selected() else {
            return Vec::new();
        };
        let file = |&index: &usize| {
            let entry = self.entries.get(index)?;
            entry.kind.is_readable().then(|| self.path_at(index))?
        };
        let after = self.visible.iter().skip(row + 1).filter_map(file);
        let before = self.visible[..row.min(self.visible.len())]
            .iter()
            .rev()
            .filter_map(file);
        if backwards {
            before.take(ahead).chain(after.take(behind)).collect()
        } else {
            after.take(ahead).chain(before.take(behind)).collect()
        }
    }

    /// The absolute path at `index`, so a result can be checked against the
    /// row it was requested for before being applied to it.
    pub(crate) fn path_at(&self, index: usize) -> Option<PathBuf> {
        self.entries
            .get(index)
            .map(|entry| self.dir.join(&entry.name))
    }

    /// Record an answer for one row, reporting whether it changed. Does not
    /// redraw — a burst of answers arrives together, so the caller calls
    /// `restyle` once afterwards rather than paying a list rebuild per row.
    pub(crate) fn set_answer(&mut self, index: usize, matched: Match) -> bool {
        match self.entries.get_mut(index) {
            Some(entry) if entry.matched != matched => {
                entry.matched = matched;
                true
            }
            _ => false,
        }
    }

    /// Rebuild the drawn rows from the current answers. A `No` answer can hide
    /// a row in `FilteredOnly` mode, so this is `rebuild_visible`, and says
    /// the same: whether the selected entry left the list.
    pub(crate) fn restyle(&mut self) -> bool {
        self.rebuild_visible()
    }

    /// Which grey dims rows (#231). Redraws, since `..` and every `No` row
    /// change colour with it.
    pub(crate) fn set_background(&mut self, background: Background) {
        if self.background != background {
            self.background = background;
            self.rebuild_list();
        }
    }

    /// Whether rows lead with a filetype icon (#512). Redraws, since every
    /// row gains or loses one.
    pub(crate) fn set_icons(&mut self, icons: Icons) {
        if self.icons != icons {
            self.icons = icons;
            self.mark_icons();
            self.rebuild_list();
        }
    }

    /// Look up every entry's icon, once per listing and setting.
    fn mark_icons(&mut self) {
        self.icon_marks = self
            .entries
            .iter()
            .map(|entry| self.icons.of(entry))
            .collect();
    }

    /// Dim or hide rows answered `No`. The same `Mode` the file view uses.
    /// Says whether the selected entry left the list, as `restyle` does.
    /// A no-op when the mode is unchanged: answer changes go through
    /// `restyle`, never here, so every call with the same mode is wasted work
    /// — and `App::sync_document` makes one on every file load and preview.
    pub(crate) fn set_mode(&mut self, mode: Mode) -> bool {
        if self.mode == mode {
            return false;
        }
        self.mode = mode;
        self.rebuild_visible()
    }

    /// List `dir` in the order of `names`, not sorted (#519). Takes effect
    /// the next time `dir` is read: [`Explorer::reload`] for the one on
    /// screen.
    pub(crate) fn set_order(&mut self, dir: PathBuf, names: &[OsString]) {
        let places = names
            .iter()
            .enumerate()
            .map(|(place, name)| (name.clone(), place))
            .collect();
        self.order = Some((dir, places));
    }

    /// Re-list `self.dir` from disk, keeping the selection on the entry it
    /// names — or on the first entry if nothing was selected.
    ///
    /// The same mechanism `go_to_parent` uses, but landing on the directory
    /// it is already showing rather than the one just left. Used by `r`
    /// (#119) so a file created since the listing was built appears; the
    /// fresh entries are all `Unknown` and are re-answered from the
    /// path-keyed scan cache with no I/O for files that have not changed.
    pub(crate) fn reload(&mut self) {
        self.reload_renamed(&[]);
    }

    /// [`Explorer::reload`], after the entries in `renamed`, as `(old,
    /// new)` in the order done, changed their names (#519): the selection
    /// stays on its entry under the new name.
    pub(crate) fn reload_renamed(&mut self, renamed: &[(OsString, OsString)]) {
        let select = self
            .selected_entry()
            .and_then(|index| self.entries.get(index))
            .map_or(Select::First, |entry| {
                Select::Named(renamed_to(&entry.name, renamed))
            });
        self.set_dir(self.dir.clone(), select);
    }

    /// Recompute which rows are listed, redraw them, and keep the selection on
    /// the entry it was on — or on a neighbor if that entry vanished: the
    /// nearest file that matches, else the row in its place (#481). A file
    /// that matches is one the view can follow to; the row in its place can
    /// be `..`, a directory or a file not scanned yet.
    ///
    /// Directories and `..` are always listed: they have no answer. `Unknown`
    /// is always listed: you do not hide what you have not read. Only `No` is
    /// removed, and only in `FilteredOnly`.
    ///
    /// Returns whether the selected entry left the list, so the selection is
    /// on another row now: the caller's cue to make the view follow (#481).
    pub(crate) fn rebuild_visible(&mut self) -> bool {
        let keep = self.selected_entry();
        let row_before = self.list.selected();
        let mode = self.mode;
        let visible: Vec<usize> = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| {
                matches!(entry.kind, Kind::Dir | Kind::Parent)
                    || mode == Mode::Dimmed
                    || entry.matched != Match::No
            })
            .map(|(index, _)| index)
            .collect();
        self.visible = visible;
        self.rebuild_list();
        // The same rule `ListMotion::clamp` follows: never `None` while
        // there is a row to be on, and `..` is always a row.
        let row = keep
            .and_then(|index| self.visible.iter().position(|&v| v == index))
            .or_else(|| row_before.and_then(|row| self.nearest_match(row)))
            .or_else(|| row_before.map(|row| row.min(self.visible.len().saturating_sub(1))))
            .unwrap_or(0);
        self.list.select((!self.visible.is_empty()).then_some(row));
        keep.is_some() && self.selected_entry() != keep
    }

    /// The visible row nearest `row` whose file matches, the row below first
    /// on a tie.
    fn nearest_match(&self, row: usize) -> Option<usize> {
        self.visible
            .iter()
            .enumerate()
            .filter(|&(_, &index)| self.entries[index].matched.is_yes())
            .min_by_key(|&(at, _)| (at.abs_diff(row), at < row))
            .map(|(at, _)| at)
    }

    /// The `entries` index of the selected row.
    pub(crate) fn selected_entry(&self) -> Option<usize> {
        self.visible.get(self.list.selected()?).copied()
    }

    /// Select by `entries` index. A hidden entry cannot be selected; the
    /// selection is left where it was.
    pub(crate) fn select_entry(&mut self, index: usize) {
        if let Some(row) = self.visible.iter().position(|&v| v == index) {
            self.list.select(Some(row));
        }
    }

    /// Ask for the highlighted entry to be previewed.
    ///
    /// Directories included. They used to be filtered out here, on the
    /// reasoning that they have nothing to show — but the consequence was
    /// that the view kept displaying the *previous* file, so moving onto a
    /// directory read as though the directory contained that text. The view
    /// renders the directory's listing instead
    /// (`views::read::directory_listing`), so the pane always describes what
    /// is actually selected.
    fn preview_selection(&self) -> Option<Action> {
        Some(Action::Preview(self.selected_path()?))
    }

    /// `activate_selection` for a key press, where opening a file also sends
    /// the focus after it (#263).
    ///
    /// `l` then means one thing in this pane: go one level deeper. For a
    /// directory, deeper is its contents; for a file, deeper is the file's
    /// own contents, and those are drawn in the sibling pane. Without the
    /// focus moving, `l` on a file changed almost nothing on screen — the
    /// explorer already previews each row as the cursor passes over it —
    /// so reading the file needed a second keystroke of a different shape.
    ///
    /// Only the key path. `click` and `open_listed` go to
    /// `activate_selection` directly: a click already moves the focus to the
    /// pane it landed in, so a click that then threw the focus out again
    /// would be a click that lands somewhere else.
    fn open_selection(&mut self) -> Option<Action> {
        match self.activate_selection()? {
            Action::Load(path) => Some(Action::LoadAndFocus(path)),
            // A descent or a climb, which previews. The explorer is still
            // where the work is, so it keeps the focus.
            other => Some(other),
        }
    }

    /// Open the highlighted entry: descend into a directory in place, or ask
    /// for a file to be loaded into the file view in full. A broken link opens
    /// nothing.
    fn activate_selection(&mut self) -> Option<Action> {
        let kind = self.entries.get(self.selected_entry()?)?.kind;

        // `..` opens like a directory, but descending into it means climbing
        // *out* — and the cursor should land on the directory being left, not
        // on that directory's own first entry.
        //
        // Asks the kind rather than comparing the name: a real entry called
        // `..` cannot exist, so the two agree, but the kind is the field that
        // actually carries the distinction.
        if kind == Kind::Parent {
            return self.go_to_parent();
        }

        // A broken link has no contents to descend into and no bytes to load,
        // so `l`, `Enter` and a click all do nothing (#404). The row is drawn
        // as not-content and the preview already names the target it cannot
        // find, so the key would only repeat what the pane is saying.
        if kind == Kind::Broken {
            return None;
        }

        let path = self.selected_path()?;

        if path.is_dir() {
            self.set_dir(path, Select::First);
            // Preview what was just selected. Descending used to raise no
            // action at all, so the view kept showing the file from the
            // directory you had just left.
            self.preview_selection()
        } else {
            Some(Action::Load(path))
        }
    }

    /// `ListState`'s own `select_previous`, kept as it was: with nothing
    /// selected it wraps to the end, which `ListMotion::select_previous`
    /// does not, and the explorer always has a row selected anyway.
    fn select_previous(&mut self) {
        self.list.state_mut().select_previous();
    }

    /// Move down one, stopping at the last entry — see
    /// `ListMotion::select_next` for why not `ListState`'s.
    fn select_next(&mut self) {
        self.list.select_next(self.visible.len());
    }

    /// A motion to the top lands on `..` when it is present, deliberately:
    /// `..` is a row like any other and `k` reaches it same as any other row,
    /// unlike a listing rebuild (`Select::First` via `index_of`), which skips
    /// past it to the first real entry.
    fn select_first(&mut self) {
        self.list.select_first(self.visible.len());
    }

    fn select_last(&mut self) {
        self.list.select_last(self.visible.len());
    }

    /// Move the selection by `delta` rows, clamping at both ends. Positive is
    /// down. Shared by the page motions; `j`/`k` keep their own one-row
    /// methods, which predate this and are the ones tests already name.
    fn move_by(&mut self, delta: isize) {
        self.list.move_by(delta, self.visible.len());
    }

    /// Rows in a page: the pane's inner height at the last render.
    fn page_rows(&self) -> usize {
        self.list.page_rows()
    }
}

/// List `dir`, sorted, with `PARENT` first.
///
/// An unreadable directory still yields `PARENT`, so the user can always climb
/// back out rather than being stranded in an empty pane. Nothing here panics.
/// The folder the pane lists for `path`, and the entry it selects there: a
/// directory itself, from its first entry; a file, its parent, on the file.
fn locate(path: &Path) -> (PathBuf, Select) {
    if path.is_dir() {
        return (path.to_path_buf(), Select::First);
    }
    // A bare filename such as `Cargo.toml` has an empty parent, so fall
    // back to the current directory.
    let dir = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
        _ => PathBuf::from("."),
    };
    let select = path
        .file_name()
        .map_or(Select::First, |name| Select::Named(name.to_owned()));
    (dir, select)
}

/// What `name` is called after `renamed`, the `(old, new)` name changes in
/// the order they were done.
pub(crate) fn renamed_to(name: &std::ffi::OsStr, renamed: &[(OsString, OsString)]) -> OsString {
    renamed.iter().fold(name.to_owned(), |name, (old, new)| {
        if name == *old { new.clone() } else { name }
    })
}

fn read_dir_entries(dir: &Path) -> Vec<Entry> {
    let mut entries = vec![Entry {
        name: PARENT.into(),
        // Its own kind, not `Kind::Dir`. It behaves like a directory in every
        // way that matters to navigation, but it is drawn as chrome — see
        // `Entry::style`.
        kind: Kind::Parent,
        // Not stat'd: `..` is a way out of this listing rather than an entry
        // in it, and the explorer shows neither field anyway.
        size: None,
        modified: None,
        matched: Match::Unknown,
    }];

    // A directory that cannot be read still offers the way out: `..` alone,
    // rather than an empty box that reads as "recon is broken". The error is
    // still swallowed on purpose — but it is logged on the way past (#83),
    // because on screen an unreadable directory and a genuinely empty one are
    // the same single `..` row.
    match sorted_entries(dir) {
        Ok(listed) => entries.extend(listed),
        Err(err) => log::warn!("cannot list {}: {err}", dir.display()),
    }
    entries
}

/// The directory's own contents, sorted, without the `..` that
/// `read_dir_entries` prepends.
///
/// Split out for the file view, which lists a directory as a look-ahead when
/// one is selected. `..` is deliberately absent there: it is the explorer's
/// way back out, and nothing in a look-ahead can act on it.
///
/// Returns the error rather than swallowing it, so the view can say *why* a
/// directory is unreadable. The explorer discards it — see above.
pub(crate) fn sorted_entries(dir: &Path) -> std::io::Result<Vec<Entry>> {
    let mut listed: Vec<Entry> = fs::read_dir(dir)?
        .filter_map(|entry| Some(describe(&entry.ok()?)))
        .collect();
    sort_listing(&mut listed);
    Ok(listed)
}

/// Directories first, then case-insensitively by name.
///
/// The order `ls`, Finder and `yazi` all use — the same `yazi` whose palette
/// `EXEC_STYLE` follows. `String`'s `Ord` is bytewise, which put every
/// capitalised name in a block above every lowercase one (`Cargo.toml`,
/// `README.md`, `app.log`, `src`) and interleaved directories among files.
///
/// The raw name comes last so that two names differing only in case have one
/// fixed order rather than inheriting whatever `read_dir` happened to yield.
/// It also keeps names that are not valid UTF-8 ordered by their actual bytes:
/// the lossy fold collapses every invalid byte to the same U+FFFD, so without
/// it a directory of them would have no stable order at all.
///
/// `Kind::Parent` never reaches here — `read_dir_entries` prepends `..` after
/// this has run, which is what keeps it pinned to the top rather than sorted
/// among the directories.
///
/// Two passes, so that the raw-name tiebreak costs no allocation (#172). The
/// first orders by raw name; the second is `sort_by_cached_key`, which is
/// stable, so entries whose folded keys are equal keep the raw-name order the
/// first pass gave them. The folded key allocates, so it is cached: computed
/// once per entry instead of twice per comparison. A single key that also
/// carried the name cloned an `OsString` for every entry to break ties that
/// almost never occur.
fn sort_listing(entries: &mut [Entry]) {
    entries.sort_unstable_by(|a, b| a.name.cmp(&b.name));
    entries.sort_by_cached_key(|entry| {
        (
            entry.kind != Kind::Dir,
            entry.name.to_string_lossy().to_lowercase(),
        )
    });
}

/// Describe one listed entry: what it is, how big, and when it changed.
///
/// `file_type()` is answered from the `d_type` that `readdir` already returned
/// on macOS and Linux, so telling a directory from a file costs no extra
/// syscall. Everything else needs `metadata()` — one `lstat` per entry — which
/// is why this runs once per listing in `set_dir` and `sorted_entries`, and is
/// stored on the `Entry`, never recomputed per render.
///
/// That `lstat` happens exactly once and feeds all three fields. It used to be
/// made for the executable bit alone and the `Metadata` thrown away, so size
/// and mtime cost nothing new here — only directories are stat'd where they
/// were not before, which is what gives them an mtime to show.
///
/// A symlink is the one entry that costs a second stat (#181): `lstat`
/// describes the link itself — not a directory, and mode `0777` on most
/// systems, which would paint every link green — so a link is followed with
/// `fs::metadata` and described as its target: a link to a directory is a
/// directory, drawn with the `/` and never handed to the scanner, which is
/// what `activate_selection` already did with it.
///
/// A link whose target is *missing* — the second stat fails `ENOENT` — is
/// `Kind::Broken` (#404): see that variant for how such a row is treated. Any
/// other follow failure (`EACCES`, `ESTALE`, `ELOOP`) says nothing about the
/// target and keeps the old shape, so the reader still names the real error.
///
/// Anything that is neither a directory nor a regular file — a FIFO, a
/// socket, a device — is `Kind::Special` (#221).
fn describe(entry: &fs::DirEntry) -> Entry {
    let follow = entry
        .file_type()
        .is_ok_and(|file_type| file_type.is_symlink())
        .then(|| fs::metadata(entry.path()));
    let missing = matches!(&follow, Some(Err(err)) if err.kind() == std::io::ErrorKind::NotFound);
    // Unresolved however it failed: there are no target bytes to measure.
    let unresolved = follow.as_ref().is_some_and(Result::is_err);
    let meta = follow
        .and_then(Result::ok)
        .or_else(|| entry.metadata().ok());
    let file_type = meta.as_ref().map(fs::Metadata::file_type);
    let kind = match file_type {
        Some(file_type) if file_type.is_dir() => Kind::Dir,
        // Still a symlink after following means the link did not resolve, and
        // never executable either — the `lstat` mode is the link's own `0777`,
        // not anything the user set.
        Some(file_type) if file_type.is_symlink() && missing => Kind::Broken,
        Some(file_type) if file_type.is_symlink() => Kind::Plain,
        Some(file_type) if !file_type.is_file() => Kind::Special,
        _ if meta.as_ref().is_some_and(is_executable) => Kind::Executable,
        _ => Kind::Plain,
    };
    Entry {
        // Exactly the bytes `readdir` returned. Converting here is what made a
        // non-UTF-8 name unopenable — see `Entry::name`.
        name: entry.file_name(),
        kind,
        // A directory's `stat` reports the size of the directory *file*; an
        // unresolved link's reports the length of its text. Neither is an answer
        // to "how big is this", so both show a blank rather than a wrong number.
        size: if matches!(kind, Kind::Dir) || unresolved {
            None
        } else {
            meta.as_ref().map(fs::Metadata::len)
        },
        modified: meta.as_ref().and_then(|meta| meta.modified().ok()),
        matched: Match::Unknown,
    }
}

/// Whether the executable bit is set for anyone.
///
/// Unix-only; elsewhere there is no such bit and nothing is ever green.
///
/// Known false positive, which `yazi` shares: FAT and some network mounts
/// report every file as executable, which turns the whole pane green. That is
/// the filesystem talking, not a bug here.
#[cfg(unix)]
fn is_executable(meta: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn is_executable(_meta: &fs::Metadata) -> bool {
    false
}

impl Widget for &mut Explorer<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let mut highlight_style = Style::new().add_modifier(Modifier::REVERSED);
        if self.active {
            highlight_style = highlight_style.fg(Color::Green);
        }
        // The block is drawn separately rather than attached to the list, and
        // the list is moved rather than cloned. Both of `Block`- and
        // `highlight_style`-attaching take `self` by value, and the obvious
        // way to satisfy that — `self.entry_list.clone()` — deep-copies every
        // `ListItem`, and with it every `Line` and `Span`, once per frame.
        // `App::run` draws after each event, so a five-thousand entry
        // directory would pay for five thousand copies on each keypress
        // (#72). A `Block` is a handful of scalars, so rebuilding it per
        // frame costs nothing; `mem::take` is a pointer swap whatever the
        // entry count.
        let block = crate::widgets::pane_block(self.dir.display().to_string(), self.active);
        let inner = block.inner(area);
        self.list.rendered(inner.height);
        block.render(area, buf);

        let list = std::mem::take(&mut self.entry_list).highlight_style(highlight_style);
        StatefulWidget::render(&list, inner, buf, self.list.state_mut());
        self.entry_list = list;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filter::DIM_STYLE;
    use crate::fixtures::{fixture_dir, fixture_path};
    use crossterm::event::{KeyEvent, KeyModifiers};

    fn press(explorer: &mut Explorer<'_>, code: KeyCode) -> Option<Action> {
        let modifiers = match code {
            KeyCode::Char(c) if c.is_uppercase() => KeyModifiers::SHIFT,
            _ => KeyModifiers::empty(),
        };
        press_mod(explorer, code, modifiers)
    }

    fn enter(explorer: &mut Explorer<'_>) -> Option<Action> {
        press(explorer, KeyCode::Enter)
    }

    /// Move the selection onto a named entry, so tests don't hard-code indices
    /// that shift as the working tree changes.
    fn select(explorer: &mut Explorer<'_>, name: &str) {
        let index = explorer
            .entries
            .iter()
            .position(|e| e.name == name)
            .unwrap_or_else(|| panic!("{name} not among {:?}", explorer.entries));
        explorer.select(index);
    }

    /// A fixture with one plain file, one executable file and one directory,
    /// which is the whole matrix the palette distinguishes.
    fn explorer_with_kinds(name: &str) -> Explorer<'static> {
        let dir = fixture_dir(name);
        fs::create_dir_all(dir.join("subdir")).expect("create subdir");
        fs::write(dir.join("plain.txt"), "x").expect("write plain");
        let script = dir.join("script.sh");
        fs::write(&script, "#!/bin/sh\n").expect("write script");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).expect("chmod");
        }
        Explorer::new(dir.join("placeholder").display().to_string())
    }

    /// The rendered row for `name`, as cells, so styles can be read off it.
    fn row_cells(explorer: &mut Explorer<'_>, name: &str) -> Vec<(String, Style)> {
        let area = Rect::new(0, 0, 40, 10);
        let mut buf = Buffer::empty(area);
        explorer.render(area, &mut buf);
        for y in 0..area.height {
            let row: Vec<(String, Style)> = (0..area.width)
                .map(|x| (buf[(x, y)].symbol().to_string(), buf[(x, y)].style()))
                .collect();
            let text: String = row.iter().map(|(sym, _)| sym.as_str()).collect();
            if text.contains(name) {
                return row;
            }
        }
        panic!("no row containing {name:?}");
    }

    fn row_text(explorer: &mut Explorer<'_>, name: &str) -> String {
        row_cells(explorer, name)
            .iter()
            .map(|(sym, _)| sym.as_str())
            .collect::<String>()
            .trim_matches(|c| c == '\u{2502}' || c == ' ')
            .to_string()
    }

    /// The style on the first cell of `name` itself, past the border and any
    /// indentation, so the assertion reads the name's own styling.
    fn name_style(explorer: &mut Explorer<'_>, name: &str) -> Style {
        let cells = row_cells(explorer, name);
        let first = name.chars().next().expect("empty name");
        cells
            .iter()
            .find(|(sym, _)| sym.starts_with(first))
            .map(|(_, style)| *style)
            .expect("name not drawn")
    }

    #[test]
    fn directories_get_a_trailing_slash() {
        let mut explorer = explorer_with_kinds("kinds_slash");

        assert!(
            row_text(&mut explorer, "subdir").ends_with("subdir/"),
            "no trailing slash: {:?}",
            row_text(&mut explorer, "subdir")
        );
        assert!(
            !row_text(&mut explorer, "plain.txt").ends_with('/'),
            "a plain file was given a directory's slash"
        );
    }

    /// Three cues on directories, not one: colour for the eye, bold for a
    /// theme with weak colour, and the slash for no colour at all.
    #[test]
    fn directories_are_bright_blue_and_bold() {
        let mut explorer = explorer_with_kinds("kinds_dir_style");

        let style = name_style(&mut explorer, "subdir");

        assert_eq!(style.fg, Some(Color::LightBlue));
        assert!(
            style.add_modifier.contains(Modifier::BOLD),
            "directories are not bold"
        );
    }

    /// Follows yazi: colour reports the file's *mode*, so green means the
    /// executable bit is set and says nothing about whether it can be viewed.
    #[cfg(unix)]
    #[test]
    fn executable_files_are_green() {
        let mut explorer = explorer_with_kinds("kinds_exec");

        assert_eq!(
            name_style(&mut explorer, "script.sh").fg,
            Some(Color::Green)
        );
    }

    /// The common case pays for no colour: with directories and executables
    /// marked, a plain row is unambiguous by absence, and the terminal's own
    /// theme governs the rows there are most of.
    #[test]
    fn ordinary_files_are_left_unstyled() {
        let mut explorer = explorer_with_kinds("kinds_plain");

        let style = name_style(&mut explorer, "plain.txt");

        // A rendered cell carries `Reset` rather than `None`; either way it
        // must not be wearing one of the kind colours.
        assert!(
            matches!(style.fg, None | Some(Color::Reset)),
            "an ordinary file was coloured: {:?}",
            style.fg
        );
        assert!(!style.add_modifier.contains(Modifier::BOLD));
    }

    /// `..` reads as chrome, not as content: it is the one row that is never
    /// what you are looking for, so it wears the same grey that already means
    /// "not the thing you want" on unmatched lines and disabled filters.
    ///
    /// It used to be drawn as a directory — bright blue and bold — which put it
    /// in open competition with the actual listing.
    #[test]
    fn the_parent_entry_is_dimmed_as_chrome() {
        let mut explorer = explorer_with_kinds("kinds_parent");

        let style = name_style(&mut explorer, PARENT);

        assert_eq!(style.fg, DIM_STYLE.fg, "`..` is not drawn in the dim grey");
        assert!(
            style.add_modifier.contains(Modifier::DIM),
            "`..` lost the DIM modifier that terminals honouring it use"
        );
        assert!(
            !style.add_modifier.contains(Modifier::BOLD),
            "`..` is still bold, which is the emphasis this removes"
        );
    }

    /// The trailing `/` stays. It is a type marker rather than emphasis —
    /// `../` is what every other tool writes — and it is the cue that survives
    /// a terminal with no colour at all.
    #[test]
    fn the_parent_entry_keeps_its_trailing_slash() {
        let mut explorer = explorer_with_kinds("kinds_parent_slash");

        assert!(row_text(&mut explorer, PARENT).ends_with("../"));
    }

    /// The case this change could quietly break: reverse video is the only
    /// selection cue since #15, and it now has to land on a *dimmed* row.
    ///
    /// Reversing a grey foreground gives a grey background, which still reads
    /// as selected — but a `..` that looked unselected while the cursor was on
    /// it would be a straight regression, and nothing else on screen would say
    /// where the cursor is.
    #[test]
    fn a_selected_parent_entry_still_reads_as_selected() {
        let mut explorer = explorer_with_kinds("kinds_parent_selected");
        select(&mut explorer, PARENT);

        let selected = name_style(&mut explorer, PARENT);
        let mut unselected_explorer = explorer_with_kinds("kinds_parent_unselected");
        select(&mut unselected_explorer, "plain.txt");
        let unselected = name_style(&mut unselected_explorer, PARENT);

        assert!(
            selected.add_modifier.contains(Modifier::REVERSED),
            "the selected `..` is not drawn as selected"
        );
        assert_ne!(
            selected, unselected,
            "a selected `..` is indistinguishable from an unselected one"
        );
    }

    /// A search hit outranks the kind colour: it is the transient, task-driven
    /// signal, and the kind is still carried by the slash and the bold.
    #[test]
    fn a_search_match_outranks_the_kind_colour() {
        let mut explorer = explorer_with_kinds("kinds_search");
        explorer.search("subdir", false).expect("valid pattern");

        assert_eq!(name_style(&mut explorer, "subdir").fg, Some(Color::Yellow));
    }

    /// The width is measured from the row *as drawn*, so the longest entry
    /// being a directory means its slash has to be counted too — sizing from
    /// the bare name would clip the slash off the one entry that has one.
    #[test]
    fn the_width_counts_a_directory_s_trailing_slash() {
        let dir = fixture_dir("kinds_width");
        fs::create_dir_all(dir.join("the_longest_entry_here")).expect("create subdir");
        fs::write(dir.join("short.txt"), "x").expect("write");
        let explorer = Explorer::new(dir.join("placeholder").display().to_string());

        assert_eq!(
            explorer.preferred_width(),
            "the_longest_entry_here".len() as u16 + 1 + 2,
            "expected the name, its slash, and two borders"
        );
    }

    /// The selection marker is gone; reverse video is what says "selected".
    #[test]
    fn no_selection_marker_is_drawn() {
        let mut explorer = explorer_with_kinds("kinds_no_marker");
        let area = Rect::new(0, 0, 40, 10);
        let mut buf = Buffer::empty(area);
        explorer.render(area, &mut buf);

        let text: String = (0..area.height)
            .flat_map(|y| (0..area.width).map(move |x| (x, y)))
            .map(|(x, y)| buf[(x, y)].symbol())
            .collect();

        assert!(!text.contains(">>"), "a selection marker is still drawn");
    }

    /// With the `>>` marker gone, reverse video is the only thing that says
    /// "selected" — and it now has to say it on top of a coloured, bold row.
    ///
    /// Checked because it is the way this change could quietly be worse than
    /// what it replaced. On a selected directory the kind colour becomes the
    /// *background* rather than being lost, and the trailing `/` and the bold
    /// survive either way, which is the whole reason for carrying three cues.
    #[test]
    fn a_selected_directory_is_still_marked_as_selected_and_as_a_directory() {
        let mut explorer = explorer_with_kinds("kinds_selected_dir");
        select(&mut explorer, "subdir");

        let cells = row_cells(&mut explorer, "subdir");
        let style = cells
            .iter()
            .find(|(sym, _)| sym == "s")
            .map(|(_, style)| *style)
            .expect("subdir not drawn");

        assert!(
            style.add_modifier.contains(Modifier::REVERSED),
            "the selected row is not drawn as selected"
        );
        assert!(
            style.add_modifier.contains(Modifier::BOLD),
            "the directory lost its bold when selected"
        );
        assert!(
            row_text(&mut explorer, "subdir").ends_with('/'),
            "the directory lost its slash when selected"
        );
    }

    /// A fixture directory with a subdirectory that has its own contents, for
    /// exercising movement in and back out.
    fn nested_fixture(name: &str) -> std::path::PathBuf {
        let dir = fixture_dir(name);
        fs::create_dir_all(dir.join("beta_dir")).expect("create subdir");
        fs::write(dir.join("beta_dir/inner_a.txt"), "x").expect("write");
        fs::write(dir.join("beta_dir/inner_b.txt"), "x").expect("write");
        fs::write(dir.join("alpha.txt"), "x").expect("write");
        fs::write(dir.join("gamma.txt"), "x").expect("write");
        dir
    }

    // ---- #21: h / l movement -------------------------------------------

    #[test]
    fn h_and_left_go_to_the_parent_directory() {
        // One fixture for both keys: the shared registry refuses a name
        // claimed twice, and nothing here writes into the directory.
        let dir = nested_fixture("keys_up");
        for code in [KeyCode::Char('h'), KeyCode::Left] {
            let mut explorer = Explorer::new(dir.join("alpha.txt").display().to_string());
            let start = explorer.dir.clone();

            press(&mut explorer, code);

            assert_eq!(
                explorer.dir,
                start.parent().expect("fixture has a parent"),
                "{code:?} did not climb out"
            );
        }
    }

    /// `h` acts on the pane, not on the selected entry — it climbs out
    /// whether a file, a directory or `..` is under the cursor.
    #[test]
    fn h_goes_up_regardless_of_what_is_selected() {
        let dir = nested_fixture("keys_up_any");
        let mut explorer = Explorer::new(dir.join("alpha.txt").display().to_string());
        select(&mut explorer, "beta_dir");
        let start = explorer.dir.clone();

        press(&mut explorer, KeyCode::Char('h'));

        assert_eq!(explorer.dir, start.parent().expect("has parent"));
    }

    #[test]
    fn l_and_right_descend_into_the_selected_directory() {
        // One fixture for both keys: the shared registry refuses a name
        // claimed twice, and nothing here writes into the directory.
        let dir = nested_fixture("keys_down");
        for code in [KeyCode::Char('l'), KeyCode::Right] {
            let mut explorer = Explorer::new(dir.join("alpha.txt").display().to_string());
            select(&mut explorer, "beta_dir");

            press(&mut explorer, code);

            assert_eq!(
                explorer.dir.file_name().expect("named"),
                "beta_dir",
                "{code:?}"
            );
        }
    }

    /// `l` is `Enter`, in every case — including on a file, where both load
    /// it. A key that works on some rows and silently does nothing on others
    /// is worse than one that always does the obvious thing.
    ///
    /// `Right` is in the loop for the same reason `l_and_right_descend_…`
    /// runs both: the three keys share one `ActionId`, and a table that bound
    /// only two of them would still pass a test that pressed only one.
    #[test]
    fn l_and_right_on_a_file_load_it_and_ask_for_the_focus() {
        let dir = nested_fixture("keys_l_file");
        for code in [KeyCode::Char('l'), KeyCode::Right] {
            let mut explorer = Explorer::new(dir.join("alpha.txt").display().to_string());
            select(&mut explorer, "gamma.txt");

            let action = press(&mut explorer, code);

            assert!(
                matches!(&action, Some(Action::LoadAndFocus(path)) if path.ends_with("gamma.txt")),
                "{code:?}: expected a load that takes the focus, got {action:?}"
            );
        }
    }

    /// The mouse carve-out (#263). A click already moves the focus to the
    /// pane it landed in, so a click on a file that then threw the focus
    /// *out* of that pane would be a click that lands somewhere else — and
    /// `click` is documented as the pointing-at version of a cursor motion
    /// and `Enter`, never a new verb.
    #[test]
    fn a_click_on_a_file_loads_it_without_asking_for_the_focus() {
        let dir = nested_fixture("click_l_file");
        let mut explorer = Explorer::new(dir.join("alpha.txt").display().to_string());
        // The drawn row, not the entry index: `click` reads `visible`, which
        // a filter can make shorter than `entries`. Nothing has rendered, so
        // the list is unscrolled and the row is also the line clicked.
        let row = explorer
            .visible
            .iter()
            .position(|&i| explorer.entries[i].name == "gamma.txt")
            .expect("gamma.txt is in the fixture");

        let action = explorer.click(u16::try_from(row).expect("small fixture"), false);

        assert!(
            matches!(&action, Some(Action::Load(path)) if path.ends_with("gamma.txt")),
            "expected a plain load, got {action:?}"
        );
    }

    // ---- #21: where the cursor lands ------------------------------------

    /// Entering a directory lands on its first entry, not on `..`. You went
    /// in to get at something inside; `..` is the way back out.
    #[test]
    fn descending_selects_the_first_entry_and_previews_it() {
        let dir = nested_fixture("keys_first_entry");
        let mut explorer = Explorer::new(dir.join("alpha.txt").display().to_string());
        select(&mut explorer, "beta_dir");

        let action = press(&mut explorer, KeyCode::Char('l'));

        assert_eq!(
            selected_name(&explorer),
            "inner_a.txt",
            "did not land on the first entry"
        );
        assert!(
            matches!(&action, Some(Action::Preview(path)) if path.ends_with("inner_a.txt")),
            "descending did not preview what it selected, got {action:?}"
        );
    }

    /// "First" means the first entry, file or directory — not the first
    /// *file*. Skipping over directories would put the cursor somewhere
    /// different in every directory depending on where its files sort.
    #[test]
    fn first_entry_means_first_entry_even_when_it_is_a_directory() {
        let dir = fixture_dir("keys_first_is_dir");
        fs::create_dir_all(dir.join("outer/aaa_dir")).expect("create");
        fs::write(dir.join("outer/zzz.txt"), "x").expect("write");
        let mut explorer = Explorer::new(dir.join("placeholder").display().to_string());
        select(&mut explorer, "outer");

        press(&mut explorer, KeyCode::Char('l'));

        assert_eq!(
            selected_name(&explorer),
            "aaa_dir",
            "skipped the directory to find a file"
        );
    }

    /// An empty directory has nothing but `..`, so that is where the cursor
    /// goes — the fallback, not the default.
    #[test]
    fn descending_into_an_empty_directory_selects_the_parent_entry() {
        let dir = fixture_dir("keys_empty");
        fs::create_dir_all(dir.join("hollow")).expect("create");
        let mut explorer = Explorer::new(dir.join("placeholder").display().to_string());
        select(&mut explorer, "hollow");

        press(&mut explorer, KeyCode::Char('l'));

        assert_eq!(selected_name(&explorer), PARENT);
    }

    /// Climbing out lands on the directory just left, so going up and into a
    /// sibling does not mean scrolling the whole parent listing.
    #[test]
    fn going_up_selects_the_directory_just_left() {
        let dir = nested_fixture("keys_back_out");
        let mut explorer = Explorer::new(dir.join("alpha.txt").display().to_string());
        select(&mut explorer, "beta_dir");
        press(&mut explorer, KeyCode::Char('l'));
        assert_eq!(
            explorer.dir.file_name().expect("named"),
            "beta_dir",
            "precondition"
        );

        let action = press(&mut explorer, KeyCode::Char('h'));

        assert_eq!(
            selected_name(&explorer),
            "beta_dir",
            "did not land on the directory just left"
        );
        assert!(
            matches!(&action, Some(Action::Preview(path)) if path.ends_with("beta_dir")),
            "going up did not preview what it selected, got {action:?}"
        );
    }

    /// `Enter` on `..` is the same movement as `h`, and lands the same way.
    #[test]
    fn enter_on_the_parent_entry_also_selects_the_directory_just_left() {
        let dir = nested_fixture("keys_enter_parent");
        let mut explorer = Explorer::new(dir.join("beta_dir/inner_a.txt").display().to_string());
        select(&mut explorer, PARENT);

        enter(&mut explorer);

        assert_eq!(selected_name(&explorer), "beta_dir");
    }

    // ---- #21 item 5 / #22: what the startup argument selects ------------

    /// Launched with a file, the cursor starts on that file — it is already
    /// open in the view, so starting on `..` was strictly less useful.
    #[test]
    fn a_file_argument_selects_that_file() {
        let dir = nested_fixture("arg_file");
        let explorer = Explorer::new(dir.join("gamma.txt").display().to_string());

        assert_eq!(selected_name(&explorer), "gamma.txt");
    }

    #[test]
    fn a_directory_argument_lists_that_directory_and_selects_its_first_entry() {
        let dir = nested_fixture("arg_dir");
        let explorer = Explorer::new(dir.display().to_string());

        assert_eq!(
            explorer.dir.file_name().expect("named"),
            "arg_dir",
            "listed the parent"
        );
        // `beta_dir` rather than `alpha.txt`: directories sort first (#96).
        assert_eq!(selected_name(&explorer), "beta_dir");
    }

    /// `j` at the bottom of the listing must stay on the last entry. It used
    /// to run off the end, leaving `selected_path` returning `None` so the
    /// preview quietly stopped updating — invisible, because the rendered
    /// highlight is clamped separately.
    #[test]
    fn select_next_stops_at_the_last_entry() {
        let mut explorer = explorer_over("clamp_bottom", &["alpha.txt"]);
        let last = explorer.entries.len() - 1;
        explorer.select(last);

        let action = press(&mut explorer, KeyCode::Char('j'));

        assert_eq!(explorer.selected(), Some(last), "ran off the end");
        assert!(
            action.is_some(),
            "preview stopped at the bottom of the list"
        );
    }

    /// A bare filename has no directory component, so the explorer pane should fall
    /// back to the current directory rather than listing nothing.
    ///
    /// The one test here that is *about* the working directory, so it reads
    /// the working directory — but compares against a fresh listing of it
    /// rather than naming entries it expects to find (#163). Whether `src`
    /// and `Cargo.toml` are in the cwd is a fact about where the suite was
    /// run, not about the explorer.
    #[test]
    fn bare_filename_lists_current_directory() {
        let explorer = Explorer::new("any-bare-name.txt".to_string());
        let cwd = std::env::current_dir().expect("cwd");

        assert_eq!(
            explorer.dir, cwd,
            "did not fall back to the current directory"
        );
        let listed = sorted_entries(&cwd).expect("cwd is readable");
        assert_eq!(
            drawn(&explorer.entries[1..]),
            drawn(&listed),
            "the entries are not the current directory's"
        );
    }

    #[test]
    fn parent_entry_comes_first() {
        let explorer = explorer_over("parent_first", &["a.txt"]);
        assert_eq!(names(&explorer).first().map(String::as_str), Some(PARENT));
    }

    /// The view lists a directory with size and modification time, and both
    /// come off the `metadata()` call `kind_of` already made for the
    /// executable bit and then discarded. Fetching them again would be a
    /// second `lstat` per entry for data already in hand.
    ///
    /// Size is `None` for a directory: the number a `stat` reports there is
    /// the size of the directory *file*, not of its contents, and showing it
    /// beside real file sizes would be a wrong answer rather than a missing
    /// one.
    #[test]
    fn entries_carry_size_and_modification_time() {
        let dir = fixture_dir("entry_metadata");
        fs::create_dir_all(dir.join("subdir")).expect("create fixture");
        fs::write(dir.join("alpha.txt"), "12345").expect("write fixture");

        let entries = sorted_entries(&dir).expect("fixture is readable");
        let file = entries
            .iter()
            .find(|e| e.name == "alpha.txt")
            .expect("file listed");
        let subdir = entries
            .iter()
            .find(|e| e.name == "subdir")
            .expect("directory listed");

        assert_eq!(file.size, Some(5), "size not carried on the entry");
        assert!(file.modified.is_some(), "mtime not carried on the entry");
        assert_eq!(subdir.size, None, "a directory reported a content size");
        assert!(
            subdir.modified.is_some(),
            "a directory carries an mtime like anything else"
        );
    }

    // ---- #96: how the listing is ordered --------------------------------

    fn entry(name: &str, kind: Kind) -> Entry {
        Entry {
            name: name.into(),
            kind,
            size: None,
            modified: None,
            matched: Match::Unknown,
        }
    }

    /// Entries as drawn, so the assertions below read in the order the user
    /// actually sees and a directory is visibly one.
    fn drawn(entries: &[Entry]) -> Vec<String> {
        entries.iter().map(Entry::display).collect()
    }

    fn listing(explorer: &Explorer<'_>) -> Vec<String> {
        drawn(&explorer.entries)
    }

    fn sort_fixture(name: &str, dirs: &[&str], files: &[&str]) -> Explorer<'static> {
        let dir = fixture_dir(name);
        for sub in dirs {
            fs::create_dir_all(dir.join(sub)).expect("create fixture subdir");
        }
        for file in files {
            fs::write(dir.join(file), "x").expect("write fixture");
        }
        Explorer::new(dir.join("placeholder").display().to_string())
    }

    /// Bytewise order put every capitalised name in a block above every
    /// lowercase one, so `Cargo.toml` and `README.md` sorted above `app.log`
    /// regardless of letter. `ls`, Finder and `yazi` all fold case instead.
    #[test]
    fn entries_sort_case_insensitively() {
        let explorer = sort_fixture(
            "sort_case",
            &[],
            &["Cargo.toml", "app.log", "README.md", "beta.rs"],
        );

        assert_eq!(
            listing(&explorer),
            ["../", "app.log", "beta.rs", "Cargo.toml", "README.md"]
        );
    }

    /// Directories group at the top rather than interleaving with files, which
    /// is what every other file lister this pane's palette follows does.
    #[test]
    fn directories_sort_before_files() {
        let explorer = sort_fixture(
            "sort_dirs_first",
            &["src", "zeta_dir"],
            &["app.log", "beta.rs"],
        );

        assert_eq!(
            listing(&explorer),
            ["../", "src/", "zeta_dir/", "app.log", "beta.rs"]
        );
    }

    /// Every rule at once, against an order written by hand: the parent row
    /// first, then the directories, then the files, each group by name with
    /// case folded. It used to sort the real repo root with `sort_listing`
    /// and compare the listing with that, which passed whatever the order
    /// was (#395).
    #[test]
    fn the_parent_comes_first_then_directories_then_files_by_name() {
        let explorer = sort_fixture(
            "sort_every_rule",
            &["Zeta_dir", "docs", "Build"],
            &["main.rs", "LICENSE", "a.log", "Cargo.toml", "zz.txt"],
        );

        assert_eq!(
            listing(&explorer),
            [
                "../",
                "Build/",
                "docs/",
                "Zeta_dir/",
                "a.log",
                "Cargo.toml",
                "LICENSE",
                "main.rs",
                "zz.txt",
            ]
        );
    }

    /// `file_type()` does not follow symlinks, so a link to a directory used
    /// to be `Kind::Plain`: drawn as a file, sorted among files, and handed to
    /// the scanner, which then opened a directory — while `activate_selection`
    /// followed the link and descended, so the pane and the key disagreed
    /// (#181).
    #[cfg(unix)]
    #[test]
    fn a_symlink_to_a_directory_is_listed_as_one() {
        let dir = fixture_dir("symlink_to_dir");
        fs::create_dir_all(dir.join("real")).expect("mkdir");
        fs::write(dir.join("zed.log"), "x").expect("write");
        // A relative target, resolved against the link's own directory.
        std::os::unix::fs::symlink("real", dir.join("link")).expect("symlink");
        let explorer = Explorer::new(dir.join("placeholder").display().to_string());

        assert_eq!(listing(&explorer), ["../", "link/", "real/", "zed.log"]);
        let link = explorer
            .entries
            .iter()
            .find(|entry| entry.name == "link")
            .expect("listed");
        assert_eq!(link.kind, Kind::Dir);
        assert!(
            explorer
                .files()
                .iter()
                .all(|(_, path)| !path.ends_with("link")),
            "a directory is never a file to scan: {:?}",
            explorer.files()
        );
    }

    /// A symlink's own `lstat` mode is `0777` on most systems, so reading the
    /// executable bit from it would paint every link green. The link takes
    /// its target's kind, size and time.
    #[cfg(unix)]
    #[test]
    fn a_symlink_to_a_file_takes_its_target_s_kind() {
        use std::os::unix::fs::PermissionsExt;
        let dir = fixture_dir("symlink_to_file");
        fs::write(dir.join("plain.log"), "twelve bytes").expect("write");
        fs::write(dir.join("run.sh"), "#!/bin/sh\n").expect("write");
        fs::set_permissions(dir.join("run.sh"), fs::Permissions::from_mode(0o755)).expect("chmod");
        std::os::unix::fs::symlink("plain.log", dir.join("to_plain")).expect("ln");
        std::os::unix::fs::symlink("run.sh", dir.join("to_run")).expect("ln");
        std::os::unix::fs::symlink("missing", dir.join("dangling")).expect("ln");
        let explorer = Explorer::new(dir.join("placeholder").display().to_string());
        let kind_of = |name: &str| {
            explorer
                .entries
                .iter()
                .find(|entry| entry.name == name)
                .unwrap_or_else(|| panic!("{name} listed"))
        };

        assert_eq!(
            kind_of("to_plain").kind,
            Kind::Plain,
            "the link mode is not the file's"
        );
        assert_eq!(
            kind_of("to_plain").size,
            Some(12),
            "the target's size, not the link's"
        );
        assert_eq!(kind_of("to_run").kind, Kind::Executable);
        assert_eq!(
            kind_of("dangling").kind,
            Kind::Broken,
            "a link to nothing is not an ordinary file (#404)"
        );
        assert_eq!(
            kind_of("dangling").size,
            None,
            "nor does it have a size: `lstat` reports the length of the link text \
             there, which is the size of nothing"
        );
    }

    /// The kind a listed row was described as, looked up by name so tests don't
    /// hand-roll the same `entries` scan.
    fn kind_named(explorer: &Explorer<'_>, name: &str) -> Kind {
        explorer
            .entries
            .iter()
            .find(|entry| entry.name == name)
            .unwrap_or_else(|| panic!("{name} listed"))
            .kind
    }

    /// Everything a row that is *listed but not content* must satisfy: dimmed
    /// like `..`, no suffix, drawn in that grey, and named by nothing that
    /// reads — neither the scanner nor `--emit files`. Shared by `Kind::Special`
    /// (#221) and `Kind::Broken` (#404), which differ in why they are not
    /// content, not in how the pane treats them.
    ///
    /// Each caller's fixture is the same shape — one readable `a.log` beside the
    /// row — so the two reader assertions keep an exact expectation.
    fn assert_listed_but_never_read(explorer: &mut Explorer<'_>, name: &str) {
        let entry = explorer
            .entries
            .iter()
            .find(|entry| entry.name == name)
            .unwrap_or_else(|| panic!("{name} listed"));
        assert_eq!(
            entry.style(DIM_STYLE),
            DIM_STYLE,
            "`{name}` is dimmed, like `..`: not content"
        );
        assert_eq!(entry.display(), name, "no suffix; the dimming is the cue");
        assert_eq!(
            name_style(explorer, name).fg,
            DIM_STYLE.fg,
            "`{name}` is drawn in that grey, not the theme's file colour"
        );
        let scanned: Vec<_> = explorer.files().into_iter().map(|(_, path)| path).collect();
        assert_eq!(
            scanned,
            [explorer.dir.join("a.log")],
            "the scanner never opens `{name}`"
        );
        assert!(
            explorer
                .listed_files()
                .iter()
                .all(|file| !file.path.ends_with(name)),
            "`--emit files` never names `{name}` either"
        );
    }

    /// A socket, FIFO or device is not a file that can be read to its end:
    /// `File::open` on a FIFO blocks until a writer appears, which hangs the
    /// scanner and a batch run alike (#221). It is listed, dimmed, and
    /// handed to nothing that reads.
    #[cfg(unix)]
    #[test]
    fn a_socket_is_special_and_never_handed_to_the_scanner() {
        let dir = fixture_dir("special_socket");
        fs::write(dir.join("a.log"), "x").expect("write");
        let _listener = std::os::unix::net::UnixListener::bind(dir.join("sock")).expect("bind");
        let mut explorer = Explorer::new(dir.join("placeholder").display().to_string());

        assert_eq!(kind_named(&explorer, "sock"), Kind::Special);
        assert_listed_but_never_read(&mut explorer, "sock");
    }

    /// The consequence #404 is about: such a row used to be `Plain`, so
    /// `is_readable` said yes and the scanner and `--emit files` each opened the
    /// path and failed on it. `Kind::Broken` is absent from `is_readable`, so
    /// both now skip it exactly as they skip a socket, and it wears the same
    /// grey as `..` — present, not content.
    #[cfg(unix)]
    #[test]
    fn a_broken_link_is_dimmed_and_never_handed_to_the_scanner() {
        let dir = fixture_dir("broken_link_scan");
        fs::write(dir.join("a.log"), "x").expect("write");
        std::os::unix::fs::symlink("nowhere", dir.join("gone.log")).expect("ln");
        let mut explorer = Explorer::new(dir.join("placeholder").display().to_string());

        assert_eq!(kind_named(&explorer, "gone.log"), Kind::Broken);
        assert_eq!(listing(&explorer), ["../", "a.log", "gone.log"]);
        assert_listed_but_never_read(&mut explorer, "gone.log");
    }

    /// `l` on a broken link does nothing (#404). A load there cannot succeed —
    /// the target is not there — and an error for a row the pane already draws
    /// as not-content is noise: `..` and a socket open nothing either. So the
    /// key is swallowed rather than reported.
    #[cfg(unix)]
    #[test]
    fn l_on_a_broken_link_opens_nothing() {
        let dir = fixture_dir("broken_link_open");
        fs::write(dir.join("a.log"), "x").expect("write");
        std::os::unix::fs::symlink("nowhere", dir.join("gone.log")).expect("ln");
        let mut explorer = Explorer::new(dir.join("placeholder").display().to_string());
        select(&mut explorer, "gone.log");

        assert!(
            press(&mut explorer, KeyCode::Char('l')).is_none(),
            "`l` should be swallowed, not load a path that cannot open"
        );
    }

    /// A symlink cycle is not a broken link. `fs::metadata` fails `ELOOP`
    /// rather than `ENOENT`, and the same is true of `EACCES` through a
    /// directory above the link and of a stale NFS handle: none of them say the
    /// target is *gone*, so none of them belong behind the dimming, where the
    /// reader that would name the real error never reaches the row. Such a link
    /// keeps the shape it had before #404 — with one exception, the size, which
    /// is still the length of the link text and still a lie.
    #[cfg(unix)]
    #[test]
    fn a_symlink_cycle_is_not_broken_and_still_reaches_the_reader() {
        let dir = fixture_dir("symlink_cycle");
        fs::write(dir.join("a.log"), "x").expect("write");
        std::os::unix::fs::symlink("cycle", dir.join("cycle")).expect("ln");
        let explorer = Explorer::new(dir.join("placeholder").display().to_string());

        let cycle = explorer
            .entries
            .iter()
            .find(|entry| entry.name == "cycle")
            .expect("a cycle is still listed");

        assert_eq!(cycle.kind, Kind::Plain, "ELOOP is not ENOENT");
        assert_eq!(cycle.size, None, "no size is honest here, either");
        assert!(
            explorer
                .files()
                .iter()
                .any(|(_, path)| path.ends_with("cycle")),
            "still offered to the reader, which reports the cycle in its own words"
        );
    }

    /// Case folding must not make two names compare equal and let their order
    /// wobble between listings. `sort_by` is stable, but its input — the order
    /// `read_dir` happens to yield — is not.
    ///
    /// Built in memory rather than on disk: the two names this needs are the
    /// same file on a case-insensitive volume, which is the default on macOS.
    #[test]
    fn names_differing_only_in_case_have_a_fixed_order() {
        let mut entries = vec![
            entry("Readme.md", Kind::Plain),
            entry("README.md", Kind::Plain),
        ];

        sort_listing(&mut entries);

        assert_eq!(drawn(&entries), ["README.md", "Readme.md"]);
    }

    /// A tie broken on the raw name, so it is broken the same way every time
    /// regardless of the order `read_dir` yielded.
    #[test]
    fn the_case_tiebreak_does_not_depend_on_the_starting_order() {
        let mut reversed = vec![
            entry("README.md", Kind::Plain),
            entry("Readme.md", Kind::Plain),
        ];

        sort_listing(&mut reversed);

        assert_eq!(drawn(&reversed), ["README.md", "Readme.md"]);
    }

    // ---- #71: names that are not valid UTF-8 -----------------------------

    /// A name that is not valid UTF-8.
    ///
    /// A lone `0xff` can never appear in UTF-8, so `to_string_lossy` replaces
    /// it with U+FFFD — and a path rebuilt from *that* names a file which does
    /// not exist.
    #[cfg(unix)]
    fn non_utf8_name() -> std::ffi::OsString {
        use std::os::unix::ffi::OsStringExt;
        std::ffi::OsString::from_vec(b"broken\xffname.txt".to_vec())
    }

    /// Create the fixture, or `None` on a filesystem that refuses the name.
    ///
    /// APFS and HFS+ enforce valid UTF-8 in filenames and reject this one with
    /// `EILSEQ`, so on macOS there is no such file to list and nothing to
    /// assert. ext4, XFS, tmpfs and every other Unix filesystem take arbitrary
    /// bytes, which is where these two tests actually run.
    #[cfg(unix)]
    fn non_utf8_fixture(name: &str, make: fn(&Path) -> std::io::Result<()>) -> Option<PathBuf> {
        let dir = fixture_dir(name);
        match make(&dir) {
            Ok(()) => Some(dir),
            Err(err) => {
                eprintln!("skipping {name}: this filesystem rejects non-UTF-8 names ({err})");
                None
            }
        }
    }

    /// The pane listed the file, and then could not open the file it listed:
    /// `selected_path` joined the lossy name back onto the directory, giving a
    /// path with a U+FFFD in it that no `open` will ever find.
    #[cfg(unix)]
    #[test]
    fn a_non_utf8_filename_resolves_to_the_file_on_disk() {
        let raw = non_utf8_name();
        let Some(dir) = non_utf8_fixture("non_utf8_name", |dir| {
            fs::write(dir.join(non_utf8_name()), "x")
        }) else {
            return;
        };

        let mut explorer = Explorer::new(dir.join("placeholder").display().to_string());
        assert_eq!(
            explorer.entries.len(),
            2,
            "expected `..` and the one fixture file"
        );
        explorer.select(1);

        let path = explorer.selected_path().expect("an entry is selected");

        assert_eq!(
            path.file_name(),
            Some(raw.as_os_str()),
            "the name was mangled on the way back to a path"
        );
        assert!(path.is_file(), "{path:?} does not exist on disk");
    }

    /// The same defect in the other direction: climbing out of a directory
    /// selects it by name in the parent's listing, and a lossy name matches
    /// nothing there — so the cursor fell back to the first entry instead.
    #[cfg(unix)]
    #[test]
    fn climbing_out_of_a_non_utf8_directory_lands_back_on_it() {
        let raw = non_utf8_name();
        let Some(dir) = non_utf8_fixture("non_utf8_dir", |dir| {
            fs::create_dir_all(dir.join(non_utf8_name()))?;
            fs::write(dir.join("aaa_first.txt"), "x")
        }) else {
            return;
        };

        let mut explorer = Explorer::new(dir.join(&raw).join("inner").display().to_string());
        assert_eq!(
            explorer.dir.file_name(),
            Some(raw.as_os_str()),
            "precondition: the pane is inside the odd directory"
        );

        press(&mut explorer, KeyCode::Char('h'));

        let landed = explorer.selected_path().expect("nothing selected");
        assert_eq!(
            landed.file_name(),
            Some(raw.as_os_str()),
            "did not land on the directory just left"
        );
    }

    /// The join that #71 is about, without a filesystem that has to accept the
    /// name — the defect was in rebuilding the path, not in reading the name.
    #[cfg(unix)]
    #[test]
    fn selected_path_joins_the_name_as_the_os_gave_it() {
        let raw = non_utf8_name();
        let mut explorer = Explorer {
            dir: PathBuf::from("/tmp/somewhere"),
            entries: vec![Entry {
                name: raw.clone(),
                kind: Kind::Plain,
                size: None,
                modified: None,
                matched: Match::Unknown,
            }],
            // Built by hand rather than through `set_dir`, so `visible` has
            // to be populated the same way `rebuild_visible` would.
            visible: vec![0],
            ..Default::default()
        };
        explorer.select(0);

        assert_eq!(
            explorer.selected_path(),
            Some(PathBuf::from("/tmp/somewhere").join(&raw))
        );
    }

    /// A name that cannot be rendered still has to be *drawn* — lossily, which
    /// is the one place a replacement character is the right answer.
    #[cfg(unix)]
    #[test]
    fn a_non_utf8_name_is_drawn_lossily() {
        let odd = Entry {
            name: non_utf8_name(),
            kind: Kind::Plain,
            size: None,
            modified: None,
            matched: Match::Unknown,
        };

        assert_eq!(odd.display(), "broken\u{fffd}name.txt");
    }

    #[test]
    fn path_with_directory_lists_that_directory() {
        let dir = repo_like("path_with_directory");
        let explorer = Explorer::new(dir.join("src/lib.rs").display().to_string());
        assert!(
            explorer.entries.iter().any(|e| e.name == "lib.rs"),
            "expected lib.rs among entries, got {:?}",
            explorer.entries
        );
        assert!(!explorer.entries.iter().any(|e| e.name == "Cargo.toml"));
    }

    /// An unreadable directory still offers `..` so the user can escape.
    #[test]
    fn missing_directory_still_offers_parent() {
        let explorer = Explorer::new("no/such/dir/file.txt".to_string());
        assert_eq!(names(&explorer), vec![PARENT]);
    }

    /// A directory shaped like a crate root — `Cargo.toml` beside
    /// `src/lib.rs` — for the tests that used to run on the real one (#163).
    /// Those tests are about moving between a file, a directory and its
    /// parent; what recon's own root happens to contain is not their
    /// subject, and a checkout with extra entries in it changed their
    /// answers.
    fn repo_like(name: &str) -> PathBuf {
        let dir = fixture_dir(name);
        fs::create_dir_all(dir.join("src")).expect("create src");
        fs::write(dir.join("Cargo.toml"), "[package]\n").expect("write Cargo.toml");
        fs::write(dir.join("src/lib.rs"), "pub struct Lib;\n").expect("write lib.rs");
        dir
    }

    /// Build a directory with known contents, so width assertions do not
    /// depend on whatever happens to be in the working tree.
    fn explorer_over(name: &str, files: &[&str]) -> Explorer<'static> {
        let dir = fixture_dir(name);
        for file in files {
            fs::write(dir.join(file), "x").expect("write fixture");
        }
        Explorer::new(dir.join("placeholder").display().to_string())
    }

    /// An explorer pane over a known set of names, for search assertions. Each test
    /// gets its own directory, since tests run in parallel.
    fn searchable(name: &str) -> Explorer<'static> {
        explorer_over(name, &["alpha.rs", "beta.rs", "beta2.rs", "gamma.rs"])
    }

    /// Prefetch takes the files ahead of the selection in the direction of
    /// travel, then a few behind it, nearest first, and skips directories.
    #[test]
    fn files_near_the_selection_go_ahead_first_and_skip_directories() {
        let mut explorer = explorer_over("files_near", &["a", "b", "c", "e", "f", "g"]);
        fs::create_dir(explorer.dir().join("d")).expect("mkdir");
        explorer.reload();
        let names = |paths: Vec<PathBuf>| -> Vec<String> {
            paths
                .iter()
                .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
                .collect()
        };
        let c = explorer.entries.iter().position(|e| e.name == "c").unwrap();
        explorer.select_entry(c);

        assert_eq!(names(explorer.files_near(2, 1, false)), ["e", "f", "b"]);
        assert_eq!(names(explorer.files_near(2, 1, true)), ["b", "a", "e"]);
    }

    fn selected_name(explorer: &Explorer<'_>) -> String {
        explorer.entries[explorer.selected_entry().expect("nothing selected")]
            .name
            .to_string_lossy()
            .into_owned()
    }

    /// Entry names in listing order, for assertions that are about the
    /// listing rather than about how a row is drawn.
    ///
    /// Reads `visible`, not `entries` directly: the point is what is
    /// *listed*, and a hidden row must not appear here even though it is
    /// still in `entries`.
    fn names(explorer: &Explorer<'_>) -> Vec<String> {
        explorer
            .visible
            .iter()
            .map(|&i| explorer.entries[i].name.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn search_selects_a_matching_entry() {
        let mut explorer = searchable("search_sel");

        explorer.search("beta", false).expect("valid pattern");

        assert_eq!(selected_name(&explorer), "beta.rs");
    }

    #[test]
    fn search_is_a_regex() {
        let mut explorer = searchable("search_regex");

        explorer
            .search(r"^gam+a\.rs$", false)
            .expect("valid pattern");

        assert_eq!(selected_name(&explorer), "gamma.rs");
    }

    /// Jumping to a file previews it, exactly as moving the cursor does.
    #[test]
    fn search_asks_for_the_matched_file_to_be_previewed() {
        let mut explorer = searchable("search_preview");

        let action = explorer.search("gamma", false).expect("valid pattern");

        match action {
            Some(Action::Preview(path)) => {
                assert_eq!(path.file_name().unwrap(), "gamma.rs");
            }
            other => panic!("expected a Preview action, got {other:?}"),
        }
    }

    #[test]
    fn n_cycles_to_the_next_match() {
        let mut explorer = searchable("search_cycle");
        explorer.search("beta", false).expect("valid pattern");

        press(&mut explorer, KeyCode::Char('n'));
        assert_eq!(selected_name(&explorer), "beta2.rs");

        press(&mut explorer, KeyCode::Char('N'));
        assert_eq!(selected_name(&explorer), "beta.rs");
    }

    #[test]
    fn search_wraps_around_the_listing() {
        let mut explorer = searchable("search_wrap");
        explorer.search("beta", false).expect("valid pattern");
        press(&mut explorer, KeyCode::Char('n')); // beta2.rs, the last match

        press(&mut explorer, KeyCode::Char('n'));

        assert_eq!(selected_name(&explorer), "beta.rs", "search did not wrap");
    }

    #[test]
    fn a_backward_search_walks_upwards() {
        let mut explorer = searchable("search_back");
        select(&mut explorer, "gamma.rs");

        explorer.search("beta", true).expect("valid pattern");

        assert_eq!(selected_name(&explorer), "beta2.rs");
    }

    #[test]
    fn an_invalid_pattern_is_reported() {
        let mut explorer = searchable("search_bad");

        assert!(explorer.search("[", false).is_err());
    }

    #[test]
    fn a_pattern_matching_nothing_leaves_the_selection_alone() {
        let mut explorer = searchable("search_nomatch");
        select(&mut explorer, "alpha.rs");

        let action = explorer.search("zzz", false).expect("valid pattern");

        assert!(action.is_none());
        assert_eq!(selected_name(&explorer), "alpha.rs");
    }

    // ---- n / N over matches ----------------------------------------------

    #[test]
    fn n_steps_to_the_next_matching_file_when_no_search_is_active() {
        let mut explorer = explorer_over("n_match", &["a.log", "b.log", "c.log"]);
        let (a, c) = (explorer.files()[0].0, explorer.files()[2].0);
        explorer.set_answer(a, Match::Yes(Style::default()));
        explorer.set_answer(c, Match::Yes(Style::default()));
        explorer.restyle();
        explorer.select_entry(a);

        let action = press(&mut explorer, KeyCode::Char('n'));

        assert_eq!(explorer.selected_entry(), Some(c));
        assert!(
            matches!(action, Some(Action::Preview(_))),
            "the step previews, like a search step"
        );

        press(&mut explorer, KeyCode::Char('n'));
        assert_eq!(explorer.selected_entry(), Some(a), "wraps");

        press(&mut explorer, KeyCode::Char('N'));
        assert_eq!(explorer.selected_entry(), Some(c), "N reverses");
    }

    /// The cross-file step the file view's `n` uses: filter matches only,
    /// even when a filename search is active and would pick differently.
    #[test]
    fn step_to_match_ignores_the_filename_search() {
        let mut explorer = explorer_over("step_match", &["a.log", "b.log", "c.log"]);
        let (a, b, c) = (
            explorer.files()[0].0,
            explorer.files()[1].0,
            explorer.files()[2].0,
        );
        explorer.set_answer(a, Match::Yes(Style::default()));
        explorer.set_answer(b, Match::Yes(Style::default()));
        explorer.set_answer(c, Match::No);
        explorer.restyle();
        explorer.search("c", false).expect("valid pattern");
        explorer.select_entry(a);

        let action = explorer.step_to_match(false);

        assert_eq!(
            explorer.selected_entry(),
            Some(b),
            "went to the filter match, not the search hit"
        );
        assert!(matches!(action, Some(Action::Preview(_))));
        assert_eq!(explorer.selected_name().as_deref(), Some("b.log"));

        explorer.step_to_match(false);
        assert_eq!(
            explorer.selected_entry(),
            Some(a),
            "wraps past the unmatched c.log"
        );

        explorer.step_to_match(true);
        assert_eq!(explorer.selected_entry(), Some(b), "reverse");
    }

    #[test]
    fn step_to_match_is_none_when_nothing_matches() {
        let mut explorer = explorer_over("step_match_none", &["a.log", "b.log"]);
        let a = explorer.files()[0].0;
        explorer.set_answer(a, Match::No);
        explorer.restyle();
        explorer.select_entry(a);

        assert!(explorer.step_to_match(false).is_none());
        assert_eq!(explorer.selected_entry(), Some(a), "selection untouched");
    }

    /// A filename search, once started, owns `n`/`N` — exactly as before.
    #[test]
    fn n_repeats_the_search_when_one_is_active() {
        let mut explorer = explorer_over("n_search", &["a.log", "b.log", "c.log"]);
        let c = explorer.files()[2].0;
        explorer.set_answer(c, Match::Yes(Style::default()));
        explorer.search("b", false).expect("valid pattern");
        explorer.select_entry(explorer.files()[0].0);

        press(&mut explorer, KeyCode::Char('n'));

        assert_eq!(
            explorer.selected_path().unwrap().file_name().unwrap(),
            "b.log"
        );
    }

    #[test]
    fn n_with_nothing_matching_and_no_search_goes_nowhere() {
        let mut explorer = explorer_over("n_nothing", &["a.log"]);
        let a = explorer.files()[0].0;
        explorer.select_entry(a);

        assert!(press(&mut explorer, KeyCode::Char('n')).is_none());
        assert_eq!(explorer.selected_entry(), Some(a));
    }

    #[test]
    fn matching_entries_are_highlighted() {
        let mut explorer = searchable("search_highlight");
        explorer.search("beta", false).expect("valid pattern");
        let area = Rect::new(0, 0, 20, 10);
        let mut buf = Buffer::empty(area);

        explorer.render(area, &mut buf);

        let row_style = |name: &str| {
            let y = explorer
                .entries
                .iter()
                .position(|e| e.name == name)
                .unwrap() as u16
                + 1;
            buf[(4, y)].style()
        };
        assert_ne!(
            row_style("beta2.rs"),
            row_style("alpha.rs"),
            "matching entries are not styled differently"
        );
    }

    #[test]
    fn preferred_width_fits_the_longest_entry() {
        let explorer = explorer_over("widths", &["a.rs", "much_longer_name.rs"]);

        // Two borders plus the name. The `>>` marker used to add two more.
        assert_eq!(
            explorer.preferred_width(),
            "much_longer_name.rs".len() as u16 + 2
        );
    }

    /// A CJK name occupies two terminal columns per ideograph, so a pane sized
    /// by `char` count comes out about half the width it needs and clips every
    /// row (#97).
    #[test]
    fn preferred_width_counts_display_columns_not_chars() {
        let explorer = explorer_over("widths_cjk", &["日本語のファイル.rs"]);

        // 8 ideographs at 2 columns each, `の` included, plus `.rs` at 1 each,
        // plus two borders. Counting chars would give 11 + 2.
        assert_eq!(explorer.preferred_width(), 16 + 3 + 2);
    }

    /// The cache #84 introduces must not outlive the listing it was measured
    /// from. Recomputing here from `entries` catches staleness on *any*
    /// mutation path, not just the two `set_dir` reaches.
    #[test]
    fn the_cached_width_matches_a_fresh_computation() {
        let mut explorer = explorer_over("widths_cache", &["a.rs", "much_longer_name.rs"]);

        let fresh = |explorer: &Explorer<'_>| {
            explorer
                .entries
                .iter()
                .map(|entry| UnicodeWidthStr::width(entry.display().as_str()))
                .max()
                .unwrap_or(0) as u16
                + 2
        };
        assert_eq!(explorer.preferred_width(), fresh(&explorer));

        explorer.go_to_parent();
        assert_eq!(
            explorer.preferred_width(),
            fresh(&explorer),
            "climbing to the parent left the width measuring the old listing"
        );
    }

    /// `..` is always present, so even an empty directory has a width.
    ///
    /// Two changes land on this number at once: the `>>` marker no longer
    /// reserves two columns, and `..` is a directory so it is drawn `../`,
    /// which claims one back. Net one column narrower than before.
    #[test]
    fn preferred_width_of_an_empty_directory_covers_the_parent_entry() {
        let explorer = explorer_over("empty", &[]);

        assert_eq!(names(&explorer), vec![PARENT]);
        // `../` plus two borders.
        assert_eq!(explorer.preferred_width(), PARENT.len() as u16 + 1 + 2);
    }

    #[test]
    fn preferred_width_tracks_the_directory_being_listed() {
        let mut explorer = explorer_over("outer", &["short.rs"]);
        let narrow = explorer.preferred_width();
        let outer = fixture_path("outer");
        fs::create_dir_all(outer.join("a_much_longer_subdir")).expect("create subdir");
        explorer.set_dir(outer, Select::First);

        assert!(
            explorer.preferred_width() > narrow,
            "width did not grow for a longer entry"
        );
    }

    /// Moving onto a file previews it, so no keypress beyond the cursor move
    /// is needed to see its contents.
    #[test]
    fn moving_onto_a_file_requests_a_preview() {
        let mut explorer = explorer_over("move_down", &["alpha.rs", "beta.rs"]);
        select(&mut explorer, "alpha.rs");

        match press(&mut explorer, KeyCode::Down) {
            Some(Action::Preview(path)) => {
                assert_eq!(path.file_name().unwrap(), "beta.rs");
            }
            other => panic!("expected a Preview action, got {other:?}"),
        }
    }

    #[test]
    fn moving_up_onto_a_file_requests_a_preview() {
        // Own fixture directory: the repo's own listing changes as files are
        // added, which would silently move which entries are adjacent.
        let mut explorer = explorer_over("move_up", &["alpha.rs", "beta.rs"]);
        select(&mut explorer, "beta.rs");

        match press(&mut explorer, KeyCode::Up) {
            Some(Action::Preview(path)) => {
                assert_eq!(path.file_name().unwrap(), "alpha.rs");
            }
            other => panic!("expected a Preview action, got {other:?}"),
        }
    }

    /// Directories have nothing to show, so the view keeps the last file.
    #[test]
    /// Moving onto a directory asks for it to be previewed, so the view can
    /// say `<directory>`. It used to request nothing, which left the previous
    /// file's text on screen under a directory's name.
    fn moving_onto_a_directory_requests_a_preview() {
        // Own fixture directory: the repo's own listing shifts as files are
        // added, which silently changes which entry follows which.
        let mut explorer = explorer_over("move_onto_dir", &["alpha.rs"]);
        let dir = fixture_path("move_onto_dir");
        fs::create_dir_all(dir.join("beta_dir")).expect("create subdir");
        explorer.set_dir(dir, Select::First);
        // `beta_dir` sorts directly under `..`, ahead of `alpha.rs`, since
        // directories come first (#96).
        select(&mut explorer, PARENT);

        let action = press(&mut explorer, KeyCode::Down);

        assert_eq!(
            selected_name(&explorer),
            "beta_dir",
            "moved onto the wrong entry"
        );
        assert!(
            matches!(&action, Some(Action::Preview(path)) if path.ends_with("beta_dir")),
            "expected a preview of the directory, got {action:?}"
        );
    }

    #[test]
    /// `..` is a directory like any other, and previews as one.
    fn moving_onto_the_parent_entry_requests_a_preview() {
        // Own fixture directory: the repo's own listing shifts as files are
        // added, which silently changes which entry follows which.
        let mut explorer = explorer_over("parent_entry", &["alpha.rs"]);
        select(&mut explorer, "alpha.rs"); // `..` is above it

        let action = press(&mut explorer, KeyCode::Up);

        assert_eq!(selected_name(&explorer), PARENT);
        assert!(
            matches!(action, Some(Action::Preview(_))),
            "expected a preview of the parent directory, got {action:?}"
        );
    }

    #[test]
    fn enter_on_a_file_requests_a_load() {
        let dir = repo_like("enter_on_file");
        let mut explorer = Explorer::new(dir.join("Cargo.toml").display().to_string());
        select(&mut explorer, "Cargo.toml");

        let action = enter(&mut explorer);

        match action {
            Some(Action::LoadAndFocus(path)) => {
                assert!(path.is_file(), "{path:?} is not a file");
                assert_eq!(path.file_name().unwrap(), "Cargo.toml");
            }
            other => panic!("expected a LoadAndFocus action, got {other:?}"),
        }
    }

    #[test]
    fn enter_on_a_directory_navigates_into_it() {
        let dir = repo_like("enter_on_directory");
        let mut explorer = Explorer::new(dir.join("Cargo.toml").display().to_string());
        select(&mut explorer, "src");

        let action = enter(&mut explorer);

        assert!(
            matches!(action, Some(Action::Preview(_))),
            "descending should preview what it selected, got {action:?}"
        );
        assert!(
            explorer.entries.iter().any(|e| e.name == "lib.rs"),
            "did not descend into src, entries: {:?}",
            explorer.entries
        );
        assert_eq!(explorer.dir.file_name().unwrap(), "src");
    }

    #[test]
    /// Descending lands on the first entry — index 1, since `..` is 0. It
    /// used to land on `..` itself, which is the way back out.
    fn descending_selects_the_first_entry_not_the_parent() {
        let dir = repo_like("descend_first_entry");
        let mut explorer = Explorer::new(dir.join("Cargo.toml").display().to_string());
        select(&mut explorer, "src");
        enter(&mut explorer);
        assert_eq!(explorer.selected(), Some(1));
    }

    #[test]
    fn parent_entry_climbs_back_up() {
        let dir = repo_like("parent_climbs");
        let mut explorer = Explorer::new(dir.join("src/lib.rs").display().to_string());
        let start = explorer.dir.clone();
        select(&mut explorer, PARENT);

        let action = enter(&mut explorer);

        assert!(
            matches!(action, Some(Action::Preview(_))),
            "climbing out should preview what it selected, got {action:?}"
        );
        assert_eq!(explorer.dir, start.parent().unwrap());
        assert!(explorer.entries.iter().any(|e| e.name == "Cargo.toml"));
    }

    /// Navigating in and back out should land on the original directory, not
    /// accumulate `./src/..` path segments.
    #[test]
    fn round_trip_returns_to_the_same_directory() {
        let dir = repo_like("explorer_round_trip");
        let mut explorer = Explorer::new(dir.join("Cargo.toml").display().to_string());
        let start = explorer.dir.clone();

        select(&mut explorer, "src");
        enter(&mut explorer);
        select(&mut explorer, PARENT);
        enter(&mut explorer);

        assert_eq!(explorer.dir, start);
    }

    /// Startup lands on the file recon was launched with, not on `..`.
    #[test]
    fn starts_on_the_launched_file() {
        let dir = repo_like("starts_on_file");
        let explorer = Explorer::new(dir.join("Cargo.toml").display().to_string());
        assert_eq!(selected_name(&explorer), "Cargo.toml");
    }

    /// The movement primitives are about moving, so these pin the starting
    /// index rather than inheriting whatever the startup argument selected.
    #[test]
    fn select_next_advances_selection() {
        let dir = repo_like("select_next");
        let mut explorer = Explorer::new(dir.join("Cargo.toml").display().to_string());
        explorer.select(0);
        explorer.select_next();
        assert_eq!(explorer.selected(), Some(1));
    }

    #[test]
    fn select_previous_clamps_at_first_entry() {
        let dir = repo_like("select_previous");
        let mut explorer = Explorer::new(dir.join("Cargo.toml").display().to_string());
        explorer.select(0);
        explorer.select_previous();
        assert_eq!(explorer.selected(), Some(0));
    }

    // ---- shared list motions (#120 §3) ----------------------------------

    fn render_at_height(explorer: &mut Explorer<'_>, height: u16) {
        let area = Rect::new(0, 0, 40, height);
        let mut buf = Buffer::empty(area);
        (&mut *explorer).render(area, &mut buf);
    }

    // `press` above takes no modifiers, and is shared by dozens of tests that
    // predate this one; these motions need Ctrl and Shift, so they get their
    // own helper rather than colliding with it.
    fn press_mod(
        explorer: &mut Explorer<'_>,
        code: KeyCode,
        modifiers: KeyModifiers,
    ) -> Option<Action> {
        let pressed = crate::keymap::normalise(KeyEvent::new(code, modifiers));
        let action =
            crate::keymap::Keymap::default().resolve(crate::keymap::Scope::Explorer, pressed)?;
        explorer.perform(action)
    }

    #[test]
    fn g_and_capital_g_select_the_first_and_last_entry() {
        let files: Vec<String> = (0..30).map(|i| format!("f{i:02}.log")).collect();
        let names: Vec<&str> = files.iter().map(String::as_str).collect();
        let mut explorer = explorer_over("motions_ends", &names);
        explorer.select_entry(explorer.files()[5].0);

        let action = press_mod(&mut explorer, KeyCode::Char('G'), KeyModifiers::SHIFT);
        assert_eq!(
            selected_name(&explorer),
            "f29.log",
            "G did not reach the end"
        );
        assert!(
            matches!(action, Some(Action::Preview(_))),
            "G did not preview"
        );

        press_mod(&mut explorer, KeyCode::Char('g'), KeyModifiers::NONE);
        assert_eq!(selected_name(&explorer), PARENT, "g did not reach the top");

        press_mod(&mut explorer, KeyCode::End, KeyModifiers::NONE);
        assert_eq!(selected_name(&explorer), "f29.log");
        press_mod(&mut explorer, KeyCode::Home, KeyModifiers::NONE);
        assert_eq!(selected_name(&explorer), PARENT);
    }

    #[test]
    fn page_motions_use_the_rendered_height_and_clamp() {
        let files: Vec<String> = (0..30).map(|i| format!("f{i:02}.log")).collect();
        let names: Vec<&str> = files.iter().map(String::as_str).collect();
        let mut explorer = explorer_over("motions_page", &names);
        // 12 rows tall, 10 inside the border: a page is 10, half is 5.
        render_at_height(&mut explorer, 12);
        explorer.select_entry(explorer.files()[0].0); // row 1, under `..`

        press_mod(&mut explorer, KeyCode::Char('d'), KeyModifiers::CONTROL);
        assert_eq!(
            selected_name(&explorer),
            "f05.log",
            "Ctrl-d is not half a page"
        );
        press_mod(&mut explorer, KeyCode::PageDown, KeyModifiers::NONE);
        assert_eq!(
            selected_name(&explorer),
            "f15.log",
            "PageDown is not a page"
        );
        press_mod(&mut explorer, KeyCode::Char('u'), KeyModifiers::CONTROL);
        assert_eq!(
            selected_name(&explorer),
            "f10.log",
            "Ctrl-u is not half a page up"
        );

        press_mod(&mut explorer, KeyCode::PageUp, KeyModifiers::NONE);
        press_mod(&mut explorer, KeyCode::PageUp, KeyModifiers::NONE);
        assert_eq!(
            selected_name(&explorer),
            PARENT,
            "PageUp did not clamp at the top"
        );
        for _ in 0..5 {
            press_mod(&mut explorer, KeyCode::PageDown, KeyModifiers::NONE);
        }
        assert_eq!(
            selected_name(&explorer),
            "f29.log",
            "PageDown did not clamp at the end"
        );
    }

    /// Before the first render, a page is the assumed height rather than
    /// zero — a zero-row page would make the keys silent no-ops.
    #[test]
    fn page_motions_assume_a_height_before_the_first_render() {
        let files: Vec<String> = (0..30).map(|i| format!("f{i:02}.log")).collect();
        let names: Vec<&str> = files.iter().map(String::as_str).collect();
        let mut explorer = explorer_over("motions_unrendered", &names);
        explorer.select_entry(explorer.files()[0].0);

        press_mod(&mut explorer, KeyCode::PageDown, KeyModifiers::NONE);

        assert_eq!(selected_name(&explorer), "f20.log");
    }

    /// Render the pane and return the selected row.
    ///
    /// Finds it by the reverse-video attribute rather than by a `>>` marker:
    /// the marker is gone, and reverse video is now the only thing that says
    /// "selected", so this probes what actually carries the meaning.
    fn highlighted_row(explorer: &mut Explorer<'_>) -> String {
        let area = Rect::new(0, 0, 20, 10);
        let mut buf = Buffer::empty(area);
        explorer.render(area, &mut buf);
        (0..area.height)
            .find(|&y| {
                (0..area.width).any(|x| {
                    buf[(x, y)]
                        .style()
                        .add_modifier
                        .contains(Modifier::REVERSED)
                })
            })
            .map(|y| {
                (0..area.width)
                    .map(|x| buf[(x, y)].symbol())
                    .collect::<String>()
            })
            .expect("no row is drawn as selected")
    }

    /// Over a fixture rather than the working directory: a 20x10 area leaves
    /// eight rows for the listing, so in a directory with more entries than
    /// that the selected file only stays on screen by scrolling `..` off the
    /// top — and this test would fail on the listing's length rather than on
    /// anything it means to assert.
    #[test]
    fn renders_entries_into_the_buffer() {
        let mut explorer = explorer_over("render_entries", &["alpha.rs", "beta.rs"]);
        let area = Rect::new(0, 0, 20, 10);
        let mut buf = Buffer::empty(area);

        explorer.render(area, &mut buf);

        let text: String = buf
            .content()
            .iter()
            .map(ratatui::buffer::Cell::symbol)
            .collect();
        assert!(text.contains("alpha.rs"), "entries not drawn:\n{text}");
        assert!(text.contains(PARENT), "parent entry not drawn:\n{text}");
    }

    /// `render` moves `entry_list` out of the pane to style it and moves it back,
    /// rather than cloning the whole item vector once a frame. That leaves the
    /// pane momentarily holding an empty list, so the second frame is the one
    /// that catches a missing hand-back — the first would draw fine either way.
    #[test]
    fn a_second_render_draws_the_same_entries() {
        let mut explorer = explorer_over("render_twice", &["alpha.rs", "beta.rs"]);
        let area = Rect::new(0, 0, 20, 10);

        let mut first = Buffer::empty(area);
        explorer.render(area, &mut first);
        let mut second = Buffer::empty(area);
        explorer.render(area, &mut second);

        let text: String = second
            .content()
            .iter()
            .map(ratatui::buffer::Cell::symbol)
            .collect();
        assert!(
            text.contains("alpha.rs"),
            "entries lost by frame two:\n{text}"
        );
        assert_eq!(first, second, "consecutive frames differ");
    }

    /// The block title tracks the directory being listed, so the user can tell
    /// where they have navigated to.
    #[test]
    fn title_shows_the_current_directory() {
        let mut explorer = explorer_over("title_dir", &["alpha.rs"]);
        // Wide enough that the absolute path is not truncated away.
        let area = Rect::new(0, 0, 120, 10);
        let mut buf = Buffer::empty(area);

        explorer.render(area, &mut buf);

        let title: String = (0..area.width).map(|x| buf[(x, 0)].symbol()).collect();
        assert!(
            title.contains(&explorer.dir.display().to_string()),
            "title does not show the current directory:\n{title}"
        );
    }

    #[test]
    fn rendered_highlight_follows_selection() {
        let mut explorer = explorer_over("highlight_follows", &["alpha.rs", "beta.rs"]);

        let first = highlighted_row(&mut explorer);
        explorer.select_next();
        let second = highlighted_row(&mut explorer);

        assert_ne!(
            first, second,
            "selection marker did not move (still on {first})"
        );
    }

    #[test]
    fn j_and_k_move_in_vim_directions() {
        let dir = repo_like("j_and_k");
        let mut explorer = Explorer::new(dir.join("Cargo.toml").display().to_string());
        explorer.select(0);
        press(&mut explorer, KeyCode::Char('j'));
        assert_eq!(explorer.selected(), Some(1), "j should move down");

        press(&mut explorer, KeyCode::Char('k'));
        assert_eq!(explorer.selected(), Some(0), "k should move back up");
    }

    /// #78: the explorer must show the path the user walked, not wherever a
    /// symlink points. `set_dir` used to call `fs::canonicalize`, which
    /// resolved the link — so `o` (which absolutises without resolving) opened
    /// a path the explorer had never displayed. The two rules disagreed on
    /// the one case both were written to settle.
    #[cfg(unix)]
    #[test]
    fn descending_into_a_symlinked_directory_keeps_the_link_path() {
        let root = fixture_dir("symlink_descend");
        fs::create_dir_all(root.join("real")).expect("create real");
        fs::write(root.join("real/inside.txt"), "x").expect("write");
        std::os::unix::fs::symlink("real", root.join("link")).expect("symlink");

        let mut explorer = Explorer::new(root.join("placeholder").display().to_string());
        select(&mut explorer, "link");
        explorer.activate_selection();

        assert!(
            explorer.dir.ends_with("symlink_descend/link"),
            "the explorer resolved the symlink away: {:?}",
            explorer.dir
        );
        assert!(
            names(&explorer).iter().any(|n| n == "inside.txt"),
            "sanity: the linked directory's contents should still list"
        );
    }

    /// The other half of #78's fix: dropping `canonicalize` must not cost the
    /// absolutising it was really providing. `Path::parent` on a bare `.` is
    /// `None`, so without it `go_to_parent` cannot climb out of the directory
    /// recon was launched in.
    #[test]
    fn a_relative_start_directory_can_still_be_climbed_out_of() {
        let mut explorer = Explorer::new(".".to_string());

        assert!(
            explorer.dir.is_absolute(),
            "a relative argument must be absolutised: {:?}",
            explorer.dir
        );
        assert!(
            explorer.go_to_parent().is_some(),
            "could not climb out of a relative start directory"
        );
    }

    /// `recon ..` should title itself with the parent directory, not with
    /// `<cwd>/..` — and climbing out of it must not land back in the cwd.
    #[test]
    fn a_parent_argument_is_collapsed_rather_than_kept_literally() {
        let explorer = Explorer::new("..".to_string());
        let cwd = std::env::current_dir().expect("cwd");

        assert_eq!(explorer.dir, cwd.parent().expect("cwd has a parent"));
    }

    // ---- filter matches ---------------------------------------------------

    fn row_style_of(explorer: &mut Explorer<'_>, name: &str) -> Style {
        name_style(explorer, name)
    }

    #[test]
    fn files_lists_every_non_directory_with_its_index_and_absolute_path() {
        let explorer = explorer_over("match_files", &["a.log", "b.log"]);
        std::fs::create_dir_all(explorer.dir().join("sub")).expect("subdir");
        let explorer = Explorer::new(explorer.dir().join("placeholder").display().to_string());

        let files = explorer.files();
        let names: Vec<_> = files
            .iter()
            .map(|(_, p)| p.file_name().unwrap().to_owned())
            .collect();
        assert_eq!(
            names,
            ["a.log", "b.log"],
            "directories and .. must not be listed"
        );
        assert!(
            files
                .iter()
                .all(|(i, p)| explorer.path_at(*i).as_ref() == Some(p))
        );
        assert!(files.iter().all(|(_, p)| p.is_absolute()));
    }

    /// `listed_files` is `files` restricted to the rows on screen: hide
    /// mode drops the `No` answers, directories and `..` are never files, and
    /// the answer travels with the path so the caller can count matches
    /// without a second pass over the entries (#143).
    #[test]
    fn listed_files_follows_the_visible_rows_and_carries_the_answer() {
        let explorer = explorer_over("listed_files", &["no.log", "unk.log", "yes.log"]);
        std::fs::create_dir_all(explorer.dir().join("sub")).expect("subdir");
        let mut explorer = Explorer::new(explorer.dir().join("placeholder").display().to_string());
        let idx = |explorer: &Explorer<'_>, name: &str| {
            explorer
                .entries
                .iter()
                .position(|e| e.name == name)
                .expect(name)
        };
        explorer.set_answer(idx(&explorer, "no.log"), Match::No);
        explorer.set_answer(idx(&explorer, "yes.log"), Match::Yes(Style::default()));
        explorer.restyle();

        let dim: Vec<(String, Option<bool>)> = explorer
            .listed_files()
            .into_iter()
            .map(|f| {
                (
                    f.path.file_name().unwrap().to_string_lossy().into_owned(),
                    f.matched,
                )
            })
            .collect();
        assert_eq!(
            dim,
            vec![
                ("no.log".to_string(), Some(false)),
                ("unk.log".to_string(), None),
                ("yes.log".to_string(), Some(true)),
            ],
            "dim mode lists every file, with its answer"
        );
        assert!(
            explorer.listed_files().iter().all(|f| f.path.is_absolute()),
            "paths are absolute"
        );

        explorer.set_mode(Mode::FilteredOnly);
        let hidden: Vec<String> = explorer
            .listed_files()
            .into_iter()
            .map(|f| f.path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            hidden,
            vec!["unk.log".to_string(), "yes.log".to_string()],
            "hide mode drops the No, keeps the unscanned"
        );
    }

    #[test]
    fn a_yes_answer_draws_the_name_in_the_style_it_was_given() {
        let mut explorer = explorer_over("match_yes", &["a.log"]);
        let index = explorer.files()[0].0;
        let style = Style::default().fg(Color::Magenta);

        assert!(explorer.set_answer(index, Match::Yes(style)));
        explorer.restyle();

        assert_eq!(
            row_style_of(&mut explorer, "a.log").fg,
            Some(Color::Magenta)
        );
    }

    #[test]
    fn a_no_answer_dims_the_name_and_unknown_leaves_it_alone() {
        let mut explorer = explorer_over("match_no", &["a.log", "b.log"]);
        let (a, b) = (explorer.files()[0].0, explorer.files()[1].0);

        // Capture b.log's style before any answers are set
        let plain = name_style(&mut explorer, "b.log");

        explorer.set_answer(a, Match::No);
        explorer.set_answer(b, Match::Unknown);
        explorer.restyle();

        // Move selection to parent so neither row is selected when we extract styles
        select(&mut explorer, PARENT);

        let a_style = name_style(&mut explorer, "a.log");
        let b_style = name_style(&mut explorer, "b.log");

        assert_eq!(a_style.fg, DIM_STYLE.fg, "a.log should be dimmed");
        assert!(
            a_style.add_modifier.contains(Modifier::DIM),
            "a.log should have DIM modifier"
        );

        assert_eq!(b_style, plain, "an unknown answer changed the row");
    }

    #[test]
    fn set_answer_reports_whether_anything_changed() {
        let mut explorer = explorer_over("match_changed", &["a.log"]);
        let index = explorer.files()[0].0;

        assert!(
            !explorer.set_answer(index, Match::Unknown),
            "unknown to unknown"
        );
        assert!(explorer.set_answer(index, Match::No));
        assert!(!explorer.set_answer(index, Match::No));
        assert!(!explorer.set_answer(99, Match::No), "no such row");
    }

    /// The filename search asked for that name by name; it keeps its highlight.
    #[test]
    fn a_search_hit_stays_yellow_whatever_its_answer() {
        let mut explorer = explorer_over("match_search", &["a.log"]);
        let index = explorer.files()[0].0;
        explorer.search("a", false).expect("valid pattern");
        explorer.set_answer(index, Match::No);
        explorer.restyle();

        // The search match outranks the answer, so it stays yellow regardless
        let style = name_style(&mut explorer, "a.log");
        assert_eq!(style.fg, MATCH_STYLE.fg, "search hit should stay yellow");
    }

    #[test]
    fn a_new_listing_forgets_every_answer() {
        let mut explorer = explorer_over("match_reset", &["a.log"]);
        explorer.set_answer(explorer.files()[0].0, Match::No);
        std::fs::create_dir_all(explorer.dir().join("sub")).expect("subdir");

        explorer.set_dir(explorer.dir().join("sub"), Select::First);
        explorer.go_to_parent();

        assert!(
            explorer
                .entries()
                .iter()
                .all(|e| e.matched == Match::Unknown)
        );
    }

    // ---- hide mode --------------------------------------------------------

    #[test]
    fn hide_mode_removes_no_answers_and_keeps_unknown_and_directories() {
        let explorer = explorer_over("hide_basic", &["no.log", "unk.log", "yes.log"]);
        std::fs::create_dir_all(explorer.dir().join("sub")).expect("subdir");
        let mut explorer = Explorer::new(explorer.dir().join("placeholder").display().to_string());
        let idx = |explorer: &Explorer<'_>, name: &str| {
            explorer
                .entries()
                .iter()
                .position(|e| e.name == name)
                .unwrap()
        };
        explorer.set_answer(idx(&explorer, "no.log"), Match::No);
        explorer.set_answer(idx(&explorer, "yes.log"), Match::Yes(Style::default()));

        explorer.set_mode(Mode::FilteredOnly);
        assert_eq!(names(&explorer), vec![PARENT, "sub", "unk.log", "yes.log"]);

        explorer.set_mode(Mode::Dimmed);
        // Directories sort before files (#96) whatever the mode — this is
        // `entries`' own order, `rebuild_visible` in `Dimmed` just keeps all
        // of it.
        assert_eq!(
            names(&explorer),
            vec![PARENT, "sub", "no.log", "unk.log", "yes.log"]
        );
    }

    #[test]
    fn the_selection_follows_its_entry_across_a_rebuild() {
        let mut explorer = explorer_over("hide_follow", &["no.log", "yes.log"]);
        let (no, yes) = (explorer.files()[0].0, explorer.files()[1].0);
        explorer.set_answer(no, Match::No);
        explorer.set_answer(yes, Match::Yes(Style::default()));
        explorer.select_entry(yes);

        explorer.set_mode(Mode::FilteredOnly);

        assert_eq!(explorer.selected_entry(), Some(yes));
        assert_eq!(
            explorer.selected_path().unwrap().file_name().unwrap(),
            "yes.log"
        );
    }

    #[test]
    fn a_selection_whose_row_vanishes_clamps_to_a_neighbor_never_to_none() {
        let mut explorer = explorer_over("hide_clamp", &["a.log", "no.log"]);
        let no = explorer.files()[1].0;
        explorer.set_answer(no, Match::No);
        explorer.select_entry(no);

        explorer.set_mode(Mode::FilteredOnly);

        assert!(explorer.selected_entry().is_some());
        assert_ne!(explorer.selected_entry(), Some(no));
    }

    /// `j`, `Enter` and the filename search all walk the *visible* rows.
    #[test]
    fn movement_and_activation_see_only_visible_rows() {
        let mut explorer = explorer_over("hide_walk", &["a.log", "no.log", "z.log"]);
        let no = explorer.files()[1].0;
        explorer.set_answer(no, Match::No);
        explorer.set_mode(Mode::FilteredOnly);
        explorer.select_entry(explorer.files()[0].0);

        press(&mut explorer, KeyCode::Char('j'));
        assert_eq!(
            explorer.selected_path().unwrap().file_name().unwrap(),
            "z.log",
            "j landed on a hidden row"
        );

        explorer.search("no", false).expect("valid pattern");
        assert_eq!(
            explorer.selected_path().unwrap().file_name().unwrap(),
            "z.log",
            "search found a hidden row"
        );
    }

    #[test]
    fn a_new_listing_shows_everything_again() {
        let mut explorer = explorer_over("hide_reset", &["no.log"]);
        explorer.set_answer(explorer.files()[0].0, Match::No);
        explorer.set_mode(Mode::FilteredOnly);
        assert_eq!(names(&explorer), vec![PARENT]);

        explorer.go_to_parent();
        assert!(names(&explorer).len() > 1);
    }

    // ---- filetype icons (#512) -------------------------------------------

    /// An explorer over `main.rs`, `notes.md` and a `src` directory, with
    /// icons on in `background`'s colours.
    fn explorer_with_icons(name: &str, background: Background) -> Explorer<'static> {
        let mut explorer = sort_fixture(name, &["src"], &["main.rs", "notes.md"]);
        explorer.set_icons(Icons::On(background));
        explorer
    }

    /// The cells of `name`'s row from the first one past the border.
    fn row_from_border(explorer: &mut Explorer<'_>, name: &str) -> Vec<(String, Style)> {
        row_cells(explorer, name).into_iter().skip(1).collect()
    }

    #[test]
    fn rows_lead_with_their_icon_in_its_own_colour() {
        let mut explorer = explorer_with_icons("icons_dark", Background::Dark);

        let rust = row_from_border(&mut explorer, "main.rs");
        assert_eq!(rust[0].0, "\u{e68b}");
        assert_eq!(rust[0].1.fg, Some(Color::Rgb(0xde, 0xa5, 0x84)));
        // One space, then the name, in the style it has without icons.
        assert_eq!(rust[1].0, " ");
        assert_eq!(rust[2].0, "m");
        assert!(matches!(rust[2].1.fg, None | Some(Color::Reset)));

        let markdown = row_from_border(&mut explorer, "notes.md");
        assert_eq!(markdown[0].0, "\u{f48a}");
        assert_eq!(markdown[0].1.fg, Some(Color::Rgb(0xdd, 0xdd, 0xdd)));
    }

    #[test]
    fn a_directory_wears_a_folder_in_its_own_blue() {
        let mut explorer = explorer_with_icons("icons_dir", Background::Dark);

        let dir = row_from_border(&mut explorer, "src/");
        assert_eq!(dir[0].0, "\u{f07b}");
        assert_eq!(dir[0].1.fg, Some(Color::LightBlue));
        assert_eq!(
            dir[2].1.fg,
            Some(Color::LightBlue),
            "the name keeps its blue"
        );
    }

    #[test]
    fn a_light_background_takes_the_light_colours() {
        let mut explorer = explorer_with_icons("icons_light", Background::Light);

        let rust = row_from_border(&mut explorer, "main.rs");
        assert_eq!(rust[0].1.fg, Some(Color::Rgb(0x6f, 0x52, 0x42)));
    }

    #[test]
    fn with_icons_off_the_row_is_the_name_alone() {
        let mut explorer = explorer_over("icons_off", &["main.rs"]);

        assert_eq!(row_from_border(&mut explorer, "main.rs")[0].0, "m");
        assert_eq!(row_text(&mut explorer, "main.rs"), "main.rs");
    }

    #[test]
    fn the_pane_widens_by_the_icon_and_its_space() {
        let mut explorer = explorer_over("icons_width", &["a.rs", "much_longer_name.rs"]);
        let without = explorer.preferred_width();

        explorer.set_icons(Icons::On(Background::Dark));

        assert_eq!(explorer.preferred_width(), without + 2);
    }

    #[test]
    fn a_filtered_row_draws_its_icon_in_the_filter_style() {
        // The filter's answer is the information on that row: a dimmed row
        // stays dim from end to end, a matched one wears the match colour.
        let mut explorer = explorer_with_icons("icons_filtered", Background::Dark);
        let files = explorer.files();
        let index = |name: &str| {
            files
                .iter()
                .find(|(_, path)| path.ends_with(name))
                .expect("listed")
                .0
        };
        let magenta = Style::default().fg(Color::Magenta);
        assert!(explorer.set_answer(index("main.rs"), Match::Yes(magenta)));
        assert!(explorer.set_answer(index("notes.md"), Match::No));
        explorer.restyle();

        let matched = row_from_border(&mut explorer, "main.rs");
        assert_eq!(matched[0].1.fg, Some(Color::Magenta));
        let dimmed = row_from_border(&mut explorer, "notes.md");
        assert_eq!(
            dimmed[0].1, dimmed[2].1,
            "the icon is not dimmed with its name"
        );
    }

    #[test]
    fn the_follow_mark_still_trails_the_name() {
        let mut explorer = explorer_with_icons("icons_follow", Background::Dark);
        let followed = std::iter::once(explorer.dir().join("main.rs")).collect();
        explorer.set_followed(&followed);

        assert_eq!(
            row_text(&mut explorer, "main.rs"),
            format!("\u{e68b} main.rs{FOLLOW_MARK}")
        );
    }

    #[test]
    fn search_still_matches_the_name_and_not_the_icon() {
        let mut explorer = explorer_with_icons("icons_search", Background::Dark);
        explorer.search("^main", false).expect("a valid pattern");

        let row = row_from_border(&mut explorer, "main.rs");
        assert_eq!(
            row[2].1.fg, MATCH_STYLE.fg,
            "an anchored search missed the name"
        );
        assert_eq!(row[0].1.fg, MATCH_STYLE.fg);
    }
}
