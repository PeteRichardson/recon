//! Turning a keypress into a named action.
//!
//! One table, one rule for modifiers, and one place that decides what a key
//! means. Before this, eight `match` sites each decided for themselves and
//! three different modifier idioms disagreed at the edges — which is what
//! #250 was.

use crate::toml_fmt::toml_string;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::fmt::Write as _;

pub(crate) mod check;
pub(crate) mod label;

use label::Label;
pub mod config;

/// A key as the table stores it: the code, and the two modifiers that carry
/// meaning.
///
/// `SHIFT` is deliberately absent. In the legacy key-reporting mode — which is
/// the only mode recon runs in, because it never pushes the keyboard
/// enhancement flags — crossterm attaches `SHIFT` exactly when the character
/// is uppercase (`char_code_to_event` in crossterm's unix parser). So for a
/// letter the modifier repeats what the `char` already says, and for
/// punctuation it is never set at all: `{` is not "shifted `[`" as far as the
/// terminal is concerned, it is the character `{`.
///
/// Keeping it would mean every table entry had to guess which of the two
/// spellings a terminal would send. That guess is what #250 was: `G` arrived
/// carrying `SHIFT`, failed an `is_empty()` guard written for keys that never
/// carry it, and fell through to a handler that answered the wrong question.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Key {
    pub(crate) code: KeyCode,
    pub(crate) ctrl: bool,
    pub(crate) alt: bool,
}

/// Put a keypress in the table's currency.
pub(crate) fn normalise(event: KeyEvent) -> Key {
    Key {
        code: event.code,
        ctrl: event.modifiers.contains(KeyModifiers::CONTROL),
        alt: event.modifiers.contains(KeyModifiers::ALT),
    }
}

/// Where a key is looked up, in the order `dispatch_event` already checks.
///
/// The first four are modal: while one is active it owns the whole keyboard
/// and nothing below it is consulted. The last three are the panes, chosen by
/// which one has focus.
///
/// `Ord` is derived and load-bearing: the discriminant order *is* the
/// precedence, and a test asserts it, so a variant reordered for tidiness
/// cannot silently change which handler sees a key first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Scope {
    /// `q` under `--emit` is finishing the work the output needs (#351,
    /// #352). Only the key that cancels it does anything.
    Finishing,
    /// A search or filter prompt is open. `handle_search_key` owns every key.
    Prompt,
    /// The help overlay is up, and any key closes it.
    ///
    /// Never constructed, and that is permanent rather than pending (#199):
    /// the overlay's dismissal has no `ActionId` — see the note on
    /// `ActionId` below — so nothing ever resolves a key *against* this
    /// scope. This variant exists only so the discriminant order matches the
    /// precedence `dispatch_event` runs: `the_modal_scopes_come_before_the_pane`
    /// checks that order, and needs this rung present to do it.
    #[allow(dead_code)]
    Help,
    /// The profile picker is open.
    Picker,
    /// The set picker is open (#284).
    Sets,
    /// The filter editor is open (#312). It takes every key; a key it does
    /// not bind is tried as a `Prompt` editing key, and then typed. Not
    /// `editor`: that word is the external editor's, as in `[editor]`.
    FilterEditor,
    /// Checked for every key that no modal scope claimed.
    Global,
    Explorer,
    View,
    Filters,
}

impl Scope {
    /// The pane scope for the focused pane.
    ///
    /// `App`'s per-focus dispatch derives `Scope::Explorer` from this at the
    /// explorer's key site (#199): the focus is the thing that
    /// decides, so reading it from the focus is the honest spelling.
    pub(crate) fn for_focus(focus: crate::widgets::Focus) -> Self {
        match focus {
            crate::widgets::Focus::Explorer => Self::Explorer,
            crate::widgets::Focus::View => Self::View,
            crate::widgets::Focus::Filters => Self::Filters,
        }
    }

    /// The scope's name, for a message that must say where a key was bound.
    ///
    /// An action's own name usually carries its scope — `explorer.up`, `global.quit`
    /// — so a message can read the scope off the name. `hit.next` and
    /// `hit.prev` cannot: they are bare names living in both `View` and
    /// `Filters`, so a collision involving one has no scope to read and needs
    /// this instead.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Finishing => "finishing",
            Self::Prompt => "prompt",
            Self::Help => "help",
            Self::Picker => "picker",
            Self::Sets => "sets",
            Self::FilterEditor => "filtereditor",
            Self::Global => "global",
            Self::Explorer => "explorer",
            Self::View => "view",
            Self::Filters => "filters",
        }
    }
}

/// Every action a key can name.
///
/// The string form is what a user writes in `config.toml` and what the help
/// overlay shows, so the two cannot drift: a test compares this table against
/// `help::KEYMAP` by name.
///
/// The grammar: `scope.verb[.object]` for a command (`global.quit`,
/// `filters.include`, `prompt.delete.word`), `scope.target[.direction]` for a
/// motion (`explorer.goto.start`, `view.halfpage.down`). A multi-word token never
/// gets a dot of its own — `halfpage` and `linenumbers` are one token each,
/// so `explorer.halfpage.down` and `view.toggle.linenumbers` are exactly three
/// segments, not four. A **bare** `verb.object` with no scope prefix —
/// `hit.next`, `hit.prev` — means the action is bound the same way in more
/// than one pane scope, so there is no single scope to prefix it with (#59
/// review: `n`/`N` bind identically in the file view and the filter pane).
/// `explorer.focus` is the one global action named for the pane it acts on,
/// not for its scope: it is the step after `explorer.set` (#556).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum ActionId {
    // Global
    GlobalQuit,
    GlobalQuitSilent,
    /// Ctrl-c (#382): quit, emitting nothing, exit 130. Read before every
    /// modal, as a terminal's own interrupt would be — see
    /// `App::dispatch_event`.
    GlobalInterrupt,
    GlobalFocusNext,
    GlobalFocusPrev,
    /// `e`, from every pane: named for the pane it focuses, not for its
    /// scope, as the step after `explorer.set` (#556).
    ExplorerFocus,
    GlobalFocusView,
    GlobalFocusFilters,
    GlobalHelp,
    GlobalSearch,
    GlobalSearchPromote,
    GlobalSearchWord,
    GlobalEscape,
    GlobalPeek,
    GlobalFiltersDisable,
    GlobalFiltersToggle,
    GlobalFileNext,
    GlobalFilePrev,
    GlobalToggleHide,
    /// Render neighbor lines bright or dim (ADR 0016).
    GlobalToggleNeighbors,
    /// Show one more lead comment line above each code item (#783).
    GlobalCommentsMore,
    /// Show one lead comment line less (#783).
    GlobalCommentsLess,
    /// Show no lead comment lines, or the last count again (#783).
    GlobalCommentsToggle,
    GlobalZoomView,
    GlobalZoomFocused,
    /// Hide one pane (#300).
    GlobalHideExplorer,
    GlobalHideView,
    GlobalHideFilters,
    /// `O`: the file's project in the editor (#42, #456).
    GlobalEditorProject,
    /// `o`: send the file to the app its type names (#456).
    GlobalHandOff,
    GlobalReload,
    /// Step to the next view in the file's view cycle (#242, #455).
    GlobalNextView,
    /// `Ctrl-t`: follow the file in the view as it grows, or stop (#493).
    GlobalFollow,
    GlobalVisualChar,
    GlobalVisualLine,
    GlobalYank,
    GlobalPageDown,
    GlobalPageUp,
    /// `L` / `H`: page the file view right / left from any pane (#644).
    GlobalPageRight,
    GlobalPageLeft,
    /// Open the set picker (#284).
    GlobalSets,
    GlobalPalette,
    /// The tour controls (#673): in demo mode the reader drives the tour
    /// with these three, and no other key does anything. They sit in the
    /// table so `?` covers them and a `[keymap]` line can rebind them,
    /// but `resolve` never returns one — outside demo mode the keys keep
    /// their everyday meanings, and the tour asks for its own rows through
    /// `Keymap::demo_control`.
    DemoNext,
    DemoPrev,
    DemoQuit,
    // Bound the same way in more than one pane scope — see the bare-name
    // rule in the doc comment above.
    HitNext,
    HitPrev,
    // Explorer
    ExplorerUp,
    ExplorerDown,
    ExplorerParent,
    ExplorerOpen,
    ExplorerGotoStart,
    ExplorerGotoEnd,
    ExplorerHalfPageDown,
    ExplorerHalfPageUp,
    ExplorerPageDown,
    ExplorerPageUp,
    ExplorerHitNext,
    ExplorerHitPrev,
    // File view
    ViewLeft,
    ViewRight,
    ViewUp,
    ViewDown,
    ViewWordForward,
    ViewLineStart,
    ViewLineEnd,
    ViewGotoStart,
    ViewGotoEnd,
    ViewParagraphNext,
    ViewParagraphPrev,
    ViewToggleLineNumbers,
    ViewToggleMinimap,
    /// `>`: reveal the hidden lines after the cursor (#609).
    ViewReveal,
    /// `<`: close the reveal that holds the cursor (#609).
    ViewRevealClose,
    /// `D`: go to the code item that the word under the cursor names, in
    /// the same file (#737).
    ViewDefinition,
    /// `Ctrl-o`: back to the place that the last jump left (#738).
    ViewJumpBack,
    /// `Ctrl-p`: forward to the place that the last back step left (#738).
    ViewJumpForward,
    ViewScrollDown,
    ViewScrollUp,
    ViewHalfPageDown,
    ViewHalfPageUp,
    ViewPageDown,
    ViewPageUp,
    /// `Enter` on a directory listing: open the entry under the cursor,
    /// as a click on its row does (#469).
    ViewOpen,
    // Filter pane
    FiltersUp,
    FiltersDown,
    FiltersGotoStart,
    FiltersGotoEnd,
    FiltersHalfPageDown,
    FiltersHalfPageUp,
    FiltersPageDown,
    FiltersPageUp,
    FiltersToggle,
    FiltersInclude,
    FiltersExclude,
    FiltersEdit,
    FiltersDelete,
    FiltersContext,
    FiltersRequire,
    FiltersProfile,
    FiltersSolo,
    FiltersReset,
    FiltersSaveSet,
    // Prompt
    PromptCommit,
    PromptCancel,
    PromptLeft,
    PromptRight,
    PromptStart,
    PromptEnd,
    PromptDeleteBack,
    PromptDeleteForward,
    PromptDeleteWord,
    PromptDeleteStart,
    /// Up / Ctrl-p and Down / Ctrl-n in a `/` prompt: the earlier committed
    /// patterns, older and newer (#274). Bound in the prompt scope like the
    /// editing keys, and a no-op in a filter prompt, which keeps no history.
    PromptHistoryPrev,
    PromptHistoryNext,
    PromptComplete,
    PromptCompletePrev,
    // Picker
    PickerUp,
    PickerDown,
    PickerChoose,
    PickerCancel,
    // Set picker (#284)
    SetsUp,
    SetsDown,
    SetsToggle,
    SetsApply,
    SetsCancel,
    /// `/` in the set picker (#285).
    SetsSearch,
    SetsHitNext,
    SetsHitPrev,
    // Filter editor (#312)
    /// `I` in the filter pane: open the filter editor on a new filter.
    FiltersEditorNew,
    /// `C` in the filter pane: open the filter editor on the selected filter
    /// (#313).
    FiltersEditorOpen,
    FilterEditorCommit,
    FilterEditorCancel,
    FilterEditorScrollUp,
    FilterEditorScrollDown,
    FilterEditorPageUp,
    FilterEditorPageDown,
    /// Tab: move the focus to the next of the name, description, prompt,
    /// pattern and lines (#314, #317).
    FilterEditorFocus,
    /// Shift-Tab: move the focus to the previous one (#317).
    FilterEditorFocusPrev,
    /// `+` on the lines: the pattern must match the line.
    FilterEditorMarkMatch,
    /// `-` on the lines: the pattern must not match the line.
    FilterEditorMarkNoMatch,
    /// `=` on the lines: remove the line's mark.
    FilterEditorMarkClear,
    /// `V` on the lines: open or close a range for the mark keys.
    FilterEditorVisualLine,
    /// `f` / `F` on the lines: the next / previous failed check (#315).
    FilterEditorFailureNext,
    FilterEditorFailurePrev,
    /// `n` / `N` on the lines: the next / previous line the pattern matches
    /// that has no mark.
    FilterEditorUnmarkedNext,
    FilterEditorUnmarkedPrev,
    /// `u` on the lines: show only the matched and the marked lines.
    FilterEditorToggleMatchesOnly,
    /// `Ctrl-z` / `Ctrl-y`: the pattern's previous / next version (#316).
    FilterEditorUndo,
    FilterEditorRedo,
    /// `Ctrl-g`: the keys to the request line, with a model (#319).
    FilterEditorRequest,
    /// `Ctrl-r`: write the pattern again from the prompt, with a model
    /// (#321).
    FilterEditorRegenerate,
    /// `Ctrl-e`: the standard engine or the advanced one (#474).
    FilterEditorEngine,
    // Finishing
    /// Stop the work `q` started under `--emit`, and emit nothing (#351,
    /// #352).
    FinishingCancel,
    // The help overlay itself has no ActionId: any key dismisses it, so
    // there is nothing to bind or rebind, and Scope::Help carries no DEFAULT
    // rows for the same reason (#59).
}

impl ActionId {
    /// Whether this is one of the three tour controls (#673): the actions
    /// `resolve` skips, `demo_control` finds, and the palette refuses.
    pub(crate) const fn is_demo(self) -> bool {
        matches!(self, Self::DemoNext | Self::DemoPrev | Self::DemoQuit)
    }
}

