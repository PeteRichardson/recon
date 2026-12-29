//! The pane listing the filters that have been defined.
//!
//! It renders from a borrowed `ActiveFilters` rather than owning one: `App` owns
//! the set, and a copy here could go stale the moment a filter changed.
//!
//! Since #129 the pane has two levels. [`rows`] is the one description of
//! what is on screen — the scratch set's filters with no header of their
//! own, then each named set as a header row with its
//! filters beneath it while it is enabled. Labels, styles, keys and height all
//! derive from that list, so they cannot disagree about what a row is.

use super::FilterCommand;
use super::listmotion::ListMotion;
use crate::filter::{ActiveFilters, Engine, Sense};
#[cfg(test)]
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::prelude::{Buffer, Color, Modifier, Rect, Style};
use ratatui::widgets::{List, ListItem, StatefulWidget};
use unicode_width::UnicodeWidthStr;

/// Rows of chrome the pane needs on top of one row per filter.
const BORDERS: u16 = 2;

/// Candidate texts for the pane's single row when no filter is defined,
/// longest first. `render` draws the first one that fits the column.
///
/// The pane is on screen whenever the explorer is, so with an empty set it
/// would otherwise be a titled box with nothing in it — space taken and
/// nothing said. Naming the binding that fills it turns that row into the one
/// place `f i` is discoverable without reading the README.
///
/// `f i`, not `i`, because the hint has to be right wherever focus happens to
/// be — and it is: `f` focuses this pane, and pressing it while the pane
/// already has focus is a no-op, so the pair works from anywhere.
///
/// Three forms rather than one because the column is sized by the *explorer*
/// (see `preferred_width`), and a directory of short names leaves well under
/// 16 columns inside the borders — the full sentence would then never be
/// drawn at all.
///
/// The bare `f i` exists because the binding grew a second key: a directory of
/// names as short as `log.txt` gives the pane 7 content columns, which fitted
/// the old `press f` exactly and does not fit `press f i`. Dropping to the
/// keys alone keeps the binding visible there rather than trading it away for
/// the politer wording. Below 3 columns `render` draws none of them: half a
/// sentence of advice is worse than none.
///
/// `keys` is what the keymap in force binds to the pair, not a literal
/// `f i` (#386): a hint that names a key a rebind took gives a wrong
/// instruction.
fn empty_hints(keys: &str) -> [String; 3] {
    [
        format!("press {keys} to add"),
        format!("press {keys}"),
        keys.to_string(),
    ]
}

/// Columns a named set's filters are indented under their header.
const INDENT: &str = "  ";

/// After the name of a filter the model wrote from its prompt (#321): the
/// filter is generated only while its `generated_from` agrees with the
/// prompt and the pattern. A star, as a set header's `*` says it has
/// profiles, but a different one.
pub(crate) const GENERATED_MARK: &str = " ✦";

/// Before the reason a filter's reference is broken (#473), which is why
/// the filter matches nothing, and before the count of lines an advanced
/// filter gave up on at the step limit (#474).
const BROKEN_MARK: &str = " ⚠ ";

/// After the name of an advanced filter (#474): Oniguruma reads its
/// pattern, with lookaround and a step limit.
pub(crate) const ADVANCED_MARK: &str = " [adv]";

/// One row of the pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Row {
    /// The `press f i to add` hint, shown while the user has typed no filter.
    /// A row rather than a substitute for the whole list
    /// (#127): the pane is never empty now that a built-in set is always
    /// present, and the hint has to sit above that set's header. Inert to
    /// every key.
    Hint,
    /// A named set's header, by set index. Never 0: the scratch set draws no
    /// header, which is what keeps a user with no `filters.toml` looking at
    /// exactly the pane they had before sets existed.
    Header(usize),
    /// A filter, by known-list index.
    Filter(usize),
    /// A built-in set's filter, by known-list index (#127). Toggled like
    /// any filter; unnumbered, uncoloured, and refused by `d` and `c`.
    BuiltIn(usize),
    /// The head of the Require section (#548): the scratch set's require
    /// filters are listed under it, above its other filters. `Enter`
    /// switches them all.
    Require,
}

/// The pane, top to bottom: the scratch set's filters; then, for each
/// listed named set in pane order, a header and —
/// only while the set is enabled — its filters. An unlisted set has no row
/// at all (#282), so the numbers run on across it.
///
/// A disabled set is one `[ ]` row and an enabled set whose filters are all
/// off is a `[x]` row over a column of `[ ]` rows. They mean different
/// things and the pane says so.
pub(crate) fn rows(filters: &ActiveFilters) -> Vec<Row> {
    let mut out = Vec::new();
    if filters.row_count() == 0 && filters.soloed().is_none() {
        out.push(Row::Hint);
    }
    // While soloed the pane is the soloed set alone: the scratch rows and
    // every other header are absent until `s` restores them. That is what
    // "isolated" means (#132).
    let filter_row = |index: usize| {
        if filters.is_user_authored(index) {
            Row::Filter(index)
        } else {
            Row::BuiltIn(index)
        }
    };
    if let Some(set) = filters.soloed() {
        out.push(Row::Header(set));
        out.extend(filters.filters_in(set).map(|(index, _)| filter_row(index)));
        return out;
    }
    // The scratch set's require filters first, under a head of their own
    // (#548): they remove files from the explorer, and are seen together.
    if filters.require_rows().next().is_some() {
        out.push(Row::Require);
    }
    out.extend(filters.require_rows().map(Row::Filter));
    out.extend(
        filters
            .filters_in(0)
            .filter(|(_, filter)| filter.sense != Sense::Require)
            .map(|(index, _)| Row::Filter(index)),
    );
    for (set, meta) in filters.sets().iter().enumerate().skip(1) {
        if !meta.listed {
            continue;
        }
        out.push(Row::Header(set));
        if meta.enabled {
            out.extend(filters.filters_in(set).map(|(index, _)| filter_row(index)));
        }
    }
    out
}

/// The user-authored filters in pane order: `numbered()[n - 1]` is the
/// known-list index of the filter the pane labels `n`, and the one the `n`
/// key toggles (#120 §14). One walk for both, so the label and the key
/// cannot disagree. Built-in filters are unnumbered and absent.
pub(crate) fn numbered(filters: &ActiveFilters) -> Vec<usize> {
    rows(filters)
        .into_iter()
        .filter_map(|row| match row {
            Row::Filter(index) => Some(index),
            _ => None,
        })
        .collect()
}

/// The pane's own state: where the cursor is and whether it has focus.
/// Both private (#169), as on the other two panes since #81 — `set_active`
/// is the one writer of `active`, and the cursor moves only through the
/// motions below, so `App` cannot leave it somewhere the rows do not reach.
#[derive(Debug, Default)]
pub(crate) struct FilterList {
    /// The cursor over the rows, and the page size (#194).
    list: ListMotion,
    active: bool,
}

impl FilterList {
    pub(crate) fn selected(&self) -> Option<usize> {
        self.list.selected()
    }

    /// Put the cursor on `row`, for tests that set up a position by hand.
    /// Production moves it only through the motions, which clamp.
    #[cfg(test)]
    pub(crate) fn select(&mut self, row: usize) {
        self.list.select(Some(row));
    }

