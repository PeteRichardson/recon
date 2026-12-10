//! The key-label grammar: how `q`, `Ctrl-e`, `PageDown`, `F5` and `1-9` name
//! keys (#371).
//!
//! The same grammar reads `DEFAULT`, a user's `[keymap]` lines and the help
//! overlay's labels, so all three spell a key one way. A label is parsed
//! **once**, into a [`Label`] that keeps its text for display and its chords
//! for matching. Nothing parses a label again on a keypress.

use crossterm::event::KeyCode;

/// A key without its modifiers: what a label names after its `Ctrl-` or
/// `Alt-` prefix is taken off.
///
/// `Named` carries the label's spelling of a `NAMED_KEYS` entry — `PageDown`,
/// `BackTab`, `Esc` — which is the `KeyCode` variant's identifier. `F` keeps
/// the function key's number (#251): `F5` and `F6` are two keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Code {
    Char(char),
    Named(&'static str),
    F(u8),
}

/// The `KeyCode` variants a label may name, each with its spelling, which is
/// the variant's identifier. One table, so a name cannot parse without also
/// matching its key. `Shift-Tab` is the one label that maps elsewhere:
/// crossterm reports it as `BackTab`, not `Tab` with a modifier.
const NAMED_KEYS: &[(&str, KeyCode)] = &[
    ("Backspace", KeyCode::Backspace),
    ("Enter", KeyCode::Enter),
    ("Left", KeyCode::Left),
    ("Right", KeyCode::Right),
    ("Up", KeyCode::Up),
    ("Down", KeyCode::Down),
    ("Home", KeyCode::Home),
    ("End", KeyCode::End),
    ("PageUp", KeyCode::PageUp),
    ("PageDown", KeyCode::PageDown),
    ("Tab", KeyCode::Tab),
    ("BackTab", KeyCode::BackTab),
    ("Delete", KeyCode::Delete),
    ("Insert", KeyCode::Insert),
    ("Esc", KeyCode::Esc),
];

/// The modifier prefix a chord is written with. A chord never holds both:
/// `split_prefix` reads at most one.
fn prefix(ctrl: bool, alt: bool) -> &'static str {
    if ctrl {
        "Ctrl-"
    } else if alt {
        "Alt-"
    } else {
        ""
    }
}

/// A label's `(ctrl, alt)` flags and the rest of it, with the prefix taken
/// off. The one place the grammar reads a prefix.
fn split_prefix(label: &str) -> (bool, bool, &str) {
    if let Some(bare) = label.strip_prefix("Ctrl-") {
        (true, false, bare)
    } else if let Some(bare) = label.strip_prefix("Alt-") {
        (false, true, bare)
    } else {
        (false, false, label)
    }
}

/// The keys the rest of a label names once its prefix is off. Empty for a
/// spelling the grammar cannot read.
///
/// A single character names that key. A label spelled like a `KeyCode`
/// variant (`Tab`, `Enter`, `PageDown`) names that key; `F` and a number from
/// 1 to 255 names that one function key; `a-b` names every character from `a`
/// to `b`. Everything else — `printable`, a chain such as `f i` — names no
/// single key and yields nothing.
fn codes(bare: &str) -> Vec<Code> {
    if let Some((name, _)) = NAMED_KEYS.iter().find(|(name, _)| *name == bare) {
        return vec![Code::Named(name)];
    }
    if let Some(digits) = bare.strip_prefix('F')
        && !digits.is_empty()
        && digits.chars().all(|c| c.is_ascii_digit())
    {
        // `KeyCode::F` carries a `u8`, and no terminal sends `F0`. A number
        // outside 1–255 names no key, so the label is refused rather than
        // bound to nothing.
        return match digits.parse::<u8>() {
            Ok(n) if n > 0 => vec![Code::F(n)],
            _ => Vec::new(),
        };
    }
    let chars: Vec<char> = bare.chars().collect();
    match chars.as_slice() {
        [c] => vec![Code::Char(*c)],
        // `1-9`: one label, nine keys. A **prefixed** range is read too:
        // `Ctrl-*-/` is `Ctrl-*` through `Ctrl-/` — that is `*` `+` `,` `-`
        // `.` `/`, six keys. `!` is 0x21 and sits below `*` at 0x2A, so it is
        // *not* in this range; it belongs to the `Ctrl- -!` example in
        // `chords`.
        //
        // Both ends must be printable (#262). crossterm turns every control
        // byte into a named key before recon sees it — 0x09 is `Tab`, 0x01 is
        // `Ctrl-a` — so a control character never arrives as a character, and
        // a range that ends on one binds a key that cannot be pressed.
        // Non-ASCII ends are printable and stay valid: `à-ÿ` is deliberate,
        // and an input method or a custom keypad can send those characters.
        [a, '-', b] if a < b && !a.is_control() && !b.is_control() => {
            (*a..=*b).map(Code::Char).collect()
        }
        _ => Vec::new(),
    }
}