impl ActionId {
    /// The name a user writes, and the name the documentation shows.
    ///
    /// `print_keymap`'s production caller (#61): every row's action is
    /// rendered under this name, which is also the name `config.toml` must
    /// use to rebind it.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::GlobalQuit => "global.quit",
            Self::GlobalQuitSilent => "global.quit.silent",
            Self::GlobalInterrupt => "global.interrupt",
            Self::GlobalFocusNext => "global.focus.next",
            Self::GlobalFocusPrev => "global.focus.prev",
            Self::ExplorerFocus => "explorer.focus",
            Self::GlobalFocusView => "global.focus.view",
            Self::GlobalFocusFilters => "global.focus.filters",
            Self::GlobalHelp => "global.help",
            Self::GlobalSearch => "global.search",
            Self::GlobalSearchPromote => "global.search.promote",
            Self::GlobalSearchWord => "global.search.word",
            Self::GlobalEscape => "global.escape",
            Self::GlobalPeek => "global.peek",
            Self::GlobalFiltersDisable => "global.filters.disable",
            Self::GlobalFiltersToggle => "global.filters.toggle",
            Self::GlobalFileNext => "global.file.next",
            Self::GlobalFilePrev => "global.file.prev",
            Self::GlobalToggleHide => "global.toggle.hide",
            Self::GlobalToggleNeighbors => "global.toggle.neighbors",
            Self::GlobalCommentsMore => "global.comments.more",
            Self::GlobalCommentsLess => "global.comments.less",
            Self::GlobalCommentsToggle => "global.comments.toggle",
            Self::GlobalZoomView => "global.zoom.view",
            Self::GlobalZoomFocused => "global.zoom.focused",
            Self::GlobalHideExplorer => "global.hide.explorer",
            Self::GlobalHideView => "global.hide.view",
            Self::GlobalHideFilters => "global.hide.filters",
            Self::GlobalEditorProject => "global.editor.project",
            Self::GlobalHandOff => "global.handoff",
            Self::GlobalReload => "global.reload",
            Self::GlobalNextView => "global.view.next",
            Self::GlobalFollow => "global.follow",
            Self::GlobalVisualChar => "global.visual.char",
            Self::GlobalVisualLine => "global.visual.line",
            Self::GlobalYank => "global.yank",
            Self::GlobalPageDown => "global.page.down",
            Self::GlobalPageUp => "global.page.up",
            Self::GlobalPageRight => "global.page.right",
            Self::GlobalPageLeft => "global.page.left",
            Self::GlobalSets => "global.sets",
            Self::GlobalPalette => "global.palette",
            Self::DemoNext => "global.demo.next",
            Self::DemoPrev => "global.demo.prev",
            Self::DemoQuit => "global.demo.quit",
            Self::HitNext => "hit.next",
            Self::HitPrev => "hit.prev",
            Self::ExplorerUp => "explorer.up",
            Self::ExplorerDown => "explorer.down",
            Self::ExplorerParent => "explorer.parent",
            Self::ExplorerOpen => "explorer.open",
            Self::ExplorerGotoStart => "explorer.goto.start",
            Self::ExplorerGotoEnd => "explorer.goto.end",
            Self::ExplorerHalfPageDown => "explorer.halfpage.down",
            Self::ExplorerHalfPageUp => "explorer.halfpage.up",
            Self::ExplorerPageDown => "explorer.page.down",
            Self::ExplorerPageUp => "explorer.page.up",
            Self::ExplorerHitNext => "explorer.hit.next",
            Self::ExplorerHitPrev => "explorer.hit.prev",
            Self::ViewLeft => "view.left",
            Self::ViewRight => "view.right",
            Self::ViewUp => "view.up",
            Self::ViewDown => "view.down",
            Self::ViewWordForward => "view.word.forward",
            Self::ViewLineStart => "view.line.start",
            Self::ViewLineEnd => "view.line.end",
            Self::ViewGotoStart => "view.goto.start",
            Self::ViewGotoEnd => "view.goto.end",
            Self::ViewParagraphNext => "view.paragraph.next",
            Self::ViewParagraphPrev => "view.paragraph.prev",
            Self::ViewToggleLineNumbers => "view.toggle.linenumbers",
            Self::ViewToggleMinimap => "view.toggle.minimap",
            Self::ViewReveal => "view.reveal",
            Self::ViewRevealClose => "view.reveal.close",
            Self::ViewDefinition => "view.definition",
            Self::ViewJumpBack => "view.jump.back",
            Self::ViewJumpForward => "view.jump.forward",
            Self::ViewScrollDown => "view.scroll.down",
            Self::ViewScrollUp => "view.scroll.up",
            Self::ViewHalfPageDown => "view.halfpage.down",
            Self::ViewHalfPageUp => "view.halfpage.up",
            Self::ViewPageDown => "view.page.down",
            Self::ViewPageUp => "view.page.up",
            Self::ViewOpen => "view.open",
            Self::FiltersUp => "filters.up",
            Self::FiltersDown => "filters.down",
            Self::FiltersGotoStart => "filters.goto.start",
            Self::FiltersGotoEnd => "filters.goto.end",
            Self::FiltersHalfPageDown => "filters.halfpage.down",
            Self::FiltersHalfPageUp => "filters.halfpage.up",
            Self::FiltersPageDown => "filters.page.down",
            Self::FiltersPageUp => "filters.page.up",
            Self::FiltersToggle => "filters.toggle",
            Self::FiltersInclude => "filters.include",
            Self::FiltersExclude => "filters.exclude",
            Self::FiltersEdit => "filters.edit",
            Self::FiltersDelete => "filters.delete",
            Self::FiltersContext => "filters.context",
            Self::FiltersRequire => "filters.require",
            Self::FiltersProfile => "filters.profile",
            Self::FiltersSolo => "filters.solo",
            Self::FiltersReset => "filters.reset",
            Self::FiltersSaveSet => "filters.save.set",
            Self::FiltersEditorNew => "filters.editor.new",
            Self::FiltersEditorOpen => "filters.editor.open",
            Self::FilterEditorCommit => "filtereditor.commit",
            Self::FilterEditorCancel => "filtereditor.cancel",
            Self::FilterEditorScrollUp => "filtereditor.scroll.up",
            Self::FilterEditorScrollDown => "filtereditor.scroll.down",
            Self::FilterEditorPageUp => "filtereditor.page.up",
            Self::FilterEditorPageDown => "filtereditor.page.down",
            Self::FilterEditorFocus => "filtereditor.focus",
            Self::FilterEditorFocusPrev => "filtereditor.focus.prev",
            Self::FilterEditorMarkMatch => "filtereditor.mark.match",
            Self::FilterEditorMarkNoMatch => "filtereditor.mark.nomatch",
            Self::FilterEditorMarkClear => "filtereditor.mark.clear",
            Self::FilterEditorVisualLine => "filtereditor.visual.line",
            Self::FilterEditorFailureNext => "filtereditor.failure.next",
            Self::FilterEditorFailurePrev => "filtereditor.failure.prev",
            Self::FilterEditorUnmarkedNext => "filtereditor.unmarked.next",
            Self::FilterEditorUnmarkedPrev => "filtereditor.unmarked.prev",
            Self::FilterEditorToggleMatchesOnly => "filtereditor.toggle.matchesonly",
            Self::FilterEditorUndo => "filtereditor.undo",
            Self::FilterEditorRedo => "filtereditor.redo",
            Self::FilterEditorRequest => "filtereditor.request",
            Self::FilterEditorEngine => "filtereditor.engine",
            Self::FilterEditorRegenerate => "filtereditor.regenerate",
            Self::FinishingCancel => "finishing.cancel",
            Self::PromptCommit => "prompt.commit",
            Self::PromptCancel => "prompt.cancel",
            Self::PromptLeft => "prompt.left",
            Self::PromptRight => "prompt.right",
            Self::PromptStart => "prompt.start",
            Self::PromptEnd => "prompt.end",
            Self::PromptDeleteBack => "prompt.delete.back",
            Self::PromptDeleteForward => "prompt.delete.forward",
            Self::PromptDeleteWord => "prompt.delete.word",
            Self::PromptDeleteStart => "prompt.delete.start",
            Self::PromptHistoryPrev => "prompt.history.prev",
            Self::PromptHistoryNext => "prompt.history.next",
            Self::PromptComplete => "prompt.complete",
            Self::PromptCompletePrev => "prompt.complete.prev",
            Self::PickerUp => "picker.up",
            Self::PickerDown => "picker.down",
            Self::PickerChoose => "picker.choose",
            Self::PickerCancel => "picker.cancel",
            Self::SetsUp => "sets.up",
            Self::SetsDown => "sets.down",
            Self::SetsToggle => "sets.toggle",
            Self::SetsApply => "sets.apply",
            Self::SetsCancel => "sets.cancel",
            Self::SetsSearch => "sets.search",
            Self::SetsHitNext => "sets.hit.next",
            Self::SetsHitPrev => "sets.hit.prev",
        }
    }
}

/// The actions recon gives no key (#783), each with the scope a key that
/// a `[keymap]` line gives it works in. The palette runs them too.
pub(crate) const UNBOUND: &[(Scope, ActionId)] = &[
    (Scope::Global, ActionId::GlobalCommentsMore),
    (Scope::Global, ActionId::GlobalCommentsLess),
    (Scope::Global, ActionId::GlobalCommentsToggle),
];