    /// Give or take focus. The only writer of `active`.
    pub(crate) fn set_active(&mut self, active: bool) {
        self.active = active;
    }

    pub(crate) fn select_next(&mut self, len: usize) {
        self.list.select_next(len);
    }

    pub(crate) fn select_previous(&mut self, len: usize) {
        self.list.select_previous(len);
    }

    pub(crate) fn select_first(&mut self, len: usize) {
        self.list.select_first(len);
    }

    pub(crate) fn select_last(&mut self, len: usize) {
        self.list.select_last(len);
    }

    /// Move by `delta` rows, clamping at both ends. Positive is down.
    pub(crate) fn move_by(&mut self, delta: isize, len: usize) {
        self.list.move_by(delta, len);
    }

    fn page_rows(&self) -> usize {
        self.list.page_rows()
    }

    /// Put the cursor back on `row` after the rows changed around it (#284),
    /// or leave it alone when `row` is gone from `rows`.
    pub(crate) fn follow(&mut self, row: Row, rows: &[Row]) {
        if let Some(index) = rows.iter().position(|r| *r == row) {
            self.list.select(Some(index));
        }
    }

    /// Pull the selection back into range after the list has shrunk, and drop
    /// it entirely when nothing is left.
    pub(crate) fn clamp_selection(&mut self, len: usize) {
        self.list.clamp(len);
    }

    /// Carry out `action`, reporting any change `App` must make to the
    /// filter set.
    ///
    /// Selection movement is handled here because it is the pane's own
    /// state; mutations are only reported, never applied, because the
    /// `ActiveFilters` they act on belongs to `App` — this pane only borrows one
    /// to render it. `rows` is what the pane is showing, from [`rows`], so
    /// the action and the label agree on which filter or set a row
    /// addresses.
    ///
    /// The same action means something different depending on the row it
    /// lands on — `FiltersDelete` is `Delete` on a filter and read-only on a
    /// built-in or a header — so the verb
    /// half of this match is on `(action, row)`, not `action` alone. The
    /// motion arms sit above the row lookup and run with no selection at
    /// all; the verb arms sit below it, since a verb with nothing selected
    /// has nothing to act on.
    pub(crate) fn perform(
        &mut self,
        action: crate::keymap::ActionId,
        rows: &[Row],
    ) -> Option<FilterCommand> {
        use crate::keymap::ActionId as A;
        let page = isize::try_from(self.page_rows()).unwrap_or(isize::MAX);
        let half = isize::try_from((self.page_rows() / 2).max(1)).unwrap_or(isize::MAX);
        match action {
            A::FiltersDown => {
                self.select_next(rows.len());
                return None;
            }
            A::FiltersUp => {
                self.select_previous(rows.len());
                return None;
            }
            // Shared list motions (#120 §3), same meaning as the other panes.
            A::FiltersGotoStart => {
                self.select_first(rows.len());
                return None;
            }
            A::FiltersGotoEnd => {
                self.select_last(rows.len());
                return None;
            }
            // `Ctrl-d` used to read as plain `d` and delete the selected
            // filter, which is why this pane once dropped every CONTROL key
            // outright before looking at its code. The table's exact
            // matching retires that guard: `Ctrl-d` is its own action here,
            // distinct from `FiltersDelete`'s plain `d`, so the half-page
            // motion runs and the delete arm below never sees it.
            A::FiltersHalfPageDown => {
                self.move_by(half, rows.len());
                return None;
            }
            A::FiltersHalfPageUp => {
                self.move_by(-half, rows.len());
                return None;
            }
            A::FiltersPageDown => {
                self.move_by(page, rows.len());
                return None;
            }
            A::FiltersPageUp => {
                self.move_by(-page, rows.len());
                return None;
            }
            _ => {}
        }
        let row = rows.get(self.selected()?).copied()?;
        match (action, row) {
            // Not `space`: #48 made `space` the global peek, because a key
            // that toggles a filter in this pane and flips hide mode
            // everywhere else is the pane-dependent meaning that change
            // exists to remove.
            //
            // `Enter` is also the key that *commits* the prompt `c`, `i` and
            // `x` open, which is why it was left unbound here until now — a
            // doubled press would commit a pattern and then silently switch a
            // filter off. `App` swallows exactly one `Enter` immediately after
            // a commit; see `swallow_next_enter` in `app/mod.rs`. The guard lives
            // there rather than here because only `App` knows a prompt closed.
            (A::FiltersToggle, row) => Self::toggle_command(row),
            (A::FiltersDelete, Row::Filter(index)) => Some(FilterCommand::Delete(index)),
            // `c` for change, as in vim.
            (A::FiltersEdit, Row::Filter(index)) => Some(FilterCommand::Edit(index)),
            // `C`: `c` in the filter editor (#313).
            (A::FiltersEditorOpen, Row::Filter(index)) => Some(FilterCommand::EditInEditor(index)),
            // `m` as in *metadata*: the filter keeps showing its lines but
            // stops choosing files in the explorer (#119).
            (A::FiltersContext, Row::Filter(index) | Row::BuiltIn(index)) => {
                Some(FilterCommand::ToggleContext(index))
            }
            // `&` as in *and*: a require row for the selected filter (#548).
            (A::FiltersRequire, Row::Filter(index) | Row::BuiltIn(index)) => {
                Some(FilterCommand::Require(index))
            }
            // A built-in filter is recon's: switch it, but do not delete or
            // rewrite it (#127).
            (A::FiltersDelete | A::FiltersEdit | A::FiltersEditorOpen, Row::BuiltIn(_)) => {
                Some(FilterCommand::BuiltInIsReadOnly)
            }
            // A set is defined by the file, and the pane says so rather than
            // doing nothing (#120's "no silent keys").
            (
                A::FiltersDelete | A::FiltersEdit | A::FiltersEditorOpen | A::FiltersContext,
                Row::Header(_),
            ) => Some(FilterCommand::SetIsReadOnly),
            // `a` as in *apply*: a profile is a set verb, so on a filter row
            // it is nothing.
            (A::FiltersProfile, Row::Header(set)) => Some(FilterCommand::PickProfile(set)),
            // `s` as in *solo*, a set verb too. `R` is uppercase because `r`
            // is the global refresh-from-disk; it acts on every set, so the
            // row does not matter.
            (A::FiltersSolo, Row::Header(set)) => Some(FilterCommand::Solo(set)),
            // The Require head is not a filter, and not a set from a file.
            (
                A::FiltersDelete
                | A::FiltersEdit
                | A::FiltersEditorOpen
                | A::FiltersContext
                | A::FiltersRequire,
                Row::Require,
            ) => Some(FilterCommand::NotAFilter),
            (A::FiltersReset, _) => Some(FilterCommand::Reset),
            _ => None,
        }
    }

    /// What `Enter` does on `row`: switch the thing it names. Shared with
    /// `click`, so a click and `Enter` cannot drift apart on which rows
    /// toggle what (#58). The hint row is inert to both.
    fn toggle_command(row: Row) -> Option<FilterCommand> {
        match row {
            Row::Filter(index) | Row::BuiltIn(index) => Some(FilterCommand::Toggle(index)),
            Row::Header(set) => Some(FilterCommand::ToggleSet(set)),
            Row::Require => Some(FilterCommand::ToggleRequire),
            Row::Hint => None,
        }
    }

