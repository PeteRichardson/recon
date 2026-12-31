//! The loaded file and what the filters made of it.

use crate::filter::{ActiveFilters, CommentLines, Neighbor, Verdict};
use crate::lines::Lines;
use crate::syntax::{self, CodeItems, KindSet};
use crate::visible::Visible;
use ratatui::style::Style;
use std::collections::VecDeque;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Cursor, Read};
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;

/// Which lines the file view shows.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Every line that no excluding filter removed; unmatched lines are dimmed.
    #[default]
    Dimmed,
    /// Only lines an including filter selected.
    FilteredOnly,
}

/// A loaded file, with a cached verdict per line.
///
/// Evaluating a filter set is not free on a large log, so verdicts are computed
/// when the lines or the filters change rather than once per frame.
///
/// There is deliberately no cached `match_count`. One used to sit here,
/// documented as read by the status line every frame — it was not: the status
/// row reports lines *shown*, counted from `visible`, and the two comments in
/// `lib.rs` that mention `match_count` both say why it is the wrong number
/// (it counts `Included` verdicts, so it read "0 matched" with
/// only excluding filters active). Nothing outside this file ever called the
/// getter (#77).
#[derive(Debug, Default)]
pub struct Document {
    /// Shared with the `FileView` that read them (#122): the view keeps the
    /// file's lines to colour them lazily, and sharing is what stops that
    /// being a third copy of every large file.
    lines: Arc<Lines>,
    verdicts: Vec<Verdict>,
    /// How many lines each advanced filter gave up on at the step limit in
    /// the last `evaluate` (#474), by filter index: what its row shows.
    over_limit: Vec<usize>,
    /// Whether anything was marking lines at the last `evaluate` — an
    /// including filter.
    ///
    /// Cached rather than asked of the `ActiveFilters` inside
    /// `recompute_visible`, so that method keeps taking no arguments and stays
    /// independent of the filter set. That independence is what makes the
    /// `Ctrl-H` path cheap: the toggle re-derives `visible` from the verdicts
    /// alone, with no borrow and no regex.
    anything_including: bool,
    mode: Mode,
    /// As runs of lines, not one index for each line (#572).
    visible: Visible,
    /// Moves exactly when `visible` changes. The viewport's rebuild-skip key
    /// (#159): comparing two `u64`s per `apply_view` — every arrow key —
    /// instead of two index vectors the length of the file, and no copy of
    /// that vector on every rebuild. `sync_document` replaces the whole
    /// document, so a fresh one starting at 0 is never mistaken for the
    /// previous one at 0: the viewport clears its key alongside.
    generation: u64,
    /// Moves every time verdicts are written: each `evaluate` and each
    /// `append`. The minimap's rebuild key (#523): a filter change can
    /// recolour lines and leave `generation` where it was.
    revision: u64,
    /// Where `lines` came from, for the grammar lookup a code filter
    /// needs (#123). `None` for a document with no file behind it.
    path: Option<std::path::PathBuf>,
    /// The code-item kinds each line starts, and the extent of each
    /// code item, computed by the first
    /// `evaluate` that has a code filter to answer and kept for the
    /// document's life. `None` until then, and `Some(empty)` for a file no
    /// grammar claims — that answer is worth caching too. Shared, so that
    /// a pass on another thread (#597) reads it with no copy.
    code_items: Option<Arc<CodeItems>>,
    /// The ranges of file rows the user made visible in hide mode with `>`
    /// (#609, ADR 0017), in the order they were made. View state, not
    /// verdicts: `recompute_visible` shows a row its verdict hides when a
    /// reveal holds it, and a filter change keeps them.
    reveals: Vec<Range<usize>>,
}

impl Document {
    /// A document over `lines` with no file behind it. Private (#167):
    /// `for_file` and the tests are its only callers, and as `pub` in a
    /// `pub mod` it was outside `unreachable_pub`'s sight.
    fn new(lines: impl Into<Arc<Lines>>) -> Self {
        let lines = lines.into();
        let verdicts = vec![Verdict::Unmatched; lines.len()];
        Self {
            lines,
            verdicts,
            over_limit: Vec::new(),
            anything_including: false,
            mode: Mode::default(),
            visible: Visible::default(),
            generation: 0,
            revision: 0,
            path: None,
            code_items: None,
            reveals: Vec::new(),
        }
    }

    /// A document over `lines` read from `path`, so that a code filter
    /// can ask which grammar to parse them with. Only the name counts, so it
    /// can be one that stands for the file's type (#518).
    #[must_use]
    pub fn for_file(path: &Path, lines: impl Into<Arc<Lines>>) -> Self {
        Self {
            path: Some(path.to_path_buf()),
            ..Self::new(lines)
        }
    }

    /// A document over the whole of `path`, read the way the file view reads
    /// a file (#143): the same NUL sniff, the same lossy decoding, the same
    /// line-end stripping — and the error instead of a placeholder message,
    /// which is what batch mode needs and the widget wraps.
    pub fn read(path: &Path) -> io::Result<Self> {
        Self::read_as(path, path, INDEX_BYTES)
    }

    /// `read`, with the grammar of the name `type_path` (#518), and an
    /// index from `threshold` bytes (#51), as `read_lines_with_threshold`
    /// reads.
    pub(crate) fn read_as(path: &Path, type_path: &Path, threshold: u64) -> io::Result<Self> {
        Ok(Self::for_file(
            type_path,
            read_lines_with_threshold(path, threshold)?,
        ))
    }

    #[must_use]
    pub fn lines(&self) -> &Lines {
        &self.lines
    }

    /// Each filter's lines over the step limit in the last `evaluate`, by
    /// index (#474). `App` hands it to `ActiveFilters::note_over_limit`.
    #[must_use]
    pub fn over_limit(&self) -> &[usize] {
        &self.over_limit
    }

    #[must_use]
    pub fn verdicts(&self) -> &[Verdict] {
        &self.verdicts
    }

    /// Recompute every line's verdict. Call when the lines or the filters change.
    ///
    /// The verdicts are overwritten in place (#185): `clear` keeps the
    /// allocation, so a 1M-line file no longer pays a 16 MB allocation and
    /// free on every toggle. The vector is the length of `lines` before and
    /// after, so nothing that indexes it by row sees a size change.
    pub fn evaluate(&mut self, filters: &ActiveFilters) {
        // The whole-file grammar pass, once, and only when a filter will
        // read its answer. A set of regex filters never pays for it.
        if filters.needs_kinds() && self.code_items.is_none() {
            self.code_items = Some(code_items(self.path.as_deref(), &self.lines));
        }
        let kinds = self
            .code_items
            .as_deref()
            .map_or(&[][..], |found| &found.kinds);
        self.verdicts.clear();
        self.over_limit.clear();
        self.over_limit.resize(filters.filters().len(), 0);
        judge(
            &self.lines,
            0..self.lines.len(),
            kinds,
            filters,
            &mut self.verdicts,
            &mut self.over_limit,
        );
        self.mark_kept(filters, 0);
        self.verdicts_written(filters);
    }

    /// The code items of the file. The grammar pass runs on the first call
    /// when no code filter ran it, and the document keeps its answer, as
    /// it keeps a code filter's (#737).
    pub(crate) fn scanned_code_items(&mut self) -> Arc<CodeItems> {
        Arc::clone(
            self.code_items
                .get_or_insert_with(|| code_items(self.path.as_deref(), &self.lines)),
        )
    }

    /// Whether the grammar pass has run.
    pub(crate) fn has_code_items(&self) -> bool {
        self.code_items.is_some()
    }

    /// The grammar pass over the lines as they are now, to run on another
    /// thread (#797). Its answer is for `take_code_items`.
    pub(crate) fn code_item_scan(&self) -> impl FnOnce() -> Arc<CodeItems> + Send + use<> {
        let lines = Arc::clone(&self.lines);
        let path = self.path.clone();
        move || code_items(path.as_deref(), &lines)
    }

    /// Keep the answer of a `code_item_scan` of these lines, unless a code
    /// filter or a jump made the pass first.
    pub(crate) fn take_code_items(&mut self, found: Arc<CodeItems>) {
        self.code_items.get_or_insert(found);
    }

    /// The innermost named code item that holds `row`, once the grammar
    /// pass has run.
    pub(crate) fn code_item_at(&self, row: usize) -> Option<&syntax::Name> {
        self.code_items.as_deref()?.name_at(row)
    }

    /// After the verdicts are written from row 0: what they depend on, and
    /// what depends on them.
    fn verdicts_written(&mut self, filters: &ActiveFilters) {
        self.anything_including = filters.any_including();
        self.revision = self.revision.wrapping_add(1);
        self.recompute_visible();
    }

    /// Start a pass that judges the lines in blocks on another thread
    /// (#597). Until it ends, the verdicts cover only the rows that the
    /// blocks given to `take_block` judged, and only those rows show.
    pub(crate) fn begin_pass(&mut self, filters: &ActiveFilters) -> Pass {
        self.verdicts.clear();
        self.over_limit.clear();
        self.over_limit.resize(filters.filters().len(), 0);
        self.verdicts_written(filters);
        Pass {
            lines: Arc::clone(&self.lines),
            path: self.path.clone(),
            code_items: self.code_items.clone(),
        }
    }

    /// Add the verdicts of the next block of a pass that `begin_pass`
    /// started, and the rows they show.
    pub(crate) fn take_block(&mut self, filters: &ActiveFilters, block: Block) {
        debug_assert_eq!(block.start, self.verdicts.len(), "blocks come in order");
        if block.code_items.is_some() {
            self.code_items = block.code_items;
        }
        self.verdicts.extend(block.verdicts);
        for (total, count) in self.over_limit.iter_mut().zip(block.over_limit) {
            *total += count;
        }
        let first = self.mark_kept(filters, block.start);
        self.revision = self.revision.wrapping_add(1);
        self.extend_visible(first);
    }

    /// Whether every line has a verdict: no pass is part way.
    #[must_use]
    pub(crate) fn judged(&self) -> bool {
        self.verdicts.len() == self.lines.len()
    }

    /// Make the end line of each code item that a code filter
    /// includes a neighbor line (#610), for the end lines from row `start`
    /// on, so that hide mode reads as an outline. An end line with a
    /// verdict of its own keeps it. An extent whose end line has no verdict
    /// yet waits for the block that judges it.
    fn mark_end_lines(&mut self, filters: &ActiveFilters, start: usize) {
        let Some(found) = self
            .code_items
            .as_deref()
            .filter(|found| found.keeps_end_lines)
        else {
            return;
        };
        let keep = filters.end_line_kinds();
        if keep.is_empty() {
            return;
        }
        let first = found.extents.partition_point(|extent| extent.end < start);
        for extent in &found.extents[first..] {
            // In order of their end lines: the rest are not judged yet.
            if extent.end >= self.verdicts.len() {
                break;
            }
            if matches!(self.verdicts[extent.start], Verdict::Included(_))
                && self.verdicts[extent.end] == Verdict::Unmatched
                && found.kinds[extent.start].intersects(keep)
            {
                self.verdicts[extent.end] = Verdict::ContextKeep;
            }
        }
    }

    /// The lines kept in hide mode for a match's sake, from row `start` on:
    /// end lines and lead comment lines first, then neighbor lines, which
    /// do not reach from them. The first row whose verdict can have moved:
    /// a match reaches back to its neighbor lines and its lead comment.
    fn mark_kept(&mut self, filters: &ActiveFilters, start: usize) -> usize {
        self.mark_end_lines(filters, start);
        let lead = self.mark_leads(filters, start);
        self.mark_neighbors(filters, start);
        let reach = start.saturating_sub(filters.neighbor_reach().before as usize);
        lead.map_or(reach, |lead| lead.min(reach))
    }

