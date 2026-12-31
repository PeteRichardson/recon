//! The status row: its badges, its text, and the one-off messages.

use crate::app::App;
use crate::document::Mode;
use crate::widgets::Focus;
use crate::widgets::elide_left;
use ratatui::prelude::{Color, Modifier, Style};
use std::fmt::Write as _;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// The badge saying hide-unmatched-lines mode is armed, and the style that
/// makes it loud enough to notice mid-skim.
///
/// Six columns rather than a spelled-out `[HIDE MODE ON]`, on a row that also
/// has to carry a filter count and the directory on a narrow terminal. A
/// filled colour block reads louder than a glyph at a quarter of the width —
/// which is the point, since issue #36 rejected a dim status-bar icon by name.
///
/// Both are config-schema candidates for #18, text and style alike.
///
/// **Filled block means state; brackets or a border mean action.** That is the
/// established TUI idiom — vim's statusline mode indicator, tmux status
/// segments and powerline segments are all filled blocks nobody clicks, while
/// buttons get `[ OK ]` or `< Cancel >`. Mouse control is planned (click a
/// file to view it, click a filter to toggle it), so the rule is recorded here
/// rather than re-derived: anything painted like this badge is not clickable.
pub(in crate::app) const HIDE_BADGE_TEXT: &str = " HIDE ";

pub(in crate::app) const HIDE_BADGE_STYLE: Style = Style::new()
    .fg(Color::Black)
    .bg(Color::LightYellow)
    .add_modifier(ratatui::style::Modifier::BOLD);

/// The badge saying neighbor lines are dim (ADR 0016). Bright is the
/// default and has none, as dim mode has no `HIDE`.
pub(in crate::app) const NEIGHBORS_DIM_BADGE_TEXT: &str = " NEIGHBORS DIM ";

/// The badge saying the file on screen is not the file on disk (#119).
///
/// Raised by `poll_stamps` when the *active* file's stamp moves, cleared by
/// reloading. The explorer's answer for that file updates on its own; the
/// view does not reload on its own. That is a real inconsistency between the
/// panes, and the badge exists so it is never a silent one: one key resolves
/// it.
///
/// A function rather than a `const` (task 8 fix round 2, #199): the badge
/// names the key that reloads, so — like the on-screen hints — it is
/// generated from `DEFAULT` rather than hard-coded, and stays correct after
/// a rebind. The default keymap renders this byte-identically to the old
/// constant, `" changed on disk · r "`, leading and trailing spaces
/// included — see `badges` in `Widget::render`, which pads each badge with
/// exactly the same column of separation regardless of where its text came
/// from.
///
/// `None` when a `[keymap]` line has left `global.reload` with no key at all
/// (#61): the badge exists to name the key that resolves the inconsistency,
/// and " changed on disk · " with nothing after it names none — a badge the
/// user cannot act on is worse than no badge.
pub(in crate::app) fn stale_badge_text(keymap: &crate::keymap::Keymap) -> Option<String> {
    let key = keymap.label_for(crate::keymap::ActionId::GlobalReload)?;
    Some(format!(" changed on disk · {key} "))
}

/// The most columns of pattern the search badge shows before eliding the
/// tail. The badge shares the status row with the filter summary and the
/// path; a regex this long is still recognisable from its head.
const SEARCH_BADGE_MAX: usize = 32;

/// The badges saying a selection is in progress (#67), character-wise and
/// line-wise. Same style as `HIDE`, and for the same reason: the mode
/// changes what the next keys do — `y` copies, `Esc` ends it — and is easy
/// to forget mid-scroll. Vim's own words for the two, shortened to fit.
pub(in crate::app) const VISUAL_BADGE_TEXT: &str = " VISUAL ";

pub(in crate::app) const VLINE_BADGE_TEXT: &str = " V-LINE ";

/// The name of the code item that holds the cursor (#797). A colour of its
/// own, so that it does not read as part of the filter state after it, and
/// no block, because it is not a mode.
pub(in crate::app) const CODE_ITEM_STYLE: Style =
    Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD);

/// What separates that name from the rest of the row.
const CODE_ITEM_GAP: &str = "   ";

/// The fewest columns an elided name is shown in.
const CODE_ITEM_MIN: usize = 4;

/// A one-off message shown on the status row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::app) struct StatusMessage {
    pub(in crate::app) text: String,
    /// Drawn red. Not derivable from the text — "opened src/lib.rs" and
    /// "zed: No such file or directory" are the same shape.
    pub(in crate::app) error: bool,
}