/// One concrete key: the two modifiers the table keeps, and the key held with
/// them.
///
/// A label and a key are not the same thing. `1-9` is one label naming nine
/// keys, and `Ctrl-q` and `q` are one character spelling two keys. So
/// anything asking whether two bindings contest has to ask it of keys rather
/// than of label text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Chord {
    ctrl: bool,
    alt: bool,
    code: Code,
}

/// Every concrete key a label names. Empty for a spelling the grammar cannot
/// read.
///
/// `space` is spelled out because a bare ` ` in a table reads as an empty
/// cell, and `Shift-Tab` names `BackTab`, which is what the terminal reports.
/// Both are whole words, read before any prefix, so neither takes one.
///
/// The modifiers come from `split_prefix` and the rest of the key from
/// `codes`, which never sees the prefix. The expansion alone is therefore
/// not an identity: `Ctrl-q` and `q` expand alike and are different keys.
pub(crate) fn chords(label: &str) -> Vec<Chord> {
    let plain = |code| {
        vec![Chord {
            ctrl: false,
            alt: false,
            code,
        }]
    };
    match label {
        "space" => return plain(Code::Char(' ')),
        "Shift-Tab" => return plain(Code::Named("BackTab")),
        _ => {}
    }
    let (ctrl, alt, bare) = split_prefix(label);
    let codes = codes(bare);
    // A modifier and the space bar together have no spelling in this grammar.
    // `Chord::label` renders `Char(' ')` as `space` whatever the modifiers
    // are, so a prefixed label reaching it produced a chord that rendered as
    // the *plain* space chord and collided with it: recon reported a contest
    // on `space`, a key the user never wrote and which `global.peek` really
    // holds, and `Keymap::evict` could not read the label back to find the row.
    //
    // Two arms of `codes` reach it — the range arm via `Ctrl- -!`, and the
    // single character arm via `Ctrl- ` with a literal space — so this sits
    // here, past both, rather than inside either. `Ctrl-space` and
    // `Ctrl-Shift-Tab` never get this far: `codes` reads neither word.
    //
    // The whole label is refused, not merely that one key. Dropping the space
    // and keeping the rest left `Ctrl- -!` binding `Ctrl-!` alone: one key
    // narrower than written, with no diagnostic, while `--print-keymap` echoed
    // the wider spelling back into output the README calls ready to copy from.
    // Returning nothing makes `Label::parse` refuse it, so the existing path
    // stops recon and names the offending line, exactly as it already did for
    // `Ctrl- `.
    //
    // A bare range keeps its space: that chord renders `space` correctly and
    // reads back, so there is nothing to refuse.
    if (ctrl || alt) && codes.contains(&Code::Char(' ')) {
        return Vec::new();
    }
    codes
        .into_iter()
        .map(|code| Chord { ctrl, alt, code })
        .collect()
}