    /// A click `line` rows below the pane's top border: put the cursor on
    /// that row and report what `Enter` there would do (#58). A click below
    /// the last row moves nothing and reports nothing.
    pub(crate) fn click(&mut self, line: u16, rows: &[Row]) -> Option<FilterCommand> {
        let row = self.list.row_at(line);
        let target = *rows.get(row)?;
        self.list.select(Some(row));
        Self::toggle_command(target)
    }

    /// Columns needed for the widest row.
    ///
    /// Two borders and the widest row. There is no selection marker to
    /// reserve room for — #15 removed it from both panes; #19 brings it back
    /// as a setting.
    ///
    /// Deliberately does **not** account for `empty_hints`: the hint is
    /// guidance, not content. `App::filter_wanted` floors the automatic width
    /// at `MIN_AUTO_FILTER_WIDTH`, which already holds the longest hint, and
    /// `render` picks a shorter form, or none, when a drag or a narrow
    /// terminal leaves less.
    pub(crate) fn preferred_width(&self, filters: &ActiveFilters) -> u16 {
        let longest = Self::texts(filters, None)
            .iter()
            .filter(|(row, _)| *row != Row::Hint)
            .map(|(_, text)| UnicodeWidthStr::width(text.as_str()))
            .max()
            .unwrap_or(0);
        u16::try_from(longest + BORDERS as usize).unwrap_or(u16::MAX)
    }

    /// Every row with its text, in pane order.
    ///
    /// Filter rows are numbered by a running count over the rows shown, top
    /// to bottom and continuously across sets. Numbers are labels, not
    /// addresses — nothing binds a digit to a filter — so enabling a set
    /// renumbers the rows below it the same way deleting a filter does.
    fn texts(filters: &ActiveFilters, kept: Option<(usize, usize)>) -> Vec<(Row, String)> {
        let numbered = numbered(filters);
        let mut next = 0;
        rows(filters)
            .into_iter()
            .map(|row| {
                // Built-in filters (#127) take no number: numbering, like the
                // palette, runs over what the user wrote. `numbered` is built
                // by the same walk over `rows`, in the same order, so a
                // running index into it — rather than a search per row — is
                // enough to keep the label and the `n` key in agreement.
                let label = match row {
                    Row::Filter(index) if numbered.get(next) == Some(&index) => {
                        next += 1;
                        // Two digits, as typed (#340): `02`, not `2`.
                        format!("{next:02}")
                    }
                    _ => "  ".to_string(),
                };
                (row, Self::row_text(filters, row, &label, kept))
            })
            .collect()
    }

    /// One row's text: its number or `/`, whether it is on, which way it
    /// filters, its name, and `GENERATED_MARK` when the model wrote its
    /// pattern from its prompt (#321) — or, for a header, the set's flag
    /// and name.
    ///
    /// The sense is spelled out because excluding filters carry no colour —
    /// nothing else on the row would distinguish them. A header carries `*`
    /// when the set has profiles, so the picker key (#130) is discoverable.
    fn row_text(
        filters: &ActiveFilters,
        row: Row,
        number: &str,
        kept: Option<(usize, usize)>,
    ) -> String {
        match row {
            // How many of the explorer's files are marked (#548): what the
            // require rows leave, while they take effect.
            Row::Require => match kept {
                Some((marked, files)) => format!("Require  {marked} of {files} files"),
                None => "Require".to_string(),
            },
            // `render` swaps in the form that fits the keys in force.
            Row::Hint => String::new(),
            Row::Header(set) => {
                let meta = &filters.sets()[set];
                let star = if meta.profiles.is_empty() { "" } else { " *" };
                let solo = if filters.soloed() == Some(set) {
                    " solo"
                } else {
                    ""
                };
                format!("[{}] {}{star}{solo}", mark(meta.enabled), meta.name)
            }
            Row::Filter(index) | Row::BuiltIn(index) => {
                let filter = &filters.filters()[index];
                // A require row sits under the Require head as a set's
                // filters sit under theirs.
                let indent = if filter.set == 0 && filter.sense != Sense::Require {
                    ""
                } else {
                    INDENT
                };
                let generated = if filter.is_generated() {
                    GENERATED_MARK
                } else {
                    ""
                };
                let broken = filter
                    .predicate
                    .broken()
                    .map(|broken| format!("{BROKEN_MARK}{broken}"))
                    .unwrap_or_default();
                // A require row's text is always advanced (#548): the mark
                // would say nothing.
                let advanced = if filter.predicate.engine() == Engine::Advanced
                    && filter.predicate.also().is_none()
                {
                    ADVANCED_MARK
                } else {
                    ""
                };
                let over = match filters.over_limit(index) {
                    0 => String::new(),
                    1 => format!("{BROKEN_MARK}1 line over the step limit"),
                    n => format!("{BROKEN_MARK}{n} lines over the step limit"),
                };
                format!(
                    "{indent}{number}[{}] {} {}{generated}{advanced}{broken}{over}",
                    mark(filter.enabled),
                    sense_word(filter.sense),
                    filter.display_name()
                )
            }
        }
    }

    /// How one row is painted.
    ///
    /// An including filter wears its own colour, so the pane and the file
    /// view agree at a glance. Disabled rows and disabled
    /// headers take `DIM_STYLE` — the file view's precedent for dimming:
    /// `Modifier::DIM` alone is silently ignored by many terminals, so an
    /// explicit grey foreground is what actually shows the difference, and
    /// the `[ ]` marker still carries the signal if colour fails.
    fn row_style(filters: &ActiveFilters, row: Row) -> Style {
        // The background's grey (#231), not the constant: the pane and the
        // file view must dim alike.
        let dim = filters.dim_style();
        match row {
            Row::Hint => dim,
            Row::Require
                if filters
                    .require_rows()
                    .any(|index| filters.filters()[index].enabled) =>
            {
                Style::default()
            }
            Row::Require => dim,
            Row::Header(set) if filters.sets()[set].enabled => Style::default(),
            Row::Header(_) => dim,
            Row::Filter(index) | Row::BuiltIn(index) => {
                let filter = &filters.filters()[index];
                if !filter.enabled {
                    return dim;
                }
                match filter.sense {
                    Sense::Include | Sense::Context | Sense::Require => filter.style,
                    Sense::Exclude => Style::default().fg(Color::DarkGray),
                }
            }
        }
    }