/// Shorten `text` to `width` columns by dropping characters from the
/// *right*, marking the cut with a trailing `…`: the start of a sentence is
/// what says what it is about. Columns, not `char`s, as in
/// `widgets::elide_left`.
pub(in crate::app) fn elide_right(text: &str, width: usize) -> String {
    if UnicodeWidthStr::width(text) <= width {
        return text.to_string();
    }
    if width == 0 {
        return String::new();
    }
    let budget = width - 1;
    let mut taken = 0;
    let mut end = 0;
    for (index, ch) in text.char_indices() {
        let w = UnicodeWidthChar::width(ch).unwrap_or(0);
        if taken + w > budget {
            break;
        }
        taken += w;
        end = index + ch.len_utf8();
    }
    format!("{}…", &text[..end])
}

/// The search badge: `/pattern`, padded like the other badges, with the
/// tail elided past `SEARCH_BADGE_MAX` columns (#361).
pub(in crate::app) fn search_badge_text(pattern: &str) -> String {
    // One more column for the `…` that `elide_right` puts after the cut.
    format!(" /{} ", elide_right(pattern, SEARCH_BADGE_MAX + 1))
}

/// The file's line count, as [`App::total_lines`] gives it.
pub(in crate::app) enum Total {
    /// The whole file is loaded.
    Exact(usize),
    /// A preview, with no estimate: the preview's own count.
    Preview(usize),
    /// A preview, and the estimate for the whole file.
    Estimate(usize),
}