/// The compiled-in bindings: scope, key label, action.
///
/// The label grammar is `keymap::label`'s — `q`, `G`, `Ctrl-d`, `space`,
/// `Shift-Tab`, `PageDown`, `Home`, `F5`. `Label::parse` reads it, and a user
/// writes the same spellings in `config.toml`.
pub(crate) const DEFAULT: &[(Scope, &str, ActionId)] = &[
    (Scope::Global, "q", ActionId::GlobalQuit),
    (Scope::Global, "Q", ActionId::GlobalQuitSilent),
    // Raw mode delivers Ctrl-c as a key, not as SIGINT, so recon has to give
    // it the meaning the terminal would have (#382).
    (Scope::Global, "Ctrl-c", ActionId::GlobalInterrupt),
    (Scope::Global, "Tab", ActionId::GlobalFocusNext),
    (Scope::Global, "Shift-Tab", ActionId::GlobalFocusPrev),
    (Scope::Global, "e", ActionId::ExplorerFocus),
    (Scope::Global, "t", ActionId::GlobalFocusView),
    (Scope::Global, "f", ActionId::GlobalFocusFilters),
    (Scope::Global, "?", ActionId::GlobalHelp),
    (Scope::Global, "/", ActionId::GlobalSearch),
    (Scope::Global, "p", ActionId::GlobalSearchPromote),
    (Scope::Global, "*", ActionId::GlobalSearchWord),
    (Scope::Global, "Esc", ActionId::GlobalEscape),
    (Scope::Global, "space", ActionId::GlobalPeek),
    (Scope::Global, "!", ActionId::GlobalFiltersDisable),
    (Scope::Global, "0-9", ActionId::GlobalFiltersToggle),
    (Scope::Global, ".", ActionId::GlobalFileNext),
    (Scope::Global, ",", ActionId::GlobalFilePrev),
    // `i`/`x`/`c`/`d`/`m`/`a`/`s` outside the filter pane, and `h`/`l`
    // inside it, are deliberately not entries here: they are not bindings,
    // only the second key of a chain (`f i`, `f x`, …) or, inside the
    // filter pane, keys the pane simply doesn't rebind.
    (Scope::Global, "u", ActionId::GlobalToggleHide),
    (Scope::Global, "Ctrl-h", ActionId::GlobalToggleHide),
    (Scope::Global, "Ctrl-n", ActionId::GlobalToggleNeighbors),
    (Scope::Global, "b", ActionId::GlobalZoomView),
    (Scope::Global, "z", ActionId::GlobalZoomFocused),
    (Scope::Global, "E", ActionId::GlobalHideExplorer),
    (Scope::Global, "T", ActionId::GlobalHideView),
    (Scope::Global, "F", ActionId::GlobalHideFilters),
    (Scope::Global, "o", ActionId::GlobalHandOff),
    (Scope::Global, "O", ActionId::GlobalEditorProject),
    (Scope::Global, "r", ActionId::GlobalReload),
    // Global, not `Scope::View`, so it works while the explorer steps
    // through files: that is where a binary file is first met (#242).
    (Scope::Global, "-", ActionId::GlobalNextView),
    (Scope::Global, "Ctrl-t", ActionId::GlobalFollow),
    (Scope::Global, "v", ActionId::GlobalVisualChar),
    (Scope::Global, "V", ActionId::GlobalVisualLine),
    (Scope::Global, "y", ActionId::GlobalYank),
    (Scope::Global, "]", ActionId::GlobalPageDown),
    (Scope::Global, "[", ActionId::GlobalPageUp),
    // Shift and a motion key moves a page (#644). `H`/`L` are Global, as
    // `[`/`]` are: sideways means only the file view, from any pane. `J`/`K`
    // are per pane, below, because `j`/`k` move the focused pane.
    (Scope::Global, "L", ActionId::GlobalPageRight),
    (Scope::Global, "H", ActionId::GlobalPageLeft),
    (Scope::Global, "P", ActionId::GlobalSets),
    (Scope::Global, ":", ActionId::GlobalPalette),
    // The tour controls (#673). They live in `Scope::Global` — a tour runs
    // over the whole app — but `resolve` skips them, so these rows claim
    // nothing outside demo mode: `q`, `space`, `l` and `Enter` keep the
    // meanings the rows above give them. The tour looks its keys up with
    // `demo_control`, which reads exactly these rows, so a `[keymap]`
    // line rebinds the tour's controls the way it rebinds everything.
    (Scope::Global, "Enter", ActionId::DemoNext),
    (Scope::Global, "space", ActionId::DemoNext),
    (Scope::Global, "l", ActionId::DemoNext),
    (Scope::Global, "Right", ActionId::DemoNext),
    (Scope::Global, "h", ActionId::DemoPrev),
    (Scope::Global, "Left", ActionId::DemoPrev),
    (Scope::Global, "q", ActionId::DemoQuit),
    // `n`/`N` are scoped away from Global (#59 review): `src/lib.rs`'s
    // global arm is guarded `self.focus != Focus::Explorer`, so in the explorer
    // it never fires and the key falls through to `explorer.rs`'s own
    // `repeat_search`. Binding it here unconditionally would let this table
    // resolve the explorer's `n` to the wrong action. It binds identically
    // in the file view and the filter pane instead (see those sections
    // below), hence the bare `hit.next` / `hit.prev` name — see the grammar
    // note on `ActionId`.
    (Scope::Explorer, "k", ActionId::ExplorerUp),
    (Scope::Explorer, "Up", ActionId::ExplorerUp),
    (Scope::Explorer, "j", ActionId::ExplorerDown),
    (Scope::Explorer, "Down", ActionId::ExplorerDown),
    (Scope::Explorer, "h", ActionId::ExplorerParent),
    (Scope::Explorer, "Left", ActionId::ExplorerParent),
    (Scope::Explorer, "l", ActionId::ExplorerOpen),
    (Scope::Explorer, "Right", ActionId::ExplorerOpen),
    (Scope::Explorer, "Enter", ActionId::ExplorerOpen),
    (Scope::Explorer, "g", ActionId::ExplorerGotoStart),
    (Scope::Explorer, "Home", ActionId::ExplorerGotoStart),
    (Scope::Explorer, "G", ActionId::ExplorerGotoEnd),
    (Scope::Explorer, "End", ActionId::ExplorerGotoEnd),
    (Scope::Explorer, "Ctrl-d", ActionId::ExplorerHalfPageDown),
    (Scope::Explorer, "Ctrl-u", ActionId::ExplorerHalfPageUp),
    (Scope::Explorer, "PageDown", ActionId::ExplorerPageDown),
    (Scope::Explorer, "J", ActionId::ExplorerPageDown), // #644: Shift-motion pages
    (Scope::Explorer, "PageUp", ActionId::ExplorerPageUp),
    (Scope::Explorer, "K", ActionId::ExplorerPageUp),
    (Scope::Explorer, "n", ActionId::ExplorerHitNext),
    (Scope::Explorer, "N", ActionId::ExplorerHitPrev),
    (Scope::View, "h", ActionId::ViewLeft),
    (Scope::View, "Left", ActionId::ViewLeft),
    (Scope::View, "l", ActionId::ViewRight),
    (Scope::View, "Right", ActionId::ViewRight),
    (Scope::View, "k", ActionId::ViewUp),
    (Scope::View, "Up", ActionId::ViewUp),
    (Scope::View, "j", ActionId::ViewDown),
    (Scope::View, "Down", ActionId::ViewDown),
    (Scope::View, "w", ActionId::ViewWordForward),
    (Scope::View, "^", ActionId::ViewLineStart),
    (Scope::View, "$", ActionId::ViewLineEnd),
    (Scope::View, "g", ActionId::ViewGotoStart),
    (Scope::View, "Home", ActionId::ViewGotoStart),
    (Scope::View, "G", ActionId::ViewGotoEnd),
    (Scope::View, "End", ActionId::ViewGotoEnd),
    (Scope::View, "}", ActionId::ViewParagraphNext),
    (Scope::View, "{", ActionId::ViewParagraphPrev),
    (Scope::View, "#", ActionId::ViewToggleLineNumbers),
    (Scope::View, "M", ActionId::ViewToggleMinimap),
    (Scope::View, ">", ActionId::ViewReveal),
    (Scope::View, "<", ActionId::ViewRevealClose),
    (Scope::View, "D", ActionId::ViewDefinition),
    (Scope::View, "Ctrl-o", ActionId::ViewJumpBack),
    (Scope::View, "Ctrl-p", ActionId::ViewJumpForward),
    (Scope::View, "Ctrl-e", ActionId::ViewScrollDown),
    (Scope::View, "Ctrl-y", ActionId::ViewScrollUp),
    (Scope::View, "Ctrl-d", ActionId::ViewHalfPageDown),
    (Scope::View, "Ctrl-u", ActionId::ViewHalfPageUp),
    (Scope::View, "Ctrl-f", ActionId::ViewPageDown),
    (Scope::View, "PageDown", ActionId::ViewPageDown),
    (Scope::View, "J", ActionId::ViewPageDown), // #644: Shift-motion pages
    (Scope::View, "Ctrl-b", ActionId::ViewPageUp),
    (Scope::View, "PageUp", ActionId::ViewPageUp),
    (Scope::View, "K", ActionId::ViewPageUp),
    (Scope::View, "Enter", ActionId::ViewOpen),
    // See the Global section above: `n`/`N` fall through to here (and to
    // the filter pane below) rather than being bound in Global.
    (Scope::View, "n", ActionId::HitNext),
    (Scope::View, "N", ActionId::HitPrev),
    (Scope::Filters, "k", ActionId::FiltersUp),
    (Scope::Filters, "Up", ActionId::FiltersUp),
    (Scope::Filters, "j", ActionId::FiltersDown),
    (Scope::Filters, "Down", ActionId::FiltersDown),
    (Scope::Filters, "g", ActionId::FiltersGotoStart),
    (Scope::Filters, "Home", ActionId::FiltersGotoStart),
    (Scope::Filters, "G", ActionId::FiltersGotoEnd),
    (Scope::Filters, "End", ActionId::FiltersGotoEnd),
    // Matching is exact: `Ctrl-d` and `d` are distinct rows here, so the
    // half-page motion below claims the modified key and `FiltersDelete`'s
    // plain `d` row (below) never sees it. A `Ctrl-d` that read as plain `d`
    // would delete the selected filter.
    (Scope::Filters, "Ctrl-d", ActionId::FiltersHalfPageDown),
    (Scope::Filters, "Ctrl-u", ActionId::FiltersHalfPageUp),
    (Scope::Filters, "PageDown", ActionId::FiltersPageDown),
    (Scope::Filters, "J", ActionId::FiltersPageDown), // #644: Shift-motion pages
    (Scope::Filters, "PageUp", ActionId::FiltersPageUp),
    (Scope::Filters, "K", ActionId::FiltersPageUp),
    (Scope::Filters, "Enter", ActionId::FiltersToggle),
    (Scope::Filters, "i", ActionId::FiltersInclude),
    (Scope::Filters, "x", ActionId::FiltersExclude),
    (Scope::Filters, "c", ActionId::FiltersEdit),
    (Scope::Filters, "d", ActionId::FiltersDelete),
    (Scope::Filters, "m", ActionId::FiltersContext),
    (Scope::Filters, "&", ActionId::FiltersRequire),
    (Scope::Filters, "a", ActionId::FiltersProfile),
    (Scope::Filters, "s", ActionId::FiltersSolo),
    (Scope::Filters, "R", ActionId::FiltersReset),
    (Scope::Filters, "S", ActionId::FiltersSaveSet),
    (Scope::Filters, "n", ActionId::HitNext),
    (Scope::Filters, "N", ActionId::HitPrev),
    (Scope::Filters, "I", ActionId::FiltersEditorNew),
    (Scope::Filters, "C", ActionId::FiltersEditorOpen),
    (Scope::Prompt, "Enter", ActionId::PromptCommit),
    (Scope::Prompt, "Esc", ActionId::PromptCancel),
    (Scope::Prompt, "Left", ActionId::PromptLeft),
    (Scope::Prompt, "Right", ActionId::PromptRight),
    (Scope::Prompt, "Home", ActionId::PromptStart),
    (Scope::Prompt, "Ctrl-a", ActionId::PromptStart),
    (Scope::Prompt, "End", ActionId::PromptEnd),
    (Scope::Prompt, "Ctrl-e", ActionId::PromptEnd),
    (Scope::Prompt, "Backspace", ActionId::PromptDeleteBack),
    (Scope::Prompt, "Delete", ActionId::PromptDeleteForward),
    (Scope::Prompt, "Ctrl-w", ActionId::PromptDeleteWord),
    (Scope::Prompt, "Ctrl-u", ActionId::PromptDeleteStart),
    (Scope::Prompt, "Up", ActionId::PromptHistoryPrev),
    (Scope::Prompt, "Ctrl-p", ActionId::PromptHistoryPrev),
    (Scope::Prompt, "Down", ActionId::PromptHistoryNext),
    (Scope::Prompt, "Ctrl-n", ActionId::PromptHistoryNext),
    // Only the command palette completes (#520); in a `/` or filter
    // prompt both keys do nothing, as before they were bound.
    (Scope::Prompt, "Tab", ActionId::PromptComplete),
    (Scope::Prompt, "Shift-Tab", ActionId::PromptCompletePrev),
    (Scope::Picker, "k", ActionId::PickerUp),
    (Scope::Picker, "Up", ActionId::PickerUp),
    (Scope::Picker, "j", ActionId::PickerDown),
    (Scope::Picker, "Down", ActionId::PickerDown),
    (Scope::Picker, "Enter", ActionId::PickerChoose),
    (Scope::Picker, "Esc", ActionId::PickerCancel),
    (Scope::Sets, "k", ActionId::SetsUp),
    (Scope::Sets, "Up", ActionId::SetsUp),
    (Scope::Sets, "j", ActionId::SetsDown),
    (Scope::Sets, "Down", ActionId::SetsDown),
    (Scope::Sets, "space", ActionId::SetsToggle),
    (Scope::Sets, "Enter", ActionId::SetsToggle),
    // The key that opens the picker (`global.sets`) closes it too (#289).
    (Scope::Sets, "P", ActionId::SetsApply),
    (Scope::Sets, "Esc", ActionId::SetsCancel),
    (Scope::Sets, "/", ActionId::SetsSearch),
    (Scope::Sets, "n", ActionId::SetsHitNext),
    (Scope::Sets, "N", ActionId::SetsHitPrev),
    (Scope::FilterEditor, "Enter", ActionId::FilterEditorCommit),
    (Scope::FilterEditor, "Esc", ActionId::FilterEditorCancel),
    (Scope::FilterEditor, "Up", ActionId::FilterEditorScrollUp),
    (
        Scope::FilterEditor,
        "Down",
        ActionId::FilterEditorScrollDown,
    ),
    (Scope::FilterEditor, "PageUp", ActionId::FilterEditorPageUp),
    (
        Scope::FilterEditor,
        "PageDown",
        ActionId::FilterEditorPageDown,
    ),
    (Scope::FilterEditor, "Tab", ActionId::FilterEditorFocus),
    (
        Scope::FilterEditor,
        "Shift-Tab",
        ActionId::FilterEditorFocusPrev,
    ),
    (Scope::FilterEditor, "+", ActionId::FilterEditorMarkMatch),
    // `-` is also the hex view's key (#242). The filter editor takes every
    // key while it is open, so the two can never meet, and #314 asks for `-`
    // by name.
    (Scope::FilterEditor, "-", ActionId::FilterEditorMarkNoMatch),
    (Scope::FilterEditor, "=", ActionId::FilterEditorMarkClear),
    (Scope::FilterEditor, "V", ActionId::FilterEditorVisualLine),
    (Scope::FilterEditor, "f", ActionId::FilterEditorFailureNext),
    (Scope::FilterEditor, "F", ActionId::FilterEditorFailurePrev),
    // `n` and `N`, as the file view steps between interesting lines.
    (Scope::FilterEditor, "n", ActionId::FilterEditorUnmarkedNext),
    (Scope::FilterEditor, "N", ActionId::FilterEditorUnmarkedPrev),
    // `u`, the key of hide mode in the main window.
    (
        Scope::FilterEditor,
        "u",
        ActionId::FilterEditorToggleMatchesOnly,
    ),
    // Control keys, so they work in the pattern as well as on the lines.
    (Scope::FilterEditor, "Ctrl-z", ActionId::FilterEditorUndo),
    (Scope::FilterEditor, "Ctrl-y", ActionId::FilterEditorRedo),
    // A control key, as every printable one is typed into a field. `g` for
    // "generate".
    (Scope::FilterEditor, "Ctrl-g", ActionId::FilterEditorRequest),
    // `r` for "regenerate". Only the key, never a load or a new model,
    // changes a generated pattern (#321).
    (
        Scope::FilterEditor,
        "Ctrl-r",
        ActionId::FilterEditorRegenerate,
    ),
    // `e` for "engine" (#474): a control key, for the reason `Ctrl-g`
    // gives, so it works from every field.
    (Scope::FilterEditor, "Ctrl-e", ActionId::FilterEditorEngine),
    // Ctrl-c, which raw mode delivers as a key and not as SIGINT, and Esc,
    // the key that backs out of everything else.
    (Scope::Finishing, "Ctrl-c", ActionId::FinishingCancel),
    (Scope::Finishing, "Esc", ActionId::FinishingCancel),
];

/// Keys 1.0 promises to 1.1, bound to nothing.
///
/// The keymap reconciliation in #120 left six keys free, and two of them were
/// spoken for. Recording them here and in the help overlay is what makes the
/// promise real: a key 1.1 adds has to be a key 1.0 already said was taken,
/// or a user who bound it loses it in an upgrade. `-` was the other one, and
/// the hex view has it now (#242). `:` was the last, and the command palette
/// has it now (#520), so nothing is reserved; the check stays for the next
/// promise.
pub(crate) const RESERVED: &[(&str, &str)] = &[];

/// Which keys of `reserved` (in use, `RESERVED`) `labels` binds, each paired
/// with what claims it. The list is an argument so that the tests can keep a
/// reserved key while `RESERVED` has none.
///
/// Compared as **keys**, not as label text. One label can name many keys, and
/// no range is spelled `-` or `:`: `'*-/'` covers `-` and `'5-<'` covers `:`,
/// so a string comparison against `RESERVED` matched neither and the warning
/// this constant exists to raise never fired. The promise is that a key 1.1
/// takes is one 1.0 already said was taken, and a user who bound a reserved
/// key inside a range would have lost it at the upgrade without ever being
/// told.
///
/// A pure function of the label list one `[keymap]` line supplies for one
/// action — never of the action's scopes — which is what makes "one
/// reserved key, one warning" true regardless of how many `DEFAULT` scopes
/// the action occupies (#242). `hit.next`/`hit.prev` hold a row in both
/// `Scope::View` and `Scope::Filters` (Ruling 12), but a `[keymap]` line
/// names an action once, with one label list; this reads that list once, so
/// a two-scope action cannot make it report a key twice. Extracted from
/// `Keymap::new`'s loop so a test can call it with the same list `Keymap::new`
/// would build for `hit.next`, without a logging harness.
///
/// Walking `reserved` on the outside keeps that same "once each" true of the
/// labels as well: a line naming one reserved key twice, as `['-', '*-/']`
/// does, is one warning and not two.
fn reserved_hits(
    reserved: &'static [(&'static str, &'static str)],
    labels: &[Label],
) -> Vec<(&'static str, &'static str)> {
    let bound: Vec<label::Chord> = labels
        .iter()
        .flat_map(|label| label.chords().iter().copied())
        .collect();
    reserved
        .iter()
        .copied()
        .filter(|(reserved, _)| {
            label::chords(reserved)
                .iter()
                .any(|key| bound.contains(key))
        })
        .collect()
}