    /// `add_keys` is the keys that add a filter from anywhere, `f i` by
    /// default; `None` when a rebind left one of them with no key, and then
    /// the hint row is blank rather than wrong.
    pub(crate) fn render(
        &mut self,
        filters: &ActiveFilters,
        add_keys: Option<&str>,
        kept: Option<(usize, usize)>,
        area: Rect,
        buf: &mut Buffer,
    ) {
        // The hint takes the longest of its forms that fits the column, and
        // is blanked rather than clipped when none does: a drag or a narrow
        // terminal can leave the column narrower than the hint (see
        // `preferred_width`), which is an expected state, not a broken one,
        // and half a sentence of advice is worse than none. `DIM_STYLE`
        // is the same grey the disabled rows use, so it reads as chrome.
        let interior = area.width.saturating_sub(BORDERS) as usize;
        let hint = add_keys
            .map(empty_hints)
            .and_then(|hints| {
                hints
                    .into_iter()
                    .find(|hint| UnicodeWidthStr::width(hint.as_str()) <= interior)
            })
            .unwrap_or_default();
        let items: Vec<ListItem> = Self::texts(filters, kept)
            .into_iter()
            .map(|(row, text)| {
                let text = if row == Row::Hint { hint.clone() } else { text };
                ListItem::new(text).style(Self::row_style(filters, row))
            })
            .collect();

        let mut highlight = Style::new().add_modifier(Modifier::REVERSED);
        if self.active {
            highlight = highlight.fg(Color::Green);
        }

        let list = List::new(items)
            .block(crate::widgets::pane_block("Filters", self.active))
            .highlight_style(highlight);
        self.list.rendered(area.height.saturating_sub(BORDERS));
        StatefulWidget::render(&list, area, buf, self.list.state_mut());
    }
}

fn mark(enabled: bool) -> char {
    if enabled { 'x' } else { ' ' }
}

fn sense_word(sense: Sense) -> &'static str {
    match sense {
        Sense::Include => "inc",
        Sense::Context => "ctx",
        Sense::Exclude => "exc",
        Sense::Require => "req",
    }
}