impl Chord {
    /// A label naming this one key, with the modifier prefix restored.
    ///
    /// The inverse of `chords`, so a message can name the exact key that two
    /// bindings contested rather than the range one of them was spelled with:
    /// `1-3` against `3-5` collides on `3`, and `3` is what the message has to
    /// say. A function key renders with its number (#257).
    pub(crate) fn label(self) -> String {
        let prefix = prefix(self.ctrl, self.alt);
        match self.code {
            // `space` and `Shift-Tab` are read as whole words, so a modified
            // one has no spelling in the grammar, and this arm drops the
            // prefix because it has nowhere to put it.
            //
            // That is safe only because `chords` refuses to hand a prefixed
            // label a `Char(' ')` at all. Without that carve-out, `Ctrl- -!`
            // and `Ctrl- ` would each produce one, and render as the plain
            // space chord.
            Code::Char(' ') => "space".to_string(),
            Code::Named("BackTab") if prefix.is_empty() => "Shift-Tab".to_string(),
            Code::Named(name) => format!("{prefix}{name}"),
            Code::F(n) => format!("{prefix}F{n}"),
            Code::Char(c) => format!("{prefix}{c}"),
        }
    }

    /// The character of a plain printable character key: no modifier held,
    /// and not the space bar (whose spelling `space` does not read back as a
    /// range end). `None` for every other key — named keys, function keys,
    /// modified combinations. The help overlay's row rejoining (#255) and
    /// the sentence lists (#256) ask it per key, so a run only spans keys the
    /// range grammar itself can spell back.
    pub(crate) fn plain_char(self) -> Option<char> {
        match self.code {
            Code::Char(c) if !c.is_control() && c != ' ' && !self.ctrl && !self.alt => Some(c),
            _ => None,
        }
    }

    /// Whether a keypress is this key.
    pub(crate) fn matches(self, key: super::Key) -> bool {
        self.ctrl == key.ctrl && self.alt == key.alt && code_of(key.code) == Some(self.code)
    }

    /// Whether a text field would receive this key as typing: a printable
    /// character with no modifier held. `space` counts — a field receives it
    /// like any other character. A `Ctrl` or `Alt` combination is dispatched
    /// as a command everywhere and never typed, and a named key (`Enter`,
    /// `F9`) names no character at all.
    #[must_use]
    pub(crate) fn is_plain_printable(self) -> bool {
        !self.ctrl && !self.alt && matches!(self.code, Code::Char(c) if !c.is_control())
    }
}

/// The grammar's name for a `KeyCode`, or `None` for a key it has no
/// spelling for (a media key, say).
fn code_of(code: KeyCode) -> Option<Code> {
    match code {
        KeyCode::Char(c) => Some(Code::Char(c)),
        KeyCode::F(n) => Some(Code::F(n)),
        code => NAMED_KEYS
            .iter()
            .find(|(_, named)| *named == code)
            .map(|(name, _)| Code::Named(name)),
    }
}

/// A label as written, and the keys it names, parsed once.
///
/// The text is what the help overlay, a hint and `--print-keymap` show: the
/// spelling the table or the user gave. The chords are what a keypress and
/// the consistency check compare against.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Label {
    text: String,
    chords: Vec<Chord>,
}

impl Label {
    /// Read one spelling, or `None` when the grammar cannot.
    ///
    /// A `[keymap]` line spelled `Mod-Q` has to be refused rather than bound
    /// to nothing at all (#61), so an unreadable label is not a label.
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let chords = chords(text);
        (!chords.is_empty()).then(|| Self {
            text: text.to_string(),
            chords,
        })
    }

    /// The label that names one chord, as `Keymap::evict` re-spells the keys
    /// a range row keeps.
    pub(crate) fn of(chord: Chord) -> Self {
        Self {
            text: chord.label(),
            chords: vec![chord],
        }
    }

    /// The spelling, as written.
    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    /// Every concrete key the label names.
    pub(crate) fn chords(&self) -> &[Chord] {
        &self.chords
    }

    /// Whether this label names the key that was pressed.
    pub(crate) fn matches(&self, key: super::Key) -> bool {
        self.chords.iter().any(|chord| chord.matches(key))
    }
}

/// How the log names a pressed key (#492): the label `[keymap]` would
/// spell it with, so a record can be read against the user's own table.
///
/// A key the grammar has no spelling for (a media key, say) is written as
/// crossterm names it.
pub(crate) fn pressed_label(pressed: super::Key) -> String {
    match code_of(pressed.code) {
        Some(code) => Chord {
            ctrl: pressed.ctrl,
            alt: pressed.alt,
            code,
        }
        .label(),
        None => format!("{}{:?}", prefix(pressed.ctrl, pressed.alt), pressed.code),
    }
}