/// The action `name` spells, or `None` when no action does.
///
/// `pub(crate)` rather than private (#61): the help overlay reads a row's
/// `names` — the same strings a `[keymap]` line uses — and needs the action
/// each one spells before it can ask what key reaches it.
/// Read one `[keymap]` line's keys: refuse a spelling nothing can parse,
/// and add a warning to `reserved` for each reserved key it binds, unless
/// it is `modal`.
fn read_line(
    name: &str,
    texts: &[String],
    modal: bool,
    reserved: &mut Vec<String>,
) -> Result<Vec<Label>, crate::config::ConfigError> {
    // Checked before the rebind rather than left to `resolve`: a
    // spelling nothing can parse would otherwise bind the action to
    // no key at all, silently, which is the state a typo produces.
    let labels = texts
        .iter()
        .map(|text| {
            Label::parse(text).ok_or_else(|| crate::config::ConfigError::BadKeyLabel {
                action: name.to_string(),
                label: text.clone(),
                path: None,
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    // `reserved_hits` above is what keeps this to one warning per
    // reserved key rather than one per scope. Collected rather than
    // logged here: `Keymap::new` cannot read a `Config`, so it cannot
    // know whether the user asked for silence. `keymap::config::build`
    // is the caller that can, and logs each of these with
    // `log::warn!` before `main` brings up the terminal — the same
    // reason `check_sets` is called there rather than from
    // `Config::load` — so a warning still reaches stderr rather than
    // being dropped by `Muted` (#246).
    // The reserved key that was found, not the label the line was
    // written with: a range names many keys and only one of them is
    // reserved, so `'*-/'` has to be reported as `-`.
    for (key, claim) in reserved_hits(RESERVED, &labels)
        .into_iter()
        .filter(|_| !modal)
    {
        reserved.push(format!(
            "{name} binds '{key}', which is reserved for {claim}; \
             a later release will want it back, but recon binds it anyway"
        ));
    }
    Ok(labels)
}

pub(crate) fn action_named(name: &str) -> Option<ActionId> {
    every_action().find(|action| action.name() == name)
}

/// The scopes `action` has a `DEFAULT` or an `UNBOUND` row in: where its
/// key works, and so which pane a command palette run of it acts on (#520).
pub(crate) fn scopes_of(action: ActionId) -> Vec<Scope> {
    let mut scopes: Vec<Scope> = Vec::new();
    let rows = DEFAULT.iter().map(|(scope, _, bound)| (scope, bound));
    for (scope, bound) in rows.chain(UNBOUND.iter().map(|(scope, bound)| (scope, bound))) {
        if *bound == action && !scopes.contains(scope) {
            scopes.push(*scope);
        }
    }
    scopes
}

/// Every action, once each, in `DEFAULT`'s order, then the `UNBOUND` ones.
///
/// `DEFAULT` holds more rows than actions, because many actions carry a
/// second key and `hit.next`/`hit.prev` each hold a row in two scopes. This
/// yields each action one time, which is the unit `--print-keymap` prints and
/// the unit a `[keymap]` line names.
pub(crate) fn every_action() -> impl Iterator<Item = ActionId> {
    let mut actions: Vec<ActionId> = Vec::new();
    for (_, _, action) in DEFAULT {
        if !actions.contains(action) {
            actions.push(*action);
        }
    }
    actions.extend(UNBOUND.iter().map(|(_, action)| *action));
    actions.into_iter()
}

/// Every action name, in table order, each once — the list an unknown name's
/// error offers as the fix.
fn known_action_names() -> Vec<String> {
    every_action()
        .map(|action| action.name().to_string())
        .collect()
}

/// Every binding in force: the defaults, with the user's changes folded in.
///
/// Built once at startup and then only read. A `Vec` scanned linearly, for the
/// reason the `DEFAULT` scan gave: about 130 entries, consulted once per
/// keypress, which is an event a human produced. A map would be faster and
/// would have to be built, held and kept in step for no measurable gain.
///
/// The label is a `String` where `DEFAULT`'s is a `&'static str`: half of them
/// can now come from `config.toml`, which is read at run time (#61).
/// `pub` rather than `pub(crate)` only so that `Config` can carry one, the
/// same reason `filter::LoadedSet` is public: `main` resolves the table
/// before the terminal comes up and hands it to `App` through the config.
/// Every method on it stays `pub(crate)` — the type is carried across the
/// crate boundary, not operated on there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Keymap {
    entries: Vec<(Scope, Label, ActionId)>,
    /// The keys `[keymap]` lines give user aliases (#559), as `(alias
    /// name, labels)`. Only in the global scope, so not in `entries`: a key
    /// there names an `ActionId`, and an alias is not one.
    aliases: Vec<(String, Vec<Label>)>,
}

/// `DEFAULT`, and nothing else: what recon binds when the file says nothing.
impl Default for Keymap {
    fn default() -> Self {
        Self {
            entries: DEFAULT
                .iter()
                .map(|(scope, label, action)| {
                    let label = Label::parse(label).expect("every DEFAULT label is readable");
                    (*scope, label, *action)
                })
                .collect(),
            aliases: Vec::new(),
        }
    }
}

impl Keymap {
    /// The defaults with a `[keymap]` table folded in (#61).
    ///
    /// Every action the table names is rebound; anything it does not mention
    /// keeps what it had. A name no action spells is
    /// [`crate::config::ConfigError::UnknownAction`], and a key spelling the
    /// label grammar cannot read is
    /// [`crate::config::ConfigError::BadKeyLabel`]: the first error of
    /// [`Keymap::new_all`], which `keymap::config::build_all` runs from
    /// `startup::start` before the terminal comes up, so a typo is refused
    /// on a screen the message can still reach rather than bound to nothing.
    #[cfg(test)]
    pub(crate) fn new(
        overlay: &config::KeymapConfig,
    ) -> Result<(Self, Vec<String>), crate::config::ConfigError> {
        let (keymap, reserved, errors) = Self::new_all(overlay);
        crate::config::first_error((keymap, reserved), errors)
    }

    /// [`Keymap::new`], with each line it refuses left out and its error
    /// returned, so that one run shows every bad line (#630).
    pub(crate) fn new_all(
        overlay: &config::KeymapConfig,
    ) -> (Self, Vec<String>, Vec<crate::config::ConfigError>) {
        let mut keymap = Self::default();
        let mut reserved = Vec::new();
        let mut errors = Vec::new();
        for (name, labels) in &overlay.bindings {
            let Some(action) = action_named(name) else {
                errors.push(crate::config::ConfigError::UnknownAction {
                    name: name.clone(),
                    known: known_action_names(),
                    path: None,
                });
                continue;
            };
            // A filter editor action is not checked for a reserved key
            // (#314): the editor takes every key while it is open, so a
            // reserved key there can never meet the key 1.1 gives it, and
            // `-` is its own default.
            let modal = DEFAULT
                .iter()
                .any(|(scope, _, bound)| *bound == action && *scope == Scope::FilterEditor);
            match read_line(name, labels, modal, &mut reserved) {
                Ok(labels) => keymap.rebind(action, &labels),
                Err(err) => errors.push(err),
            }
        }
        (keymap, reserved, errors)
    }

    /// Give each alias of `lines` its keys (#559), in the global scope, and
    /// say which reserved keys they take, as `Keymap::new` does.
    ///
    /// A line with a [`crate::config::ConfigError::BadKeyLabel`], for the
    /// reason `Keymap::new` refuses one, is left out, and its error is
    /// returned with the others.
    pub(crate) fn bind_aliases(
        &mut self,
        lines: &std::collections::BTreeMap<String, Vec<String>>,
    ) -> (Vec<String>, Vec<crate::config::ConfigError>) {
        let mut reserved = Vec::new();
        let mut errors = Vec::new();
        for (name, labels) in lines {
            match read_line(name, labels, false, &mut reserved) {
                Ok(labels) => self.aliases.push((name.clone(), labels)),
                Err(err) => errors.push(err),
            }
        }
        (reserved, errors)
    }

    /// Put `labels` in place of every key `action` currently holds.
    ///
    /// The replacement lands **once per scope the action already appeared
    /// in**, at the position of its first row there. Two things turn on that
    /// (#61). `hit.next` and `hit.prev` each hold a row in `Scope::View` and
    /// another in `Scope::Filters`, and a config line names an action, not a
    /// scope — putting the new key back in only one of them would take `n`
    /// away from the other pane, which is not what a rebind was asked to do.
    /// And leaving each action where it sat is what makes a round trip
    /// through `--print-keymap` rebuild the table it printed, rather than the
    /// same bindings in a different order.
    ///
    /// That round trip relies on `HitNext`/`HitPrev` carrying identical
    /// labels in both of their scopes: `print_keymap` deduplicates a printed
    /// action's labels *across* scopes, while this puts the whole `labels`
    /// list back in *every* scope the action held. If an action ever bound
    /// different keys per scope, printing it would lose which scope had
    /// which key, and parsing the result back in would hand every scope the
    /// union — a `--print-keymap` round trip that quietly widens the map.
    /// `the_printed_keymap_parses_back_as_the_same_bindings` would catch it
    /// loudly, so no guard lives here — this comment is the warning for
    /// whoever binds an action to different keys per scope next.
    ///
    /// An `UNBOUND` action holds no row: its keys go last, in each of its
    /// scopes.
    fn rebind(&mut self, action: ActionId, labels: &[Label]) {
        let mut replaced: Vec<Scope> = Vec::new();
        let mut entries = Vec::with_capacity(self.entries.len());
        for (scope, label, entry_action) in self.entries.drain(..) {
            if entry_action != action {
                entries.push((scope, label, entry_action));
            } else if !replaced.contains(&scope) {
                replaced.push(scope);
                entries.extend(labels.iter().map(|label| (scope, label.clone(), action)));
            }
        }
        for (scope, unbound) in UNBOUND {
            if *unbound == action && !replaced.contains(scope) {
                entries.extend(labels.iter().map(|label| (*scope, label.clone(), action)));
            }
        }
        self.entries = entries;
    }

    /// Drop the rows a `check::Report` named as losing their key.
    ///
    /// This is what makes a written line win. `resolve` takes the first
    /// matching row and `rebind` keeps every action at its original position,
    /// so without this the built-in table's row order decides a contested key
    /// — an order the user cannot see and no test holds still.
    ///
    /// It also keeps `labels_for` honest, and through it the `?` overlay:
    /// a row removed here stops being offered as a key that reaches its
    /// action, because it no longer does.
    ///
    /// A row loses **the keys named**, not the label spelling them. One label
    /// can name several keys, and only `0-9` in `DEFAULT` does today: a line
    /// taking `5` from `global.filters.toggle` must leave the other nine
    /// digits toggling filters, so that row is re-spelled as the keys it keeps
    /// rather than dropped whole. A row naming one key — every other row — is
    /// dropped exactly as it was before, since the keys it keeps are none.
    pub(crate) fn evict(&mut self, rows: &[(Scope, label::Chord, ActionId)]) {
        let mut entries = Vec::with_capacity(self.entries.len());
        for (scope, label, action) in self.entries.drain(..) {
            let lost: Vec<label::Chord> = rows
                .iter()
                .filter(|(row_scope, _, row_action)| *row_scope == scope && *row_action == action)
                .map(|(_, key, _)| *key)
                .collect();
            let held = label.chords();
            let kept: Vec<label::Chord> = held
                .iter()
                .copied()
                .filter(|chord| !lost.contains(chord))
                .collect();
            if kept.len() == held.len() {
                // Nothing of this row was taken. Pushed back exactly as it
                // was, label and all, so a row that keeps every key it had
                // keeps the spelling the table or the user gave it.
                entries.push((scope, label, action));
            } else {
                entries.extend(
                    kept.into_iter()
                        .map(|chord| (scope, Label::of(chord), action)),
                );
            }
        }
        self.entries = entries;
    }

    /// The action a key names in a scope, or `None` when the scope does not
    /// bind it.
    ///
    /// The three tour controls (#673) never come back: their rows sit in
    /// `Scope::Global` next to the everyday bindings, and returning one
    /// here would let a demo key fire outside demo mode — `l` resolves in
    /// no scope today, so a `DemoNext` row would silently take it from
    /// every pane that falls through to it. The tour asks for its own rows
    /// with [`Keymap::demo_control`](Self::demo_control) instead.
    pub(crate) fn resolve(&self, scope: Scope, key: Key) -> Option<ActionId> {
        self.entries
            .iter()
            .filter(|(_, _, action)| !action.is_demo())
            .find(|(entry_scope, label, _)| *entry_scope == scope && label.matches(key))
            .map(|(_, _, action)| *action)
    }

    /// The tour control a key names, or `None` when no demo row holds it
    /// (#673). The tour's own lookup, for the reason `resolve` gives: the
    /// demo rows live in the table and follow a `[keymap]` rebind, but no
    /// other lookup ever sees them.
    pub(crate) fn demo_control(&self, key: Key) -> Option<ActionId> {
        self.entries
            .iter()
            .find(|(_, label, action)| action.is_demo() && label.matches(key))
            .map(|(_, _, action)| *action)
    }

    /// The user alias a key runs (#559), or `None` when no `[keymap]` line
    /// gives the key to one.
    pub(crate) fn alias_for(&self, key: Key) -> Option<&str> {
        self.aliases
            .iter()
            .find(|(_, labels)| labels.iter().any(|label| label.matches(key)))
            .map(|(name, _)| name.as_str())
    }

    /// Each alias that has a key (#559), by name, with its keys in the order
    /// its line gives them.
    pub(crate) fn alias_keys(&self) -> Vec<(&str, Vec<&str>)> {
        self.aliases
            .iter()
            .map(|(name, labels)| (name.as_str(), labels.iter().map(Label::text).collect()))
            .collect()
    }

    /// The key label bound to `action`, or `None` when nothing is.
    ///
    /// An action bound to more than one key (`explorer.parent` also binds `Left`)
    /// takes its first row: that is the canonical spelling, listed first, and
    /// the one a hint should show. Under an overlay that is the first key the
    /// user listed, which is what makes a hint track a rebind.
    ///
    /// `Option`, not an `expect` (#61): a `[keymap]`
    /// line can leave an action with no key at all, so an absent label is a
    /// config file's doing and must not crash the TUI — the same rule
    /// `App::perform`'s `debug_assert!` arms record.
    ///
    /// `pub(crate)` rather than private (#199): the
    /// "nothing selected" hint in `selection.rs` names only a key, with no
    /// verb of its own to attach to it — `hint_for` would say too much — so
    /// it calls this directly instead of going through `hint_for`.
    pub(crate) fn label_for(&self, action: ActionId) -> Option<&str> {
        self.entries
            .iter()
            .find(|(_, _, a)| *a == action)
            .map(|(_, label, _)| label.text())
    }

    /// The keys that reach `actions` one after the other, joined by a space:
    /// `f i` for focusing the filter pane and adding an include (#386).
    ///
    /// `None` when any of them is unbound, for `hint_for`'s reason: a hint
    /// with a hole where a key should be tells the user less than none.
    pub(crate) fn keys_for(&self, actions: &[ActionId]) -> Option<String> {
        let labels: Option<Vec<&str>> = actions.iter().map(|&a| self.label_for(a)).collect();
        Some(labels?.join(" "))
    }

    /// Every key bound to `action`, in table order, each once.
    ///
    /// `label_for` answers "which one key should a hint name"; this answers
    /// "which keys reach this at all", which is what a help row shows — a row
    /// lists `h / Left`, not just `h` (#61).
    ///
    /// Deduplicated for the reason `print_keymap` deduplicates: `hit.next`
    /// and `hit.prev` each hold a row in `Scope::View` and another in
    /// `Scope::Filters` carrying the identical label, and a row reading
    /// `n / n` would be a lie told twice.
    ///
    /// Empty when a `[keymap]` line has left the action with no key at all —
    /// the same state `label_for` reports as `None`.
    pub(crate) fn labels_for(&self, action: ActionId) -> Vec<&str> {
        let mut labels: Vec<&str> = Vec::new();
        for (_, label, entry_action) in &self.entries {
            if *entry_action == action && !labels.contains(&label.text()) {
                labels.push(label.text());
            }
        }
        labels
    }

    /// How many actions have keys other than their default keys: the
    /// `[keymap]` lines that changed something, for the log (#490).
    #[must_use]
    pub fn overrides(&self) -> usize {
        let defaults = Self::default();
        every_action()
            .filter(|&action| self.labels_for(action) != defaults.labels_for(action))
            .count()
    }

    /// Build a key hint: the key that reaches `action`, the verb describing
    /// what it does, and the key that reaches `opener`.
    ///
    /// The key is looked up here, not spelled in the caller's hint text, so
    /// the hint tracks a rebind for free; a spelled key names the wrong one
    /// after a rebind (#199).
    ///
    /// The verb is not looked up here: the table holds no prose, and
    /// `help::KEYMAP`'s `action` text is both the wrong register for a
    /// status-line sentence (imperative and capitalised, for a command list —
    /// not third-person lowercase, for a sentence) and, for `explorer.open`,
    /// ambiguous — it names two different rows. So a caller supplies its own
    /// verb, and only the key and the opener are generated.
    ///
    /// `None` when any key the sentence needs is unbound: a hint with a hole
    /// where a key should be ("· t " with nothing after it) tells the user
    /// less than no hint at all (#61).
    pub(crate) fn hint_for(
        &self,
        action: ActionId,
        verb: &str,
        opener: ActionId,
    ) -> Option<String> {
        self.hint_for_trailing(action, verb, opener, action)
    }

    /// `hint_for`, widened for the one hint whose trailing key names a
    /// different action than the one the hint explains (#199): `y`'s hint reads "then press v", not "then press y", because
    /// copying needs a selection first, and a selection is started with `v`
    /// (`GlobalVisualChar`), not `y` (`GlobalYank`). `hint_for` is this with
    /// `trailing` pinned to `action`, which is what every other hint wants.
    pub(crate) fn hint_for_trailing(
        &self,
        action: ActionId,
        verb: &str,
        opener: ActionId,
        trailing: ActionId,
    ) -> Option<String> {
        let key = self.label_for(action)?;
        let opener_key = self.label_for(opener)?;
        let trailing_key = self.label_for(trailing)?;
        Some(format!("{key} {verb} · {opener_key} {trailing_key}"))
    }
}

/// The keymap as a `[keymap]` stanza a user can paste.
///
/// Prints the map **in force**, not the defaults. Once a file can change the
/// map, the defaults describe a map the user does not have — and after
/// `Keymap::evict` the map can differ from a plain reading of their own file
/// too, which is exactly what the comments explain.
///
/// A line matching its default carries no comment, so a user who has changed
/// nothing sees what they have always seen. A comment is not data, so the
/// output still parses and still pastes.
///
/// One line **per action**, not per row: TOML has no duplicate keys, and 26
/// of the table's 93 actions bind more than one key in the same scope
/// (`GlobalToggleHide` alone has three: `u`, `H`, `Ctrl-h`). A row per
/// binding would print `'global.toggle.hide'` three times and the file the
/// parser rejects would be recon's own advice. An action's several keys
/// become a TOML array instead, in table order.
///
/// Labels are deduplicated before printing. `HitNext`/`HitPrev` are the one
/// case that needs it: each name is shared by a `View` row and a `Filters`
/// row, and both rows carry the identical label (`n`/`N`) — without
/// deduplication that is a valid but false `['n', 'n']`.
///
/// Grouped by the scope of an action's first `DEFAULT` row, in table order,
/// which is the order the help overlay shows — the same reason
/// `print_editor_config`'s FLAVOURS stays in a fixed, deliberate order.
#[must_use]
pub fn print_keymap(keymap: &Keymap, defaults: &Keymap) -> String {
    let mut out = String::from(
        "# recon's keymap in effect\n\
         # Paste into ~/.config/recon/config.toml — recon never writes it for you.\n\
         # Keep only the lines you want to change; anything absent keeps its default.\n\
         # A line with no comment matches recon's built-in default.\n\
         [keymap]\n",
    );

    let mut last_scope = None;
    for action in every_action() {
        let labels = keymap.labels_for(action);
        let scope = first_scope_of(defaults, action);
        if last_scope != Some(scope) {
            out.push('\n');
            last_scope = Some(scope);
        }

        // `writeln!` rather than `push_str(&format!(...))`: writing into the
        // `String` directly avoids allocating a throwaway one per row.
        // Infallible — `String`'s `Write` impl never errs.
        let _ = writeln!(
            out,
            "{} = {}{}",
            toml_string(action.name()),
            toml_keys(&labels),
            annotation(keymap, defaults, action),
        );
    }

    // The keys of user aliases (#559), last: they are not in `DEFAULT`, so
    // no scope's group holds them.
    let aliases = keymap.alias_keys();
    if !aliases.is_empty() {
        out.push_str("\n# Your aliases from [aliases], in the global scope.\n");
    }
    for (name, labels) in aliases {
        let _ = writeln!(out, "{} = {}", toml_string(name), toml_keys(&labels));
    }
    out
}

/// One `[keymap]` row of `--print-startup` (#628).
#[derive(Debug, PartialEq, Eq)]
pub struct KeyRow {
    /// The action or the alias.
    pub name: String,
    /// Its keys in force.
    pub keys: Vec<String>,
    /// Whether `config.toml` set the keys: they are not the default keys.
    pub yours: bool,
    /// Each default key another action or alias took, as `--print-keymap`
    /// says it: `'x' taken by name`.
    pub lost: Vec<String>,
}

/// The rows of `--print-startup`'s `[keymap]` table: each action whose keys
/// `config.toml` changed or another binding took, then each alias with a
/// key. With `all`, every action.
#[must_use]
pub fn key_rows(keymap: &Keymap, defaults: &Keymap, all: bool) -> Vec<KeyRow> {
    let mut rows = Vec::new();
    for action in every_action() {
        let keys = keymap.labels_for(action);
        let yours = keys != defaults.labels_for(action);
        let lost = losses(keymap, defaults, action);
        if all || yours || !lost.is_empty() {
            rows.push(KeyRow {
                name: action.name().to_string(),
                keys: keys.into_iter().map(str::to_string).collect(),
                yours,
                lost,
            });
        }
    }
    rows.extend(keymap.alias_keys().into_iter().map(|(name, keys)| KeyRow {
        name: name.to_string(),
        keys: keys.into_iter().map(str::to_string).collect(),
        yours: true,
        lost: Vec::new(),
    }));
    rows
}

/// One `[keymap]` value: a bare string for one key, an array for any other
/// number.
fn toml_keys(labels: &[&str]) -> String {
    if let [only] = labels {
        toml_string(only)
    } else {
        format!(
            "[{}]",
            labels
                .iter()
                .map(|label| toml_string(label))
                .collect::<Vec<_>>()
                .join(", ")
        )
    }
}

/// The scope an action's first `DEFAULT` row sits in, for the blank-line
/// grouping. Read from the defaults rather than the live map: grouping must
/// not move about because a user rebound something.
fn first_scope_of(defaults: &Keymap, action: ActionId) -> Scope {
    defaults
        .entries
        .iter()
        .find(|(_, _, a)| *a == action)
        .map_or(Scope::Global, |(scope, _, _)| *scope)
}

/// Every key `action` no longer answers to, and what holds each one now.
///
/// Asked scope by scope, and in concrete keys. `Keymap::evict` removes one
/// `(scope, key, action)` row, so an action holding a row in two scopes can
/// lose a key in one of them and keep it in the other. (`rebind` replaces an
/// action's list in every scope at once, so it alone could not do this.)
///
/// `labels_for` merges an action's scopes into one list, so comparing merged
/// lists cannot see any of this. It reports a key as still held when only one
/// scope still holds it, and a single search for the thief names whichever
/// comes first in the table when two scopes lost one key to two different
/// actions. Both are answered by asking per scope instead.
///
/// A key the user simply rebound away is not a loss and yields nothing here:
/// nobody else holds it, so there is no thief to name, and `annotation` says
/// "yours" instead.
fn losses(keymap: &Keymap, defaults: &Keymap, action: ActionId) -> Vec<String> {
    let mut lost: Vec<(label::Chord, String)> = Vec::new();
    for (scope, label, entry_action) in &defaults.entries {
        if *entry_action != action {
            continue;
        }
        for &key in label.chords() {
            if reaches(keymap, *scope, action, key) {
                continue;
            }
            // Only `Scope::Global` shadows a pane, which is `check`'s pass
            // two. A peer pane holding the same key by coincidence — `j`
            // defaults `explorer.down`, `view.down` and `filters.down` — never
            // crosses with this one, so it must not be searched.
            let mut scopes = vec![*scope];
            if matches!(scope, Scope::Explorer | Scope::View | Scope::Filters) {
                scopes.push(Scope::Global);
            }
            let thief = keymap
                .entries
                .iter()
                // The tour controls (#673) never hold a key as far as the
                // everyday keymap is concerned: `resolve` skips their rows,
                // so they take nothing from anyone and name nobody's thief.
                .filter(|(_, _, a)| !a.is_demo())
                .find(|(entry_scope, entry, a)| {
                    scopes.contains(entry_scope) && *a != action && entry.chords().contains(&key)
                })
                .map(|(_, _, thief)| thief.name())
                // A user alias's key (#559) is in the global scope, over
                // every pane.
                .or_else(|| {
                    keymap
                        .aliases
                        .iter()
                        .find(|(_, labels)| {
                            labels.iter().any(|label| label.chords().contains(&key))
                        })
                        .map(|(alias, _)| alias.as_str())
                });
            let Some(thief) = thief else {
                continue;
            };
            // Deduplicated: an action that lost one key in both of its scopes
            // to the same thief lost it once as far as a reader is concerned.
            let entry = (key, thief.to_string());
            if !lost.contains(&entry) {
                lost.push(entry);
            }
        }
    }

    // One statement per thief and per run of consecutive keys (#256): nine
    // keys one line took is one fact, not nine repeats of one. The thief
    // order is first-taken, the key order within it the chord order, so the
    // annotation never depends on the order the table rows went in.
    let mut taken: Vec<String> = Vec::new();
    let mut thieves: Vec<String> = Vec::new();
    for (_, thief) in &lost {
        if !thieves.contains(thief) {
            thieves.push(thief.clone());
        }
    }
    for thief in &thieves {
        let keys: Vec<label::Chord> = lost
            .iter()
            .filter(|(_, taken_by)| taken_by == thief)
            .map(|(key, _)| *key)
            .collect();
        for item in label::key_runs(&keys) {
            taken.push(format!("{item} taken by {thief}"));
        }
    }
    taken
}

/// Whether `action` still answers `key` in `scope`.
fn reaches(keymap: &Keymap, scope: Scope, action: ActionId, key: label::Chord) -> bool {
    keymap
        .entries
        .iter()
        .any(|(entry_scope, label, entry_action)| {
            *entry_scope == scope && *entry_action == action && label.chords().contains(&key)
        })
}

/// What to say about a line that is no longer its default, or nothing at all.
///
/// Two things are worth saying, and they are different. An action whose keys
/// the user set says what it replaced. An action that merely *lost* a key
/// says which action took it, because that is the part a user cannot work
/// out from the line in front of them.
///
/// The losses are counted first, before the two label lists are compared at
/// all: a key lost in one scope of a two-scope action leaves the merged lists
/// equal, so a comparison of those lists returns with nothing said about a
/// key that has gone.
fn annotation(keymap: &Keymap, defaults: &Keymap, action: ActionId) -> String {
    let taken = losses(keymap, defaults, action);
    if !taken.is_empty() {
        return format!("   # {}", taken.join(", "));
    }

    let now = keymap.labels_for(action);
    let was = defaults.labels_for(action);
    if now == was {
        return String::new();
    }
    format!(
        "   # yours; default {}",
        if was.is_empty() {
            "none".to_string()
        } else {
            was.iter()
                .map(|label| format!("'{label}'"))
                .collect::<Vec<_>>()
                .join(", ")
        }
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    #[test]
    fn shift_is_dropped_from_an_uppercase_letter() {
        let real_terminal = KeyEvent::new(KeyCode::Char('G'), KeyModifiers::SHIFT);
        let test_helper = KeyEvent::new(KeyCode::Char('G'), KeyModifiers::empty());

        assert_eq!(
            normalise(real_terminal),
            normalise(test_helper),
            "a real terminal's G must resolve to the same entry as a synthetic one"
        );
    }

    #[test]
    fn shift_is_kept_nowhere_else_either() {
        // Punctuation never carries SHIFT in legacy mode, but a terminal that
        // sent it must not get a different answer.
        let braced = KeyEvent::new(KeyCode::Char('{'), KeyModifiers::SHIFT);
        assert!(!normalise(braced).ctrl);
        assert!(!normalise(braced).alt);
    }

    #[test]
    fn control_and_alt_are_kept() {
        let ctrl_d = KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL);
        assert!(normalise(ctrl_d).ctrl);
        assert!(!normalise(ctrl_d).alt);

        let alt_d = KeyEvent::new(KeyCode::Char('d'), KeyModifiers::ALT);
        assert!(normalise(alt_d).alt);
        assert!(!normalise(alt_d).ctrl);
    }

    #[test]
    fn a_plain_key_carries_neither() {
        let plain = KeyEvent::new(KeyCode::Char('q'), KeyModifiers::empty());
        assert_eq!(
            normalise(plain),
            Key {
                code: KeyCode::Char('q'),
                ctrl: false,
                alt: false
            }
        );
    }

    #[test]
    fn the_modal_scopes_come_before_the_panes() {
        // The order is the order `dispatch_event` already runs, and the table
        // must not be free to disagree with it.
        assert!(Scope::Finishing < Scope::Prompt);
        assert!(Scope::Prompt < Scope::Help);
        assert!(Scope::Help < Scope::Picker);
        assert!(Scope::Picker < Scope::Sets);
        assert!(Scope::Sets < Scope::FilterEditor);
        assert!(Scope::FilterEditor < Scope::Global);
        assert!(Scope::Global < Scope::Explorer);
    }

    #[test]
    fn a_pane_scope_is_named_for_its_focus() {
        assert_eq!(
            Scope::for_focus(crate::widgets::Focus::Explorer),
            Scope::Explorer
        );
        assert_eq!(Scope::for_focus(crate::widgets::Focus::View), Scope::View);
        assert_eq!(
            Scope::for_focus(crate::widgets::Focus::Filters),
            Scope::Filters
        );
    }

    /// Labels a row documents in its action text rather than its `keys`
    /// array.
    ///
    /// `Home`/`End` alias `g`/`G` in all three panes, but adding them to the
    /// shared row's `keys` would lengthen the joined label past what the
    /// 150-column layout can afford — see
    /// `help::tests::a_normal_terminal_shows_the_whole_keymap`, which has no
    /// width slack left. The row says "also Home / End" in prose instead, so
    /// the binding is discoverable without costing a column.
    ///
    /// This is a deliberate, narrow exception for the layout budget, not a
    /// judgment that these aliases are unimportant. Anything added here has
    /// to earn its place the same way: every label outside this list still
    /// has to be named on a row whose `keys` actually list it.
    const DOCUMENTED_IN_PROSE: &[&str] = &["Home", "End"];

    /// Every documented binding resolves, and every entry in the table is
    /// documented. It compares tables rather than grepping `Char('x')`
    /// literals out of source files, a scan that can silently stop working
    /// (#162).
    ///
    /// The set comparison alone cannot see a `names` entry sitting on the
    /// *wrong* row — two sets can agree while a name is attached to a key
    /// that never binds it. The per-entry loop below is what makes "every
    /// documented binding resolves" true rather than aspirational: for each
    /// row `DEFAULT` actually has, some `KEYMAP` binding whose `keys`
    /// contains that label has to name that exact action (#59 review: this
    /// is what would have caught `n`/`N` being bound in both `Global` and
    /// `Explorer` — the set comparison alone did not).
    ///
    /// A `RESERVED` row is documented on purpose while binding
    /// nothing: its `names` is empty, so it contributes nothing to either
    /// set and needs no exception here (#242).
    #[test]
    fn the_table_and_the_documentation_agree() {
        let documented: std::collections::BTreeSet<&str> = crate::help::KEYMAP
            .iter()
            .flat_map(|section| section.bindings)
            .flat_map(|binding| binding.names.iter().copied())
            .collect();

        let tabled: std::collections::BTreeSet<&str> = every_action().map(ActionId::name).collect();

        let undocumented: Vec<&&str> = tabled.difference(&documented).collect();
        assert!(
            undocumented.is_empty(),
            "in the table but not in KEYMAP: {undocumented:?}"
        );

        let unbound: Vec<&&str> = documented.difference(&tabled).collect();
        assert!(
            unbound.is_empty(),
            "in KEYMAP but not in the table: {unbound:?}"
        );

        let mut mismatched = Vec::new();
        for (scope, label, action) in DEFAULT {
            if DOCUMENTED_IN_PROSE.contains(label) {
                continue;
            }
            let named_on_that_row = crate::help::KEYMAP
                .iter()
                .flat_map(|section| section.bindings)
                .any(|binding| {
                    binding.keys.contains(label) && binding.names.contains(&action.name())
                });
            if !named_on_that_row {
                mismatched.push(format!("{scope:?} {label:?} -> {}", action.name()));
            }
        }
        assert!(
            mismatched.is_empty(),
            "not named on any KEYMAP row whose keys include the label:\n  {}",
            mismatched.join("\n  ")
        );
    }

    #[test]
    fn a_real_terminals_capital_g_resolves_in_the_view() {
        let event = KeyEvent::new(KeyCode::Char('G'), KeyModifiers::SHIFT);
        assert_eq!(
            Keymap::default().resolve(Scope::View, normalise(event)),
            Some(ActionId::ViewGotoEnd),
            "this is #250: G carries SHIFT on a real terminal"
        );
    }

    /// `[` and `]` took over paging from space and Enter (#48). The view
    /// must not still page on either. Space is bound to nothing there;
    /// Enter opens the entry under the cursor of a listing (#469).
    #[test]
    fn space_and_enter_no_longer_page_the_view() {
        let resolve = |code| {
            Keymap::default().resolve(
                Scope::View,
                normalise(KeyEvent::new(code, KeyModifiers::empty())),
            )
        };
        assert_eq!(resolve(KeyCode::Char(' ')), None);
        assert_eq!(resolve(KeyCode::Enter), Some(ActionId::ViewOpen));
    }

    /// #340: `0` is the first digit of `01` to `09`, so it starts a filter
    /// toggle and no longer moves to the start of the line. `^` still does.
    #[test]
    fn zero_toggles_filters_and_caret_keeps_the_line_start() {
        let press = |c| normalise(KeyEvent::new(KeyCode::Char(c), KeyModifiers::empty()));
        let keymap = Keymap::default();

        assert_eq!(
            keymap.resolve(Scope::Global, press('0')),
            Some(ActionId::GlobalFiltersToggle)
        );
        assert_eq!(keymap.resolve(Scope::View, press('0')), None);
        assert_eq!(
            keymap.resolve(Scope::View, press('^')),
            Some(ActionId::ViewLineStart)
        );
    }

    /// The tour controls join the table so `?` covers them and a
    /// `[keymap]` line can rebind them, but `resolve` never returns one:
    /// outside demo mode `q`, `space`, `l` and `Enter` keep their everyday
    /// meanings, and the tour asks for its own rows through
    /// `demo_control` (#673).
    #[test]
    fn the_demo_controls_stay_out_of_the_regular_resolution() {
        let keymap = Keymap::default();
        let press = |code| normalise(KeyEvent::new(code, KeyModifiers::empty()));

        assert_eq!(
            keymap.resolve(Scope::Global, press(KeyCode::Char('q'))),
            Some(ActionId::GlobalQuit)
        );
        assert_eq!(
            keymap.resolve(Scope::Global, press(KeyCode::Char(' '))),
            Some(ActionId::GlobalPeek)
        );
        assert_eq!(
            keymap.resolve(Scope::Global, press(KeyCode::Char('l'))),
            None
        );
        assert_eq!(
            keymap.resolve(Scope::View, press(KeyCode::Char('l'))),
            Some(ActionId::ViewRight)
        );

        assert_eq!(
            keymap.demo_control(press(KeyCode::Char('q'))),
            Some(ActionId::DemoQuit)
        );
        assert_eq!(
            keymap.demo_control(press(KeyCode::Char('l'))),
            Some(ActionId::DemoNext)
        );
        assert_eq!(
            keymap.demo_control(press(KeyCode::Right)),
            Some(ActionId::DemoNext)
        );
        assert_eq!(
            keymap.demo_control(press(KeyCode::Char('h'))),
            Some(ActionId::DemoPrev)
        );
        assert_eq!(keymap.demo_control(press(KeyCode::Char('j'))), None);
    }

    #[test]
    fn an_unbound_key_resolves_to_nothing() {
        let event = KeyEvent::new(KeyCode::Char('~'), KeyModifiers::empty());
        assert_eq!(
            Keymap::default().resolve(Scope::Global, normalise(event)),
            None
        );
    }

    #[test]
    fn the_printed_keymap_is_a_keymap_stanza() {
        let defaults = Keymap::default();
        let printed = print_keymap(&defaults, &defaults);

        assert!(printed.contains("[keymap]"), "{printed}");
        assert!(
            printed.contains("recon never writes it for you"),
            "the header must say recon will not write the file: {printed}"
        );
        assert!(printed.contains("'q'"), "{printed}");
        assert!(printed.contains("global.quit"), "{printed}");
    }

    /// A map equal to the defaults must print with no annotation at all, so a
    /// user who has changed nothing sees exactly what they saw before.
    ///
    /// Checks for `annotation`'s own delimiter (three spaces then `#`) rather
    /// than a bare `#`: `view.toggle.linenumbers` binds the literal key `'#'`
    /// by default, so a naive `contains('#')` would flag that unannotated
    /// line as if it carried a comment.
    #[test]
    fn an_unchanged_keymap_prints_without_comments() {
        let defaults = Keymap::default();
        let printed = print_keymap(&defaults, &defaults);

        for line in printed.lines().filter(|line| line.contains(" = ")) {
            assert!(
                !line.contains("   #"),
                "an unchanged line was annotated: {line}"
            );
        }
    }

    /// The point of printing the map in effect: the line tells you what it is
    /// now *and* what it was, so you can see what your file did.
    #[test]
    fn a_changed_line_says_what_it_replaced() {
        let defaults = Keymap::default();
        let (mut keymap, _) = Keymap::new(&overlay("global.reload", &["F5"])).expect("valid");
        let report = check::check(&keymap, &[ActionId::GlobalReload]);
        keymap.evict(report.evict());

        let printed = print_keymap(&keymap, &defaults);
        let line = printed
            .lines()
            .find(|line| line.starts_with("'global.reload'"))
            .expect("global.reload must be printed");

        assert!(line.contains("'F5'"), "{line}");
        assert!(
            line.contains('#'),
            "a changed line must be annotated: {line}"
        );
        assert!(
            line.contains("'r'"),
            "the comment must name the old key: {line}"
        );
    }

    /// A key a *different* action took must be said so, because that is the
    /// case a user cannot work out from the line alone.
    ///
    /// Cross-scope: `global.quit` is in `Scope::Global`, which shadows every
    /// pane, so all three panes that defaulted `j` to their own `down` action
    /// lose it to `global.quit` — not to each other.
    #[test]
    fn a_taken_key_names_what_took_it() {
        let defaults = Keymap::default();
        let (mut keymap, _) = Keymap::new(&overlay("global.quit", &["j"])).expect("valid");
        let report = check::check(&keymap, &[ActionId::GlobalQuit]);
        keymap.evict(report.evict());

        let printed = print_keymap(&keymap, &defaults);
        for action in ["'explorer.down'", "'view.down'", "'filters.down'"] {
            let line = printed
                .lines()
                .find(|line| line.starts_with(action))
                .unwrap_or_else(|| panic!("{action} must be printed"));
            assert!(line.contains("'j' taken by global.quit"), "{line}");
        }
    }

    /// The thief must be searched for in the scope the key was lost in (and
    /// `Scope::Global`, which can shadow it), never a peer pane. `j` is also
    /// `explorer.down`'s, `view.down`'s and `picker.down`'s default key, so a
    /// lookup across every scope would report a same-scope eviction — one
    /// write in `Scope::Filters` taking `Scope::Filters`'s own `j` — as
    /// `explorer.down`'s doing, because `Scope::Explorer` sorts first in the
    /// table.
    #[test]
    fn a_same_scope_taken_key_names_the_real_thief() {
        let defaults = Keymap::default();
        let (mut keymap, _) = Keymap::new(&overlay("filters.exclude", &["j"])).expect("valid");
        let report = check::check(&keymap, &[ActionId::FiltersExclude]);
        keymap.evict(report.evict());

        let printed = print_keymap(&keymap, &defaults);
        let line = printed
            .lines()
            .find(|line| line.starts_with("'filters.down'"))
            .expect("filters.down must be printed");

        assert!(
            line.contains("'j' taken by filters.exclude"),
            "the real thief is in the same scope: {line}"
        );
        assert!(
            !line.contains("explorer.down"),
            "explorer.down never touched this key and must not be blamed: {line}"
        );

        let explorer_line = printed
            .lines()
            .find(|line| line.starts_with("'explorer.down'"))
            .expect("explorer.down must be printed");
        assert!(
            !explorer_line.contains('#'),
            "explorer.down's own 'j' is untouched and must carry no annotation: {explorer_line}"
        );
    }

    /// A second reproduction of the same fault, along the axis the first one
    /// didn't cover: `k` has **no default `Global` row at all** (its only
    /// rows are `Explorer`, `View`, `Filters` and `Picker`), so a buggy unscoped
    /// scan does not even need a `Global` coincidence to misfire — it walks
    /// straight past every scope to `Explorer`'s untouched `k` and blames
    /// `explorer.up`, which never lost anything.
    #[test]
    fn a_same_scope_contest_with_no_global_row_still_names_the_real_thief() {
        let defaults = Keymap::default();
        let (mut keymap, _) = Keymap::new(&overlay("view.word.forward", &["k"])).expect("valid");
        let report = check::check(&keymap, &[ActionId::ViewWordForward]);
        keymap.evict(report.evict());

        let printed = print_keymap(&keymap, &defaults);
        let line = printed
            .lines()
            .find(|line| line.starts_with("'view.up'"))
            .expect("view.up must be printed");

        assert!(
            line.contains("'k' taken by view.word.forward"),
            "the real thief is in the same scope: {line}"
        );
        assert!(
            !line.contains("explorer.up"),
            "explorer.up never touched this key and must not be blamed: {line}"
        );

        let explorer_line = printed
            .lines()
            .find(|line| line.starts_with("'explorer.up'"))
            .expect("explorer.up must be printed");
        assert!(
            !explorer_line.contains('#'),
            "explorer.up's own 'k' is untouched and must carry no annotation: {explorer_line}"
        );
    }

    /// A key taken out of a *range* was the third place the label-vs-key
    /// confusion hid, and the one a user was most likely to read.
    /// `global.filters.toggle` holds `0-9`, so losing `5` left no label
    /// *string* missing from its list: the comparison of label text saw
    /// nothing taken, fell through to the "yours" branch, and told the user
    /// they had written a line they never wrote — while never naming what had
    /// taken the digit.
    #[test]
    fn a_key_taken_out_of_a_range_names_the_thief_and_is_not_called_yours() {
        let defaults = Keymap::default();
        let (mut keymap, _) =
            Keymap::new(&overlay("global.editor.project", &["5"])).expect("valid");
        let report = check::check(&keymap, &[ActionId::GlobalEditorProject]);
        keymap.evict(report.evict());

        let printed = print_keymap(&keymap, &defaults);
        let line = printed
            .lines()
            .find(|line| line.starts_with("'global.filters.toggle'"))
            .expect("global.filters.toggle must be printed");

        assert!(
            line.contains("'5' taken by global.editor.project"),
            "the annotation must name the key lost and what took it: {line}"
        );
        assert!(
            !line.contains("yours"),
            "nobody wrote this line, so it must not be called yours: {line}"
        );
        assert!(
            line.contains("'4'") && line.contains("'6'"),
            "the nine digits it kept must still be on the line: {line}"
        );

        // And the value list must not still offer the key the comment says it
        // lost. `losses` asks `reaches` first today, so the two halves of the
        // line cannot disagree — but a change that separated them could
        // satisfy every assertion above while printing '5' in both, a line
        // claiming the action still holds the key it has just announced
        // losing. Split on the annotation's own delimiter, because '5'
        // belongs in the comment by design.
        let value = line
            .split("   #")
            .next()
            .expect("the value comes before the comment");
        assert!(
            !value.contains("'5'"),
            "the key it lost must be gone from the value list: {line}"
        );
    }

    /// A whole range taken by one thief is said once as a range (#256), not
    /// once per key: nine keys, one scope, one thief was nine repeats of one
    /// fact, and an annotation of about 280 characters that pushed the
    /// warnings about other lines out of a truncating panel.
    #[test]
    fn a_range_of_lost_keys_is_said_once_as_a_range() {
        let defaults = Keymap::default();
        let (mut keymap, _) =
            Keymap::new(&overlay("global.editor.project", &["1-9"])).expect("valid");
        let report = check::check(&keymap, &[ActionId::GlobalEditorProject]);
        keymap.evict(report.evict());

        let printed = print_keymap(&keymap, &defaults);
        let line = printed
            .lines()
            .find(|line| line.starts_with("'global.filters.toggle'"))
            .expect("global.filters.toggle must be printed");

        assert!(
            line.contains("'1' to '9' taken by global.editor.project"),
            "the run as one statement: {line}"
        );
        assert!(
            !line.contains("'2' taken by"),
            "one thief, one scope, said once: {line}"
        );
    }

    /// Annotations are comments, so the output is still a `[keymap]` table
    /// and still parses. Without this the flag stops being paste-able, which
    /// is its whole purpose.
    #[test]
    fn an_annotated_keymap_still_parses_back_as_itself() {
        let defaults = Keymap::default();
        let (mut keymap, _) = Keymap::new(&overlay("global.reload", &["F5"])).expect("valid");
        let report = check::check(&keymap, &[ActionId::GlobalReload]);
        keymap.evict(report.evict());

        let printed = print_keymap(&keymap, &defaults);
        let parsed: crate::config::FileConfig =
            toml::from_str(&printed).expect("recon must print what it accepts");
        let overlay = parsed.keymap.expect("a [keymap] table");

        let (rebuilt, _) = Keymap::new(&overlay).expect("valid");
        assert_eq!(rebuilt, keymap, "printing then parsing changed a binding");
    }

    /// One `[keymap]` value, either a bare string or an array of them — the
    /// two shapes `print_keymap` emits depending on how many keys an action
    /// has.
    #[derive(serde::Deserialize)]
    #[serde(untagged)]
    enum Keys {
        One(String),
        Many(Vec<String>),
    }

    impl Keys {
        fn as_vec(&self) -> Vec<String> {
            match self {
                Self::One(key) => vec![key.clone()],
                Self::Many(keys) => keys.clone(),
            }
        }
    }

    /// A local, test-only mirror of the `[keymap]` table rather than
    /// `crate::config::FileConfig`: this needs only `serde`, which the pinned
    /// `toml` build always
    /// carries (`display`, the serializer, is the one feature dropped).
    #[derive(serde::Deserialize)]
    struct Parsed {
        keymap: std::collections::BTreeMap<String, Keys>,
    }

    /// Parses as TOML — a `contains` check cannot prove this, and would let a
    /// syntax the parser rejects ship as "printed" — and every printed
    /// action's keys match `DEFAULT` exactly: same set of names, same labels
    /// in the same order, deduplicated. A plain substring check on the action name cannot tell
    /// `global.quit` from `global.quit.silent`, so this compares the parsed
    /// structure instead.
    #[test]
    fn every_default_binding_is_printed_exactly_once() {
        let printed = print_keymap(&Keymap::default(), &Keymap::default());
        let parsed: Parsed = toml::from_str(&printed).unwrap_or_else(|err| {
            panic!("the printed keymap must parse as TOML: {err}\n{printed}")
        });

        let mut expected: std::collections::BTreeMap<&str, Vec<&str>> =
            std::collections::BTreeMap::new();
        for (_, label, action) in DEFAULT {
            let labels = expected.entry(action.name()).or_default();
            if !labels.contains(label) {
                labels.push(label);
            }
        }
        for (_, action) in UNBOUND {
            expected.entry(action.name()).or_default();
        }

        let parsed_names: std::collections::BTreeSet<&str> =
            parsed.keymap.keys().map(String::as_str).collect();
        let expected_names: std::collections::BTreeSet<&str> = expected.keys().copied().collect();
        assert_eq!(
            parsed_names, expected_names,
            "the printed action names must match DEFAULT's and UNBOUND's distinct actions exactly"
        );

        for (name, labels) in &expected {
            let actual = parsed.keymap[*name].as_vec();
            assert_eq!(
                &actual, labels,
                "{name}'s printed keys must match DEFAULT, in order and deduplicated"
            );
        }
    }

    /// A key bound to a user alias is printed as its `[keymap]` line, and
    /// a default it took says who took it (#559). The printed stanza builds
    /// the same keymap again.
    #[test]
    fn the_printed_keymap_has_the_alias_keys_and_parses_back() {
        let aliases = std::collections::BTreeMap::from([("proj".to_string(), "e ~".to_string())]);
        let (keymap, _) = config::build(&overlay("proj", &["q", "F6"]), &aliases, None, true)
            .expect("an alias can take a default key");
        let printed = print_keymap(&keymap, &Keymap::default());
        assert!(printed.contains("\n'proj' = ['q', 'F6']\n"), "{printed}");
        let quit = printed
            .lines()
            .find(|line| line.starts_with("'global.quit'"))
            .expect("a global.quit line");
        assert!(quit.contains("'q' taken by proj"), "{quit}");

        let parsed: crate::config::FileConfig =
            toml::from_str(&printed).expect("recon must print what it accepts");
        let (built, _) = config::build(
            &parsed.keymap.expect("a [keymap] table"),
            &aliases,
            None,
            true,
        )
        .expect("the printed keymap is valid");
        assert_eq!(built, keymap, "printing then parsing changed a binding");
    }

    #[test]
    fn the_printed_keymap_parses_back_as_the_same_bindings() {
        // The whole point of printing in the accepted syntax: a user pastes a
        // line and it means what it meant.
        let printed = print_keymap(&Keymap::default(), &Keymap::default());
        let parsed: crate::config::FileConfig =
            toml::from_str(&printed).expect("recon must print what it accepts");
        // Not named `overlay`: the loop below calls the helper of that name.
        let table = parsed.keymap.expect("a [keymap] table");

        let (built, _) = Keymap::new(&table).expect("the defaults must be valid");
        assert_eq!(
            built,
            Keymap::default(),
            "printing then parsing changed a binding"
        );

        // And a map that has been **evicted**, which is what `rebind`'s
        // comment above names this test as the guard for. The defaults alone
        // cannot catch that class: eviction is the only thing that removes a
        // single row, so it is the only way the printed stanza can come to
        // describe a map it cannot rebuild.
        for (action, keys) in [
            // A two-scope action as the **winner**, taking one key into both
            // of its scopes at once. Nothing held this shape, and it is the
            // one all-or-nothing eviction makes interesting.
            ("hit.next", &["j"][..]),
            // A two-scope action robbed in one of its scopes.
            ("view.line.end", &["n"][..]),
            // One key taken out of a default range.
            ("global.editor.project", &["5"][..]),
            // A global line shadowing the same key in three panes at once.
            ("global.quit", &["j"][..]),
            // Two function keys, which are two keys and print as written
            // (#251).
            ("global.reload", &["F5", "Ctrl-F12"][..]),
        ] {
            let (mut keymap, _) = Keymap::new(&overlay(action, keys)).expect("valid");
            let written = vec![action_named(action).expect("a real action")];
            let report = check::check(&keymap, &written);
            assert!(report.errors().is_empty(), "{action}: {report:?}");
            keymap.evict(report.evict());

            let printed = print_keymap(&keymap, &Keymap::default());
            let parsed: crate::config::FileConfig = toml::from_str(&printed)
                .unwrap_or_else(|err| panic!("{action}: must print what it accepts: {err}"));
            let pasted = parsed.keymap.expect("a [keymap] table");
            let (rebuilt, _) = Keymap::new(&pasted).expect("valid");

            assert_eq!(
                rebuilt, keymap,
                "{action}: the printed stanza rebuilt a different map\n{printed}"
            );
        }
    }

    // ---- the overlay (#61) ----------------------------------------------

    /// The shape one `[keymap]` line parses to.
    fn overlay(action: &str, keys: &[&str]) -> config::KeymapConfig {
        let mut bindings = std::collections::BTreeMap::new();
        bindings.insert(
            action.to_string(),
            keys.iter().map(|key| (*key).to_string()).collect(),
        );
        config::KeymapConfig { bindings }
    }

    #[test]
    fn an_override_moves_an_action_and_frees_the_old_key() {
        let mut bindings = std::collections::BTreeMap::new();
        bindings.insert("global.quit".to_string(), vec!["Ctrl-q".to_string()]);
        let overlay = config::KeymapConfig { bindings };

        let (keymap, _) = Keymap::new(&overlay).expect("valid");
        let ctrl_q = normalise(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::CONTROL));
        let plain_q = normalise(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::empty()));

        assert_eq!(
            keymap.resolve(Scope::Global, ctrl_q),
            Some(ActionId::GlobalQuit)
        );
        assert_eq!(
            keymap.resolve(Scope::Global, plain_q),
            None,
            "rebinding an action must take its default key away, or q would do two things"
        );
    }

    /// A function key is one key, not every function key (#251): `F5`
    /// reloads, and `F6` is still free.
    #[test]
    fn a_function_key_line_binds_that_function_key_alone() {
        let (keymap, _) = Keymap::new(&overlay("global.reload", &["F5"])).expect("valid");
        let f = |n| normalise(KeyEvent::new(KeyCode::F(n), KeyModifiers::empty()));

        assert_eq!(
            keymap.resolve(Scope::Global, f(5)),
            Some(ActionId::GlobalReload)
        );
        assert_eq!(keymap.resolve(Scope::Global, f(6)), None, "F6 is not F5");
        assert_eq!(keymap.resolve(Scope::Global, f(12)), None, "F12 is not F5");
    }

    /// A range that ends on a control character names a key no terminal
    /// sends as a character, so the line is refused by name (#262). A
    /// non-ASCII range is printable and stays valid.
    #[test]
    fn a_range_ending_on_a_control_character_is_refused() {
        for range in ["\t-z", "\u{1}-a", "a-\u{7f}"] {
            assert!(
                matches!(
                    Keymap::new(&overlay("global.reload", &[range])),
                    Err(crate::config::ConfigError::BadKeyLabel { ref label, .. }) if label == range
                ),
                "{range:?} must be refused as a bad key label"
            );
        }

        let (keymap, _) = Keymap::new(&overlay("global.reload", &["à-ÿ"])).expect("valid");
        let e_grave = normalise(KeyEvent::new(KeyCode::Char('è'), KeyModifiers::empty()));
        assert_eq!(
            keymap.resolve(Scope::Global, e_grave),
            Some(ActionId::GlobalReload),
            "a non-ASCII printable range is still a range"
        );
    }

    #[test]
    fn an_untouched_action_keeps_its_default() {
        let mut bindings = std::collections::BTreeMap::new();
        bindings.insert("global.quit".to_string(), vec!["Ctrl-q".to_string()]);
        let overlay = config::KeymapConfig { bindings };

        let (keymap, _) = Keymap::new(&overlay).expect("valid");
        let help = normalise(KeyEvent::new(KeyCode::Char('?'), KeyModifiers::empty()));

        assert_eq!(
            keymap.resolve(Scope::Global, help),
            Some(ActionId::GlobalHelp)
        );
    }

    /// `hit.next` and `hit.prev` are the only two actions bound in more than
    /// one scope, and a config line names an action, not a scope: rebinding
    /// one must move it in *both* panes, or `n` would quietly stop working in
    /// one of them (#61).
    #[test]
    fn rebinding_a_two_scope_action_keeps_both_scopes() {
        let (keymap, _) = Keymap::new(&overlay("hit.next", &["Ctrl-n"])).expect("valid");
        let ctrl_n = normalise(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::CONTROL));
        let plain_n = normalise(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::empty()));

        for scope in [Scope::View, Scope::Filters] {
            assert_eq!(
                keymap.resolve(scope, ctrl_n),
                Some(ActionId::HitNext),
                "the new key must reach the action in {scope:?}"
            );
            assert_eq!(
                keymap.resolve(scope, plain_n),
                None,
                "the old key must be free in {scope:?} too"
            );
        }
    }

    /// The hint mechanism's reason for existing (#199, #61): the key a hint
    /// names is looked up rather than written out, so a rebind moves it.
    #[test]
    fn a_hint_names_the_rebound_keys() {
        let mut bindings = std::collections::BTreeMap::new();
        bindings.insert("global.visual.char".to_string(), vec!["s".to_string()]);
        bindings.insert("global.focus.view".to_string(), vec!["T".to_string()]);
        let (keymap, _) = Keymap::new(&config::KeymapConfig { bindings }).expect("valid");

        assert_eq!(
            keymap.hint_for(
                ActionId::GlobalVisualChar,
                "selects text in the file view",
                ActionId::GlobalFocusView,
            ),
            Some("s selects text in the file view · T s".to_string()),
            "the hint must name the user's keys, not v and t"
        );
    }

    /// An overlay may leave an action with no key at all, which is a config
    /// file's doing and must not crash the TUI (#61). The hint is dropped
    /// rather than rendered with a hole where its key would be.
    #[test]
    fn an_action_left_unbound_has_no_label_and_no_hint() {
        let (keymap, _) = Keymap::new(&overlay("global.reload", &[])).expect("valid");

        assert_eq!(keymap.label_for(ActionId::GlobalReload), None);
        assert_eq!(
            keymap.hint_for(
                ActionId::GlobalReload,
                "reloads the file",
                ActionId::GlobalFocusView,
            ),
            None
        );
    }

    /// An action with no default key (#783) has none until a `[keymap]`
    /// line gives it one, in its global scope.
    #[test]
    fn a_keymap_line_gives_an_unbound_action_a_key() {
        let defaults = Keymap::default();
        assert_eq!(
            defaults.labels_for(ActionId::GlobalCommentsMore),
            Vec::<&str>::new()
        );

        let (keymap, _) = Keymap::new(&overlay("global.comments.more", &["F7"])).expect("valid");
        assert_eq!(keymap.labels_for(ActionId::GlobalCommentsMore), vec!["F7"]);
        assert_eq!(scopes_of(ActionId::GlobalCommentsMore), vec![Scope::Global]);
    }

    // ---- reserved keys (#242, #61) --------------------------------------

    /// The filter editor takes every key while it is open, so a reserved
    /// key bound there can never meet the key 1.1 gives it (#314).
    #[test]
    fn a_reserved_key_in_the_filter_editor_does_not_warn() {
        let mut bindings = std::collections::BTreeMap::new();
        bindings.insert("filtereditor.mark.match".to_string(), vec!["-".to_string()]);
        bindings.insert(
            "filtereditor.mark.nomatch".to_string(),
            vec!["_".to_string()],
        );
        let overlay = config::KeymapConfig { bindings };

        let (keymap, warnings) = Keymap::new(&overlay).expect("a valid keymap");
        let dash = normalise(KeyEvent::new(KeyCode::Char('-'), KeyModifiers::empty()));

        assert_eq!(
            keymap.resolve(Scope::FilterEditor, dash),
            Some(ActionId::FilterEditorMarkMatch)
        );
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    /// A reserved key the tests can bind, now that `RESERVED` is empty:
    /// `;` binds nothing, and `'5-<'` covers it as it covered `:`.
    const TEST_RESERVED: &[(&str, &str)] = &[(";", "a later feature")];

    /// `:` was reserved until the command palette took it (#520), so a
    /// `[keymap]` line that binds it is an ordinary rebind and warns about
    /// nothing.
    #[test]
    fn binding_the_palettes_key_does_not_warn() {
        let mut bindings = std::collections::BTreeMap::new();
        bindings.insert("global.quit".to_string(), vec![":".to_string()]);
        let overlay = config::KeymapConfig { bindings };

        let (keymap, warnings) = Keymap::new(&overlay).expect("`:` is an ordinary key");
        let colon = normalise(KeyEvent::new(KeyCode::Char(':'), KeyModifiers::empty()));

        assert_eq!(
            keymap.resolve(Scope::Global, colon),
            Some(ActionId::GlobalQuit)
        );
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    /// Each spelling read as a label, as `read_line` reads a line.
    fn parsed(texts: &[impl AsRef<str>]) -> Vec<Label> {
        texts
            .iter()
            .map(|text| Label::parse(text.as_ref()).expect("readable"))
            .collect()
    }

    /// One warning per key, not per scope: a check that fired once per
    /// scope would pass a one-scope action such as `global.quit`.
    /// `hit.next` is the real two-scope action (Ruling 12: a `DEFAULT` row
    /// in both `Scope::View` and `Scope::Filters`), and a `[keymap]` line
    /// for it still supplies exactly one label list — the same one
    /// `reserved_hits` is handed here. A version of the check that walked
    /// `Scope`s instead of this list — say, one moved inside `rebind`'s
    /// per-scope loop — would report the key twice; this asserts it does
    /// not, without needing a logging harness to watch `Keymap::new` warn.
    #[test]
    fn a_two_scope_actions_reserved_key_is_one_hit_not_two() {
        let mut bindings = std::collections::BTreeMap::new();
        bindings.insert("hit.next".to_string(), vec![";".to_string()]);
        let overlay = config::KeymapConfig { bindings };

        // The same slice `Keymap::new` would read for this config line —
        // one list, regardless of `hit.next` holding two `DEFAULT` scopes.
        let labels = parsed(&overlay.bindings["hit.next"]);
        assert_eq!(
            reserved_hits(TEST_RESERVED, &labels),
            vec![(";", "a later feature")],
            "hit.next holds two scopes, but one config line must warn once"
        );
    }

    /// A range that covers a reserved key binds it, so it has to warn about
    /// it.
    ///
    /// `reserved_hits` compared label text, and no range is spelled `:`, so
    /// `'5-<'` took the command palette's key in silence while it was
    /// reserved — the one failure `RESERVED` exists to prevent. The warning
    /// names the reserved key that was found rather than the label written,
    /// because `'5-<'` is not a key.
    #[test]
    fn a_range_covering_a_reserved_key_warns_about_that_key() {
        // '5' through '<' covers ';'.
        assert_eq!(
            reserved_hits(TEST_RESERVED, &parsed(&["5-<"])),
            vec![(";", "a later feature")],
            "a range covering ';' binds it, so it must be reported as ';'"
        );
        // And a line reaching one reserved key two ways is still one warning.
        assert_eq!(
            reserved_hits(TEST_RESERVED, &parsed(&[";", "5-<"])),
            vec![(";", "a later feature")]
        );
    }

    /// The guard against over-warning. `0-9` is `global.filters.toggle`'s own
    /// default, so a check that fired here would warn about the built-in
    /// table on a config that says nothing.
    #[test]
    fn a_range_covering_no_reserved_key_stays_silent() {
        for range in ["0-9", "a-f", "A-Z"] {
            assert!(
                reserved_hits(TEST_RESERVED, &parsed(&[range])).is_empty(),
                "{range} covers no reserved key"
            );
        }
    }

    #[test]
    fn the_reserved_keys_are_bound_to_nothing_by_default() {
        let keymap = Keymap::default();
        // Every scope, not just the panes: the promise is that a reserved
        // key binds nothing anywhere, and `Prompt` or `Picker` growing a
        // default binding later should fail this test rather than slip past
        // it.
        for (label, _) in RESERVED {
            // Not `FilterEditor`: it binds `-` as a mark key (#314). It takes
            // every key while it is open, so the hex view's `-` in the file
            // view can never meet it.
            for scope in [
                Scope::Prompt,
                Scope::Help,
                Scope::Picker,
                Scope::Sets,
                Scope::Global,
                Scope::Explorer,
                Scope::View,
                Scope::Filters,
            ] {
                assert!(
                    !keymap
                        .entries
                        .iter()
                        .any(|(s, l, _)| s == &scope && l.text() == *label),
                    "{label} is reserved and must bind nothing"
                );
            }
        }
    }

    /// `check`'s same-scope pass assumes a contested key always has a written
    /// claimant, because a group of two defaults cannot happen. That is a fact
    /// about `DEFAULT`, so it is pinned here rather than trusted.
    ///
    /// By concrete key, not by label text, since `check` groups by key: two
    /// labels that expand onto one key — a `0-9` beside a `5` — are a
    /// duplicate that a comparison of strings cannot see, and
    /// would reach `check` as a contest between two defaults.
    #[test]
    fn the_defaults_hold_no_duplicate_key() {
        let mut seen: Vec<(Scope, label::Chord)> = Vec::new();
        for (scope, label, action) in DEFAULT {
            // The tour controls (#673) are the one deliberate exception: their
            // rows live in `Scope::Global` beside the everyday bindings, but
            // `resolve` skips them, so a key they hold is never a second
            // binding of the same keypress — `demo_control` reads that row
            // and nothing else does.
            if action.is_demo() {
                continue;
            }
            for chord in label::chords(label) {
                assert!(
                    !seen.contains(&(*scope, chord)),
                    "{} is bound two times in {scope:?}",
                    chord.label()
                );
                seen.push((*scope, chord));
            }
        }
    }

    #[test]
    fn every_scope_has_a_name_for_a_message() {
        assert_eq!(Scope::Global.name(), "global");
        assert_eq!(Scope::Explorer.name(), "explorer");
        assert_eq!(Scope::View.name(), "view");
        assert_eq!(Scope::Filters.name(), "filters");
        assert_eq!(Scope::Prompt.name(), "prompt");
        assert_eq!(Scope::Picker.name(), "picker");
        assert_eq!(Scope::Help.name(), "help");
        assert_eq!(Scope::FilterEditor.name(), "filtereditor");
    }

    /// An action bound to several keys hints with the first one the user
    /// listed — the same rule `label_for` keeps for `DEFAULT`.
    #[test]
    fn several_keys_hint_with_the_first() {
        let (keymap, _) = Keymap::new(&overlay("global.reload", &["F5", "r"])).expect("valid");

        assert_eq!(keymap.label_for(ActionId::GlobalReload), Some("F5"));
        let f5 = normalise(KeyEvent::new(KeyCode::F(5), KeyModifiers::empty()));
        let r = normalise(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::empty()));
        assert_eq!(
            keymap.resolve(Scope::Global, f5),
            Some(ActionId::GlobalReload)
        );
        assert_eq!(
            keymap.resolve(Scope::Global, r),
            Some(ActionId::GlobalReload),
            "every key the user listed must reach the action"
        );
    }

    /// The heart of phase 2c. Before this, `resolve` took the first matching
    /// row and `rebind` left every action at its original position, so 'q'
    /// went to `global.quit` — the earlier row — however plainly the file
    /// asked for `global.reload`. Driving the real binary confirmed it: recon
    /// quit.
    #[test]
    fn a_written_line_beats_a_default_on_the_same_key() {
        let (mut keymap, _) = Keymap::new(&overlay("global.reload", &["q"])).expect("valid");
        let report = check::check(&keymap, &[ActionId::GlobalReload]);
        keymap.evict(report.evict());

        let q = normalise(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::empty()));
        assert_eq!(
            keymap.resolve(Scope::Global, q),
            Some(ActionId::GlobalReload),
            "the file said reload, so 'q' must reload and not quit"
        );
    }

    /// A written line takes one key out of a default range, and the other
    /// eight keys of that range go on working.
    ///
    /// Both halves were broken before the checker compared concrete keys:
    /// nothing saw the contest, so `5` went on toggling a filter however
    /// plainly the file asked for the editor — and an eviction that dropped
    /// the whole `0-9` row would have been the opposite fault, costing nine
    /// keys nobody contested.
    #[test]
    fn a_written_line_takes_one_key_out_of_a_default_range() {
        let (mut keymap, _) =
            Keymap::new(&overlay("global.editor.project", &["5"])).expect("valid");
        let report = check::check(&keymap, &[ActionId::GlobalEditorProject]);
        keymap.evict(report.evict());

        let five = normalise(KeyEvent::new(KeyCode::Char('5'), KeyModifiers::empty()));
        let four = normalise(KeyEvent::new(KeyCode::Char('4'), KeyModifiers::empty()));
        assert_eq!(
            keymap.resolve(Scope::Global, five),
            Some(ActionId::GlobalEditorProject),
            "the file said the editor, so '5' must open it"
        );
        assert_eq!(
            keymap.resolve(Scope::Global, four),
            Some(ActionId::GlobalFiltersToggle),
            "the nine digits nobody asked for must still toggle their filters"
        );
    }

    /// A two-scope action that loses a key loses it in both scopes, so what
    /// `--print-keymap` prints is a stanza that pastes back.
    ///
    /// `hit.next` and `hit.prev` are the only actions holding a row in two
    /// scopes, and a `[keymap]` line names an action with no scope in it — so
    /// "n reaches `hit.next` in the filter pane but not in the file view" is a
    /// state the file format cannot express. Evicting one scope at a time
    /// built that state and printed `'hit.next' = 'n'` with no comment, and
    /// recon then refused that line when it was pasted back.
    #[test]
    fn a_two_scope_action_loses_a_key_in_both_scopes_and_still_pastes_back() {
        let defaults = Keymap::default();
        let (mut keymap, _) = Keymap::new(&overlay("view.line.end", &["n"])).expect("valid");
        let report = check::check(&keymap, &[ActionId::ViewLineEnd]);
        keymap.evict(report.evict());

        let n = normalise(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::empty()));
        assert_eq!(
            keymap.resolve(Scope::View, n),
            Some(ActionId::ViewLineEnd),
            "the file asked for 'n' in the file view"
        );
        assert!(
            keymap.labels_for(ActionId::HitNext).is_empty(),
            "the key goes from every scope the action held it in, or the
             printed line cannot say which scope kept it"
        );
        assert_eq!(
            keymap.resolve(Scope::Filters, n),
            None,
            "the filter pane's 'n' goes with it"
        );

        let printed = print_keymap(&keymap, &defaults);
        let line = printed
            .lines()
            .find(|line| line.starts_with("'hit.next'"))
            .expect("hit.next must be printed");
        assert!(
            line.contains("[]"),
            "an action with no key prints as []: {line}"
        );
        assert!(line.contains("'n' taken by view.line.end"), "{line}");

        // The round trip the README promises: the dump, read back and checked
        // again, is refused by nothing.
        let parsed: crate::config::FileConfig =
            toml::from_str(&printed).expect("recon must print what it accepts");
        let pasted = parsed.keymap.expect("a [keymap] table");
        let written: Vec<ActionId> = pasted
            .bindings
            .keys()
            .filter_map(|name| action_named(name))
            .collect();
        let (rebuilt, _) = Keymap::new(&pasted).expect("valid");

        let again = check::check(&rebuilt, &written);
        assert_eq!(
            again,
            check::Report::default(),
            "pasting recon's own output back must say nothing at all: {again:?}"
        );
    }

    /// The overlay defect the same eviction removes, with no change to
    /// `help.rs`: `labels_for` fed the `?` overlay a key that now quits.
    #[test]
    fn a_shadowed_pane_key_leaves_the_actions_label_list() {
        let (mut keymap, _) = Keymap::new(&overlay("global.quit", &["j"])).expect("valid");
        let report = check::check(&keymap, &[ActionId::GlobalQuit]);
        keymap.evict(report.evict());

        assert!(
            !keymap.labels_for(ActionId::ExplorerDown).contains(&"j"),
            "the overlay must stop offering a key that quits"
        );
        assert_eq!(
            keymap.labels_for(ActionId::ExplorerDown),
            vec!["Down"],
            "and must still offer the key that works"
        );
    }

    /// `check`'s cross-scope pass assumes two *defaults* never cross, so the
    /// "neither written" case cannot occur. That is a fact about `DEFAULT`.
    #[test]
    fn no_default_key_is_in_both_global_and_a_pane() {
        // By concrete key, for the reason `the_defaults_hold_no_duplicate_key`
        // gives: the global `0-9` shadows a pane's `5` while sharing no
        // character with the label that spells it.
        let global: Vec<label::Chord> = DEFAULT
            .iter()
            .filter(|(scope, _, action)| *scope == Scope::Global && !action.is_demo())
            .flat_map(|(_, label, _)| label::chords(label))
            .collect();
        for (scope, label, action) in DEFAULT {
            // The tour controls (#673) are excluded for the reason
            // `the_defaults_hold_no_duplicate_key` gives: `resolve` never
            // returns one, so their global rows shadow no pane key.
            if matches!(scope, Scope::Explorer | Scope::View | Scope::Filters) && !action.is_demo()
            {
                for chord in label::chords(label) {
                    assert!(
                        !global.contains(&chord),
                        "{} is bound both globally and in {scope:?}",
                        chord.label()
                    );
                }
            }
        }
    }
}
