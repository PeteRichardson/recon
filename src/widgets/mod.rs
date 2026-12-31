pub(crate) mod explorer;
pub(crate) mod fileview;
pub(crate) mod filterlist;
/// The horizontal scroll bar (#578): a one-row track and thumb whose
/// geometry is pinned and tested in its own module. The file view
/// reserves its row and the mouse reaches it (#580, #581).
pub(crate) mod hbar;
pub(crate) mod listmotion;
pub(crate) mod minimap;
pub(crate) mod picker;
pub(crate) mod setpicker;

use ratatui::prelude::{Color, Style};
use ratatui::symbols::border;
use ratatui::widgets::Block;
use std::path::PathBuf;

/// The focused pane's frame: an even band on all four sides.
///
/// A cell is about twice as tall as it is wide, so a half-height band
/// (`▀ ▄`) looks twice as thick as a half-width one (`▌ ▐`). The top and
/// bottom are a quarter of the cell's height, to match the half-width sides.
/// No older character fills a half-width side *and* a quarter-height edge,
/// so the corners are Unicode 16 octants; the `▛`-style quadrants left a
/// bump at each corner.
pub(crate) const FOCUS_BORDER: border::Set = border::Set {
    top_left: "\u{1CD4A}",         // block octant-12357
    top_right: "\u{1CD98}",        // block octant-12468
    bottom_left: "\u{1CDC0}",      // block octant-13578
    bottom_right: "\u{1CDD5}",     // block octant-24678
    vertical_left: "\u{258C}",     // left half block
    vertical_right: "\u{2590}",    // right half block
    horizontal_top: "\u{1FB82}",   // upper one quarter block
    horizontal_bottom: "\u{2582}", // lower one quarter block
};

/// The bordered block every pane draws, carrying whether it has focus.
///
/// Focus used to be signalled by one thing: the selected row's foreground
/// turning green inside an already reverse-video highlight. That is a
/// low-contrast shift on a single row, while the border — the largest element
/// the pane owns — said nothing at all.
///
/// Colour *and* weight, not colour alone. This is the argument #19 makes about
/// the selection marker: a single visual channel fails on a theme with weak
/// contrast and for a colour-blind reader, and border weight survives a
/// terminal with no colour whatsoever. Green because it is already this app's
/// focus colour, so nothing new is introduced.
///
/// The weight is a band about half a cell-width thick on all four sides
/// ([`FOCUS_BORDER`]), not the thick box line (`┏━┓┃`). In many fonts `━` is
/// only a little heavier than `─`, so the focused pane was easy to miss.
///
/// One helper rather than four call sites styling their own blocks — the
/// filter pane alone builds two, and they are exactly where a copy would drift.
pub(crate) fn pane_block<'a>(title: impl Into<ratatui::text::Line<'a>>, active: bool) -> Block<'a> {
    let block = Block::bordered().title(title);
    if active {
        block
            .border_set(FOCUS_BORDER)
            .border_style(Style::new().fg(Color::Green))
    } else {
        block
    }
}

/// Shorten `text` to `width` columns by dropping characters from the *left*,
/// marking the cut with a leading `…`.
///
/// The tail is what identifies a path: `…/projects/recon/src` still says where
/// you are, where the same cut taken from the right would not.
/// Measured in terminal columns, not `char`s. A CJK ideograph or an emoji
/// occupies two columns, so counting chars over-filled the budget by one column
/// per wide glyph and the row then overran the terminal it was sized for (#97).
///
/// The tail is accumulated from the right — the one place where columns and
/// chars genuinely differ in *how* the cut is taken, not merely in what it
/// measures, since a wide glyph can no longer be assumed to cost one.
pub(crate) fn elide_left(text: &str, width: usize) -> String {
    if unicode_width::UnicodeWidthStr::width(text) <= width {
        return text.to_string();
    }
    if width == 0 {
        return String::new();
    }
    // One column goes to the ellipsis itself.
    let budget = width - 1;
    let mut taken = 0;
    let mut start = text.len();
    for (index, ch) in text.char_indices().rev() {
        let w = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0);
        if taken + w > budget {
            break;
        }
        taken += w;
        start = index;
    }
    format!("…{}", &text[start..])
}

/// Shorten `text` to `width` columns by dropping characters from the
/// *right*, marking the cut with a trailing `…`: the start of a sentence is
/// what says what it is about. Columns, not `char`s, as in
/// `elide_left`.
pub(crate) fn elide_right(text: &str, width: usize) -> String {
    if unicode_width::UnicodeWidthStr::width(text) <= width {
        return text.to_string();
    }
    if width == 0 {
        return String::new();
    }
    let budget = width - 1;
    let mut taken = 0;
    let mut end = 0;
    for (index, ch) in text.char_indices() {
        let w = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0);
        if taken + w > budget {
            break;
        }
        taken += w;
        end = index + ch.len_utf8();
    }
    format!("{}…", &text[..end])
}

/// A request raised by a widget that only `App` can carry out, because it
/// needs to reach a sibling widget.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Action {
    /// Show this file in the file view, reading all of it.
    Load(PathBuf),
    /// `Load`, and put the cursor in the file view afterwards (#263).
    ///
    /// A second variant rather than a `focus: bool` on `Load`, because the
    /// two are raised for different reasons and each reads as a whole
    /// sentence at the call site. Only the explorer's *keys* raise this
    /// one. Its two mouse paths — `Explorer::click` and `open_listed` — keep
    /// `Load`, because a click has already put the focus on the pane it
    /// landed in, and a bool there would have been a bare `false` with no
    /// room to say why.
    LoadAndFocus(PathBuf),
    /// Show enough of this file to fill the pane, as the selection passes over
    /// it. Bounded so that holding a cursor key stays responsive.
    Preview(PathBuf),
}