    /// Make lines of the lead comment above each code item that a code
    /// filter includes neighbor lines (#783), as `comment_lines` says, for
    /// the code items from row `start` on. A line with a verdict of its own
    /// keeps it. The first line it marked, if any.
    fn mark_leads(&mut self, filters: &ActiveFilters, start: usize) -> Option<usize> {
        let comment_lines = filters.comment_lines();
        if comment_lines == CommentLines::Count(0) {
            return None;
        }
        let found = self.code_items.as_deref()?;
        let keep = filters.end_line_kinds();
        if keep.is_empty() {
            return None;
        }
        let from = found.leads.partition_point(|lead| lead.row < start);
        let mut marked = None;
        for lead in &found.leads[from..] {
            if lead.row >= self.verdicts.len() {
                break;
            }
            if !matches!(self.verdicts[lead.row], Verdict::Included(_))
                || !found.kinds[lead.row].intersects(keep)
            {
                continue;
            }
            let mut rows: Vec<usize> = match comment_lines {
                CommentLines::All => (lead.first..lead.row).collect(),
                CommentLines::Count(count) => lead.comments.iter().copied().take(count).collect(),
            };
            // A docstring shows from its first line to its last counted
            // one, by a full count of its own (#788).
            if let Some(doc) = &lead.docstring {
                let last = match comment_lines {
                    CommentLines::All => Some(doc.last),
                    CommentLines::Count(count) => count
                        .min(doc.counted.len())
                        .checked_sub(1)
                        .map(|at| doc.counted[at]),
                };
                if let Some(last) = last {
                    rows.extend(doc.first..=last);
                }
            }
            for row in rows {
                if self.verdicts[row] == Verdict::Unmatched {
                    self.verdicts[row] = Verdict::ContextKeep;
                    marked.get_or_insert(row);
                }
            }
        }
        marked
    }

    /// Make each unmatched line within reach of an include match a
    /// neighbor line (ADR 0016), for the verdicts from row `start` on. An
    /// exclude filter's line and a line with a filter of its own keep their
    /// verdict.
    ///
    /// Each sweep covers only the rows a match can reach them from, and
    /// marks as it goes, so a band of overlapping ranges costs the same as
    /// one range: O(lines), however large the counts.
    ///
    /// Here and not in `recompute_visible`: a verdict does not depend on the
    /// mode, so `u` still runs on the verdicts alone.
    fn mark_neighbors(&mut self, filters: &ActiveFilters, start: usize) {
        let reach = filters.neighbor_reach();
        if reach == Neighbor::default() {
            return;
        }
        let first = start.saturating_sub(reach.after as usize);
        sweep(self.verdicts[first..].iter_mut(), |verdict| {
            filters.neighbor_of(verdict).after
        });
        let first = start.saturating_sub(reach.before as usize);
        sweep(self.verdicts[first..].iter_mut().rev(), |verdict| {
            filters.neighbor_of(verdict).before
        });
    }

    /// Add the lines a followed file grew by (#493). `replace_last`: the
    /// first of them is the last line again, which had no line end and has
    /// grown.
    ///
    /// Only the new lines are evaluated, so a tick of a large followed log
    /// costs the lines it added, and the neighbor counts' reach. A replaced
    /// line, or a code filter,
    /// which parses the whole file, takes a full `evaluate`. The lines are
    /// copied when the view still shares them: `App` lets go of its
    /// reference first, so a tick does not copy the file.
    pub fn append(&mut self, lines: Vec<String>, replace_last: bool, filters: &ActiveFilters) {
        let shared = Arc::make_mut(&mut self.lines);
        if replace_last {
            shared.pop();
        }
        let start = shared.len();
        shared.extend(lines);
        // A grammar's answers were for the lines before.
        self.code_items = None;
        if replace_last || filters.needs_kinds() {
            self.evaluate(filters);
            return;
        }
        self.over_limit.resize(filters.filters().len(), 0);
        judge(
            &self.lines,
            start..self.lines.len(),
            &[],
            filters,
            &mut self.verdicts,
            &mut self.over_limit,
        );
        let first = self.mark_kept(filters, start);
        self.revision = self.revision.wrapping_add(1);
        self.extend_visible(first);
    }

    /// Add to `visible` the rows that verdicts from row `first` on show:
    /// the first row `mark_kept` says can have moved.
    ///
    /// They only gain lines, so the length says whether the set moved.
    fn extend_visible(&mut self, first: usize) {
        let before = self.visible.len();
        self.visible.truncate(self.visible.rows_before(first));
        self.visible.extend(shown_rows(
            &self.verdicts,
            &self.reveals,
            self.mode,
            self.anything_including,
            first,
        ));
        if self.visible.len() != before {
            self.generation = self.generation.wrapping_add(1);
        }
    }

    /// Reveal the extent of the code item `row` starts or ends (#611), or
    /// else the rows from `row` to the next row its verdict shows (#609):
    /// the hidden lines after a visible `row`, or from a hidden `row` that a
    /// reveal already holds, which makes a reveal inside it. The range
    /// holds `row`, so that `<` on the line `>` was pressed on closes it.
    /// `None` when no hidden line is there to show.
    pub fn reveal(&mut self, row: usize) -> Option<Range<usize>> {
        if row >= self.verdicts.len() {
            return None;
        }
        let range = self.extent_at(row).unwrap_or_else(|| self.gap_at(row));
        let hidden = |row: usize| self.verdicts[row] != Verdict::Excluded && !self.shown(row);
        if !range.clone().any(hidden) {
            return None;
        }
        if !self.reveals.contains(&range) {
            self.reveals.push(range.clone());
        }
        self.recompute_visible();
        Some(range)
    }

    /// Reveal `row` alone when the filters hide it (#737), so that a jump
    /// to it lands there. `false` when `row` shows already, or when an
    /// exclude filter removes it, which no reveal shows.
    pub fn reveal_line(&mut self, row: usize) -> bool {
        let hidden = self
            .verdicts
            .get(row)
            .is_some_and(|&verdict| verdict != Verdict::Excluded)
            && self.visible_position(row).is_none();
        if hidden {
            self.reveals.push(row..row + 1);
            self.recompute_visible();
        }
        hidden
    }

    /// The rows of the smallest code item that starts or ends on `row`,
    /// when a grammar pass found its extent. An extent whose end line has
    /// no verdict yet waits for the block that judges it, as an end line
    /// does.
    fn extent_at(&self, row: usize) -> Option<Range<usize>> {
        self.code_items
            .as_deref()?
            .extents
            .iter()
            .filter(|extent| extent.start == row || extent.end == row)
            .filter(|extent| extent.end < self.verdicts.len())
            .min_by_key(|extent| extent.end - extent.start)
            .map(|extent| extent.start..extent.end + 1)
    }

    /// The rows from `row` to the next row its verdict shows.
    fn gap_at(&self, row: usize) -> Range<usize> {
        let first = if self.shown(row) { row + 1 } else { row };
        let end = (first..self.verdicts.len())
            .find(|&row| self.shown(row))
            .unwrap_or(self.verdicts.len());
        row..end
    }

    /// Whether `row`'s verdict shows it in the current mode.
    fn shown(&self, row: usize) -> bool {
        shows(self.mode, self.verdicts[row], self.anything_including)
    }

    /// Close the smallest reveal that holds `row` (#609), and give its first
    /// row, where the cursor goes. A reveal inside it stays. `None` when no
    /// reveal holds `row`.
    pub fn close_reveal(&mut self, row: usize) -> Option<usize> {
        let (index, range) = self
            .reveals
            .iter()
            .enumerate()
            .filter(|(_, range)| range.contains(&row))
            .min_by_key(|(_, range)| range.len())?;
        let first = range.start;
        self.reveals.remove(index);
        self.recompute_visible();
        Some(first)
    }

    /// The reveals, in the order they were made.
    #[must_use]
    pub fn reveals(&self) -> &[Range<usize>] {
        &self.reveals
    }

    /// Put back the reveals a load of the same file kept (#609). The
    /// next `evaluate` shows them.
    pub fn set_reveals(&mut self, reveals: Vec<Range<usize>>) {
        self.reveals = reveals;
    }

    /// Close every reveal (#609). `false` when none was open.
    pub fn close_reveals(&mut self) -> bool {
        if self.reveals.is_empty() {
            return false;
        }
        self.reveals.clear();
        self.recompute_visible();
        true
    }

    /// How many lines are interesting: what the summaries count as matches,
    /// in the TUI and in batch mode alike.
    #[must_use]
    pub fn interesting_count(&self) -> usize {
        self.verdicts
            .iter()
            .filter(|&&verdict| crate::app::viewport::is_interesting(verdict))
            .count()
    }

    /// The lines, shared, for the file view to hold the same copy (#122).
    #[must_use]
    pub(crate) fn shared_lines(&self) -> &Arc<Lines> {
        &self.lines
    }

    /// The rebuild-skip key: unchanged for as long as `visible` is, moved
    /// every time `recompute_visible` (and so `evaluate`) changes it.
    #[must_use]
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// The minimap's rebuild key: unchanged for as long as the verdicts are.
    #[must_use]
    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    /// Recompute `visible` from the existing verdicts and the current mode,
    /// without re-running the filters.
    ///
    /// A verdict depends on the lines and the filters; `visible` depends only
    /// on the verdicts and the mode. So toggling the mode (`H` / `Ctrl-H`)
    /// only needs this, not a full `evaluate` — which matters, since
    /// `evaluate` is O(lines × filters) and this is O(lines).
    ///
    /// Built anew and kept only when it differs from the current set, so
    /// `generation` moves exactly when the rows on screen do. A filter change that leaves the same rows visible — an including
    /// filter swapped for another in dimmed mode —
    /// therefore keeps the viewport's buffer, cursor column and scroll
    /// exactly where they were, which is what the old whole-vector compare
    /// in `apply_view` bought and what the `u64` key keeps (#159). The
    /// compare is O(runs), paid once per filter change here rather than
    /// once per arrow key there. No buffer is kept for the next set (#572):
    /// a set of few runs is a small allocation, and a set of many runs
    /// would double the memory it takes.
    pub fn recompute_visible(&mut self) {
        let next: Visible = shown_rows(
            &self.verdicts,
            &self.reveals,
            self.mode,
            self.anything_including,
            0,
        )
        .collect();
        if next != self.visible {
            self.visible = next;
            self.generation = self.generation.wrapping_add(1);
        }
    }

    /// One style slot per line, for `FileView::set_line_styles`.
    ///
    /// Always covers every line, so a shorter vector can never leave trailing
    /// lines wearing styles computed for a previously loaded file.
    #[cfg(test)]
    #[must_use]
    pub fn line_styles(&self, filters: &ActiveFilters) -> Vec<Option<Style>> {
        self.verdicts
            .iter()
            .map(|verdict| filters.style_for(*verdict))
            .collect()
    }