/// The keys of a sentence: each key quoted, and a run of three or more
/// consecutive plain characters spelled as one range — `'1' to '9'`, not
/// nine quotes (#256).
///
/// The same rule the help overlay's row rejoining uses (#255): a run of one
/// or two keys stays individual, because `1-2` would teach a notation the
/// rest of the table never uses, to save two characters. Only plain
/// characters can join — a range is spelled between two of its plain
/// characters alone, so `Ctrl-e` beside `Ctrl-f`, `F5` beside `F6` and
/// anything holding `space` are walls.
///
/// The keys are sorted by chord first, so the list never depends on the
/// order the faults were raised in.
pub(crate) fn key_list(keys: &[Chord]) -> String {
    // The join a sentence uses: commas between, and before the last.
    match key_runs(keys).as_slice() {
        [] => String::new(),
        [only] => only.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// The items of a sentence list: one range per run of three or more
/// consecutive plain characters, one quote per other key. The run rule is
/// [`key_list`]'s, and the keys are sorted by chord first, so the list never
/// depends on the order the faults were raised in.
pub(crate) fn key_runs(keys: &[Chord]) -> Vec<String> {
    let mut ordered: Vec<Chord> = keys.to_vec();
    ordered.sort_unstable();
    ordered.dedup();

    let mut items: Vec<String> = Vec::new();
    let mut run: Vec<Chord> = Vec::new();
    for &chord in &ordered {
        let continues = match (run.last(), chord.plain_char()) {
            (Some(last), Some(c)) => last
                .plain_char()
                .is_some_and(|p| u32::from(p) + 1 == u32::from(c)),
            _ => false,
        };
        if continues {
            run.push(chord);
        } else {
            flush_run(&run, &mut items);
            run = vec![chord];
        }
    }
    flush_run(&run, &mut items);
    items
}

/// One run of the sentence list: three or more consecutive plain characters
/// become a range, anything shorter is quoted key by key.
fn flush_run(run: &[Chord], items: &mut Vec<String>) {
    match run {
        [first, .., last] if run.len() >= 3 => {
            items.push(format!("'{}' to '{}'", first.label(), last.label()));
        }
        _ => {
            for chord in run {
                items.push(format!("'{}'", chord.label()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The keys a label names, without their modifiers.
    fn codes_of(label: &str) -> Vec<Code> {
        chords(label).into_iter().map(|chord| chord.code).collect()
    }

    /// Each shape the grammar reads, read as the right key.
    #[test]
    fn each_label_shape_is_read_as_its_key() {
        let read: Vec<Vec<Code>> = [
            "Ctrl-e",
            "H",
            "space",
            "PageDown",
            "Shift-Tab",
            "F3",
            "f i",
            "printable",
        ]
        .iter()
        .map(|label| codes_of(label))
        .collect();

        assert_eq!(
            read,
            vec![
                vec![Code::Char('e')],
                vec![Code::Char('H')],
                vec![Code::Char(' ')],
                vec![Code::Named("PageDown")],
                vec![Code::Named("BackTab")],
                vec![Code::F(3)],
                vec![],
                vec![],
            ],
            "a key label was read as the wrong key"
        );
    }

    /// `KeyCode::F` carries a `u8` and no terminal sends `F0`, so a number
    /// outside 1–255 is refused rather than bound to a key nobody can press.
    #[test]
    fn a_function_key_outside_one_to_255_is_not_a_label() {
        for unreadable in ["F0", "F256", "F300"] {
            assert_eq!(Label::parse(unreadable), None, "{unreadable}");
        }
        assert_eq!(codes_of("F255"), vec![Code::F(255)]);
        assert_eq!(
            Label::parse("Ctrl-F5").map(|l| l.chords()[0].label()),
            Some("Ctrl-F5".to_string())
        );
    }

    #[test]
    fn a_range_label_names_every_key_in_it() {
        assert_eq!(
            codes_of("1-9"),
            ('1'..='9').map(Code::Char).collect::<Vec<_>>()
        );
        // `Ctrl-d` is not a range: one key, `d`.
        assert_eq!(codes_of("Ctrl-d"), vec![Code::Char('d')]);
    }

    /// The sentence list spells long runs of consecutive plain characters as
    /// a range, so one fact about nine keys is one item and not nine (#256).
    /// Runs of one or two keys stay individual: `1-2` would teach a notation
    /// the rest of the table never uses, to save two characters.
    #[test]
    fn a_sentence_list_spells_a_long_run_as_a_range() {
        let list = |labels: &[&str]| -> String {
            let keys: Vec<Chord> = labels.iter().flat_map(|label| chords(label)).collect();
            key_list(&keys)
        };

        assert_eq!(list(&["5"]), "'5'");
        assert_eq!(list(&["1", "2"]), "'1' and '2'");
        assert_eq!(list(&["1-3"]), "'1' to '3'");
        assert_eq!(list(&["a-c", "F5"]), "'a' to 'c' and 'F5'");
        // A run broken by a non-plain key is two runs, each on its own rule.
        // Chord order puts plain characters before modified ones, so the run
        // of digits closes before `Ctrl-e` joins the list.
        assert_eq!(
            list(&["1", "2", "Ctrl-e", "3", "4", "5"]),
            "'1' to '5' and 'Ctrl-e'"
        );
    }

    /// `Ctrl- ` — a prefix and a literal space — is not a readable label, so
    /// the line is refused by name rather than bound to a key recon cannot
    /// report.
    ///
    /// The carve-out below the range arm is what makes this true, and nothing
    /// else pins it. The injectivity test in `keymap::check` would still pass
    /// if a future change made `Chord::label` render `Ctrl-space` instead —
    /// that is injective — while breaking the `Keymap::evict` round trip,
    /// because `Ctrl-space` is a spelling the grammar cannot read back.
    #[test]
    fn a_prefixed_lone_space_is_not_a_readable_label() {
        assert_eq!(Label::parse("Ctrl- "), None, "Ctrl- must not parse");
        assert_eq!(Label::parse("Alt- "), None, "Alt- must not parse either");

        // The bare one is a key, and still reads.
        assert!(Label::parse("space").is_some());
    }

    /// A prefixed range that touches the space bar is refused by name.
    ///
    /// `Ctrl- -!` is the range `' '..='!'`, and it has been wrong twice. It
    /// first yielded a ctrl-held space, which `Chord::label` renders as plain
    /// `space` — colliding with the real space chord and reporting a contest on
    /// a key the user never wrote. Carving out that one key then left it
    /// binding `Ctrl-!` alone: one key narrower than written, with no
    /// diagnostic, while `--print-keymap` echoed the wider spelling back into
    /// output the README calls ready to copy from.
    ///
    /// Pete's decision: refuse the whole label, as `Ctrl- ` already was. A
    /// spelling recon cannot honour in full stops it by name instead of
    /// binding a subset in silence.
    #[test]
    fn a_prefixed_range_touching_the_space_bar_is_refused() {
        assert_eq!(
            Label::parse("Ctrl- -!"),
            None,
            "a prefixed range over the space bar must not parse"
        );
        assert_eq!(Label::parse("Alt- -!"), None, "the same for Alt-");

        // A bare range keeps its space: that chord renders `space` correctly
        // and reads back, so there is nothing to carve out.
        assert_eq!(
            chords(" -!")
                .into_iter()
                .map(Chord::label)
                .collect::<Vec<_>>(),
            vec!["space", "!"],
        );

        // A prefixed range clear of the space bar is untouched. Asserted by
        // rendering rather than described in prose, because the comment on the
        // range arm twice stated this set wrongly — `!` is 0x21 and is not in
        // it. `-` at 0x2D is.
        assert_eq!(
            chords("Ctrl-*-/")
                .into_iter()
                .map(Chord::label)
                .collect::<Vec<_>>(),
            vec!["Ctrl-*", "Ctrl-+", "Ctrl-,", "Ctrl--", "Ctrl-.", "Ctrl-/"],
        );
    }
}