/// Which of the three panes is receiving input.
///
/// The panes themselves are three named fields on `App`, so this names one
/// rather than indexing a collection. That is the whole difference from the
/// `Vec<AppWidget>` this replaced: "the file view" is a value you can write
/// down, not a position you have to go and find, so the twenty linear scans
/// that used to search for a variant are field reads (#73).
///
/// `Explorer` is the default because the explorer is where a session starts.
/// `Tab` order, left to right, and the rule that skips a hidden pane, are in
/// `panes.rs` (#300).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Focus {
    #[default]
    Explorer,
    View,
    Filters,
}

/// What a keypress in the filter pane asks `App` to do.
///
/// `FilterList` cannot mutate the `ActiveFilters` it only borrows for rendering,
/// so it reports what the user asked for and lets `App` — the set's owner —
/// carry it out. This is not carried on `Action`: that enum is about a
/// widget asking `App` to show a *file* (`Load`/`Preview`), and a filter
/// request is a different kind of thing that would only muddy it.
///
/// The line this enum draws is **"needs the pane's selection"**, not "mutates
/// the set". `i` and `x` are not variants here even though they do end in a
/// mutation, because they address no row — they are `App`'s own keys that
/// happen to be typed while this pane has focus, and `App` handles them
/// directly. `Edit` is a variant despite only opening a prompt, because it
/// asks about *the selected row*, and the row-to-filter mapping lives in this
/// module (see `filter_index_for_row`, which is deliberately the single place
/// that translation happens).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FilterCommand {
    Toggle(usize),
    Delete(usize),
    /// Reopen the prompt over this filter's existing pattern, to overwrite it
    /// in place. The one variant `App` answers by opening a prompt rather than
    /// by changing the set — nothing is mutated until that prompt commits.
    Edit(usize),
    /// Open the filter editor over this filter's pattern (#313). Like
    /// `Edit`, nothing is mutated until the editor commits.
    EditInEditor(usize),
    /// Flip the selected numbered filter between `Include` and `Context`.
    ToggleContext(usize),
    /// Enable or disable a named set as a unit (#129). Never set 0.
    ToggleSet(usize),
    /// `d`, `c`, `C` or `m` on a set's header row: sets are defined in
    /// `filters.toml`, and `App` says so on the status row rather than
    /// letting the key do nothing.
    SetIsReadOnly,
    /// `a` on a set's header row: open the profile picker for it (#130, #539).
    /// `App` owns the picker, and reports a set with no profiles instead.
    PickProfile(usize),
    /// `s` on a set's header row: solo it, or un-solo it (#132).
    Solo(usize),
    /// `R` anywhere in the pane: every set back to its startup state (#132).
    Reset,
    /// `&` on a filter's row (#548): add a require row whose base is this
    /// filter, and ask for its text.
    Require(usize),
    /// `Enter` on the Require head (#548): switch the require rows.
    ToggleRequire,
    /// A filter verb on the Require head, which is not a filter.
    NotAFilter,
    /// `d`, `c` or `C` on a built-in filter's row (#127): recon's filters can be
    /// switched and collapsed, not deleted or rewritten.
    BuiltInIsReadOnly,
}

// There is deliberately no `Widget` impl covering all three panes.
//
// One of them could never satisfy it: `FilterList::render` needs a borrowed
// `ActiveFilters`, `App` owns the only true set, and a copy held beside the
// pane could go stale the moment a filter changed. The old `AppWidget` enum
// implemented `Widget` anyway and left that variant drawing nothing behind a
// `debug_assert!(false)`, with a free `render_widget` function existing purely
// to route around the impl it could not use (#75).
//
// `App::render` now calls each pane directly with the arguments that pane
// actually needs, so the routing is structural rather than a convention a
// runtime assertion has to police.

#[cfg(test)]
mod tests {
    use super::elide_left;
    use unicode_width::UnicodeWidthStr;

    /// `elide_left` cuts to a column budget, not a `char` budget. Counting
    /// chars over-fills by one column per wide glyph, and the row then overruns
    /// the terminal it was supposed to fit inside (#97).
    #[test]
    fn eliding_a_path_of_wide_glyphs_fits_the_column_budget() {
        // 6 ideographs = 12 columns, plus `/x` = 14. Asked for 10.
        let path = "日本語ロググ/x";
        assert_eq!(UnicodeWidthStr::width(path), 14);

        let elided = elide_left(path, 10);

        assert!(
            UnicodeWidthStr::width(elided.as_str()) <= 10,
            "elided to {} columns, budget was 10: {elided:?}",
            UnicodeWidthStr::width(elided.as_str())
        );
        assert!(elided.starts_with('…'), "the cut is unmarked: {elided:?}");
        assert!(
            elided.ends_with("/x"),
            "cut from the wrong end — the tail is what identifies a path: {elided:?}"
        );
    }

    /// A path that already fits is returned whole, wide glyphs included.
    #[test]
    fn a_path_of_wide_glyphs_that_fits_is_not_elided() {
        let path = "日本語/x";
        assert_eq!(UnicodeWidthStr::width(path), 8);
        assert_eq!(elide_left(path, 8), path);
    }
}