#[cfg(test)]
impl FilterList {
    /// `perform`'s predecessor: it took the raw key and resolved it itself,
    /// against exactly the scope `App::handle_filter_key` resolves against
    /// in production now. Kept test-only so the dozens of tests already
    /// written against a key, rather than an action, need no change (task 6,
    /// #199).
    fn handle_key(&mut self, key: KeyEvent, rows: &[Row]) -> Option<FilterCommand> {
        let pressed = crate::keymap::normalise(key);
        let action =
            crate::keymap::Keymap::default().resolve(crate::keymap::Scope::Filters, pressed)?;
        self.perform(action, rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filter::DIM_STYLE;

    /// The keys the default keymap gives the hint.
    const ADD_KEYS: &str = "f i";

    /// #386: the hint names the keys it is given, so a rebind moves it.
    #[test]
    fn the_hint_names_the_keys_in_force() {
        let mut list = FilterList::default();
        let filters = ActiveFilters::new();
        let area = Rect::new(0, 0, 30, 3);
        let mut buf = Buffer::empty(area);

        list.render(&filters, Some("g a"), None, area, &mut buf);

        let text: String = (0..area.width).map(|col| buf[(col, 1)].symbol()).collect();
        assert!(text.contains("press g a to add"), "{text:?}");
    }

    /// A pair a rebind left without a key draws no hint rather than half of
    /// one.
    #[test]
    fn an_unbound_pair_draws_no_hint() {
        let mut list = FilterList::default();
        let filters = ActiveFilters::new();
        let area = Rect::new(0, 0, 30, 3);
        let mut buf = Buffer::empty(area);

        list.render(&filters, None, None, area, &mut buf);

        let text: String = (0..area.width).map(|col| buf[(col, 1)].symbol()).collect();
        assert!(text.trim_matches(['│', ' ']).is_empty(), "{text:?}");
    }

    fn set_of(includes: &[&str], excludes: &[&str]) -> ActiveFilters {
        let mut set = ActiveFilters::new();
        for pattern in includes {
            set.add(pattern).expect("valid pattern");
        }
        for pattern in excludes {
            set.add_excluding(pattern).expect("valid pattern");
        }
        set
    }

    /// The text of pane row `row`, as `render` would draw it.
    fn text_at(filters: &ActiveFilters, row: usize) -> String {
        FilterList::texts(filters, None)
            .into_iter()
            .nth(row)
            .map_or_else(|| panic!("no row {row}"), |(_, text)| text)
    }

    fn rendered(list: &mut FilterList, filters: &ActiveFilters, width: u16) -> Vec<String> {
        let area = Rect::new(0, 0, width, 8);
        let mut buf = Buffer::empty(area);
        list.render(filters, Some(ADD_KEYS), None, area, &mut buf);
        (0..area.height)
            .map(|y| {
                (0..area.width)
                    .map(|x| buf[(x, y)].symbol())
                    .collect::<String>()
                    .trim_end()
                    .to_string()
            })
            .collect()
    }

    /// A file filter's row sits under its set's header and shows the
    /// filter's own name; a scratch filter's row is unchanged from before
    /// sets existed.
    #[test]
    fn file_filters_sit_under_their_set_by_name() {
        let mut loaded = crate::filter::test_support::loaded("w", 50, true, &["associated"]);
        loaded.filters[0].name = "assoc".into();
        let mut filters = ActiveFilters::with_sets(None, &[loaded]);
        filters.add("typed").expect("valid");
        let mut list = FilterList::default();
        let rows = rendered(&mut list, &filters, 30);
        assert!(rows[1].contains("01[x] inc typed"), "{rows:?}");
        assert!(rows[2].contains("[ ] code"), "{rows:?}");
        assert!(rows[3].contains("[x] w"), "{rows:?}");
        assert!(rows[4].contains("  02[ ] inc assoc"), "{rows:?}");
    }

    #[test]
    fn each_filter_gets_a_row_showing_its_pattern() {
        let filters = set_of(&["foo", "bar"], &[]);
        let mut list = FilterList::default();

        let rows = rendered(&mut list, &filters, 30).join("\n");

        assert!(rows.contains("foo"), "pattern missing:\n{rows}");
        assert!(rows.contains("bar"), "pattern missing:\n{rows}");
    }

    /// A disabled filter must be distinguishable at a glance from an enabled
    /// one, since that is the pane's main job. Comparing whole rows with only
    /// the pattern stripped out would pass even if the marker were hardcoded,
    /// since each row also carries its own 1-based index — so this asserts
    /// the specific marker that carries the meaning.
    #[test]
    fn enabled_and_disabled_filters_are_marked_differently() {
        let mut filters = set_of(&["foo", "bar"], &[]);
        filters.set_enabled(1, false);
        let mut list = FilterList::default();

        let rows = rendered(&mut list, &filters, 30);
        let foo = rows.iter().find(|r| r.contains("foo")).expect("foo row");
        let bar = rows.iter().find(|r| r.contains("bar")).expect("bar row");

        assert!(
            foo.contains("[x]"),
            "enabled filter should show [x]:\n{foo}"
        );
        assert!(
            bar.contains("[ ]"),
            "disabled filter should show [ ], not [x]:\n{bar}"
        );
    }

    /// Excluding filters carry no colour, so the pane must say what they are
    /// some other way. As above, this asserts the specific marker rather than
    /// comparing whole rows, since the leading index would make any such
    /// comparison pass regardless of the sense marker.
    #[test]
    fn excluding_filters_are_marked_as_excluding() {
        let filters = set_of(&["foo"], &["noise"]);
        let mut list = FilterList::default();

        let rows = rendered(&mut list, &filters, 30);
        let noise = rows
            .iter()
            .find(|r| r.contains("noise"))
            .expect("noise row");
        let foo = rows.iter().find(|r| r.contains("foo")).expect("foo row");

        assert!(
            noise.contains("exc"),
            "excluding filter should be marked exc:\n{noise}"
        );
        assert!(
            foo.contains("inc"),
            "including filter should be marked inc:\n{foo}"
        );
    }

    #[test]
    fn preferred_width_grows_with_the_longest_pattern() {
        let list = FilterList::default();
        let short = set_of(&["foo"], &[]);
        let long = set_of(&["a pattern much longer than foo"], &[]);

        assert!(
            list.preferred_width(&long) > list.preferred_width(&short),
            "width should grow with the longest pattern"
        );
    }

    /// A pattern can hold wide glyphs as readily as a filename can, and this
    /// pane sizes itself the same way the explorer does — so it needs the
    /// same measurement (#97).
    #[test]
    fn preferred_width_counts_display_columns_not_chars() {
        let filters = set_of(&["日本語"], &[]);
        let list = FilterList::default();

        let row = text_at(&filters, 0);
        assert!(
            usize::from(list.preferred_width(&filters))
                >= UnicodeWidthStr::width(row.as_str()) + BORDERS as usize,
            "too narrow for {row:?} at {} columns",
            UnicodeWidthStr::width(row.as_str())
        );
    }

    /// The `u16::try_from(..).unwrap_or(u16::MAX)` fallback must saturate on
    /// overflow rather than wrap, the way an `as u16` truncation would — this
    /// project has already shipped a real defect from that kind of silent
    /// wraparound elsewhere.
    #[test]
    fn preferred_width_saturates_rather_than_wrapping_on_overflow() {
        let huge_pattern = "a".repeat(usize::from(u16::MAX) + 100);
        let filters = set_of(&[huge_pattern.as_str()], &[]);
        let list = FilterList::default();

        assert_eq!(
            list.preferred_width(&filters),
            u16::MAX,
            "an overflowing width should saturate at u16::MAX, not wrap"
        );
    }

    /// A disabled excluding filter must read as dimmed, not as the ordinary
    /// excluding grey — disabled wins visually. Nothing else pinned this
    /// ordering, so a future change to how the style branches combine could
    /// silently flip it.
    #[test]
    fn a_disabled_excluding_filter_is_dimmed_not_grey() {
        let mut filters = set_of(&[], &["noise"]);
        filters.set_enabled(0, false);
        let mut list = FilterList::default();
        let area = Rect::new(0, 0, 30, 8);
        let mut buf = Buffer::empty(area);

        list.render(&filters, Some(ADD_KEYS), None, area, &mut buf);

        assert!(
            (0..area.width).any(|x| buf[(x, 1)].style().fg == DIM_STYLE.fg),
            "a disabled excluding filter should use the dim style"
        );
        assert!(
            !(0..area.width).any(|x| buf[(x, 1)].style().fg == Some(Color::DarkGray)),
            "a disabled excluding filter should not render in the ordinary excluding grey"
        );
    }

    #[test]
    fn an_including_filter_shows_its_colour() {
        let filters = set_of(&["foo"], &[]);
        let mut list = FilterList::default();
        let area = Rect::new(0, 0, 30, 8);
        let mut buf = Buffer::empty(area);

        list.render(&filters, Some(ADD_KEYS), None, area, &mut buf);

        let expected = filters.filters()[0].style.fg;
        assert!(
            (0..area.width).any(|x| buf[(x, 1)].style().fg == expected),
            "the filter's colour is not shown anywhere on its row"
        );
    }

    /// `preferred_width` must size the column from every row. Putting the
    /// longer pattern on the *last* filter, rather than the first, means a
    /// loop bound that drops the last row is not masked by some other row
    /// happening to already be the longest.
    #[test]
    fn preferred_width_accounts_for_every_row_including_the_last() {
        let filters = set_of(&["a", "a pattern much longer than the rest"], &[]);
        let list = FilterList::default();

        let width = list.preferred_width(&filters) as usize;
        let (_, last_row_text) = FilterList::texts(&filters, None).pop().expect("rows");

        assert!(
            width >= last_row_text.chars().count() + BORDERS as usize,
            "preferred_width ({width}) is too narrow for the last row: {last_row_text:?}"
        );
    }

    /// Pressing `j` on a freshly focused pane must land on the first filter,
    /// not skip past it — a first keypress that lands on row two would be a
    /// bug.
    #[test]
    fn the_first_move_lands_on_the_first_row() {
        let mut list = FilterList::default();

        list.select_next(2);

        assert_eq!(list.selected(), Some(0));
    }

    #[test]
    fn selection_moves_and_clamps() {
        let mut list = FilterList::default();

        list.select_next(2);
        assert_eq!(list.selected(), Some(0));
        list.select_next(2);
        assert_eq!(list.selected(), Some(1));
        list.select_next(2);
        assert_eq!(list.selected(), Some(1), "selection ran past the end");
        list.select_previous(2);
        assert_eq!(list.selected(), Some(0));
    }

    /// Deleting the last filter must not leave the selection pointing past the
    /// end of the list.
    #[test]
    fn clamping_pulls_the_selection_back_into_range() {
        let mut list = FilterList::default();
        list.select_next(3);
        list.select_next(3);
        list.select_next(3);
        assert_eq!(list.selected(), Some(2));

        list.clamp_selection(1);

        assert_eq!(list.selected(), Some(0));
    }

    #[test]
    fn an_empty_set_has_no_selection() {
        let mut list = FilterList::default();

        list.clamp_selection(0);

        assert_eq!(list.selected(), None);
    }

    /// The hint is not content, so it does not count toward the width the
    /// pane asks for. `MIN_AUTO_FILTER_WIDTH` is what makes room for it.
    #[test]
    fn the_hint_does_not_widen_the_column() {
        let list = FilterList::default();

        let width = list.preferred_width(&ActiveFilters::new()) as usize;

        // The one row with content is the built-in set's header; the hint,
        // though longer, adds nothing to the width.
        assert_eq!(
            width,
            "[ ] code".len() + BORDERS as usize,
            "the pane is asking for {width} columns, so the hint widened it"
        );
    }

    /// The short form is what keeps the binding visible at the widths the
    /// explorer actually produces — a directory of short names leaves about
    /// nine columns inside the borders, well under the full sentence.
    #[test]
    fn a_column_too_narrow_for_the_sentence_still_shows_the_binding() {
        let mut list = FilterList::default();
        let filters = ActiveFilters::new();
        let area = Rect::new(0, 0, 11, 3);
        let mut buf = Buffer::empty(area);

        list.render(&filters, Some(ADD_KEYS), None, area, &mut buf);

        let row: String = (0..area.width).map(|col| buf[(col, 1)].symbol()).collect();
        assert!(
            row.contains("press f"),
            "no binding shown at width 11: {row:?}"
        );
        assert!(
            !row.contains("to add"),
            "the full sentence was clipped in rather than falling back: {row:?}"
        );
    }

    /// Half a sentence of advice is worse than none, so a column too narrow
    /// for the whole hint gets a plain bordered box instead of a clipped one.
    #[test]
    fn a_narrow_pane_omits_the_hint_rather_than_clipping_it() {
        let mut list = FilterList::default();
        let filters = ActiveFilters::new();
        // One column short of the *shortest* hint, derived rather than
        // hard-coded: adding a shorter fallback moves this threshold, and a
        // literal width would quietly start testing a pane that does fit one.
        let shortest = ADD_KEYS.chars().count() as u16;
        let area = Rect::new(0, 0, shortest + BORDERS - 1, 3);
        let mut buf = Buffer::empty(area);

        list.render(&filters, Some(ADD_KEYS), None, area, &mut buf);

        let text: String = (0..area.width)
            .map(|col| buf[(col, 1)].symbol())
            .collect::<String>();
        assert!(
            text.trim_matches(['│', ' ']).is_empty(),
            "clipped hint drawn in a narrow pane: {text:?}"
        );
    }

    #[test]
    fn an_empty_pane_draws_the_hint() {
        let mut list = FilterList::default();
        let filters = ActiveFilters::new();
        let area = Rect::new(0, 0, 30, 3);
        let mut buf = Buffer::empty(area);

        list.render(&filters, Some(ADD_KEYS), None, area, &mut buf);

        let text: String = (0..area.height)
            .map(|row| {
                (0..area.width)
                    .map(|col| buf[(col, row)].symbol())
                    .collect::<String>()
            })
            .collect();
        assert!(
            text.contains("Filters"),
            "no title on an empty pane: {text}"
        );
        assert!(
            text.contains(&empty_hints(ADD_KEYS)[0]),
            "no hint on an empty pane: {text}"
        );
    }

    /// The hint is guidance, not content — it must not read as a filter.
    #[test]
    fn the_hint_is_dimmed() {
        let mut list = FilterList::default();
        let filters = ActiveFilters::new();
        let area = Rect::new(0, 0, 30, 3);
        let mut buf = Buffer::empty(area);

        list.render(&filters, Some(ADD_KEYS), None, area, &mut buf);

        let hint_cell = (0..area.width)
            .map(|col| &buf[(col, 1)])
            .find(|cell| cell.symbol().trim() == "p")
            .expect("hint row not drawn");
        assert_eq!(hint_cell.style().fg, DIM_STYLE.fg);
    }

    #[test]
    fn the_numbered_filters_start_at_row_zero() {
        let mut set = ActiveFilters::new();
        set.add("ERROR").expect("valid pattern");

        assert_eq!(text_at(&set, 0), "01[x] inc ERROR");
    }

    /// `space` gave this pane up in #48: it became the global peek, and a
    /// pane that still claimed it would swallow the peek whenever the filter
    /// pane happened to be focused — the exact confusion the change exists to
    /// remove.
    #[test]
    fn space_no_longer_toggles_a_filter() {
        let mut set = ActiveFilters::new();
        set.add("ERROR").expect("valid pattern");
        let mut list = FilterList::default();
        list.select(0);

        let command = list.handle_key(KeyEvent::from(KeyCode::Char(' ')), &rows(&set));

        assert_eq!(command, None, "`space` is still claimed by the filter pane");
    }

    /// Cross-checks `handle_key`'s row-to-filter translation against
    /// `resolve_row`'s, the two callers `filter_index_for_row` unifies. Before
    /// that extraction each kept its own copy of the row match, so a future
    /// edit to one without the other — the issue #8 scenario in the review
    /// that prompted this test — would toggle or delete a different filter
    /// than the row on screen names. Checks every row over a set with
    /// numbered filters and a set header.
    #[test]
    fn handle_key_and_the_labels_agree_on_which_filter_a_row_addresses() {
        let mut set = ActiveFilters::new();
        set.add("alpha").expect("valid pattern");
        set.add("beta").expect("valid pattern");
        let mut list = FilterList::default();
        let rows = rows(&set);

        for (row, (_, text)) in FilterList::texts(&set, None).into_iter().enumerate() {
            list.select(row);
            let command = list
                .handle_key(KeyEvent::from(KeyCode::Enter), &rows)
                .unwrap_or_else(|| panic!("row {row}: no command"));
            match command {
                FilterCommand::Toggle(index) => assert!(
                    text.starts_with(&format!("{:02}", index + 1)),
                    "row {row}: handle_key resolved filter {index}, the label is {text:?}"
                ),
                FilterCommand::ToggleSet(_) => {
                    assert!(text.starts_with('['), "row {row}: {text:?}");
                }
                other => panic!("row {row}: unexpected command {other:?}"),
            }
        }
    }

    #[test]
    fn m_reports_a_context_toggle_for_the_selected_filter() {
        let mut list = FilterList::default();
        list.select_next(2);
        list.select_next(2);

        let command = list.handle_key(
            KeyEvent::from(KeyCode::Char('m')),
            &[Row::Filter(0), Row::Filter(1)],
        );

        assert_eq!(command, Some(FilterCommand::ToggleContext(1)));
    }

    #[test]
    fn a_context_filter_reads_ctx_in_its_row() {
        let mut filters = set_of(&["foo"], &[]);
        filters.toggle_context(0);

        assert_eq!(text_at(&filters, 0), "01[x] ctx foo");
    }

    /// #547: a require filter changes which files the explorer marks, so
    /// its row must say so. A scratch one sits under the Require head
    /// (#548), with no count until the explorer gives one.
    #[test]
    fn a_require_filter_reads_req_in_its_row() {
        let mut filters = set_of(&["foo"], &[]);
        filters.set_sense(0, Sense::Require);

        assert_eq!(text_at(&filters, 0), "Require");
        assert_eq!(text_at(&filters, 1), "  01[x] req foo");
    }

    /// #473: the pattern as typed, then the marker and the reason, so the
    /// row says why the filter matches nothing.
    #[test]
    fn a_broken_reference_shows_its_reason_in_its_row() {
        let filters = set_of(&["${Nope}x"], &[]);

        assert_eq!(text_at(&filters, 0), "01[x] inc ${Nope}x ⚠ Nope not found");
    }

    /// #474: an advanced filter wears its mark, and the lines it gave up
    /// on at the step limit, once there are any.
    #[test]
    fn an_advanced_filter_shows_its_mark_and_the_lines_over_the_limit() {
        let mut filters = set_of(&["x"], &[]);
        filters
            .edit(
                0,
                "(?<=a)b",
                crate::filter::Engine::Advanced,
                crate::filter::Details::default(),
            )
            .expect("valid");
        assert_eq!(text_at(&filters, 0), "01[x] inc (?<=a)b [adv]");

        filters.note_over_limit(&[2]);
        assert_eq!(
            text_at(&filters, 0),
            "01[x] inc (?<=a)b [adv] ⚠ 2 lines over the step limit"
        );
        filters.note_over_limit(&[1]);
        assert_eq!(
            text_at(&filters, 0),
            "01[x] inc (?<=a)b [adv] ⚠ 1 line over the step limit"
        );
    }

    // ---- two levels (#129) --------------------------------------------------

    fn two_sets(a_enabled: bool, b_enabled: bool) -> ActiveFilters {
        let a = crate::filter::test_support::loaded("a", 10, a_enabled, &["x", "y"]);
        let b = crate::filter::test_support::loaded("b", 20, b_enabled, &["z"]);
        let mut filters = ActiveFilters::with_sets(None, &[a, b]);
        filters.add("scratch").expect("valid");
        filters
    }

    /// Scratch (no header), then each set: header, and rows only while
    /// enabled.
    #[test]
    fn rows_follow_the_spec_order() {
        let filters = two_sets(true, false);
        assert_eq!(
            rows(&filters),
            vec![
                Row::Filter(0),
                Row::Header(1),
                Row::Filter(1),
                Row::Filter(2),
                Row::Header(2),
                Row::Header(3),
            ]
        );
    }

    #[test]
    fn with_no_file_sets_the_rows_are_todays_plus_the_built_in_header() {
        let filters = set_of(&["a", "b"], &[]);
        assert_eq!(
            rows(&filters),
            vec![Row::Filter(0), Row::Filter(1), Row::Header(1)],
            "the built-in set's header is the one addition"
        );
    }

    #[test]
    fn an_enabled_set_shows_a_header_and_indented_rows() {
        let filters = two_sets(true, false);
        let mut list = FilterList::default();
        let rows = rendered(&mut list, &filters, 30);
        assert!(rows[1].contains("01[x] inc scratch"), "{rows:?}");
        assert!(rows[2].contains("[x] a"), "{rows:?}");
        assert!(rows[3].contains("  02[ ] inc x"), "{rows:?}");
        assert!(rows[4].contains("  03[ ] inc y"), "{rows:?}");
        assert!(rows[5].contains("[ ] b"), "{rows:?}");
        assert!(
            !rows.iter().any(|row| row.contains("inc z")),
            "a disabled set shows no filters: {rows:?}"
        );
    }

    #[test]
    fn numbers_run_over_what_is_shown() {
        let mut filters = two_sets(false, true);
        let mut list = FilterList::default();
        let rows_before = rendered(&mut list, &filters, 30);
        assert!(rows_before[4].contains("2[ ] inc z"), "{rows_before:?}");
        filters.set_enabled_set(1, true);
        let rows_after = rendered(&mut list, &filters, 30);
        assert!(
            rows_after[6].contains("4[ ] inc z"),
            "enabling a set above renumbers below: {rows_after:?}"
        );
    }

    #[test]
    fn a_header_carries_a_star_when_the_set_has_profiles() {
        let mut a = crate::filter::test_support::loaded("a", 10, true, &["x"]);
        a.profiles.insert("default".into(), vec!["x".into()]);
        let filters = ActiveFilters::with_sets(None, &[a]);
        let mut list = FilterList::default();
        let rows = rendered(&mut list, &filters, 30);
        assert!(rows[1].contains("[x] a *"), "{rows:?}");
    }

    #[test]
    fn a_disabled_header_is_dimmed_and_an_enabled_one_is_not() {
        let filters = two_sets(true, false);
        let mut list = FilterList::default();
        let area = Rect::new(0, 0, 30, 8);
        let mut buf = Buffer::empty(area);
        list.render(&filters, Some(ADD_KEYS), None, area, &mut buf);
        assert_eq!(buf[(1, 5)].style().fg, DIM_STYLE.fg, "[ ] b is dimmed");
        assert_ne!(buf[(1, 2)].style().fg, DIM_STYLE.fg, "[x] a is not");
    }

    #[test]
    fn preferred_width_counts_header_rows() {
        let a = crate::filter::test_support::loaded("a-very-long-set-name", 10, false, &["x"]);
        let filters = ActiveFilters::with_sets(None, &[a]);
        let list = FilterList::default();
        assert!(list.preferred_width(&filters) as usize >= "[ ] a-very-long-set-name".len() + 2);
    }

    #[test]
    fn enter_on_a_header_toggles_the_set() {
        let filters = two_sets(true, false);
        let rows = rows(&filters);
        let mut list = FilterList::default();
        list.select(1); // Header(1)
        assert_eq!(
            list.handle_key(KeyEvent::from(KeyCode::Enter), &rows),
            Some(FilterCommand::ToggleSet(1))
        );
    }

    #[test]
    fn d_c_m_on_a_header_report_read_only() {
        let filters = two_sets(true, false);
        let rows = rows(&filters);
        let mut list = FilterList::default();
        list.select(1);
        for c in ['d', 'c', 'm'] {
            assert_eq!(
                list.handle_key(KeyEvent::from(KeyCode::Char(c)), &rows),
                Some(FilterCommand::SetIsReadOnly),
                "{c}"
            );
        }
    }

    /// Built-in rows are unnumbered and user filters keep their numbers
    /// whether or not the code set is expanded (#127).
    #[test]
    fn builtin_rows_take_no_number_and_user_filters_keep_theirs() {
        let mut filters = ActiveFilters::with_sets(None, &[]);
        filters.add("typed").expect("valid");
        let index = filters
            .sets()
            .iter()
            .position(|s| s.origin == crate::filter::Origin::BuiltIn)
            .expect("present");
        let mut list = FilterList::default();
        let collapsed = rendered(&mut list, &filters, 34);
        assert!(collapsed[1].contains("1[x] inc typed"), "{collapsed:?}");
        assert!(collapsed[2].contains("[ ] code"), "{collapsed:?}");
        filters.set_enabled_set(index, true);
        let expanded = rendered(&mut list, &filters, 34);
        assert!(expanded[1].contains("1[x] inc typed"), "{expanded:?}");
        assert!(
            expanded[3].contains("   [ ] inc functions"),
            "no number: {expanded:?}"
        );
        assert!(expanded[4].contains("   [ ] inc methods"), "{expanded:?}");
        assert!(expanded[6].contains("   [ ] inc structs"), "{expanded:?}");
        assert!(
            !expanded.iter().any(|r| r.contains("2[")),
            "nothing numbered 2: {expanded:?}"
        );
    }

    #[test]
    fn a_on_a_header_opens_the_picker_and_on_a_filter_does_nothing() {
        let filters = two_sets(true, false);
        let rows = rows(&filters);
        let mut list = FilterList::default();
        list.select(1); // Header(1)
        assert_eq!(
            list.handle_key(KeyEvent::from(KeyCode::Char('a')), &rows),
            Some(FilterCommand::PickProfile(1))
        );
        list.select(0); // the scratch filter
        assert_eq!(
            list.handle_key(KeyEvent::from(KeyCode::Char('a')), &rows),
            None
        );
    }

    // ---- shared list motions (#120 §3) ----------------------------------

    /// Twelve scratch filters: enough rows for a page to be smaller than the
    /// list on a short pane. `rows()` always appends the built-in set's own
    /// header row after the scratch filters (#127), so the pane actually
    /// shows thirteen rows here — the last at index 12, not 11.
    fn twelve() -> ActiveFilters {
        let patterns: Vec<String> = (0..12).map(|i| format!("p{i:02}")).collect();
        let refs: Vec<&str> = patterns.iter().map(String::as_str).collect();
        set_of(&refs, &[])
    }

    fn press(list: &mut FilterList, code: KeyCode, modifiers: KeyModifiers, rows: &[Row]) {
        let pressed = crate::keymap::normalise(KeyEvent::new(code, modifiers));
        let command = crate::keymap::Keymap::default()
            .resolve(crate::keymap::Scope::Filters, pressed)
            .and_then(|action| list.perform(action, rows));
        assert_eq!(command, None, "a motion is not a command");
    }

    #[test]
    fn g_and_capital_g_select_the_first_and_last_row() {
        let filters = twelve();
        let rows = rows(&filters);
        let mut list = FilterList::default();
        list.select(4);

        press(&mut list, KeyCode::Char('G'), KeyModifiers::SHIFT, &rows);
        assert_eq!(list.selected(), Some(12));
        press(&mut list, KeyCode::Char('g'), KeyModifiers::NONE, &rows);
        assert_eq!(list.selected(), Some(0));
        press(&mut list, KeyCode::End, KeyModifiers::NONE, &rows);
        assert_eq!(list.selected(), Some(12));
        press(&mut list, KeyCode::Home, KeyModifiers::NONE, &rows);
        assert_eq!(list.selected(), Some(0));
    }

    #[test]
    fn page_motions_use_the_rendered_height_and_clamp() {
        let filters = twelve();
        let rows = rows(&filters);
        let mut list = FilterList::default();
        // 8 rows tall, 6 inside the border: a page is 6, half is 3.
        let area = Rect::new(0, 0, 40, 8);
        let mut buf = Buffer::empty(area);
        list.render(&filters, Some(ADD_KEYS), None, area, &mut buf);
        list.select(0);

        press(&mut list, KeyCode::Char('d'), KeyModifiers::CONTROL, &rows);
        assert_eq!(list.selected(), Some(3), "Ctrl-d is not half a page");
        press(&mut list, KeyCode::PageDown, KeyModifiers::NONE, &rows);
        assert_eq!(list.selected(), Some(9), "PageDown is not a page");
        press(&mut list, KeyCode::PageDown, KeyModifiers::NONE, &rows);
        assert_eq!(list.selected(), Some(12), "PageDown did not clamp");
        press(&mut list, KeyCode::Char('u'), KeyModifiers::CONTROL, &rows);
        assert_eq!(list.selected(), Some(9), "Ctrl-u is not half a page up");
        press(&mut list, KeyCode::PageUp, KeyModifiers::NONE, &rows);
        press(&mut list, KeyCode::PageUp, KeyModifiers::NONE, &rows);
        assert_eq!(list.selected(), Some(0), "PageUp did not clamp");
    }

    /// `Ctrl-d` was already guarded from reading as `d` (delete). It now
    /// moves instead of being dropped, and still never deletes.
    #[test]
    fn ctrl_d_moves_and_never_deletes() {
        let filters = twelve();
        let rows = rows(&filters);
        let mut list = FilterList::default();
        list.select(0);

        let command = list.handle_key(
            KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL),
            &rows,
        );

        assert_eq!(command, None);
        assert_ne!(list.selected(), Some(0), "Ctrl-d did not move");
    }

    /// The digit keys and the gutter labels are one walk, so they cannot
    /// drift: label `n` is `numbered()[n - 1]`, written as the two digits
    /// that toggle it (#340).
    #[test]
    fn numbered_agrees_with_the_pane_labels() {
        let filters = two_sets(true, true);
        let numbered = numbered(&filters);

        // The gutter has no separator between the number and the `[` that
        // follows it (`"1[x] inc scratch"`), so the label is the leading run
        // of digits rather than the first whitespace-delimited token.
        let labelled: Vec<(String, Row)> = FilterList::texts(&filters, None)
            .into_iter()
            .filter_map(|(row, text)| {
                let label: String = text
                    .trim_start()
                    .chars()
                    .take_while(char::is_ascii_digit)
                    .collect();
                (!label.is_empty()).then_some((label, row))
            })
            .collect();

        assert!(!labelled.is_empty(), "sanity: the pane numbers something");
        assert_eq!(labelled[0].0, "01", "the label is the two keys you type");
        for (label, row) in labelled {
            assert_eq!(label.len(), 2, "label {label} is not two digits");
            let n: usize = label.parse().expect("digit label");
            assert_eq!(
                Some(row),
                numbered.get(n - 1).map(|&i| Row::Filter(i)),
                "label {n}"
            );
        }
        assert!(
            numbered.iter().all(|&i| filters.is_user_authored(i)),
            "a built-in filter got a number"
        );
    }

    #[test]
    fn while_soloed_rows_are_the_soloed_set_only() {
        let mut filters = two_sets(true, true);
        filters.solo(2);
        assert_eq!(rows(&filters), vec![Row::Header(2), Row::Filter(3)]);
        filters.solo(2);
        assert_eq!(rows(&filters).len(), 7, "un-solo brings every row back");
    }

    #[test]
    fn the_soloed_header_says_so() {
        let mut filters = two_sets(true, true);
        filters.solo(2);
        let mut list = FilterList::default();
        let rows = rendered(&mut list, &filters, 30);
        assert!(rows[1].contains("[x] b solo"), "{rows:?}");
    }

    #[test]
    fn s_on_a_header_and_big_r_anywhere() {
        let filters = two_sets(true, false);
        let rows = rows(&filters);
        let mut list = FilterList::default();
        list.select(1); // Header(1)
        assert_eq!(
            list.handle_key(KeyEvent::from(KeyCode::Char('s')), &rows),
            Some(FilterCommand::Solo(1))
        );
        list.select(0); // the scratch filter
        assert_eq!(
            list.handle_key(KeyEvent::from(KeyCode::Char('s')), &rows),
            None
        );
        assert_eq!(
            list.handle_key(KeyEvent::from(KeyCode::Char('R')), &rows),
            Some(FilterCommand::Reset)
        );
    }

    /// Collapsing a set shortens the list; the selection follows.
    #[test]
    fn selection_clamps_to_the_rows_shown() {
        let mut filters = two_sets(true, true);
        let mut list = FilterList::default();
        list.select(rows(&filters).len() - 1);
        filters.set_enabled_set(2, false);
        list.clamp_selection(rows(&filters).len());
        assert_eq!(list.selected(), Some(rows(&filters).len() - 1));
    }

    // ---- unlisted sets (#282) -----------------------------------------------

    /// An unlisted set has no header and no rows, and the numbers below it
    /// run on without a gap.
    #[test]
    fn an_unlisted_set_has_no_row_and_the_numbers_stay_continuous() {
        let mut filters = two_sets(true, true);
        filters.set_listed(1, false);
        assert!(
            !rows(&filters).contains(&Row::Header(1)),
            "{:?}",
            rows(&filters)
        );
        // `a`'s filters leave the list with it (#305), so `b`'s `z` moves up
        // to index 1; its pane number is 2 either way.
        assert_eq!(numbered(&filters), vec![0, 1], "scratch, then b's z");
        let mut list = FilterList::default();
        let rendered = rendered(&mut list, &filters, 30);
        assert!(
            rendered.iter().any(|row| row.contains("2[ ] inc z")),
            "{rendered:?}"
        );
        assert!(
            !rendered.iter().any(|row| row.contains("] a")),
            "{rendered:?}"
        );
    }
}