    #[must_use]
    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// Change which lines are shown. The caller must re-`evaluate` (or, if
    /// the verdicts have not changed, just `recompute_visible`) afterwards.
    pub fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
    }

    /// Source line indices currently on screen, in order.
    #[must_use]
    pub fn visible(&self) -> &Visible {
        &self.visible
    }

    /// The visible lines that `--emit lines` and `:w` write: in hide mode
    /// without the neighbor lines unless `neighbors`. A file too large to
    /// hold whole gives the same lines from [`Shown`].
    pub(crate) fn emitted(&self, neighbors: bool) -> impl Iterator<Item = usize> + '_ {
        let drop_neighbors = self.mode == Mode::FilteredOnly && !neighbors;
        self.visible
            .iter()
            .filter(move |&row| !(drop_neighbors && self.verdicts[row] == Verdict::ContextKeep))
    }

    /// The text of the visible lines, for rebuilding the view's buffer.
    #[cfg(test)]
    #[must_use]
    pub fn visible_lines(&self) -> Vec<String> {
        self.visible_lines_range(0, self.visible.len())
    }

    /// The text of visible rows `start..end`, for rebuilding the view's buffer
    /// from a window rather than the whole visible set.
    ///
    /// The range is clamped rather than panicking on a stale bound: the window
    /// is computed from a pane height captured on the previous frame, and a
    /// filter change between frames can shorten the visible set under it. A
    /// short buffer for one frame is a cosmetic glitch; an index panic takes
    /// the whole TUI down.
    #[must_use]
    pub fn visible_lines_range(&self, start: usize, end: usize) -> Vec<String> {
        self.visible
            .rows(start, end)
            .map(|source| self.lines.line(source).into_owned())
            .collect()
    }

    /// One style slot per *visible* line, aligned with `visible_lines`.
    #[cfg(test)]
    #[must_use]
    pub fn visible_styles(&self, filters: &ActiveFilters) -> Vec<Option<Style>> {
        self.visible_styles_range(filters, 0, self.visible.len())
    }

    /// One style slot per row of visible `start..end`, aligned with
    /// `visible_lines_range` over the same bounds.
    ///
    /// Windowing this matters more than it looks: unlike the gutter numbers,
    /// the style vector was never gated on hiding, so an unfiltered million-line
    /// file rebuilt a million-entry vector on every explorer arrow key.
    #[must_use]
    pub fn visible_styles_range(
        &self,
        filters: &ActiveFilters,
        start: usize,
        end: usize,
    ) -> Vec<Option<Style>> {
        // A visible line its verdict hides shows because a reveal holds it
        // (#609), and it shows as with no filter on: not dimmed.
        let revealed = !shows(self.mode, Verdict::Unmatched, self.anything_including);
        self.visible
            .rows(start, end)
            .map(|source| match self.verdicts[source] {
                Verdict::Unmatched if revealed => None,
                verdict => filters.style_for(verdict),
            })
            .collect()
    }

    /// One flag per *visible* line, aligned with `visible_lines`: whether the
    /// source line after it is hidden.
    ///
    /// Hiding unmatched lines collapses a file into groups of consecutive
    /// matches with nothing on screen to say how much was skipped between
    /// them, so ten matched lines either side of a hundred hidden ones read as
    /// twenty consecutive lines (issue #2). A set flag is where the view draws
    /// the boundary.
    ///
    /// "The next source line is hidden" rather than "another group follows",
    /// so a group running into trailing hidden lines is marked like any other
    /// — the file really does continue below it. The last line of the file has
    /// no next line and is never marked, which is what keeps an unfiltered
    /// document unmarked throughout.
    #[cfg(test)]
    #[must_use]
    pub fn visible_group_ends(&self) -> Vec<bool> {
        self.visible_group_ends_range(0, self.visible.len())
    }

    /// `visible_group_ends` over visible rows `start..end` only.
    ///
    /// **Peeks one row past `end`**, which is the whole reason this is not a
    /// slice of the full vector. A row's mark asks "is the next source line
    /// hidden?", and for the final *visible* row it means "does the file
    /// continue below?". Sliced naively, the window's last row would be
    /// mistaken for the document's last row and marked wrong — a gap marker
    /// appearing or vanishing purely because of where the window happens to
    /// stop. Reading `visible[end]` when it exists keeps every mark
    /// independent of the window.
    #[must_use]
    pub fn visible_group_ends_range(&self, start: usize, end: usize) -> Vec<bool> {
        let next = self.visible.iter_from(start + 1).map(Some);
        self.visible
            .rows(start, end)
            .zip(next.chain(std::iter::repeat(None)))
            .map(|(source, next)| match next {
                Some(next) => next != source + 1,
                // Nothing visible after it: a gap only if the file continues.
                None => source + 1 < self.lines.len(),
            })
            .collect()
    }

    /// Where a source line sits in the visible list, if it is shown at all.
    #[must_use]
    pub fn visible_position(&self, source: usize) -> Option<usize> {
        self.visible.position(source)
    }

    /// The source index of the visible row at `visible_row`.
    #[must_use]
    pub fn source_at(&self, visible_row: usize) -> Option<usize> {
        self.visible.get(visible_row)
    }

    /// The nearest visible source line at or after `source`, falling back to
    /// the last one before it.
    ///
    /// Used when a mode change hides the line the cursor was on: snapping
    /// forward lands on the match the user was navigating towards, and the
    /// backward fallback stops the cursor being lost when nothing follows.
    #[must_use]
    pub fn nearest_visible(&self, source: usize) -> Option<usize> {
        self.visible
            .get(self.visible.rows_before(source))
            .or_else(|| self.visible.last())
    }
}

/// How much of a file's head is examined for a NUL before it is read as text.
pub(crate) const BINARY_SNIFF_BYTES: usize = 8 << 10;

/// The message on the `InvalidData` error `read_lines` returns for a file
/// whose head holds a NUL. `is_binary` recognises it; the file view turns it
/// into its own `<binary file>` message and batch mode prints it as is.
pub(crate) const BINARY_FILE: &str = "binary file";

/// The message for a FIFO, socket or device named as a file (#221).
pub(crate) const NOT_A_FILE: &str = "not a regular file";

/// Refuse, before opening, what an open would get wrong: a directory opens
/// fine on macOS and only the read fails `EISDIR`, and a FIFO's open blocks
/// until a writer appears — for ever, in a scanner thread or a cron job.
/// One `stat`, following symlinks, so a link to a file is a file. A path
/// that cannot be stat'd is left for `File::open` to report in its own
/// words: not found, permission denied.
pub(crate) fn refuse_unreadable(path: &Path) -> io::Result<()> {
    let Ok(meta) = std::fs::metadata(path) else {
        return Ok(());
    };
    let file_type = meta.file_type();
    if file_type.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::IsADirectory,
            "is a directory",
        ));
    }
    if !file_type.is_file() {
        return Err(io::Error::new(io::ErrorKind::Unsupported, NOT_A_FILE));
    }
    Ok(())
}

/// Whether `err` is `read_lines`' own binary-file refusal rather than an OS
/// error.
#[must_use]
pub(crate) fn is_binary(err: &io::Error) -> bool {
    err.kind() == io::ErrorKind::InvalidData && err.to_string() == BINARY_FILE
}

/// The byte order a UTF-16 byte-order mark announced.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Endian {
    Little,
    Big,
}

/// What the sniff made of a file's head.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Sniff {
    /// No NUL in the head: read as lines, decoded lossily from UTF-8.
    Text,
    /// A UTF-16 byte-order mark (#165). Half the bytes are NULs and every
    /// one of them is text; the file is decoded whole in the marked order.
    Utf16(Endian),
    /// A NUL in the head and nothing to explain it.
    Binary,
}

/// Whether the head of `reader` looks like binary rather than text, along with
/// the bytes that had to be read to decide — they are the file's first bytes
/// and belong back in front of the stream.
///
/// A NUL byte is the signal, not a decode error. A decode error says one byte
/// in the file is not UTF-8, which is routine in a log; a NUL in the first few
/// KiB says the file is not a document at all.
///
/// The one exception is UTF-16, which is text made of NULs. A byte-order mark
/// — `FF FE` or `FE FF` — is the only signal short of statistics that the
/// NULs are encoding, not content, so it is the only one read: UTF-16 without
/// a mark is still reported binary, as the README says (#165).
pub(crate) fn sniff<R: Read>(reader: &mut R) -> io::Result<(Sniff, Vec<u8>)> {
    let mut head = Vec::new();
    (&mut *reader)
        .take(BINARY_SNIFF_BYTES as u64)
        .read_to_end(&mut head)?;
    let verdict = match head.first_chunk::<2>() {
        Some([0xff, 0xfe]) => Sniff::Utf16(Endian::Little),
        Some([0xfe, 0xff]) => Sniff::Utf16(Endian::Big),
        _ if head.contains(&0) => Sniff::Binary,
        _ => Sniff::Text,
    };
    Ok((verdict, head))
}

/// The lines of a UTF-16 file whose head `sniff` read into `head` and whose
/// remainder is still in `reader`, decoded in `endian`'s order.
///
/// Whole, not streamed: a line ends at a two-byte `0A 00` (or `00 0A`), and a
/// byte-at-a-time `read_until` would cut it in half, so the file is decoded
/// first and split after. The byte-order mark is dropped, an unpaired
/// surrogate becomes U+FFFD as an undecodable UTF-8 sequence would, and an
/// odd byte at the end — a file cut mid-unit by a preview's byte cap, or
/// simply damaged — is one more U+FFFD rather than an error.
pub(crate) fn read_utf16_lines<R: Read>(
    head: Vec<u8>,
    reader: &mut R,
    endian: Endian,
) -> io::Result<Lines> {
    let mut bytes = head;
    reader.read_to_end(&mut bytes)?;
    let (pairs, odd_byte) = bytes.as_chunks::<2>();
    let mut units: Vec<u16> = pairs
        .iter()
        .map(|&pair| match endian {
            Endian::Little => u16::from_le_bytes(pair),
            Endian::Big => u16::from_be_bytes(pair),
        })
        .collect();
    if !odd_byte.is_empty() {
        units.push(0xfffd);
    }
    let units = units.strip_prefix(&[0xfeff]).unwrap_or(&units);
    Ok(Lines::from_text(String::from_utf16_lossy(units)))
}

/// Read one newline-terminated line, decoded lossily. `None` at end of file.
///
/// Lossy, not fatal: one bad byte in a two-gigabyte log must not cost the
/// other two gigabytes. U+FFFD marks the spot in place and the read carries
/// on, which is the whole difference from `lines()` — that short-circuits the
/// entire file on its first undecodable byte.
pub(crate) fn read_lossy_line<R: BufRead>(
    reader: &mut R,
    buf: &mut Vec<u8>,
) -> io::Result<Option<String>> {
    buf.clear();
    if reader.read_until(b'\n', buf)? == 0 {
        return Ok(None);
    }
    Ok(Some(crate::lines::decode(buf).into_owned()))
}

/// The rows from `first` on that show in `mode`: those their verdict
/// shows, and those a reveal holds that no exclude filter removed. With no
/// reveal, or in dim mode, where a reveal changes nothing, a row costs what
/// it cost before reveals.
fn shown_rows<'a>(
    verdicts: &'a [Verdict],
    reveals: &[Range<usize>],
    mode: Mode,
    anything_including: bool,
    first: usize,
) -> impl Iterator<Item = usize> + 'a {
    let any = mode == Mode::FilteredOnly && !reveals.is_empty();
    let mut revealed = if any { merged(reveals) } else { Vec::new() }
        .into_iter()
        .peekable();
    verdicts
        .iter()
        .enumerate()
        .skip(first)
        .filter(move |&(row, &verdict)| {
            shows(mode, verdict, anything_including)
                || (any && verdict != Verdict::Excluded && {
                    // Rows only grow, so a range that ended is done with.
                    while revealed.next_if(|range| range.end <= row).is_some() {}
                    revealed.peek().is_some_and(|range| range.contains(&row))
                })
        })
        .map(|(row, _)| row)
}

/// `ranges` as sorted ranges that do not overlap or touch.
fn merged(ranges: &[Range<usize>]) -> Vec<Range<usize>> {
    let mut sorted = ranges.to_vec();
    sorted.sort_by_key(|range| range.start);
    let mut out: Vec<Range<usize>> = Vec::with_capacity(sorted.len());
    for range in sorted {
        match out.last_mut() {
            Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
            _ => out.push(range),
        }
    }
    out
}

/// Make the unmatched lines after each match a neighbor line, for as many
/// lines as `reach` gives it, in the order of `verdicts`.
fn sweep<'a>(verdicts: impl Iterator<Item = &'a mut Verdict>, reach: impl Fn(Verdict) -> u32) {
    let mut left = 0_u32;
    for verdict in verdicts {
        if step(&mut left, *verdict, reach(*verdict)) {
            *verdict = Verdict::ContextKeep;
        }
    }
}