impl App<'_> {
    /// A one-line summary of the filter state, empty when no filters exist.
    ///
    /// Dimming alone does not say *why* lines are dim, or that a filter is
    /// defined but currently disabled — the pane would just look ordinary.
    fn status_text(&self) -> String {
        // `FilteredOnly` only hides anything when something enabled is
        // including: issue #36's guard in `Document::recompute_visible`
        // shows the whole file instead once nothing is, so `any_including`
        // has to gate the funnel here too — otherwise a filter that exists
        // but is disabled would claim lines are hidden while the guard is
        // already showing everything.
        //
        // An excluding filter (`x`) is counted on its own, regardless of
        // mode: it removes its matches in `Dimmed` mode too, which is the
        // entire point of it, so gating the funnel on `FilteredOnly` alone
        // let `x` empty the pane with nothing on the status line saying so.
        let hiding = (self.document.mode() == Mode::FilteredOnly && self.filters.any_including())
            || self.filters.any_excluding();
        let funnel = if hiding { "▼ " } else { "" };
        if self.filters.is_empty() {
            // With no filters at all, `any_including` and
            // `any_excluding` are both trivially false, so `hiding` above is
            // always false too — there is nothing this early return could be
            // discarding. Filters that exist but are all disabled are a
            // different state, one the same `hiding` expression already
            // keeps honest below (see the `!any_enabled` branch): nothing
            // enabled can be including or excluding either, so the funnel
            // stays off there as well.
            return String::new();
        }
        // `row_count`, not `len`: the user-authored filters, which is what
        // the pane numbers. See `ActiveFilters::row_count`.
        let count = self.filters.row_count();
        let noun = if count == 1 { "filter" } else { "filters" };
        if !self.filters.any_enabled() {
            return format!("{funnel}{count} {noun} (disabled)");
        }
        // Report what is actually on screen (lines *shown*) rather than how
        // many matched an including filter: an excluding filter alone can
        // remove lines while matching nothing, which used to read as "0
        // matched" over a pane that had in fact lost lines.
        let (total, previewing) = self.total_lines_text();
        let note = if previewing { " (preview)" } else { "" };
        // With the filter pane hidden, nothing on the screen says which
        // filters colour or remove lines, so the count is of those in effect
        // rather than of rows a pane is not showing (#300).
        let on = self.filters.effective_count();
        let filters = if !self.panes.is_shown(Focus::Filters) && on > 0 {
            format!("filters: {on} on")
        } else {
            format!("{count} {noun}")
        };
        let off = self
            .filters
            .scan_off()
            // Permanent rather than a message, because the cause stays until
            // the user removes it: the explorer marks nothing and its `n`
            // finds nothing, and without this nothing on the screen says why.
            .map(|off| format!("   {off}"))
            .unwrap_or_default();
        // Beside the count it changes: while a pass runs (#597), the count
        // is of the rows judged so far.
        let filtering = self
            .filtering_text()
            .map(|text| format!("   {text}"))
            .unwrap_or_default();
        format!(
            "{funnel}{filters}   {}/{total} lines shown{filtering}{note}{off}",
            self.document.visible().len(),
        )
    }

    /// The file's line count as the row should report it, and whether that is
    /// a preview's estimate rather than a fact.
    ///
    /// The document holds whatever the view holds, so while the view is
    /// showing a bounded preview `document.lines().len()` is the *preview's*
    /// length — the cap, not the file's count — and reporting it unqualified is
    /// not a rounding error but a wrong answer. The estimate is a guess, but
    /// it is a guess marked as one.
    fn total_lines_text(&self) -> (String, bool) {
        match self.total_lines() {
            Total::Exact(lines) => (lines.to_string(), false),
            // Truncated with nothing to scale from: the count is still the
            // preview's, so it stays flagged even without a better number.
            Total::Preview(lines) => (lines.to_string(), true),
            Total::Estimate(lines) => (format!("~{lines}"), true),
        }
    }

    /// The file's line count, and how far to trust it: one rule for the
    /// status bar and the status report to Rex (#638).
    pub(in crate::app) fn total_lines(&self) -> Total {
        let loaded = self.document.lines().len();
        match (self.view.is_truncated(), self.view.estimated_lines()) {
            (true, None) => Total::Preview(loaded),
            (true, Some(estimate)) => Total::Estimate(estimate),
            (false, _) => Total::Exact(loaded),
        }
    }

    /// The directory the explorer is listing.
    fn explorer_dir(&self) -> &std::path::Path {
        self.explorer.dir()
    }

    /// The description of the filter the filter pane's selection is on, while
    /// the pane has the focus (#317): the place outside the filter editor
    /// where a filter's description can be read.
    fn selected_description(&self) -> Option<&str> {
        use crate::widgets::filterlist::{Row, rows};
        if self.focus != Focus::Filters {
            return None;
        }
        let row = self.filters_pane.selected()?;
        let (Row::Filter(index) | Row::BuiltIn(index)) = *rows(&self.filters).get(row)? else {
            return None;
        };
        self.filters.filters().get(index)?.description.as_deref()
    }

    /// The whole bottom row: filter state first, then the directory in
    /// whatever width is left — or, with the filter pane's selection on a
    /// filter that has one, the filter's description (#317).
    ///
    /// Filter state comes first because it cannot degrade — a count with its
    /// digits cut off is wrong rather than short — whereas the path elides
    /// from the left and stays readable. That is the priority order the row
    /// needs on a narrow terminal, where all of this cannot fit at once.
    pub(in crate::app) fn status_bar_text(&self, width: usize) -> String {
        let status = self.status_text();
        let tail = |room: usize| match self.selected_description() {
            Some(description) => elide_right(description, room),
            None => elide_left(&self.explorer_dir().display().to_string(), room),
        };
        if status.is_empty() {
            return if width > 1 {
                tail(width)
            } else {
                String::new()
            };
        }
        // Two spaces of separation, and the path only gets what survives the
        // status text. Too narrow for any of it and the path is dropped
        // entirely rather than rendered as a lone ellipsis.
        let spent = status.chars().count() + 2;
        match width.checked_sub(spent) {
            Some(room) if room > 1 => format!("{status}  {}", tail(room)),
            _ => status,
        }
    }

    /// The bottom row with the name of the code item that holds the cursor
    /// in front (#797), and how many columns that name takes.
    ///
    /// The name gives way to the filter state, which cannot degrade, and the
    /// directory gives way to the name. A qualified name with too little
    /// room loses its parent first, then its end.
    pub(in crate::app) fn status_row(&self, width: usize) -> (String, usize) {
        let Some(item) = self.code_item_at_cursor() else {
            return (self.status_bar_text(width), 0);
        };
        let room = match UnicodeWidthStr::width(self.status_text().as_str()) {
            0 => width,
            counts => width.saturating_sub(counts + CODE_ITEM_GAP.len()),
        };
        let qualified = format!("{}{}", item.parent, item.text);
        let name = if UnicodeWidthStr::width(qualified.as_str()) <= room {
            qualified
        } else {
            elide_right(&item.text, room)
        };
        let taken = UnicodeWidthStr::width(name.as_str());
        // One letter and an ellipsis name nothing.
        if name.ends_with('…') && taken < CODE_ITEM_MIN {
            return (self.status_bar_text(width), 0);
        }
        let rest = self.status_bar_text(width.saturating_sub(taken + CODE_ITEM_GAP.len()));
        if rest.is_empty() {
            return (name, taken);
        }
        (format!("{name}{CODE_ITEM_GAP}{rest}"), taken)
    }

    /// The two status rows while a tour runs (#673, #683): `None` outside
    /// demo mode. A tour takes two rows, so the reader always sees what
    /// happened and what the next key does on the same screen.
    ///
    /// The first row is the act's caption — its words, frozen or running —
    /// or, while an act the reader types waits (#685), the ask with the
    /// expects that do not hold yet.
    ///
    /// The second row answers "how do I get on?". Mid-run it is the tour's
    /// own — `DEMO <name> · act 3/6 · <key> next · <key> back · <key> quit`
    /// — with each control's key read from the keymap in force, the way the
    /// stale badge's is, so a rebind moves the row with it. Frozen at a
    /// boundary it keeps the controls, which is where a lost reader looks
    /// for the way out, and previews the next act with its keys — or its
    /// caption when it carries no keys. At the last act's boundary there is
    /// no next, and the row says the tour is done.
    pub(in crate::app) fn demo_status_lines(&self, room: usize) -> Option<(String, String)> {
        use crate::keymap::ActionId;
        let player = self.demo.as_ref()?;
        // An act the reader types that has not finished (#685): the ask
        // stands in for the frozen caption, and the row says which expects
        // do not hold yet — the act waits, and the row tells the reader
        // what it is still waiting for.
        let awaiting = player.is_interactive() && !player.act_done();
        let caption = if awaiting {
            let mut text = player.ask().unwrap_or_default().to_string();
            let missing: Vec<&str> = player
                .expect_entries()
                .iter()
                .map(String::as_str)
                .filter(|entry| !self.expect_holds(entry))
                .collect();
            if !missing.is_empty() {
                let _ = write!(text, " · still missing: {}", missing.join(", "));
            }
            elide_right(&text, room)
        } else {
            player
                .caption()
                .map(|caption| elide_right(caption, room))
                .unwrap_or_default()
        };

        // The controls, each keyed from the keymap in force. An unbound
        // control drops off the row rather than naming a key that does
        // nothing, as the stale badge does (#61).
        let control = |verb: &str, action: ActionId| {
            self.keymap
                .label_for(action)
                .map(|key| format!(" · {key} {verb}"))
                .unwrap_or_default()
        };
        let back = control("back", ActionId::DemoPrev);
        let quit = control("quit", ActionId::DemoQuit);

        let second = if player.is_running() {
            let mut text = format!(
                "DEMO {} · act {}/{}",
                player.name(),
                player.act_number(),
                player.act_count()
            );
            if let Some(key) = self.keymap.label_for(ActionId::DemoNext) {
                let _ = write!(text, " · {key} next");
            }
            text.push_str(&back);
            text.push_str(&quit);
            elide_right(&text, room)
        } else if awaiting {
            // While the act waits, the next key is its skip: it runs the
            // act's steps for the reader, so the row says what that key
            // does now (#685).
            let mut text = format!("act {}/{}", player.act_number(), player.act_count());
            if let Some(key) = self.keymap.label_for(ActionId::DemoNext) {
                let _ = write!(text, " · {key} skip");
            }
            text.push_str(&back);
            text.push_str(&quit);
            elide_right(&text, room)
        } else {
            let mut text = format!("act {}/{}", player.act_number(), player.act_count());
            let at_end = player.act_index() + 1 >= player.act_count();
            if at_end {
                text.push_str(" · the tour is done");
            } else if let (Some(key), Some(preview)) = (
                self.keymap.label_for(ActionId::DemoNext),
                player.next_act_preview(),
            ) {
                // The controls come first in the budget: `q quit` is the way
                // out, and it must survive a narrow terminal over the words
                // of whatever comes next.
                let tail_len = back.chars().count() + quit.chars().count();
                let budget = room.saturating_sub(text.chars().count() + tail_len + 6);
                let _ = write!(
                    text,
                    " · {key} next: {}",
                    elide_right(preview, budget.max(8))
                );
            }
            text.push_str(&back);
            text.push_str(&quit);
            elide_right(&text, room)
        };
        Some((caption, second))
    }
}