/// What a pass on another thread reads (#597): the lines, and what a
/// code filter needs to judge them. `begin_pass` makes one.
#[derive(Debug)]
pub(crate) struct Pass {
    lines: Arc<Lines>,
    path: Option<std::path::PathBuf>,
    code_items: Option<Arc<CodeItems>>,
}

/// The verdicts of `size` lines, from row `start`, for `take_block`.
#[derive(Debug)]
pub(crate) struct Block {
    start: usize,
    verdicts: Vec<Verdict>,
    /// Each filter's lines over the step limit in this block.
    over_limit: Vec<usize>,
    /// The grammar's answers, when this pass found them: the first block
    /// carries them back for the document to keep.
    code_items: Option<Arc<CodeItems>>,
}

impl Pass {
    /// The pass, as blocks of `size` lines in file order. The whole-file
    /// grammar pass, when a filter needs it and the document did not keep
    /// one, runs before the first block.
    pub(crate) fn blocks(self, filters: ActiveFilters, size: usize) -> impl Iterator<Item = Block> {
        let mut found = None;
        let code_items = match self.code_items {
            Some(code_items) => code_items,
            None if filters.needs_kinds() => {
                let code_items = code_items(self.path.as_deref(), &self.lines);
                found = Some(Arc::clone(&code_items));
                code_items
            }
            None => Arc::default(),
        };
        let lines = self.lines;
        let size = size.max(1);
        (0..lines.len()).step_by(size).map(move |start| {
            let mut verdicts = Vec::with_capacity(size);
            let mut over_limit = vec![0; filters.filters().len()];
            let end = (start + size).min(lines.len());
            judge(
                &lines,
                start..end,
                &code_items.kinds,
                &filters,
                &mut verdicts,
                &mut over_limit,
            );
            Block {
                start,
                verdicts,
                over_limit,
                code_items: found.take(),
            }
        })
    }
}

/// The grammar's answer for `lines`: empty for a document with no file, or
/// a file no grammar claims.
fn code_items(path: Option<&Path>, lines: &Lines) -> Arc<CodeItems> {
    Arc::new(
        path.and_then(|path| syntax::code_items(path, lines))
            .unwrap_or_default(),
    )
}

/// Add the verdicts of the lines in `rows` to `verdicts`, and count each
/// filter's lines over the step limit in `over_limit`.
fn judge(
    lines: &Lines,
    rows: std::ops::Range<usize>,
    kinds: &[KindSet],
    filters: &ActiveFilters,
    verdicts: &mut Vec<Verdict>,
    over_limit: &mut [usize],
) {
    let mut pass = filters.pass();
    let mut row = rows.start;
    verdicts.reserve(rows.len());
    lines.each(rows, |line| {
        let kinds = kinds.get(row).copied().unwrap_or(KindSet::EMPTY);
        verdicts.push(pass.verdict_noting(line, kinds, |index| {
            over_limit[index] += 1;
        }));
        row += 1;
    });
}

/// One line of a sweep: whether a line with `verdict` is a neighbor line,
/// with `left` lines of reach still to go. `left` then becomes the reach
/// for the next line, which `count` — this line's own — can extend.
fn step(left: &mut u32, verdict: Verdict, count: u32) -> bool {
    let neighbor = *left > 0 && verdict == Verdict::Unmatched;
    *left = left.saturating_sub(1).max(count);
    neighbor
}

/// Whether a line with `verdict` is visible in `mode`, given whether any
/// including filter is enabled. `Document::recompute_visible`'s rule, and
/// the one `q` under `--emit lines` applies to a file it streams (#351).
#[must_use]
pub(crate) fn shows(mode: Mode, verdict: Verdict, anything_including: bool) -> bool {
    match (mode, verdict) {
        // Excluded lines are gone in both modes; the toggle governs
        // unmatched lines only.
        (_, Verdict::Excluded) => false,
        (Mode::Dimmed, _) => true,
        // A context line stays in hide mode: that is what the sense
        // is for. Only `n` treats it differently from an include.
        // So does a neighbor line, which is what it is.
        (Mode::FilteredOnly, Verdict::Included(_) | Verdict::Context(_) | Verdict::ContextKeep) => {
            true
        }
        // Issue #36: with nothing including, there is nothing to hide
        // *against*, so hiding shows the file rather than blanking the
        // pane. Dimming has always had this guard in `style_for`;
        // hiding never did, which made `Ctrl-H` with no filters — and
        // with only excluding filters — produce an empty view that read
        // as "this file is empty".
        (Mode::FilteredOnly, Verdict::Unmatched) => !anything_including,
    }
}

/// The lines a file read one at a time shows in a mode, with the neighbor
/// lines `Document::evaluate` would mark (ADR 0016), for a reader that
/// cannot look ahead. A line a match to come can still reach back to is
/// held until then, so each line comes out once and in order.
pub(crate) struct Shown<'a> {
    filters: &'a ActiveFilters,
    mode: Mode,
    anything_including: bool,
    /// How far back a match can reach.
    reach: usize,
    /// Unmatched lines since the last one shown, within `reach` of the next.
    behind: VecDeque<(usize, String)>,
    /// How many lines on the last match still reaches forward.
    ahead: u32,
}

impl<'a> Shown<'a> {
    pub(crate) fn new(filters: &'a ActiveFilters, mode: Mode) -> Self {
        Self {
            filters,
            mode,
            anything_including: filters.any_including(),
            reach: filters.neighbor_reach().before as usize,
            behind: VecDeque::new(),
            ahead: 0,
        }
    }

    /// Take line `row`, with `verdict`. `show` gets each line that shows,
    /// as its row and text: the held lines this one reaches back to, then
    /// this one.
    ///
    /// # Errors
    /// Any `show` returns.
    pub(crate) fn line(
        &mut self,
        row: usize,
        text: &str,
        verdict: Verdict,
        mut show: impl FnMut(usize, &str) -> io::Result<()>,
    ) -> io::Result<()> {
        let count = self.filters.neighbor_of(verdict);
        let neighbor = step(&mut self.ahead, verdict, count.after);
        while self
            .behind
            .front()
            .is_some_and(|&(held, _)| held + self.reach < row)
        {
            self.behind.pop_front();
        }
        if neighbor || shows(self.mode, verdict, self.anything_including) {
            let first = row.saturating_sub(count.before as usize);
            for (held, text) in self.behind.drain(..).filter(|&(held, _)| held >= first) {
                show(held, &text)?;
            }
            show(row, text)?;
        } else if verdict == Verdict::Unmatched && self.reach > 0 {
            // The oldest line is out of reach of the next one: its buffer
            // takes this line, so a run of unmatched lines does not allocate.
            let mut held = if self.behind.len() == self.reach {
                self.behind
                    .pop_front()
                    .map(|(_, held)| held)
                    .unwrap_or_default()
            } else {
                String::new()
            };
            held.clear();
            held.push_str(text);
            self.behind.push_back((row, held));
        }
        Ok(())
    }
}

/// Read `path` whole, as lines.
///
/// `File::open` succeeds on a directory on Unix and only fails when read, so
/// that case is refused up front with `IsADirectory`. A file whose head holds
/// a NUL is refused as [`BINARY_FILE`] — unless a byte-order mark says the
/// NULs are UTF-16, in which case it is decoded as such; one that merely
/// holds undecodable bytes is read anyway, a U+FFFD per bad sequence.
/// Anything else the OS refuses comes back verbatim.
///
/// One read into one buffer (#593), not a `String` for each line: on a
/// large log that is several times faster, and so is the free. From
/// [`INDEX_BYTES`] the text is not kept at all: see `Lines::index`.
pub fn read_lines(path: &Path) -> io::Result<Lines> {
    read_lines_with_threshold(path, INDEX_BYTES)
}

/// The size from which `read_lines` keeps only where each line starts
/// (#51). Smaller files are read far more often, and keep the text.
pub const INDEX_BYTES: u64 = 256 << 20;

/// `read_lines`, with an index from `threshold` bytes: what a view job
/// reads with, and the tests take that path with a file of a few bytes.
///
/// The file's size from its metadata only chooses the path. The index is
/// of the bytes the read gets.
pub(crate) fn read_lines_with_threshold(path: &Path, threshold: u64) -> io::Result<Lines> {
    refuse_unreadable(path)?;
    let mut file = File::open(path)?;
    if file.metadata()?.len() < threshold {
        return read_text(&mut file);
    }
    read_sniffed(file, |file, _| Lines::index(file))
}

/// All of `reader`, as lines: `read_lines` without the path, for a reader
/// a preview has capped. A head with a NUL and no byte-order mark is
/// refused as [`BINARY_FILE`].
pub(crate) fn read_text<R: Read>(reader: &mut R) -> io::Result<Lines> {
    read_sniffed(reader, |reader, mut bytes| {
        reader.read_to_end(&mut bytes)?;
        Ok(Lines::from_bytes(bytes))
    })
}

/// The lines of `reader` after a sniff of its head: `text` reads a text
/// file from the reader and the head it read, UTF-16 is decoded whole, and
/// a binary file is refused as [`BINARY_FILE`].
fn read_sniffed<R: Read>(
    mut reader: R,
    text: impl FnOnce(R, Vec<u8>) -> io::Result<Lines>,
) -> io::Result<Lines> {
    match sniff(&mut reader)? {
        (Sniff::Text, head) => text(reader, head),
        (Sniff::Utf16(endian), head) => read_utf16_lines(head, &mut reader, endian),
        (Sniff::Binary, _) => Err(io::Error::new(io::ErrorKind::InvalidData, BINARY_FILE)),
    }
}

/// `read_lines`, one line at a time: `line` gets each line as it is read
/// and says whether to go on (#351). Memory stays at one line however
/// large the file is — except for UTF-16, which is decoded whole, as
/// `read_lines` decodes it.
///
/// `read` counts the bytes taken from the file so far, for a progress
/// report on another thread. Returns whether the file was read to its end:
/// `false` when `line` stopped it.
///
/// # Errors
/// `read_lines`' errors, and any `line` returns.
pub(crate) fn each_line(
    path: &Path,
    read: &std::sync::atomic::AtomicU64,
    mut line: impl FnMut(String) -> io::Result<bool>,
) -> io::Result<bool> {
    refuse_unreadable(path)?;
    let mut reader = BufReader::new(Counted {
        inner: File::open(path)?,
        read,
    });
    let head = match sniff(&mut reader)? {
        (Sniff::Text, head) => head,
        (Sniff::Utf16(endian), head) => {
            for text in read_utf16_lines(head, &mut reader, endian)?.iter() {
                if !line(text.to_string())? {
                    return Ok(false);
                }
            }
            return Ok(true);
        }
        (Sniff::Binary, _) => {
            return Err(io::Error::new(io::ErrorKind::InvalidData, BINARY_FILE));
        }
    };
    // The sniffed bytes are content, so they go back in front of the rest.
    let mut reader = Cursor::new(head).chain(reader);
    let mut buf = Vec::new();
    while let Some(text) = read_lossy_line(&mut reader, &mut buf)? {
        if !line(text)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// A reader that counts the bytes it hands out, for `each_line`.
struct Counted<'a, R> {
    inner: R,
    read: &'a std::sync::atomic::AtomicU64,
}

impl<R: Read> Read for Counted<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.read
            .fetch_add(n as u64, std::sync::atomic::Ordering::Relaxed);
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::{fixture_dir, fixture_file};

    // ---- neighbor lines (#585, ADR 0016) ------------------------------------

    use crate::filter::test_support::with_count;

    fn hidden(lines: &[&str], filters: &ActiveFilters) -> Document {
        let mut document = doc(lines);
        document.set_mode(Mode::FilteredOnly);
        document.evaluate(filters);
        document
    }

    #[test]
    fn hide_mode_keeps_the_lines_around_a_match() {
        let filters = with_count("hit", 1, 2);
        let document = hidden(&["a", "b", "hit", "c", "d", "e"], &filters);
        assert_eq!(document.visible(), &[1, 2, 3, 4]);
        assert_eq!(
            document.verdicts()[1..=4],
            [
                Verdict::ContextKeep,
                Verdict::Included(0),
                Verdict::ContextKeep,
                Verdict::ContextKeep
            ]
        );
    }

    #[test]
    fn a_range_stops_at_the_ends_of_the_file() {
        let filters = with_count("hit", 5, 5);
        let document = hidden(&["hit", "a", "hit"], &filters);
        assert_eq!(document.visible(), &[0, 1, 2]);
    }

    #[test]
    fn two_overlapping_ranges_are_one_band() {
        let filters = with_count("hit", 2, 2);
        let document = hidden(&["a", "hit", "b", "c", "hit", "d", "e", "f"], &filters);
        assert_eq!(document.visible(), &[0, 1, 2, 3, 4, 5, 6]);
    }

    #[test]
    fn an_exclude_filter_removes_a_neighbor_line() {
        let mut filters = with_count("hit", 1, 1);
        filters.add_excluding("noise").expect("valid");
        let document = hidden(&["noise", "hit", "a"], &filters);
        assert_eq!(document.visible(), &[1, 2]);
        assert_eq!(document.verdicts()[0], Verdict::Excluded);
    }

    /// A line that matches a filter keeps what its own filter says.
    #[test]
    fn a_context_line_in_a_range_keeps_its_verdict() {
        let mut filters = with_count("hit", 0, 1);
        filters
            .add_as(
                "note",
                crate::filter::Sense::Context,
                crate::filter::Engine::Standard,
            )
            .expect("valid");
        let document = hidden(&["hit", "note"], &filters);
        assert_eq!(document.verdicts()[1], Verdict::Context(1));
    }

    /// A match inside a range is a line of that range.
    #[test]
    fn a_match_with_no_count_uses_up_a_line_of_the_range() {
        let mut filters = with_count("hit", 0, 2);
        filters.add("other").expect("valid");
        let document = hidden(&["hit", "other", "a", "b"], &filters);
        assert_eq!(document.visible(), &[0, 1, 2]);
    }

    #[test]
    fn a_count_of_zero_keeps_no_neighbors() {
        let filters = with_count("hit", 0, 0);
        let document = hidden(&["a", "hit", "b"], &filters);
        assert_eq!(document.visible(), &[1]);
    }

    #[test]
    fn dim_mode_shows_no_new_lines() {
        let filters = with_count("hit", 1, 1);
        let mut document = doc(&["a", "hit", "b", "c"]);
        document.evaluate(&filters);
        assert_eq!(document.visible(), &[0, 1, 2, 3]);
    }

    #[test]
    fn a_neighbor_line_has_no_filter_colour_and_is_not_dimmed() {
        let filters = with_count("hit", 0, 1);
        let document = hidden(&["hit", "a", "b"], &filters);
        assert_eq!(
            filters.style_for(document.verdicts()[1]),
            None,
            "the default foreground"
        );
        assert_eq!(document.interesting_count(), 1);
    }

    /// Dim: a neighbor line recedes, and its match keeps its colour.
    #[test]
    fn the_flag_dims_a_neighbor_line_and_not_its_match() {
        let mut filters = with_count("hit", 0, 1);
        let document = hidden(&["hit", "a"], &filters);
        let (hit, near) = (document.verdicts()[0], document.verdicts()[1]);
        let colour = filters.style_for(hit);

        filters.toggle_dim_neighbors();
        assert_eq!(filters.style_for(near), Some(filters.dim_style()));
        assert_eq!(filters.style_for(hit), colour);

        filters.toggle_dim_neighbors();
        assert_eq!(filters.style_for(near), None);
    }

    #[test]
    fn a_new_match_in_a_followed_file_reaches_back() {
        let filters = with_count("hit", 1, 0);
        let mut document = hidden(&["a", "b"], &filters);
        assert_eq!(document.visible(), &[] as &[usize]);
        document.append(vec!["hit".into()], false, &filters);
        assert_eq!(document.visible(), &[1, 2]);
    }

    #[test]
    fn an_old_match_reaches_forward_into_a_followed_files_new_lines() {
        let filters = with_count("hit", 0, 2);
        let mut document = hidden(&["hit"], &filters);
        let generation = document.generation();
        document.append(vec!["a".into(), "b".into(), "c".into()], false, &filters);
        assert_eq!(document.visible(), &[0, 1, 2]);
        assert_ne!(document.generation(), generation);
    }

    // ---- code filters (#123) -----------------------------------------

    /// A document that knows its file answers a code filter from the
    /// grammar; lines that start no code item are unmatched whatever they
    /// say, and the pass runs only once.
    #[test]
    fn evaluating_a_code_filter_reads_the_grammar() {
        let mut filters = ActiveFilters::new();
        filters.add_code_item(crate::syntax::Kind::Function);
        let lines = vec![
            "// fn not_a_code_item".to_string(),
            "fn real() {}".to_string(),
            "struct S;".to_string(),
        ];
        let mut document = Document::for_file(Path::new("t.rs"), Lines::from(lines));
        document.evaluate(&filters);
        assert_eq!(
            document.verdicts(),
            [Verdict::Unmatched, Verdict::Included(0), Verdict::Unmatched]
        );
        assert!(document.code_items.is_some(), "the pass ran and was kept");
    }

    /// No file behind the lines, or a file no grammar claims: a code item
    /// filter matches nothing, and a regex filter is unaffected either way.
    #[test]
    fn without_a_grammar_a_code_filter_matches_nothing() {
        let mut filters = ActiveFilters::new();
        filters.add_code_item(crate::syntax::Kind::Function);
        filters.add("real").expect("valid");
        let lines = vec!["fn real() {}".to_string()];
        for mut document in [
            Document::new(Lines::from(lines.clone())),
            Document::for_file(Path::new("app.log"), Lines::from(lines.clone())),
        ] {
            document.evaluate(&filters);
            assert_eq!(document.verdicts(), [Verdict::Included(1)]);
        }
    }

    // ---- end lines (#610) --------------------------------------------------

    const OUTLINE: &[&str] = &[
        "impl Clip {",
        "    fn new() -> Self {",
        "        Self {}",
        "    }",
        "}",
    ];

    /// The `functions` code filter alone.
    fn functions() -> ActiveFilters {
        code_items_of(crate::syntax::Kind::Function)
    }

    /// The `methods` code filter alone: the `fn` of `OUTLINE` is in an
    /// impl, so it is a method (#769).
    fn methods() -> ActiveFilters {
        code_items_of(crate::syntax::Kind::Method)
    }

    /// The code filter for `kind` alone.
    fn code_items_of(kind: crate::syntax::Kind) -> ActiveFilters {
        let mut filters = ActiveFilters::new();
        filters.add_code_item(kind);
        filters
    }

    /// `OUTLINE` as the Rust file it is, evaluated in hide mode.
    fn outline(filters: &ActiveFilters) -> Document {
        hidden_file("t.rs", OUTLINE, filters)
    }

    /// `lines` as the file `path`, evaluated in hide mode.
    fn hidden_file(path: &str, lines: &[&str], filters: &ActiveFilters) -> Document {
        let mut document = Document::for_file(Path::new(path), Lines::from(lines.to_vec()));
        document.set_mode(Mode::FilteredOnly);
        document.evaluate(filters);
        document
    }

    /// The end line of each code item a code filter matches is a
    /// neighbor line: hide mode keeps it, and it is not interesting.
    #[test]
    fn a_code_filter_keeps_the_end_line_of_each_match() {
        let document = outline(&methods());
        assert_eq!(
            document.verdicts(),
            [
                Verdict::Unmatched,
                Verdict::Included(0),
                Verdict::Unmatched,
                Verdict::ContextKeep,
                Verdict::Unmatched,
            ]
        );
        assert_eq!(document.visible(), &[1, 3]);
    }

    /// A code filter keeps the first `comment_lines` comment lines of the
    /// lead comment above each match as neighbor lines (#783), none by
    /// default. `all` keeps the whole lead, with its attribute lines.
    #[cfg(feature = "tree-sitter")]
    #[test]
    fn a_code_filter_keeps_the_lead_comment_lines_by_count() {
        let lines = [
            "/// One.",
            "/// Two.",
            "#[inline]",
            "/// Three.",
            "fn draw() {",
            "}",
        ];
        let document = |comment_lines| {
            let mut filters = functions();
            filters.set_comment_lines(comment_lines);
            hidden_file("t.rs", &lines, &filters)
        };
        assert_eq!(
            document(CommentLines::default()).visible(),
            &[4, 5],
            "none by default"
        );
        assert_eq!(document(CommentLines::Count(2)).visible(), &[0, 1, 4, 5]);
        assert_eq!(document(CommentLines::Count(5)).visible(), &[0, 1, 3, 4, 5]);
        let all = document(CommentLines::All);
        assert_eq!(all.visible(), &[0, 1, 2, 3, 4, 5]);
        assert_eq!(all.verdicts()[0], Verdict::ContextKeep, "a neighbor line");
    }

    /// A Python end line is the last line of the body, which does not read
    /// as an end: hide mode shows only the code-item line.
    #[test]
    fn a_python_code_item_keeps_no_end_line() {
        let lines = ["def area(r):", "    return r * r", "x = 1"];
        let document = hidden_file("t.py", &lines, &functions());
        assert_eq!(document.verdicts()[1], Verdict::Unmatched);
        assert_eq!(document.visible(), &[0]);
    }

    /// With no end line kept, `>` on a Python code item still reveals its
    /// extent, not the gap up to the next visible line.
    #[test]
    fn a_python_code_item_reveals_its_extent() {
        let lines = [
            "def area(r):",
            "    return r * r",
            "x = 1",
            "def f():",
            "    pass",
        ];
        let mut document = hidden_file("t.py", &lines, &functions());
        assert_eq!(document.reveal(0), Some(0..2));
        assert_eq!(document.visible(), &[0, 1, 3]);
    }

    /// An exclude filter still removes an end line, as it removes a
    /// neighbor line.
    #[test]
    fn an_exclude_filter_removes_an_end_line() {
        let mut filters = methods();
        filters.add_excluding("^    }$").expect("valid");
        let document = outline(&filters);
        assert_eq!(document.verdicts()[3], Verdict::Excluded);
        assert_eq!(document.visible(), &[1]);
    }

    /// A regex filter that matches a code-item line keeps no end line:
    /// only a code filter knows the extent.
    #[test]
    fn a_regex_filter_keeps_no_end_line() {
        let mut filters = ActiveFilters::new();
        filters.add("fn new").expect("valid");
        assert_eq!(outline(&filters).visible(), &[1]);
    }

    /// Regex-only sets never pay for the grammar pass.
    #[test]
    fn a_regex_only_set_does_not_run_the_grammar_pass() {
        let filters = {
            let mut set = ActiveFilters::new();
            set.add("fn").expect("valid");
            set
        };
        let mut document = Document::for_file(Path::new("t.rs"), Lines::from(vec!["fn x() {}"]));
        document.evaluate(&filters);
        assert!(document.code_items.is_none());
    }
    use ratatui::style::Modifier;

    fn doc(lines: &[&str]) -> Document {
        Document::new(Lines::from(lines.to_vec()))
    }

    fn set_with(patterns: &[&str]) -> ActiveFilters {
        let mut set = ActiveFilters::new();
        for pattern in patterns {
            set.add(pattern).expect("valid pattern");
        }
        set
    }

    #[test]
    fn a_new_document_has_a_verdict_for_every_line() {
        let document = doc(&["one", "two", "three"]);

        assert_eq!(document.verdicts().len(), document.lines().len());
    }

    #[test]
    fn evaluating_records_each_line_s_verdict() {
        let mut document = doc(&["alpha", "beta", "gamma"]);
        let filters = set_with(&["beta"]);

        document.evaluate(&filters);

        assert_eq!(
            document.verdicts(),
            &[Verdict::Unmatched, Verdict::Included(0), Verdict::Unmatched]
        );
    }

    #[test]
    fn re_evaluating_replaces_the_previous_verdicts() {
        let mut document = doc(&["alpha", "beta"]);
        document.evaluate(&set_with(&["beta"]));

        document.evaluate(&set_with(&["alpha"]));

        assert_eq!(
            document.verdicts(),
            &[Verdict::Included(0), Verdict::Unmatched]
        );
    }

    /// A 1M-line file paid a 16 MB allocation and free on every toggle;
    /// the verdicts are overwritten in place now, so the second `evaluate`
    /// reuses the first one's buffer (#185).
    #[test]
    fn re_evaluating_reuses_the_verdict_allocation() {
        let mut document = doc(&["alpha", "beta", "gamma"]);
        document.evaluate(&set_with(&["beta"]));
        let before = document.verdicts().as_ptr();

        document.evaluate(&set_with(&["alpha"]));

        assert_eq!(
            document.verdicts().as_ptr(),
            before,
            "evaluate allocated a fresh Vec<Verdict>"
        );
        assert_eq!(document.verdicts().len(), 3);
    }

    /// The viewport keys its rebuild-skip on `generation`, so it must move
    /// exactly when the visible set does (#159): a filter change that leaves
    /// the same rows on screen must not disturb the view, and one that
    /// changes them must rebuild.
    #[test]
    fn the_generation_advances_only_when_the_visible_set_changes() {
        let mut document = doc(&["alpha", "beta", "gamma"]);
        let start = document.generation();

        document.evaluate(&set_with(&["beta"]));
        let after_first = document.generation();
        assert_ne!(after_first, start, "the first evaluate fills `visible`");

        // Dimmed mode shows every line an excluding filter did not remove,
        // so a different including filter leaves the same rows on screen.
        document.evaluate(&set_with(&["gamma"]));
        assert_eq!(
            document.generation(),
            after_first,
            "same rows, same generation — the view must not be rebuilt"
        );

        document.set_mode(Mode::FilteredOnly);
        document.recompute_visible();
        assert_ne!(
            document.generation(),
            after_first,
            "hiding changed the rows"
        );
        assert_eq!(document.visible(), &[2]);
    }

    /// `set_mode` alone changes nothing on screen until `recompute_visible`
    /// runs, so it moves nothing here either.
    #[test]
    fn set_mode_alone_leaves_the_generation() {
        let mut document = doc(&["alpha"]);
        document.evaluate(&set_with(&["alpha"]));
        let generation = document.generation();
        document.set_mode(Mode::FilteredOnly);
        assert_eq!(document.generation(), generation);
    }

    // ---- windowed accessors (#7) ---------------------------------------

    /// Everything visible, which is what `visible_lines_range` and friends are
    /// windowing over. `Document::new` leaves `visible` empty until something
    /// evaluates, so an unfiltered pass is the "no filters yet" baseline.
    fn shown(lines: &[&str]) -> Document {
        let mut document = doc(lines);
        document.evaluate(&ActiveFilters::new());
        document
    }

    #[test]
    fn visible_lines_range_returns_only_the_window() {
        let document = shown(&["a", "b", "c", "d", "e"]);

        assert_eq!(
            document.visible_lines_range(1, 4),
            vec!["b".to_string(), "c".to_string(), "d".to_string()]
        );
    }

    /// The window is computed from a pane height captured on the previous
    /// frame, so a filter change can shorten the visible set under it. Clamping
    /// costs a short buffer for one frame; panicking takes the TUI down.
    #[test]
    fn visible_lines_range_clamps_a_stale_end() {
        let document = shown(&["a", "b"]);

        assert_eq!(document.visible_lines_range(1, 999), vec!["b".to_string()]);
    }

    #[test]
    fn visible_lines_range_clamps_a_start_past_the_end() {
        let document = shown(&["a", "b"]);

        let lines = document.visible_lines_range(9, 999);
        assert!(lines.is_empty(), "{lines:?}");
    }

    #[test]
    fn visible_styles_range_lines_up_with_its_window() {
        let mut document = doc(&["alpha", "beta", "gamma"]);
        let filters = set_with(&["beta"]);
        document.evaluate(&filters);

        let windowed = document.visible_styles_range(&filters, 1, 3);

        assert_eq!(windowed.len(), 2);
        assert_eq!(windowed, document.visible_styles(&filters)[1..3].to_vec());
    }

    /// The regression this range method exists to prevent. Row 1 is followed by
    /// a *hidden* line, so it is a group end — and must stay one when the
    /// window stops right after it. Slicing a whole-set vector would give the
    /// same answer; computing the range in isolation, without peeking at
    /// `visible[end]`, would treat row 1 as the document's last row and ask the
    /// wrong question.
    #[test]
    fn visible_group_ends_range_peeks_past_the_window() {
        let mut document = doc(&["keep", "keep", "drop", "keep"]);
        document.set_mode(Mode::FilteredOnly);
        document.evaluate(&set_with(&["keep"]));

        // Visible rows are sources 0, 1, 3 — source 2 is hidden.
        assert_eq!(document.visible(), &[0, 1, 3]);

        let windowed = document.visible_group_ends_range(0, 2);

        assert_eq!(
            windowed,
            vec![false, true],
            "row 1 is followed by a hidden line and must be marked a group end \
             even though the window stops there"
        );
        assert_eq!(windowed, document.visible_group_ends()[0..2].to_vec());
    }

    #[test]
    fn visible_group_ends_range_clamps_a_stale_end() {
        let document = shown(&["a", "b"]);

        assert_eq!(document.visible_group_ends_range(0, 999).len(), 2);
    }

    /// The vector handed to the textarea has one entry per line, so no line is
    /// left to fall through to whatever the previous file's styles were.
    #[test]
    fn line_styles_covers_every_line() {
        let mut document = doc(&["alpha", "beta"]);
        let filters = set_with(&["beta"]);
        document.evaluate(&filters);

        let styles = document.line_styles(&filters);

        assert_eq!(styles.len(), 2);
    }

    #[test]
    fn matching_lines_take_their_filter_s_colour_and_others_dim() {
        let mut document = doc(&["alpha", "beta"]);
        let filters = set_with(&["beta"]);
        document.evaluate(&filters);

        let styles = document.line_styles(&filters);

        assert_eq!(
            styles[1].expect("beta styled").fg,
            filters.filters()[0].style.fg
        );
        assert!(
            styles[0]
                .expect("alpha styled")
                .add_modifier
                .contains(Modifier::DIM),
            "unmatched line not dimmed"
        );
    }

    /// Without filters nothing is dimmed, so an ordinary file looks ordinary.
    #[test]
    fn an_unfiltered_document_styles_nothing() {
        let mut document = doc(&["alpha", "beta"]);
        let filters = ActiveFilters::new();
        document.evaluate(&filters);

        let styles = document.line_styles(&filters);

        assert!(styles.iter().all(Option::is_none));
    }

    #[test]
    fn two_filters_colour_their_lines_differently() {
        let mut document = doc(&["alpha", "beta"]);
        let filters = set_with(&["alpha", "beta"]);
        document.evaluate(&filters);

        let styles = document.line_styles(&filters);

        assert_ne!(styles[0].unwrap().fg, styles[1].unwrap().fg);
    }

    fn set_excluding(patterns: &[&str]) -> ActiveFilters {
        let mut set = ActiveFilters::new();
        for pattern in patterns {
            set.add_excluding(pattern).expect("valid pattern");
        }
        set
    }

    #[test]
    fn dimmed_mode_shows_every_line_that_is_not_excluded() {
        let mut document = doc(&["alpha", "beta", "gamma"]);
        document.evaluate(&set_with(&["beta"]));

        assert_eq!(document.visible(), &[0, 1, 2]);
    }

    /// Excluded lines are gone in both modes — the toggle governs unmatched
    /// lines only.
    #[test]
    fn excluded_lines_are_hidden_even_when_dimmed() {
        let mut document = doc(&["alpha", "noise", "gamma"]);
        document.evaluate(&set_excluding(&["noise"]));

        assert_eq!(document.mode(), Mode::Dimmed);
        assert_eq!(document.visible(), &[0, 2]);
    }

    /// A pass asks the compiled set in one of two ways, and a run of hits
    /// changes the way (#592). The verdicts must be the same through both:
    /// a run of hits long enough to change it, then a run of misses long
    /// enough to change it back, then lines on each side of that.
    #[test]
    fn verdicts_hold_across_runs_of_hits_and_misses() {
        let mut lines = vec!["alpha"; 600];
        lines.extend(["plain"; 600]);
        lines.extend(["noise alpha", "alpha", "plain"]);
        let mut document = doc(&lines);
        let mut filters = set_with(&["alpha"]);
        filters.add_excluding("noise").expect("valid");
        document.evaluate(&filters);

        let mut expected = vec![Verdict::Included(0); 600];
        expected.extend([Verdict::Unmatched; 600]);
        expected.extend([Verdict::Excluded, Verdict::Included(0), Verdict::Unmatched]);
        assert_eq!(document.verdicts(), expected);

        // Follow mode: the lines a file grew by, after a run of misses.
        document.append(vec!["plain".into(); 300], false, &filters);
        document.append(vec!["noise".into(), "alpha".into()], false, &filters);
        expected.extend([Verdict::Unmatched; 300]);
        expected.extend([Verdict::Excluded, Verdict::Included(0)]);
        assert_eq!(document.verdicts(), expected);
    }

    // ---- a pass in blocks (#597) -------------------------------------------

    /// A neighbor range that goes across a block boundary, in each
    /// direction, gives the same verdicts and rows as one `evaluate`. While
    /// the pass runs, only rows that have a verdict show.
    #[test]
    fn a_pass_in_blocks_gives_what_evaluate_gives() {
        let lines = ["a", "b", "hit", "c", "d", "e", "f", "hit", "g", "h"];
        let filters = with_count("hit", 2, 2);
        let whole = hidden(&lines, &filters);

        let mut partial = doc(&lines);
        partial.set_mode(Mode::FilteredOnly);
        let mut blocks = partial.begin_pass(&filters).blocks(filters.snapshot(), 3);
        assert!(partial.visible().is_empty());
        partial.take_block(&filters, blocks.next().expect("a first block"));
        partial.take_block(&filters, blocks.next().expect("a second block"));
        // Rows 0-5 have a verdict. Row 5 is a neighbor of the match on
        // row 7, which is not judged yet.
        assert_eq!(partial.visible(), &[0, 1, 2, 3, 4]);
        for block in blocks {
            partial.take_block(&filters, block);
        }

        assert_eq!(partial.verdicts(), whole.verdicts());
        assert_eq!(partial.visible(), whole.visible());
    }

    /// A code filter reads the grammar before the first block, and
    /// the document keeps the answer as `evaluate` does.
    #[test]
    fn a_pass_in_blocks_reads_the_grammar_once() {
        let mut filters = ActiveFilters::new();
        filters.add_code_item(crate::syntax::Kind::Function);
        let lines = vec![
            "// fn not_a_code_item".to_string(),
            "fn real() {}".to_string(),
            "struct S;".to_string(),
        ];
        let mut document = Document::for_file(Path::new("t.rs"), Lines::from(lines));
        for block in document.begin_pass(&filters).blocks(filters.snapshot(), 2) {
            document.take_block(&filters, block);
        }
        assert_eq!(
            document.verdicts(),
            [Verdict::Unmatched, Verdict::Included(0), Verdict::Unmatched]
        );
        assert!(document.code_items.is_some(), "the pass ran and was kept");
    }

    /// An end line two blocks after its code item still becomes a
    /// neighbor line, as `evaluate` makes it.
    #[test]
    fn a_pass_in_blocks_keeps_an_end_line_in_a_later_block() {
        let filters = methods();
        let lines = Lines::from(OUTLINE.to_vec());
        let mut whole = Document::for_file(Path::new("t.rs"), lines.clone());
        whole.evaluate(&filters);
        let mut document = Document::for_file(Path::new("t.rs"), lines);
        for block in document.begin_pass(&filters).blocks(filters.snapshot(), 2) {
            document.take_block(&filters, block);
        }
        assert_eq!(document.verdicts()[3], Verdict::ContextKeep);
        assert_eq!(document.verdicts(), whole.verdicts());
    }

    /// A lead comment line in a block before its code item still becomes a
    /// neighbor line, and hide mode shows it, as `evaluate` does (#783).
    #[cfg(feature = "tree-sitter")]
    #[test]
    fn a_pass_in_blocks_keeps_a_lead_comment_in_an_earlier_block() {
        let mut filters = functions();
        filters.set_comment_lines(CommentLines::All);
        let lines = Lines::from(vec!["// a", "// b", "// c", "fn f() {", "}"]);
        let mut whole = Document::for_file(Path::new("t.rs"), lines.clone());
        whole.set_mode(Mode::FilteredOnly);
        whole.evaluate(&filters);
        let mut document = Document::for_file(Path::new("t.rs"), lines);
        document.set_mode(Mode::FilteredOnly);
        for block in document.begin_pass(&filters).blocks(filters.snapshot(), 2) {
            document.take_block(&filters, block);
        }
        assert_eq!(document.visible(), &[0, 1, 2, 3, 4]);
        assert_eq!(document.verdicts(), whole.verdicts());
    }

    // ---- reveals (#609) ----------------------------------------------------

    const GAPS: &[&str] = &["hit a", "x", "y", "hit b", "z"];

    /// `>` on a visible line shows every hidden line up to the next visible
    /// one, and the reveal starts on the cursor's line.
    #[test]
    fn a_reveal_shows_the_hidden_lines_up_to_the_next_visible_line() {
        let mut document = hidden(GAPS, &set_with(&["hit"]));
        assert_eq!(document.visible(), &[0, 3]);
        assert_eq!(document.reveal(0), Some(0..3));
        assert_eq!(document.visible(), &[0, 1, 2, 3]);
    }

    /// `<` closes the smallest reveal that holds the row and gives the row
    /// the cursor goes to: the reveal's first.
    #[test]
    fn closing_a_reveal_hides_its_lines_again() {
        let mut document = hidden(GAPS, &set_with(&["hit"]));
        document.reveal(0);
        assert_eq!(document.close_reveal(2), Some(0));
        assert_eq!(document.visible(), &[0, 3]);
        assert_eq!(document.close_reveal(2), None, "nothing holds it now");
    }

    /// A reveal inside another changes nothing on screen until the outer
    /// one closes; then the inner one stays.
    #[test]
    fn an_inner_reveal_stays_when_its_outer_reveal_closes() {
        let mut document = hidden(&["hit", "a", "b", "c", "hit"], &set_with(&["hit"]));
        assert_eq!(document.reveal(0), Some(0..4));
        assert_eq!(document.reveal(2), Some(2..4));
        assert_eq!(document.visible(), &[0, 1, 2, 3, 4]);
        assert_eq!(document.close_reveal(3), Some(2), "the smaller one first");
        assert_eq!(document.reveal(2), Some(2..4));
        assert_eq!(document.close_reveal(1), Some(0));
        assert_eq!(document.visible(), &[0, 2, 3, 4]);
    }

    /// An exclude filter still removes a revealed line, and a filter
    /// change keeps the reveal: it uses file rows, not verdicts.
    #[test]
    fn a_reveal_keeps_through_a_filter_change_and_an_exclude_still_removes() {
        let mut document = hidden(GAPS, &set_with(&["hit"]));
        document.reveal(0);
        let mut filters = set_with(&["hit"]);
        filters.add_excluding("^x$").expect("valid");
        document.evaluate(&filters);
        assert_eq!(document.visible(), &[0, 2, 3]);
    }

    /// A revealed line is not dimmed: it shows as with no filter on, in
    /// full syntax colour. A matched line keeps its filter's colour.
    #[test]
    fn a_revealed_line_renders_as_with_no_filter() {
        let filters = set_with(&["hit"]);
        let mut document = hidden(GAPS, &filters);
        document.reveal(0);
        let hit = filters.style_for(Verdict::included(0));
        assert_eq!(
            document.visible_styles_range(&filters, 0, 4),
            [hit, None, None, hit]
        );
    }

    #[test]
    fn closing_every_reveal_hides_all_their_lines() {
        let mut document = hidden(&["hit", "a", "hit", "b", "hit"], &set_with(&["hit"]));
        document.reveal(0);
        document.reveal(2);
        assert!(document.close_reveals());
        assert_eq!(document.visible(), &[0, 2, 4]);
        assert!(!document.close_reveals(), "none was open");
    }

    // ---- code-item reveals (#611) -----------------------------------------

    /// `>` on the line that starts a code-item reveals its extent, to the
    /// end line, not the gap to the next visible line.
    #[test]
    fn a_reveal_on_a_start_line_shows_the_extent() {
        let mut document = outline(&methods());
        assert_eq!(document.reveal(1), Some(1..4));
        assert_eq!(document.visible(), &[1, 2, 3]);
    }

    /// `>` on an end line reveals the same extent, and `<` there closes it
    /// with the cursor on the start line.
    #[test]
    fn a_reveal_on_an_end_line_shows_the_extent() {
        let mut document = outline(&methods());
        assert_eq!(document.reveal(3), Some(1..4));
        assert_eq!(document.visible(), &[1, 2, 3]);
        assert_eq!(document.close_reveal(3), Some(1));
    }

    /// A code item with no extent — a protocol requirement has no body —
    /// reveals the gap to the next visible line.
    #[test]
    fn a_reveal_on_a_code_item_with_no_extent_shows_the_gap() {
        let lines = &[
            "protocol Store {",
            "    func load() throws",
            "    var count: Int { get }",
            "    func save()",
            "}",
        ];
        let filters = code_items_of(crate::syntax::Kind::Method);
        let mut document = hidden_file("t.swift", lines, &filters);
        assert_eq!(document.visible(), &[1, 3]);
        assert_eq!(document.reveal(1), Some(1..3));
    }

    /// Reveal an impl, reveal one of its functions, close the impl: only
    /// that function stays.
    #[test]
    fn a_function_revealed_inside_an_impl_stays_when_the_impl_closes() {
        let lines = &[
            "impl Clip {",
            "    fn new() -> Self {",
            "        Self {}",
            "    }",
            "    fn len(&self) -> usize {",
            "        0",
            "    }",
            "}",
        ];
        let filters = code_items_of(crate::syntax::Kind::Impl);
        let mut document = hidden_file("t.rs", lines, &filters);
        assert_eq!(document.visible(), &[0, 7]);
        assert_eq!(document.reveal(0), Some(0..8));
        assert_eq!(document.reveal(1), Some(1..4));
        assert_eq!(document.close_reveal(0), Some(0));
        assert_eq!(document.visible(), &[0, 1, 2, 3, 7]);
    }

    // ---- follow mode (#493) -------------------------------------------------

    /// New lines get the verdicts the old ones did, and only the shown
    /// ones join the visible set.
    #[test]
    fn appended_lines_are_filtered_like_the_others() {
        let mut document = doc(&["ERROR one", "fine"]);
        document.set_mode(Mode::FilteredOnly);
        let filters = set_with(&["ERROR"]);
        document.evaluate(&filters);
        let before = document.generation();

        document.append(
            vec!["fine again".into(), "ERROR two".into()],
            false,
            &filters,
        );

        assert_eq!(document.lines().len(), 4);
        assert_eq!(document.visible(), &[0, 3]);
        assert_ne!(document.generation(), before);
    }

    /// The last line had no line end: its new text replaces it, and its
    /// verdict is for the new text.
    #[test]
    fn an_appended_line_can_replace_the_last_one() {
        let mut document = doc(&["fine", "ERR"]);
        document.set_mode(Mode::FilteredOnly);
        let filters = set_with(&["ERROR"]);
        document.evaluate(&filters);
        assert!(document.visible().is_empty(), "{:?}", document.visible());

        document.append(vec!["ERROR".into()], true, &filters);

        assert_eq!(*document.lines(), ["fine", "ERROR"]);
        assert_eq!(document.visible(), &[1]);
    }

    /// Issue #36. With nothing including, there is nothing to hide against, so
    /// hiding shows the file rather than blanking the pane. Dimming has always
    /// had this guard (`style_for`); hiding never did.
    #[test]
    fn hiding_with_no_filters_shows_the_whole_file() {
        let mut document = doc(&["alpha", "beta", "gamma"]);
        document.set_mode(Mode::FilteredOnly);
        document.evaluate(&ActiveFilters::new());

        assert_eq!(document.visible(), &[0, 1, 2]);
    }

    /// The same bug through a second door, unreported until #36 was investigated:
    /// with only excluding filters there is nothing to hide unmatched lines
    /// *against* — the user wants the file minus the noise, not an empty pane.
    #[test]
    fn hiding_with_only_excluding_filters_shows_the_rest_of_the_file() {
        let mut document = doc(&["alpha", "noise here", "gamma"]);
        document.set_mode(Mode::FilteredOnly);
        document.evaluate(&set_excluding(&["noise"]));

        assert_eq!(document.visible(), &[0, 2]);
    }

    /// The guard must not soften a real filter set: a file with no hits still
    /// renders blank, which is exactly what the directory-skim feature needs
    /// "blank" to mean.
    #[test]
    fn a_file_with_no_hits_is_still_blank_when_hiding() {
        let mut document = doc(&["alpha", "beta"]);
        document.set_mode(Mode::FilteredOnly);
        document.evaluate(&set_with(&["ERROR"]));

        let visible = document.visible();
        assert!(visible.is_empty(), "{visible:?}");
    }

    /// The guard is cached at `evaluate` time precisely so that the mode toggle
    /// stays O(lines) and runs no regex — see `recompute_visible`.
    #[test]
    fn the_guard_survives_a_mode_toggle_without_re_evaluating() {
        let mut document = doc(&["alpha", "beta"]);
        document.evaluate(&ActiveFilters::new());

        document.set_mode(Mode::FilteredOnly);
        document.recompute_visible();

        assert_eq!(document.visible(), &[0, 1]);
    }

    #[test]
    fn filtered_only_mode_shows_matches_alone() {
        let mut document = doc(&["alpha", "beta", "gamma", "beta again"]);
        document.set_mode(Mode::FilteredOnly);
        document.evaluate(&set_with(&["beta"]));

        assert_eq!(document.visible(), &[1, 3]);
    }

    #[test]
    fn visible_lines_are_the_text_of_the_visible_indices() {
        let mut document = doc(&["alpha", "beta", "gamma"]);
        document.set_mode(Mode::FilteredOnly);
        document.evaluate(&set_with(&["beta"]));

        assert_eq!(document.visible_lines(), vec!["beta".to_string()]);
    }

    #[test]
    fn visible_styles_line_up_with_visible_lines() {
        let mut document = doc(&["alpha", "beta", "gamma"]);
        let filters = set_with(&["beta"]);
        document.evaluate(&filters);

        assert_eq!(
            document.visible_styles(&filters).len(),
            document.visible().len()
        );
    }

    /// Issue #2. Hiding collapses a file into groups of consecutive matches
    /// separated by invisible gaps; this is what marks where a group stops.
    #[test]
    fn a_group_ends_where_the_next_source_line_is_hidden() {
        let mut document = doc(&["beta", "beta", "alpha", "beta", "beta"]);
        document.set_mode(Mode::FilteredOnly);
        document.evaluate(&set_with(&["beta"]));

        assert_eq!(document.visible(), &[0, 1, 3, 4]);
        assert_eq!(
            document.visible_group_ends(),
            vec![false, true, false, false]
        );
    }

    /// The mark means "the next source line is not shown", so a group running
    /// to the end of the file has nothing after it to mark.
    #[test]
    fn the_last_line_of_the_file_never_ends_a_group() {
        let mut document = doc(&["alpha", "beta"]);
        document.set_mode(Mode::FilteredOnly);
        document.evaluate(&set_with(&["beta"]));

        assert_eq!(document.visible_group_ends(), vec![false]);
    }

    /// Trailing hidden lines are a gap like any other — the group really does
    /// stop there, and the rest of the file is below it.
    #[test]
    fn a_group_ends_where_the_rest_of_the_file_is_hidden() {
        let mut document = doc(&["beta", "alpha"]);
        document.set_mode(Mode::FilteredOnly);
        document.evaluate(&set_with(&["beta"]));

        assert_eq!(document.visible_group_ends(), vec![true]);
    }

    #[test]
    fn nothing_ends_a_group_when_every_line_is_visible() {
        let mut document = doc(&["alpha", "beta", "gamma"]);
        document.evaluate(&set_with(&["beta"]));

        assert_eq!(document.visible_group_ends(), vec![false; 3]);
    }

    #[test]
    fn group_ends_line_up_with_visible_lines() {
        let mut document = doc(&["alpha", "beta", "gamma", "beta again"]);
        document.set_mode(Mode::FilteredOnly);
        document.evaluate(&set_with(&["beta"]));

        assert_eq!(
            document.visible_group_ends().len(),
            document.visible().len()
        );
    }

    #[test]
    fn source_and_visible_positions_map_both_ways() {
        let mut document = doc(&["alpha", "beta", "gamma", "beta again"]);
        document.set_mode(Mode::FilteredOnly);
        document.evaluate(&set_with(&["beta"]));

        assert_eq!(document.visible_position(3), Some(1));
        assert_eq!(document.source_at(1), Some(3));
        assert_eq!(document.visible_position(0), None, "line 0 is hidden");
    }

    /// Toggling into filtered mode from a hidden line snaps forward to the
    /// next match, which is what the user was navigating towards.
    #[test]
    fn nearest_visible_snaps_forward() {
        let mut document = doc(&["alpha", "beta", "gamma", "beta again"]);
        document.set_mode(Mode::FilteredOnly);
        document.evaluate(&set_with(&["beta"]));

        assert_eq!(document.nearest_visible(0), Some(1));
        assert_eq!(document.nearest_visible(2), Some(3));
    }

    /// With no match after it, fall back to the one before rather than losing
    /// the cursor entirely.
    #[test]
    fn nearest_visible_falls_back_to_the_previous_match() {
        let mut document = doc(&["beta", "alpha", "gamma"]);
        document.set_mode(Mode::FilteredOnly);
        document.evaluate(&set_with(&["beta"]));

        assert_eq!(document.nearest_visible(2), Some(0));
    }

    #[test]
    fn nearest_visible_is_none_when_nothing_is_visible() {
        let mut document = doc(&["alpha", "beta"]);
        document.set_mode(Mode::FilteredOnly);
        document.evaluate(&set_with(&["zzz"]));

        let visible = document.visible();
        assert!(visible.is_empty(), "{visible:?}");
        assert_eq!(document.nearest_visible(0), None);
    }

    /// `set_mode` records the mode but does not recompute anything: `visible`
    /// catches up on the next `evaluate`. The task that toggles modes relies on
    /// that ordering, because it captures the cursor's source line against the
    /// *old* mapping before rebuilding.
    #[test]
    fn set_mode_alone_does_not_change_what_is_visible() {
        let mut document = doc(&["alpha", "beta", "gamma"]);
        let filters = set_with(&["beta"]);
        document.evaluate(&filters);
        assert_eq!(document.visible(), &[0, 1, 2]);

        document.set_mode(Mode::FilteredOnly);

        assert_eq!(
            document.mode(),
            Mode::FilteredOnly,
            "the mode was not recorded"
        );
        assert_eq!(
            document.visible(),
            &[0, 1, 2],
            "visible changed before evaluate was called"
        );

        document.evaluate(&filters);
        assert_eq!(document.visible(), &[1], "visible did not catch up");
    }

    /// The point of splitting `recompute_visible` out of `evaluate`: the mode
    /// toggle can refresh `visible` alone, without redoing the verdict pass
    /// (the expensive part on a large document).
    #[test]
    fn recompute_visible_updates_visible_without_rerunning_the_filters() {
        let mut document = doc(&["alpha", "beta", "gamma"]);
        let filters = set_with(&["beta"]);
        document.evaluate(&filters);
        let verdicts_before = document.verdicts().to_vec();

        document.set_mode(Mode::FilteredOnly);
        document.recompute_visible();

        assert_eq!(
            document.visible(),
            &[1],
            "visible did not pick up the new mode"
        );
        assert_eq!(
            document.verdicts(),
            verdicts_before.as_slice(),
            "recompute_visible must not touch the verdicts"
        );
    }

    // ---- reading (#143) -----------------------------------------------------

    #[test]
    fn read_lines_strips_line_ends_and_decodes_lossily() {
        let file = fixture_file("document_read_lossy.log", b"one\r\ntwo\xff\nthree");

        let lines = read_lines(&file).expect("readable");

        assert_eq!(lines, ["one", "two\u{FFFD}", "three"]);
    }

    /// A large file (#51) keeps only where its lines start; a smaller one
    /// keeps its text, as before. The threshold is a few bytes here, so
    /// that a test file reaches it.
    #[test]
    fn read_lines_keeps_an_index_of_a_file_at_the_threshold() {
        let file = fixture_file("document_read_index.log", b"one\r\ntwo\xff\nthree");

        let at = read_lines_with_threshold(&file, 15).expect("readable");
        let under = read_lines_with_threshold(&file, 16).expect("readable");

        assert!(at.is_index());
        assert_eq!(at, ["one", "two\u{FFFD}", "three"]);
        assert!(!under.is_index());
        assert_eq!(under, ["one", "two\u{FFFD}", "three"]);
    }

    /// The sniff still runs first: UTF-16 is decoded whole, as before, and
    /// a binary file is refused.
    #[test]
    fn read_lines_keeps_no_index_of_utf16_or_binary() {
        let utf16 = fixture_file(
            "document_read_index_utf16.txt",
            &utf16(Endian::Little, "hi\nthere\r\n"),
        );
        let binary = fixture_file("document_read_index_binary.bin", b"abc\0def\n");

        let lines = read_lines_with_threshold(&utf16, 1).expect("UTF-16 is text");
        assert!(!lines.is_index());
        assert_eq!(lines, ["hi", "there"]);
        let err = read_lines_with_threshold(&binary, 1).expect_err("binary");
        assert!(is_binary(&err), "not the binary error: {err}");
    }

    #[test]
    fn read_builds_a_document_over_the_file() {
        let file = fixture_file("document_read_document.log", b"a\nb\n");

        let document = Document::read(&file).expect("readable");

        assert_eq!(*document.lines(), ["a", "b"]);
        assert_eq!(document.verdicts().len(), 2, "one verdict slot per line");
    }

    #[test]
    fn read_lines_refuses_a_binary_file() {
        let file = fixture_file("document_read_binary.bin", b"abc\0def\n");

        let err = read_lines(&file).expect_err("a NUL in the head is binary");

        assert!(is_binary(&err), "not the binary error: {err}");
        assert_eq!(err.to_string(), BINARY_FILE);
    }

    /// UTF-16 text is half NUL bytes, and the sniff used to call every such
    /// file binary (#165). A byte-order mark says what the NULs are: the
    /// file is decoded, the mark dropped, and the lines come out as they
    /// would from the same text in UTF-8.
    #[test]
    fn read_lines_decodes_utf16_with_a_byte_order_mark() {
        let le = fixture_file(
            "document_read_utf16le.txt",
            &utf16(Endian::Little, "hi\nthere\r\n"),
        );
        let be = fixture_file(
            "document_read_utf16be.txt",
            &utf16(Endian::Big, "hi\nthere\r\n"),
        );

        assert_eq!(read_lines(&le).expect("UTF-16 LE is text"), ["hi", "there"]);
        assert_eq!(read_lines(&be).expect("UTF-16 BE is text"), ["hi", "there"]);
    }

    /// The same lenience as UTF-8: an unpaired surrogate and a stray odd byte
    /// at the end each become U+FFFD, and the rest of the file survives.
    #[test]
    fn read_lines_decodes_damaged_utf16_lossily() {
        let mut bytes = utf16(Endian::Little, "ok\n");
        bytes.extend_from_slice(&[0x00, 0xd8]); // a lone high surrogate
        bytes.extend_from_slice(&utf16_body(Endian::Little, "x\n"));
        bytes.push(0x41); // an odd trailing byte
        let file = fixture_file("document_read_utf16_damaged.txt", &bytes);

        assert_eq!(
            read_lines(&file).expect("damage is lossy, not fatal"),
            ["ok", "\u{fffd}x", "\u{fffd}"]
        );
    }

    /// Without a byte-order mark the NULs are still the verdict: the rule the
    /// README documents is unchanged, only its exception is new.
    #[test]
    fn read_lines_still_refuses_utf16_without_a_byte_order_mark() {
        let file = fixture_file(
            "document_read_utf16_no_bom.txt",
            &utf16_body(Endian::Little, "hi\n"),
        );

        let err = read_lines(&file).expect_err("no mark, so the NULs are binary");

        assert!(is_binary(&err), "not the binary error: {err}");
    }

    /// `text` in UTF-16 with `endian`'s byte order, byte-order mark first.
    fn utf16(endian: Endian, text: &str) -> Vec<u8> {
        let mut bytes = match endian {
            Endian::Little => vec![0xff, 0xfe],
            Endian::Big => vec![0xfe, 0xff],
        };
        bytes.extend(utf16_body(endian, text));
        bytes
    }

    /// `text` in UTF-16 with `endian`'s byte order and no mark.
    fn utf16_body(endian: Endian, text: &str) -> Vec<u8> {
        text.encode_utf16()
            .flat_map(|unit| match endian {
                Endian::Little => unit.to_le_bytes(),
                Endian::Big => unit.to_be_bytes(),
            })
            .collect()
    }

    #[test]
    fn read_lines_refuses_a_directory_up_front() {
        let dir = fixture_dir("document_read_dir");

        let err = read_lines(&dir).expect_err("a directory is not a file");

        assert_eq!(err.kind(), io::ErrorKind::IsADirectory);
        assert_eq!(err.to_string(), "is a directory");
        assert!(!is_binary(&err));
    }

    /// A FIFO blocks `File::open` until a writer appears and a socket cannot
    /// be opened as a file at all; neither has an end to read to. Refused by
    /// a stat before the open, so the caller never blocks (#221).
    #[cfg(unix)]
    #[test]
    fn read_lines_refuses_a_non_regular_file_before_opening_it() {
        let dir = fixture_dir("document_read_socket");
        let sock = dir.join("sock");
        let _listener = std::os::unix::net::UnixListener::bind(&sock).expect("bind");

        let err = read_lines(&sock).expect_err("a socket is not a file");

        assert_eq!(err.kind(), io::ErrorKind::Unsupported);
        assert_eq!(err.to_string(), NOT_A_FILE);
        assert!(!is_binary(&err));
    }

    #[test]
    fn read_lines_reports_a_missing_file_as_not_found() {
        let err =
            read_lines(Path::new("target/document_read_no_such_file.log")).expect_err("missing");

        assert_eq!(err.kind(), io::ErrorKind::NotFound);
    }
}
