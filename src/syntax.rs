//! Syntax colouring for the file view (#122).
//!
//! `syntect` parses each line against a Sublime grammar and hands back byte
//! ranges carrying a theme colour; `FileView` paints those through the
//! vendored textarea's `custom_highlight`. The grammar and theme bundles are
//! bat's, via `two-face`, rather than syntect's own — see `Cargo.toml` for
//! why. Everything that is a *decision* rather than glue lives here:
//!
//! * **Colour arrives lazily, in file order.** A grammar's state at line N
//!   depends on every line before it, so a file cannot be coloured from the
//!   middle; nor can it be coloured whole on open, since at roughly 13 µs a
//!   line a 10 MiB log would stall the explorer for seconds on every arrow
//!   key. [`Highlighter::ensure`] colours forward from where it left off when
//!   the wanted line is near, and otherwise *resyncs*: it restarts the grammar
//!   [`RESYNC_LOOKBACK`] lines above the wanted one and accepts that a
//!   construct opened further up — a block comment, a raw string — is
//!   coloured wrong until it closes. Every editor makes the same trade on a
//!   jump to the end of a large file; what it buys is a cost bounded by the
//!   lookback rather than by the file.
//! * **A theme is a `&'static`.** Bundled themes live in a process-wide set;
//!   one loaded from a `.tmTheme` file is leaked on purpose. A theme is
//!   process-lifetime configuration parsed once, and `'static` is what lets
//!   the per-file parser state be stored without a lifetime parameter
//!   threading through `FileView` and `App`.
//! * **Terminal colours are encoded in the alpha channel.** bat's `ansi` and
//!   `base16` themes name the terminal's own palette slots rather than RGB
//!   values, using the convention [`colour`] decodes. `ansi` is the default
//!   for the same reason the explorer's blue and green are ANSI slots: the
//!   result follows the terminal's theme instead of fighting it, and it needs
//!   no truecolor support.

use crate::lines::Lines;
use ratatui::style::{Color, Modifier, Style};
use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::{LazyLock, OnceLock};
use syntect::easy::HighlightLines;
use syntect::highlighting::{
    Color as SynColor, FontStyle, Style as SynStyle, Theme as SynTheme, ThemeSet,
};
use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxReference, SyntaxSet};
use two_face::theme::LazyThemeSet;

/// The theme used when neither the CLI, the environment nor `config.toml`
/// names one. See the module docs for why it is the terminal-palette theme
/// rather than a truecolor one.
pub(crate) const DEFAULT_THEME: &str = "ansi";

/// The spellings that turn colouring off, compared case-insensitively.
const OFF_SPELLINGS: [&str; 2] = ["none", "off"];

/// How far ahead of the parser a wanted line may be before colouring resyncs
/// instead of parsing every line in between.
///
/// A page is well under a hundred lines, so ordinary scrolling — `j`, `Ctrl-D`,
/// `]` — always continues from where the parser stopped and stays exactly
/// right. `G` on a large file, or a filter that shows lines thousands apart,
/// resyncs. Deliberately not larger: the worst case per frame is one gap per
/// buffer row, so this bounds a frame's parsing at rows × gap.
const RESYNC_GAP: usize = 256;

/// How many lines above a wanted line a resync starts parsing.
///
/// Enough to close most block comments and doc strings that a jump lands
/// inside; small enough that a window of scattered filter hits costs a few
/// thousand lines rather than tens of thousands.
const RESYNC_LOOKBACK: usize = 64;

/// Extensions left plain even though the bundle has a grammar for them
/// (#125).
///
/// bat's `log` grammar is generic by design: it colours whatever most logs
/// contain — bare numbers, dates, IPv4 octets, quoted strings, `key=value`,
/// URLs, lines that mention `error` or `warn` — rather than any one format.
/// On a free-form log the visible result is stray yellow numbers and green
/// quotes, which is noise on exactly the files recon is for. Hard-coded until
/// there is a per-extension setting to hang it on; compared case-insensitively,
/// so `.LOG` is a log too.
const PLAIN_EXTENSIONS: [&str; 1] = ["log"];

#[cfg(feature = "tree-sitter")]
mod tree;

/// A line longer than this is left uncoloured.
///
/// Grammar regexes are written for source lines, and a minified megabyte on
/// one line can cost seconds. Ten thousand bytes is past any line a person
/// reads and well under what a single-line data file is.
const MAX_LINE_BYTES: usize = 10_000;

/// The grammars, loaded once per process. Two milliseconds in release, so a
/// `OnceLock` rather than a field passed around.
fn syntaxes() -> &'static SyntaxSet {
    static SYNTAXES: OnceLock<SyntaxSet> = OnceLock::new();
    SYNTAXES.get_or_init(two_face::syntax::extra_newlines)
}

/// The bundled themes. `LazyThemeSet` deserialises each theme on first use,
/// so naming one costs only that one.
fn bundled() -> &'static LazyThemeSet {
    static THEMES: OnceLock<LazyThemeSet> = OnceLock::new();
    THEMES.get_or_init(|| LazyThemeSet::from(two_face::theme::extra()))
}

/// Every bundled theme name, for `--theme` and the error message that lists
/// them.
pub(crate) fn bundled_names() -> impl Iterator<Item = &'static str> {
    bundled().theme_names()
}

/// Which colours the file view paints, if any.
///
/// `Copy` because the loaded theme is `'static` — see the module docs. The
/// `Off` variant exists so that `--theme none` is a *value* that beats a
/// `[syntax] theme` in the file, exactly as any other CLI setting does; an
/// `Option` could not express "set, and set to nothing".
#[derive(Clone, Copy, Default)]
pub enum Theme {
    /// No colouring: the file view renders as it did before #122.
    #[default]
    Off,
    /// Colour with this theme.
    On(&'static SynTheme),
}

impl Theme {
    /// [`DEFAULT_THEME`], resolved.
    ///
    /// # Panics
    ///
    /// If the bundled set does not contain [`DEFAULT_THEME`], which
    /// `the_default_theme_is_bundled` pins.
    #[must_use]
    pub fn builtin() -> Self {
        DEFAULT_THEME
            .parse()
            .expect("DEFAULT_THEME names a bundled theme")
    }

    /// The theme's own name, or `None` when off. A theme file without a
    /// `name` key reports its path — see `FromStr`.
    #[must_use]
    pub fn name(&self) -> Option<&str> {
        match self {
            Self::Off => None,
            Self::On(theme) => theme.name.as_deref(),
        }
    }
}

impl PartialEq for Theme {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Off, Self::Off) => true,
            (Self::On(a), Self::On(b)) => std::ptr::eq(*a, *b),
            _ => false,
        }
    }
}

impl Eq for Theme {}

impl fmt::Debug for Theme {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.name() {
            None => f.write_str("Off"),
            Some(name) => write!(f, "On({name:?})"),
        }
    }
}

/// Why a theme spelling could not be turned into a [`Theme`].
#[derive(Debug)]
pub enum ThemeError {
    /// Neither `none`, a bundled name, nor an existing file.
    Unknown(String),
    /// A file that exists but is not a `.tmTheme` syntect can read.
    Unreadable {
        path: PathBuf,
        source: syntect::LoadingError,
    },
}

impl fmt::Display for ThemeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unknown(spec) => {
                let names = bundled_names().collect::<Vec<_>>().join(", ");
                write!(
                    f,
                    "{spec:?} is not a bundled theme or a readable .tmTheme file. \
                     Bundled themes: {names}. \"none\" turns colouring off"
                )
            }
            Self::Unreadable { path, source } => {
                write!(f, "could not load theme {}: {source}", path.display())
            }
        }
    }
}

impl std::error::Error for ThemeError {}

impl FromStr for Theme {
    type Err = ThemeError;

    /// `none`/`off`, then a bundled name, then a path to a `.tmTheme` file.
    ///
    /// The bundled name wins over a file of the same name in the working
    /// directory, so that `--theme Dracula` means the same thing in every
    /// directory. Names match case-insensitively — `dracula` is accepted, and
    /// the theme reports its own spelling — but a path is used as written.
    fn from_str(spec: &str) -> Result<Self, Self::Err> {
        if OFF_SPELLINGS
            .iter()
            .any(|off| off.eq_ignore_ascii_case(spec))
        {
            return Ok(Self::Off);
        }
        if let Some(name) = bundled_names().find(|name| name.eq_ignore_ascii_case(spec)) {
            let theme = bundled()
                .get(name)
                .expect("a name the set reported is in the set");
            return Ok(Self::On(theme));
        }
        let path = Path::new(spec);
        if !path.is_file() {
            return Err(ThemeError::Unknown(spec.to_string()));
        }
        let mut theme = ThemeSet::get_theme(path).map_err(|source| ThemeError::Unreadable {
            path: path.to_path_buf(),
            source,
        })?;
        // A file's `name` key is optional, and a theme with no name renders
        // as `On("")` in a debug log — the path is what the user typed and
        // what they would grep for.
        theme.name.get_or_insert_with(|| spec.to_string());
        // Leaked, see the module docs: one theme per process, parsed once.
        Ok(Self::On(Box::leak(Box::new(theme))))
    }
}

/// One coloured byte range within a line. `start..end` is half-open and
/// indexes the line's bytes, which is what `custom_highlight` compares
/// against — syntect returns `&str` slices, so no column conversion is
/// needed in either direction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Span {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) style: Style,
}

/// A syntect colour as a ratatui one, decoding bat's terminal-palette
/// convention.
///
/// `#RRGGBBAA` with `AA = 00` names terminal palette slot `RR`: the sixteen
/// ANSI colours by their named variants, so they render on a 16-colour
/// terminal, and anything above by index. `AA = 01` is the terminal's
/// *default* colour — `None`, no escape at all. Everything else is the RGB
/// value it says it is.
fn colour(colour: SynColor) -> Option<Color> {
    match colour.a {
        0 => Some(match colour.r {
            0 => Color::Black,
            1 => Color::Red,
            2 => Color::Green,
            3 => Color::Yellow,
            4 => Color::Blue,
            5 => Color::Magenta,
            6 => Color::Cyan,
            7 => Color::Gray,
            8 => Color::DarkGray,
            9 => Color::LightRed,
            10 => Color::LightGreen,
            11 => Color::LightYellow,
            12 => Color::LightBlue,
            13 => Color::LightMagenta,
            14 => Color::LightCyan,
            15 => Color::White,
            index => Color::Indexed(index),
        }),
        1 => None,
        _ => Some(Color::Rgb(colour.r, colour.g, colour.b)),
    }
}

/// A syntect style as a ratatui one: foreground and font style only.
///
/// The background is dropped deliberately. A custom highlight *replaces* the
/// line's style within its range rather than layering on it, so a theme
/// background would punch holes in the cursor line and in any filter colour —
/// and every bundled theme's background is the one it expects the whole
/// pane to have, which recon does not paint.
fn style(style: SynStyle) -> Style {
    let mut out = Style::default();
    if let Some(fg) = colour(style.foreground) {
        out = out.fg(fg);
    }
    if style.font_style.contains(FontStyle::BOLD) {
        out = out.add_modifier(Modifier::BOLD);
    }
    if style.font_style.contains(FontStyle::ITALIC) {
        out = out.add_modifier(Modifier::ITALIC);
    }
    if style.font_style.contains(FontStyle::UNDERLINE) {
        out = out.add_modifier(Modifier::UNDERLINED);
    }
    out
}

/// The grammar for `path`, or `None` when the file should stay uncoloured.
///
/// [`PLAIN_EXTENSIONS`] are refused before any lookup. A `.h` file gets
/// its grammar from its text (#768). Otherwise the whole
/// file name is tried before the extension, which is what catches
/// `Makefile`, `Dockerfile` and `.zshrc`; the first line is the fallback for
/// an extensionless script with a shebang. Plain text is a grammar the set
/// does define — `.txt` maps to it — and is reported as `None`, since running
/// a parser that colours nothing is pure cost.
fn detect(path: &Path, lines: &Lines) -> Option<&'static SyntaxReference> {
    if has_plain_extension(path) {
        return None;
    }
    if is_header(path)
        && let Some(syntax) = header_syntax(lines)
    {
        return Some(syntax);
    }
    let by_first_line = || {
        lines
            .get(0)
            .and_then(|line| syntaxes().find_syntax_by_first_line(&line))
    };
    not_plain(by_name(path).or_else(by_first_line)?)
}

/// Whether `path` is a `.h` file, which C, C++ and Objective-C all use.
fn is_header(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("h"))
}

/// How many lines of a `.h` file [`header_syntax`] reads (#768). In the
/// C++ headers of leveldb and absl, the first C++ form is at most on line
/// 795.
const HEADER_LINES: usize = 2_000;

/// The grammar of a `.h` file, from the code in its first
/// [`HEADER_LINES`] lines (#768): Objective-C when a line starts with
/// `#import`, `@interface` or `@protocol`, else C++ when a line has a C++
/// form, else C. Text in comments and strings is not code, and a
/// preprocessor line is not a C++ form: C headers keep C++ in macros for
/// C++ readers.
fn header_syntax(lines: &Lines) -> Option<&'static SyntaxReference> {
    /// The start of a line that only Objective-C has.
    static OBJECTIVE_C: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"^\s*(?:@interface|@protocol|#\s*import)\b").expect("a valid pattern")
    });
    /// A form that C++ has and C does not: `class X {` or `class X :`,
    /// `namespace X {`, `template <`, an access label, `a::b`.
    static CPP: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(concat!(
            r"\bclass\s+[A-Za-z_]\w*\s*(?:\{|:(?:[^:]|$))",
            r"|\bnamespace\s*(?:[A-Za-z_]\w*)?\s*\{",
            r"|\btemplate\s*<",
            r"|\b(?:public|private|protected)\s*:(?:[^:]|$)",
            r"|\w::[A-Za-z_~]",
        ))
        .expect("a valid pattern")
    });
    let mut in_comment = false;
    let mut in_directive = false;
    let mut cpp = false;
    for line in lines.range(0..lines.len().min(HEADER_LINES)) {
        let code = code_of(&line, &mut in_comment);
        if OBJECTIVE_C.is_match(&code) {
            return syntaxes().find_syntax_by_name("Objective-C");
        }
        // A directive goes on to the next line when this one ends in `\`.
        let directive = in_directive || code.trim_start().starts_with('#');
        in_directive = directive && line.trim_end().ends_with('\\');
        cpp = cpp || (!directive && CPP.is_match(&code));
    }
    syntaxes().find_syntax_by_name(if cpp { "C++" } else { "C" })
}

/// `line` with each comment, string and character literal changed to one
/// space, so only its C code is left. `in_comment` is true while a `/* */`
/// comment is open: it comes in from the line before and goes out to the
/// next.
fn code_of(line: &str, in_comment: &mut bool) -> String {
    let mut code = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if *in_comment {
            if c == '*' && chars.next_if_eq(&'/').is_some() {
                *in_comment = false;
            }
            continue;
        }
        match c {
            '/' if chars.next_if_eq(&'/').is_some() => break,
            '/' if chars.next_if_eq(&'*').is_some() => {
                *in_comment = true;
                code.push(' ');
            }
            '"' | '\'' => {
                while let Some(inner) = chars.next() {
                    if inner == '\\' {
                        chars.next();
                    } else if inner == c {
                        break;
                    }
                }
                code.push(' ');
            }
            _ => code.push(c),
        }
    }
    code
}

/// Whether a grammar claims the file at `path`, as far as its name tells
/// (#739): `None` for a file with no extension and no grammar of its own
/// name, which only its first line can decide. A project scan uses this
/// to pass over the files no grammar claims without reading them.
pub(crate) fn claims_by_path(path: &Path) -> Option<bool> {
    if has_plain_extension(path) {
        return Some(false);
    }
    match by_name(path) {
        Some(syntax) => Some(not_plain(syntax).is_some()),
        None => path.extension().is_some().then_some(false),
    }
}

/// Whether `path` has one of the [`PLAIN_EXTENSIONS`].
fn has_plain_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            PLAIN_EXTENSIONS
                .iter()
                .any(|plain| plain.eq_ignore_ascii_case(ext))
        })
}

/// The grammar of `path`'s whole file name, else of its extension.
fn by_name(path: &Path) -> Option<&'static SyntaxReference> {
    let set = syntaxes();
    let of = |text: Option<&std::ffi::OsStr>| {
        text.and_then(|text| text.to_str())
            .and_then(|text| set.find_syntax_by_extension(text))
    };
    of(path.file_name()).or_else(|| of(path.extension()))
}

/// `syntax`, unless it is plain text, which colours nothing and is not
/// worth a parser.
fn not_plain(syntax: &'static SyntaxReference) -> Option<&'static SyntaxReference> {
    (!std::ptr::eq(syntax, syntaxes().find_syntax_plain_text())).then_some(syntax)
}

/// The grammar for a command's output of MIME type `mime` (#457), or `None`
/// for plain text and for a type no grammar claims.
///
/// Parameters (`; charset=utf-8`) and case do not count. A few types are
/// named here because their subtype is not a grammar's name or extension;
/// any other is tried by its subtype, without `x-`, then by the suffix
/// after a `+` (`application/ld+json`).
fn detect_mime(mime: &str) -> Option<&'static SyntaxReference> {
    let mime = mime
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let (_, subtype) = mime.split_once('/')?;
    let subtype = subtype.strip_prefix("x-").unwrap_or(subtype);
    let token = match subtype {
        "plain" => return None,
        "shellscript" | "sh" => "sh",
        "javascript" | "ecmascript" => "js",
        "markdown" => "md",
        "python" => "py",
        "rust" => "rs",
        other => other,
    };
    let set = syntaxes();
    let find = |token: &str| {
        set.find_syntax_by_extension(token)
            .or_else(|| set.find_syntax_by_token(token))
    };
    not_plain(find(token).or_else(|| find(token.rsplit_once('+')?.1))?)
}

/// Whether the grammar of `path`'s name is the one of MIME type `mime`
/// (#518).
pub(crate) fn speaks(path: &Path, mime: &str) -> bool {
    by_name(path)
        .zip(detect_mime(mime))
        .is_some_and(|(named, typed)| std::ptr::eq(named, typed))
}

/// The colouring of one file, filled in as lines are asked for.
///
/// Holds the grammar's running state and one slot per source line. Built by
/// [`Highlighter::for_file`] when a file is loaded or previewed; the view asks
/// [`Highlighter::ensure`] for each row it is about to draw and reads the
/// result back with [`Highlighter::spans`].
pub(crate) struct Highlighter {
    theme: &'static SynTheme,
    syntax: &'static SyntaxReference,
    state: HighlightLines<'static>,
    /// The source line `state` is positioned to parse next.
    next: usize,
    /// One entry per source line, `None` until that line has been coloured.
    spans: Vec<Option<Vec<Span>>>,
}

/// Names rather than contents: the parser state is opaque and the spans
/// run to one entry per line of the file.
impl fmt::Debug for Highlighter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Highlighter")
            .field("syntax", &self.syntax.name)
            .field("theme", &self.theme.name)
            .field("next", &self.next)
            .field("lines", &self.spans.len())
            .finish_non_exhaustive()
    }
}

impl Highlighter {
    /// A highlighter for `lines` read from `path`, or `None` when there is
    /// nothing to colour with — the theme is off, or no grammar claims the
    /// file. Costs nothing beyond the grammar lookup: no line is parsed
    /// until [`ensure`](Self::ensure) asks for it.
    #[must_use]
    pub(crate) fn for_file(theme: Theme, path: &Path, lines: &Lines) -> Option<Self> {
        let Theme::On(theme) = theme else {
            return None;
        };
        let syntax = detect(path, lines)?;
        Some(Self::new(theme, syntax, lines.len()))
    }

    /// A highlighter for `lines` of MIME type `mime`: a command's output
    /// (#457). `None` as `for_file` gives it, and for plain text.
    #[must_use]
    pub(crate) fn for_mime(theme: Theme, mime: &str, lines: &Lines) -> Option<Self> {
        let Theme::On(theme) = theme else {
            return None;
        };
        let syntax = detect_mime(mime)?;
        Some(Self::new(theme, syntax, lines.len()))
    }

    /// A highlighter in `syntax` for `lines` lines, none parsed yet.
    fn new(theme: &'static SynTheme, syntax: &'static SyntaxReference, lines: usize) -> Self {
        Self {
            theme,
            syntax,
            state: HighlightLines::new(syntax, theme),
            next: 0,
            spans: vec![None; lines],
        }
    }

    /// Make room for lines a followed file grew by (#493): `lines` lines in
    /// all, with every line from `from` on not coloured yet. The colour
    /// already made for the lines before `from` stays.
    pub(crate) fn extend(&mut self, lines: usize, from: usize) {
        self.spans.truncate(from);
        self.spans.resize(lines, None);
        // The parser's state is past a line that changed: the next row
        // resyncs above it instead of going on from there.
        if self.next > from {
            self.next = usize::MAX;
        }
    }

    /// The grammar's own name — `Rust`, `JSON`, `Bourne Again Shell (bash)`.
    #[cfg(test)]
    pub(crate) fn syntax_name(&self) -> &str {
        &self.syntax.name
    }

    /// Make sure source line `row` of `lines` is coloured, spending at most
    /// `budget` lines of parsing to get there. Returns whether it is.
    ///
    /// `lines` must be the same lines `for_file` was built over. Continues
    /// from where the parser stopped when `row` is within [`RESYNC_GAP`] of
    /// it, and otherwise resyncs [`RESYNC_LOOKBACK`] lines above `row` — see
    /// the module docs. The budget is what keeps a frame's worth of scattered
    /// rows from stalling the app: a row that would overspend is left plain
    /// this time and asked for again on the next frame.
    pub(crate) fn ensure(&mut self, lines: &Lines, row: usize, budget: &mut usize) -> bool {
        debug_assert_eq!(
            lines.len(),
            self.spans.len(),
            "coloured over different lines"
        );
        if row >= self.spans.len() {
            return false;
        }
        if self.spans[row].is_some() {
            return true;
        }
        let start = if self.next <= row && row - self.next <= RESYNC_GAP {
            self.next
        } else {
            row.saturating_sub(RESYNC_LOOKBACK)
        };
        let work = row + 1 - start;
        if work > *budget {
            return false;
        }
        *budget -= work;
        if start != self.next {
            self.state = HighlightLines::new(self.syntax, self.theme);
        }
        // The parser is advanced over every line in the range, because the
        // state at `row` depends on all of them — but a slot that already
        // holds spans keeps them. Those came from a parse that started at
        // the top of the file and are exact; these come from a fresh state
        // `RESYNC_LOOKBACK` lines up and are a good guess. Overwriting the
        // first with the second degrades colour the user has already seen
        // (#183).
        for (slot, line) in self.spans[start..=row]
            .iter_mut()
            .zip(lines.range(start..row + 1))
        {
            let spans = Self::colour_line(&mut self.state, &line);
            if slot.is_none() {
                *slot = Some(spans);
            }
        }
        self.next = row + 1;
        true
    }

    /// The coloured ranges of source line `row`: empty until
    /// [`ensure`](Self::ensure) has reached it, and empty for a line that
    /// needs no colour.
    #[must_use]
    pub(crate) fn spans(&self, row: usize) -> &[Span] {
        self.spans
            .get(row)
            .and_then(Option::as_deref)
            .unwrap_or(&[])
    }

    /// Parse one line through `state`, advancing it, and report the
    /// coloured ranges. A function of the state rather than `&mut self` so
    /// `ensure` can hold `spans` borrowed alongside it.
    fn colour_line(state: &mut HighlightLines<'static>, line: &str) -> Vec<Span> {
        if line.len() > MAX_LINE_BYTES {
            return Vec::new();
        }
        // The grammars are the `newlines` variants, which expect the
        // terminator they were written against; without it a construct that
        // ends at end-of-line is left open into the next.
        let with_newline = format!("{line}\n");
        let Ok(regions) = state.highlight_line(&with_newline, syntaxes()) else {
            return Vec::new();
        };
        let mut spans: Vec<Span> = Vec::new();
        let mut offset = 0;
        for (region_style, text) in regions {
            let start = offset;
            offset += text.len();
            // Drop the synthetic newline, and with it any region that was
            // only ever the newline.
            let end = offset.min(line.len());
            let style = style(region_style);
            if end <= start || style == Style::default() {
                continue;
            }
            // syntect reports a region per scope change, and most changes
            // resolve to the same colour under any theme. Merging keeps the
            // count the render loop walks per row proportional to the
            // colours on the line rather than to its tokens.
            match spans.last_mut() {
                Some(last) if last.end == start && last.style == style => last.end = end,
                _ => spans.push(Span { start, end, style }),
            }
        }
        spans
    }
}

// ---- code items (#123) ----------------------------------------------------

/// A kind of code item a source line can start.
///
/// The scope table and keyword map below describe each kind but `Method`,
/// which [`mark_methods`] finds from the extents.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Function,
    /// A function whose innermost code item is a class, a struct, an enum,
    /// an impl or an interface (#769). No grammar scope says so: the
    /// extents do, after the parse, in [`mark_methods`].
    Method,
    Class,
    Struct,
    Enum,
    /// Type aliases, typedefs, Go `type` declarations, TypeScript types.
    Type,
    /// Interfaces, traits and protocols: one concept to a reader, three
    /// names across languages (#141). Called `traits` before #769, which
    /// took tree-sitter's name for it.
    Interface,
    /// Modules, namespaces and packages.
    Module,
    /// Rust `impl` blocks and Swift extensions.
    Impl,
    Constant,
    Macro,
    /// Headings in Markdown and `AsciiDoc`: a document outline, from the
    /// same mechanism for free.
    Section,
}

impl Kind {
    pub const ALL: [Self; 12] = [
        Self::Function,
        Self::Method,
        Self::Class,
        Self::Struct,
        Self::Enum,
        Self::Type,
        Self::Interface,
        Self::Module,
        Self::Impl,
        Self::Constant,
        Self::Macro,
        Self::Section,
    ];

    /// The `TextMate` scopes a well-behaved grammar gives the *name* of a
    /// code item of this kind. Rust, C, Go, Python and JavaScript all
    /// follow the convention; see `keywords` for the ones that do not.
    /// Several scopes where languages spell one concept differently:
    /// `entity.name.trait` in Rust, `.interface` in C#, `.protocol` in
    /// Elixir. Measured across the bundle in #141.
    fn scopes(self) -> &'static [&'static str] {
        match self {
            Self::Function => &["entity.name.function"],
            Self::Method => &[],
            Self::Class => &["entity.name.class"],
            Self::Struct => &["entity.name.struct"],
            Self::Enum => &["entity.name.enum"],
            Self::Type => &["entity.name.type"],
            Self::Interface => &[
                "entity.name.trait",
                "entity.name.interface",
                "entity.name.protocol",
            ],
            Self::Module => &[
                "entity.name.module",
                "entity.name.namespace",
                "entity.name.package",
            ],
            Self::Impl => &["entity.name.impl"],
            Self::Constant => &["entity.name.constant"],
            Self::Macro => &["entity.name.macro"],
            Self::Section => &["entity.name.section"],
        }
    }

    /// The declaration keywords that start a code item of this kind, for
    /// grammars that scope the keyword (`storage.type` or
    /// `keyword.declaration`) but leave the name unscoped. bat's Swift
    /// grammar is the one that forced this: `class Canvas` there is a
    /// `storage.type.swift` keyword followed by plain text, `func` names
    /// itself `entity.type.function.swift`, which is not the convention
    /// either, and `init` is a `keyword.declaration.swift` (#758).
    fn keywords(self) -> &'static [&'static str] {
        match self {
            Self::Function => &["fn", "func", "def", "fun", "init", "deinit", "subscript"],
            Self::Method => &[],
            Self::Class => &["class"],
            Self::Struct => &["struct"],
            Self::Enum => &["enum"],
            Self::Type => &["type", "typealias", "typedef"],
            Self::Interface => &["trait", "interface", "protocol"],
            Self::Module => &["mod", "namespace", "package"],
            Self::Impl => &["impl", "extension"],
            // `const` only: C's `static` is storage too and is not a
            // declaration keyword.
            Self::Constant => &["const"],
            Self::Macro => &["macro_rules"],
            Self::Section => &[],
        }
    }

    /// The plural noun the pane will call a filter of this kind.
    ///
    /// A compatibility contract, not just a label (#220): these are the
    /// names a `[sets.code.profiles]` table in `filters.toml` refers
    /// to, so renaming one breaks a user's file. Add kinds freely; rename
    /// one only with an alias or a release note.
    #[must_use]
    pub fn plural(self) -> &'static str {
        match self {
            Self::Function => "functions",
            Self::Method => "methods",
            Self::Class => "classes",
            Self::Struct => "structs",
            Self::Enum => "enums",
            Self::Type => "types",
            Self::Interface => "interfaces",
            Self::Module => "modules",
            Self::Impl => "impls",
            Self::Constant => "constants",
            Self::Macro => "macros",
            Self::Section => "sections",
        }
    }

    /// The noun for one code item of this kind, as the definition picker
    /// shows it (#740).
    #[must_use]
    pub fn singular(self) -> &'static str {
        match self {
            Self::Function => "function",
            Self::Method => "method",
            Self::Class => "class",
            Self::Struct => "struct",
            Self::Enum => "enum",
            Self::Type => "type",
            Self::Interface => "interface",
            Self::Module => "module",
            Self::Impl => "impl",
            Self::Constant => "constant",
            Self::Macro => "macro",
            Self::Section => "section",
        }
    }
}

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.plural())
    }
}

/// The declaration keywords that no name comes after. Each code item takes
/// its keyword as its name, as tree-sitter's Swift tags do (#758).
const NAMED_BY_KEYWORD: [&str; 3] = ["init", "deinit", "subscript"];

/// The kinds of code item one line starts. A bitset, because a line can
/// start more than one — `trait Area { fn area(&self); }` on one line is
/// both a trait and a function, and that is the right answer for "lines
/// that start a code item".
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct KindSet(u16);

impl KindSet {
    pub(crate) const EMPTY: Self = Self(0);

    /// One bit per kind, in `Kind::ALL` order. `u16` holds sixteen kinds;
    /// there are twelve.
    fn bit(kind: Kind) -> u16 {
        let position = Kind::ALL
            .iter()
            .position(|&k| k == kind)
            .expect("every kind is in ALL");
        1 << position
    }

    /// A set holding exactly `kinds`.
    #[must_use]
    pub(crate) fn of(kinds: &[Kind]) -> Self {
        kinds.iter().fold(Self::EMPTY, |mut set, &kind| {
            set.insert(kind);
            set
        })
    }

    #[must_use]
    pub(crate) fn contains(self, kind: Kind) -> bool {
        self.0 & Self::bit(kind) != 0
    }

    #[must_use]
    pub(crate) fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Whether the two sets share a kind.
    #[must_use]
    pub(crate) fn intersects(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }

    fn insert(&mut self, kind: Kind) {
        self.0 |= Self::bit(kind);
    }

    fn remove(&mut self, kind: Kind) {
        self.0 &= !Self::bit(kind);
    }
}

/// What [`code_items`] finds in a file: the kinds each line starts, the
/// extent of each code item with a body, and the name of each code item.
#[derive(Debug, Clone, Default)]
pub(crate) struct CodeItems {
    /// One set per line, by row.
    pub(crate) kinds: Vec<KindSet>,
    /// In order of their end lines; an inner extent ends before the one
    /// that holds it.
    pub(crate) extents: Vec<Extent>,
    /// Whether an end line reads as the end of its code item, as a
    /// closing brace does. A Python end line is only the last line of the
    /// body, so a code filter does not keep it (#612); `>` still
    /// reveals the extent.
    pub(crate) keeps_end_lines: bool,
    /// One entry per named code item, in row order. A line can start more
    /// than one; a code item whose name the scan cannot see has none.
    pub(crate) names: Vec<Name>,
    /// The lead comment of each code item that has one (#783), in row
    /// order. Only a tree-sitter grammar finds them.
    pub(crate) leads: Vec<Lead>,
}

impl CodeItems {
    /// The innermost named code item that holds `row` (#797): the last one
    /// to start on or before it that has not ended. A code item with no
    /// extent holds its own line. A section holds nothing: recon knows its
    /// heading but not where it ends.
    pub(crate) fn name_at(&self, row: usize) -> Option<&Name> {
        let started = self.names.partition_point(|name| name.row <= row);
        self.names[..started]
            .iter()
            .rev()
            .find(|name| name.end >= row && name.kind != Kind::Section)
    }
}

/// The lead comment of one code item (#783): the comment and attribute
/// lines directly above it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Lead {
    /// The line that starts the code item.
    pub(crate) row: usize,
    /// The first line of the lead. Each line from it to `row` is a comment
    /// line or an attribute line.
    pub(crate) first: usize,
    /// The comment lines of the lead, in order, without its attribute lines.
    pub(crate) comments: Vec<usize>,
    /// The docstring under a Python def or class (#788).
    pub(crate) docstring: Option<Docstring>,
}

/// The docstring of a Python code item (#788): the string that is the
/// first statement of its body, on the lines after the code item's line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Docstring {
    /// The first line of the string.
    pub(crate) first: usize,
    /// The last line of the string.
    pub(crate) last: usize,
    /// The lines that a count counts, in order: each line but one with
    /// only the opening or the closing quotes.
    pub(crate) counted: Vec<usize>,
}

/// The name of one code item (#736), so that a code item can be found by
/// its name.
#[derive(Debug, Clone)]
pub(crate) struct Name {
    /// The line that starts the code item.
    pub(crate) row: usize,
    /// The end line of its extent, or `row` when it has none.
    pub(crate) end: usize,
    pub(crate) kind: Kind,
    pub(crate) text: String,
    /// What comes before `text` in the qualified name (#796): the nearest
    /// parent and the separator of the language, `App::` or `AppStore.`.
    /// Empty for a code item with no parent, and where recon has no
    /// tree-sitter grammar.
    pub(crate) parent: String,
}

/// The rows of one code item, from the line that starts it to its end
/// line, both included.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Extent {
    pub(crate) start: usize,
    pub(crate) end: usize,
}

/// The scopes `code` tests against, parsed once per call rather than
/// once per token. `Scope::new` consults the global scope repository, which
/// takes a lock.
struct KindScopes {
    /// One entry per `(kind, scope)` pair; a kind with several spellings
    /// appears several times.
    named: Vec<(Kind, Scope)>,
    storage_type: Scope,
    keyword_declaration: Scope,
    meta: Scope,
    meta_block: Scope,
    string: Scope,
    comment: Scope,
}

impl KindScopes {
    fn new() -> Self {
        let scope = |text: &str| Scope::new(text).expect("a literal scope parses");
        Self {
            named: Kind::ALL
                .iter()
                .flat_map(|&kind| kind.scopes().iter().map(move |text| (kind, scope(text))))
                .collect(),
            storage_type: scope("storage.type"),
            keyword_declaration: scope("keyword.declaration"),
            meta: scope("meta"),
            meta_block: scope("meta.block"),
            string: scope("string"),
            comment: scope("comment"),
        }
    }

    /// Whether a token under `stack` is in a string or a comment, where a
    /// brace is text (#758).
    fn is_text(&self, stack: &[Scope]) -> bool {
        stack
            .iter()
            .any(|open| self.string.is_prefix_of(*open) || self.comment.is_prefix_of(*open))
    }

    /// What one token says about its line. `token` is the token's own text;
    /// `stack` the scopes open over it, innermost last.
    fn note(&self, stack: &[Scope], token: &str, line: &mut LineNotes) {
        let text = token.trim();
        if !text.is_empty() {
            if stack.iter().any(|open| self.comment.is_prefix_of(*open)) {
                line.comment = true;
            } else {
                line.code = true;
            }
        }
        // A blank token can only carry on a name the one before it started.
        if text.is_empty() && line.open_names.is_empty() {
            return;
        }
        let mut open_names = KindSet::EMPTY;
        for &(kind, scope) in &self.named {
            // A kind with several scopes takes one name from a token that is
            // under two of them.
            if open_names.contains(kind) || !stack.iter().any(|open| scope.is_prefix_of(*open)) {
                continue;
            }
            // The Rust grammar names a closure's binding `entity.name.function`
            // too: `let f = |x| x` would otherwise start a "function". A real
            // code item's name is enclosed by `meta.function.*`; a closure's
            // by the `meta.block.*` of the body it sits in. The nearest
            // enclosing `meta.*` scope tells them apart.
            if kind == Kind::Function
                && stack
                    .iter()
                    .rev()
                    .find(|open| self.meta.is_prefix_of(**open))
                    .is_some_and(|nearest| self.meta_block.is_prefix_of(*nearest))
            {
                continue;
            }
            if line.open_names.contains(kind) {
                // The token before is part of this name too: the Markdown
                // grammar splits a heading at its inline code.
                let (_, name, _) = line
                    .names
                    .iter_mut()
                    .rev()
                    .find(|&&mut (of, _, by_keyword)| of == kind && !by_keyword)
                    .expect("the name the previous token started");
                name.push_str(token);
            } else if text.is_empty() {
                continue;
            } else {
                line.named.insert(kind);
                line.names
                    .push((kind, token.trim_start().to_string(), false));
            }
            open_names.insert(kind);
        }
        line.open_names = open_names;
        if text.is_empty() {
            return;
        }
        // Swift's `super.init(…)` and `.init(…)` call an initializer: a
        // keyword right after a `.` is a member's name (#758).
        let member = std::mem::replace(&mut line.after_dot, text.ends_with('.'));
        let keyword = !member
            && stack.iter().any(|open| {
                self.storage_type.is_prefix_of(*open)
                    || self.keyword_declaration.is_prefix_of(*open)
            });
        // The token after a declaration keyword names its code item for the
        // fallback, if it starts with an identifier: `class Canvas {`. A
        // second keyword (`class func`) or a symbol (`func +`) is no name.
        let awaiting = std::mem::take(&mut line.awaiting);
        if let Some(name) = identifier(text).filter(|_| !keyword) {
            for kind in Kind::ALL {
                if awaiting.contains(kind) {
                    line.names.push((kind, name.to_string(), true));
                }
            }
        }
        if keyword {
            for kind in Kind::ALL {
                if kind.keywords().contains(&text) {
                    line.keyworded.insert(kind);
                    if NAMED_BY_KEYWORD.contains(&text) {
                        line.names.push((kind, text.to_string(), true));
                    } else {
                        line.awaiting.insert(kind);
                    }
                }
            }
        }
    }
}

/// What the tokens of one line say about it, as [`KindScopes::note`]
/// gathers them in line order.
#[derive(Default)]
struct LineNotes {
    /// The kinds the grammar names on the line.
    named: KindSet,
    /// The kinds whose declaration keyword is on the line.
    keyworded: KindSet,
    /// Each name on the line, in order, and whether it is the word after a
    /// keyword: such a name counts only where the fallback does. A name from
    /// the grammar can end in white space until the line is done.
    names: Vec<(Kind, String, bool)>,
    /// The kinds whose name the previous token was part of: the next token
    /// can add to it.
    open_names: KindSet,
    /// The kinds whose keyword was the last token that is not blank.
    awaiting: KindSet,
    /// Whether the last token that is not blank ends with a `.`.
    after_dot: bool,
    /// Whether a token that is not blank is in a comment, and whether one
    /// is not: a line with only the first is a comment line (#789).
    comment: bool,
    code: bool,
}

/// The identifier `text` starts with, if any: a letter or `_`, then
/// letters, digits and `_`.
fn identifier(text: &str) -> Option<&str> {
    let end = text
        .find(|c: char| !(c.is_alphanumeric() || c == '_'))
        .unwrap_or(text.len());
    let word = &text[..end];
    word.starts_with(|c: char| !c.is_numeric()).then_some(word)
}

/// Which code-item kinds each line of `lines`, read from `path`, starts —
/// or `None` when no grammar claims the file, in which case no line starts
/// anything.
///
/// The syntect grammar that colours the file says its language. Where
/// recon has a tree-sitter grammar for that language, the code items come
/// from its syntax tree (ADR 0024); otherwise from [`syntect_items`].
#[must_use]
pub(crate) fn code_items(path: &Path, lines: &Lines) -> Option<CodeItems> {
    let syntax = detect(path, lines)?;
    #[cfg(feature = "tree-sitter")]
    if let Some(items) = tree::code_items(&syntax.name, lines) {
        return Some(items);
    }
    Some(syntect_items(syntax, lines))
}

/// The code items of `lines` from the scopes of the syntect grammar
/// `syntax`.
///
/// A whole-file pass, unlike colouring, which [`Highlighter`] does lazily
/// under a budget: a filter needs every line's answer at once, and the
/// answer for a source file is the kind of thing that fits in memory (one
/// byte per line). The cost is one parse of the file, on the order of ten
/// microseconds per line, paid once per load and only when a code item
/// filter exists — see `Document::evaluate`. Log files have no grammar and
/// never pay it.
///
/// Two signals, combined per file. The grammar's `entity.name.<kind>` scope
/// on a name is the primary one. A declaration keyword under `storage.type`
/// or `keyword.declaration`, and not right after a `.`, is the fallback,
/// and it is applied **only for kinds the grammar never named anywhere in
/// this file**: C scopes `struct` in `struct point p;` as
/// `storage.type` too, and since the C grammar does name real struct
/// code items, the fallback stays off for structs there. In a Swift file
/// nothing is ever named, so the fallback carries all four kinds.
///
/// The same pass finds each code item's *extent* (#610). syntect gives no
/// syntax tree, but its scope stack carries over from line to line: a
/// code item with a body opens a scope on its first line that stays open
/// until its closing brace. So a code-item line whose stack ends deeper
/// than it started has a body, and the body ends on the first later line
/// whose stack ends no deeper than that. A code item with no body opens
/// nothing and has no extent. Python opens no such scope: its extents come
/// from indentation instead, in [`indented_extents`]. The Swift grammar
/// opens none for a class and closes a function's at the first `}` in its
/// body (#758): its extents come from brace depth instead, in
/// [`braced_extents`].
///
/// The same pass also keeps each code item's *name* (#736), from the same
/// two signals: the text under the `entity.name.<kind>` scope, or, for a
/// kind the fallback carries, the identifier that starts the next token
/// after the keyword. That second one is a heuristic. A code item with no
/// identifier after its keyword on the same line has no name.
fn syntect_items(syntax: &SyntaxReference, lines: &Lines) -> CodeItems {
    let scopes = KindScopes::new();
    let mut state = ParseState::new(syntax);
    let mut stack = ScopeStack::new();
    let mut named = vec![KindSet::EMPTY; lines.len()];
    let mut keyworded = vec![KindSet::EMPTY; lines.len()];
    let mut names = Vec::new();
    // Whether each line holds only a comment (#789).
    let mut comment = vec![false; lines.len()];
    // Each line that may start a code item with a body, and the depth of
    // the stack before it: innermost last.
    let mut open: Vec<(usize, usize)> = Vec::new();
    let mut extents = Vec::new();
    let scope = syntax.scope.build_string();
    // Python's blocks are its indentation (#612): what each line says
    // about them, and no scope-depth extents.
    let indented = scope == "source.python";
    // Markdown and MultiMarkdown.
    let markdown = scope.starts_with("text.html.markdown");
    let mut layout = Vec::with_capacity(if indented { lines.len() } else { 0 });
    // Swift's blocks are its braces, but the grammar closes a function's
    // scope at the first `}` in its body (#758): what each line does to
    // the brace depth, and no scope-depth extents.
    let braced = scope == "source.swift";
    let mut braces: Vec<BraceLine> = Vec::with_capacity(if braced { lines.len() } else { 0 });

    for (row, line) in lines.iter().enumerate() {
        if indented {
            layout.push(Layout::of(&line, stack.len() > 1));
        }
        if braced {
            let mut brace = braces
                .last()
                .map_or_else(BraceLine::default, BraceLine::next);
            brace.continues = continues_signature(&line);
            braces.push(brace);
        }
        if line.len() > MAX_LINE_BYTES {
            continue;
        }
        // The first line also pushes the file's own scope (`source.rust`),
        // which stays open to the end: count it as open from the start.
        let depth = stack.len().max(1);
        let with_newline = format!("{line}\n");
        let Ok(ops) = state.parse_line(&with_newline, syntaxes()) else {
            continue;
        };
        let mut last = 0;
        let mut notes = LineNotes::default();
        let mut brace = braces.last_mut();
        let mut note = |stack: &ScopeStack, start: usize, end: usize| {
            let end = end.min(line.len());
            if start < end {
                let token = &line[start..end];
                scopes.note(stack.as_slice(), token, &mut notes);
                if let Some(brace) = brace
                    .as_deref_mut()
                    .filter(|_| !scopes.is_text(stack.as_slice()))
                {
                    brace.count(token);
                }
            }
        };
        for (pos, op) in &ops {
            note(&stack, last, *pos);
            if stack.apply(op).is_err() {
                break;
            }
            last = *pos;
        }
        note(&stack, last, line.len());
        // The grammar makes a heading of `#520 …` too, as the first
        // Markdown did, but `CommonMark` does not (#756). A Setext heading
        // has no `#` to judge, so it stays.
        if markdown
            && notes.named.contains(Kind::Section)
            && line.trim_start().starts_with('#')
            && !opens_atx_heading(&line)
        {
            notes.named.remove(Kind::Section);
            notes.names.retain(|&(kind, _, _)| kind != Kind::Section);
        }
        named[row] = notes.named;
        keyworded[row] = notes.keyworded;
        comment[row] = notes.comment && !notes.code;
        names.extend(notes.names.into_iter().map(|(kind, mut text, by_keyword)| {
            text.truncate(text.trim_end().len());
            let name = Name {
                row,
                end: row,
                kind,
                text,
                parent: String::new(),
            };
            (name, by_keyword)
        }));
        if indented || braced {
            continue;
        }
        while let Some(&(start, before)) = open.last() {
            if stack.len() > before {
                break;
            }
            open.pop();
            extents.push(Extent { start, end: row });
        }
        // Only a line that may start a code item, so that every `if` and
        // loop body does not pass through `open`. Which of them start one
        // is known only after the fallback, below.
        if stack.len() > depth && !(named[row].is_empty() && keyworded[row].is_empty()) {
            open.push((row, depth));
        }
    }

    let seen_named: Vec<Kind> = Kind::ALL
        .into_iter()
        .filter(|&kind| named.iter().any(|set| set.contains(kind)))
        .collect();
    let mut kinds: Vec<KindSet> = named
        .into_iter()
        .zip(keyworded)
        .map(|(mut kinds, fallback)| {
            for kind in Kind::ALL {
                if fallback.contains(kind) && !seen_named.contains(&kind) {
                    kinds.insert(kind);
                }
            }
            kinds
        })
        .collect();
    if indented {
        extents = indented_extents(&kinds, &layout);
    } else if braced {
        extents = braced_extents(&kinds, &braces);
    } else {
        // A line the fallback did not keep starts nothing, so it has no extent.
        extents.retain(|extent| !kinds[extent.start].is_empty());
    }
    // The word after a keyword names a code item only where the fallback
    // made it one.
    let mut names: Vec<Name> = names
        .into_iter()
        .filter(|(name, by_keyword)| !by_keyword || !seen_named.contains(&name.kind))
        .map(|(name, _)| name)
        .collect();
    mark_methods(&mut kinds, &extents, &mut names);
    mark_ends(&extents, &mut names);
    let leads = comment_leads(&kinds, &comment);
    CodeItems {
        kinds,
        extents,
        keeps_end_lines: !indented,
        names,
        leads,
    }
}

/// The lead of each line that starts a code item (#789): the comment
/// lines directly above it. The scan does not find attribute lines, so
/// one stops the lead as code does.
fn comment_leads(kinds: &[KindSet], comment: &[bool]) -> Vec<Lead> {
    let mut leads = Vec::new();
    for (row, kinds) in kinds.iter().enumerate() {
        if kinds.is_empty() {
            continue;
        }
        let mut first = row;
        while first > 0 && comment[first - 1] {
            first -= 1;
        }
        if first < row {
            leads.push(Lead {
                row,
                first,
                comments: (first..row).collect(),
                docstring: None,
            });
        }
    }
    leads
}

/// The kinds whose functions are methods (#769).
const METHOD_HOLDERS: [Kind; 5] = [
    Kind::Class,
    Kind::Struct,
    Kind::Enum,
    Kind::Impl,
    Kind::Interface,
];

/// Make a method of each function whose innermost extent starts on a line
/// that starts one of [`METHOD_HOLDERS`], in `kinds` and in `names`. A
/// function in a function or in a module stays a function. So does one on
/// the line of a code item with no extent, such as the `fn` of a one-line
/// `trait Area { fn area(&self); }`: an extent holds only the lines after
/// its first.
fn mark_methods(kinds: &mut [KindSet], extents: &[Extent], names: &mut [Name]) {
    let holders = KindSet::of(&METHOD_HOLDERS);
    let mut by_start = extents.to_vec();
    by_start.sort_by_key(|extent| (extent.start, std::cmp::Reverse(extent.end)));
    let mut by_start = by_start.into_iter().peekable();
    // The extents that hold the current row, innermost last.
    let mut holding: Vec<Extent> = Vec::new();
    for row in 0..kinds.len() {
        while holding.last().is_some_and(|extent| extent.end < row) {
            holding.pop();
        }
        if kinds[row].contains(Kind::Function)
            && holding
                .last()
                .is_some_and(|extent| kinds[extent.start].intersects(holders))
        {
            kinds[row].remove(Kind::Function);
            kinds[row].insert(Kind::Method);
        }
        while let Some(extent) = by_start.next_if(|extent| extent.start == row) {
            holding.push(extent);
        }
    }
    // No grammar scope or keyword gives `Method`: a row has it only
    // from the loop above.
    for name in names {
        if name.kind == Kind::Function && kinds[name.row].contains(Kind::Method) {
            name.kind = Kind::Method;
        }
    }
}

/// Give each name the end line of its extent (#797). The names of one line
/// are in column order, so the first takes the longest extent that starts
/// there, and one with no extent left ends on its own line.
fn mark_ends(extents: &[Extent], names: &mut [Name]) {
    let mut by_start = extents.to_vec();
    by_start.sort_by_key(|extent| (extent.start, std::cmp::Reverse(extent.end)));
    let mut by_start = by_start.into_iter().peekable();
    for name in names {
        while by_start.next_if(|extent| extent.start < name.row).is_some() {}
        if let Some(extent) = by_start.next_if(|extent| extent.start == name.row) {
            name.end = extent.end;
        }
    }
}

/// Whether `line` opens an ATX heading as `CommonMark` reads it: up to 3
/// spaces, then 1 to 6 `#` characters, then a space, a tab or the end of
/// the line (#756).
fn opens_atx_heading(line: &str) -> bool {
    let text = line.trim_start_matches(' ');
    let hashes = text.len() - text.trim_start_matches('#').len();
    line.len() - text.len() <= 3
        && (1..=6).contains(&hashes)
        && matches!(text.as_bytes().get(hashes), None | Some(b' ' | b'\t'))
}

/// What one line of an indented language says about the blocks around it.
#[derive(Debug, Clone, Copy)]
enum Layout {
    /// Holds nothing but white space: it neither ends a block nor is its
    /// last line.
    Blank,
    /// Starts inside a construct an earlier line opened (a docstring, a
    /// parameter list, a bracket), so its indent, which can be column 0,
    /// ends no block.
    Continued,
    /// Starts a statement at this many bytes of indent.
    Indent(usize),
}

impl Layout {
    fn of(line: &str, continued: bool) -> Self {
        let text = line.trim_start();
        if text.is_empty() {
            Self::Blank
        } else if continued {
            Self::Continued
        } else {
            Self::Indent(line.len() - text.len())
        }
    }
}

/// The extents of a language whose blocks are their indentation (#612).
/// The Python grammar closes its scopes at the `:` of a `def` line, so the
/// scope depth finds no body there. A code item's extent is its start line
/// and each later line that is blank, continued, or indented more than the
/// start; it ends on the last of them that is not blank. A code item on one
/// line has no extent.
///
/// One pass with a stack of the open code items, innermost last: a
/// statement closes each one indented as far as it or further. Each closes
/// before the ones that hold it, so the extents come out in order of their
/// end lines.
fn indented_extents(kinds: &[KindSet], layout: &[Layout]) -> Vec<Extent> {
    // Each open code item's start, its indent, and its last line so far.
    // Only the innermost one's last line is kept up to date; it passes to
    // the one that holds it when it closes.
    let mut open: Vec<(usize, usize, usize)> = Vec::new();
    let mut extents = Vec::new();
    let mut close = |open: &mut Vec<(usize, usize, usize)>| {
        let (start, _, end) = open.pop().expect("an open code item");
        if end > start {
            extents.push(Extent { start, end });
        }
        if let Some(outer) = open.last_mut() {
            outer.2 = outer.2.max(end);
        }
    };
    for (row, line) in layout.iter().enumerate() {
        let depth = match *line {
            Layout::Blank => continue,
            Layout::Continued => None,
            Layout::Indent(depth) => Some(depth),
        };
        if let Some(depth) = depth {
            while open.last().is_some_and(|&(_, outer, _)| outer >= depth) {
                close(&mut open);
            }
        }
        if let Some(inner) = open.last_mut() {
            inner.2 = row;
        }
        if let Some(depth) = depth.filter(|_| !kinds[row].is_empty()) {
            open.push((row, depth, row));
        }
    }
    while !open.is_empty() {
        close(&mut open);
    }
    extents
}

/// What one line of a language whose blocks are its braces does to the
/// brace depth, and to the depth of the brackets a signature can go on in
/// (#758).
#[derive(Debug, Clone, Copy, Default)]
struct BraceLine {
    /// The brace depth before the line.
    start: usize,
    /// The lowest brace depth in the line.
    low: usize,
    /// The brace depth after the line.
    end: usize,
    /// The depth of `(` and `[` before the line.
    brackets_start: usize,
    /// The depth of `(` and `[` after the line.
    brackets_end: usize,
    /// Whether the line starts with a word that goes on with a signature.
    continues: bool,
}

impl BraceLine {
    /// The line after this one, before its tokens are counted.
    fn next(&self) -> Self {
        Self {
            start: self.end,
            low: self.end,
            end: self.end,
            brackets_start: self.brackets_end,
            brackets_end: self.brackets_end,
            continues: false,
        }
    }

    fn count(&mut self, token: &str) {
        for byte in token.bytes() {
            match byte {
                b'{' => self.end += 1,
                b'}' => {
                    self.end = self.end.saturating_sub(1);
                    self.low = self.low.min(self.end);
                }
                b'(' | b'[' => self.brackets_end += 1,
                b')' | b']' => self.brackets_end = self.brackets_end.saturating_sub(1),
                _ => {}
            }
        }
    }
}

/// Whether `line` goes on with a Swift signature whose parameter list is
/// closed: it starts with the result type, an effect, a `where` clause or
/// the body.
fn continues_signature(line: &str) -> bool {
    let text = line.trim_start();
    text.starts_with("->")
        || text.starts_with('{')
        || identifier(text)
            .is_some_and(|word| ["throws", "rethrows", "async", "where"].contains(&word))
}

/// The extents of a language whose blocks are its braces (#758). A code
/// item's body opens on the first line that ends deeper than the code item
/// starts, and its extent ends on the first later line that goes back to
/// that depth. The body can open after the code item's line, while its
/// signature goes on: in an open `(`, or on a line that
/// [`continues_signature`]. A code item whose signature ends without a
/// body has no extent.
///
/// One pass with a stack of the open code items, innermost last, so the
/// extents come out in order of their end lines.
fn braced_extents(kinds: &[KindSet], braces: &[BraceLine]) -> Vec<Extent> {
    // Each open code item's start, and the depth before it.
    let mut open: Vec<(usize, usize)> = Vec::new();
    // The code item whose signature is not done yet: its start, and the
    // brace and bracket depths before it.
    let mut signature: Option<(usize, usize, usize)> = None;
    let mut extents = Vec::new();
    for (row, line) in braces.iter().enumerate() {
        let goes_on = signature.take().filter(|&(_, depth, brackets)| {
            (line.brackets_start > brackets || line.continues) && line.low >= depth
        });
        while let Some(&(start, before)) = open.last() {
            if line.low > before {
                break;
            }
            open.pop();
            extents.push(Extent { start, end: row });
        }
        let item = if kinds[row].is_empty() {
            goes_on
        } else {
            Some((row, line.start, line.brackets_start))
        };
        if let Some((start, depth, brackets)) = item {
            if line.end > depth {
                open.push((start, depth));
            } else if line.low >= depth {
                signature = Some((start, depth, brackets));
            }
        }
    }
    extents
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &str) -> Lines {
        Lines::from_text(text.to_string())
    }

    // ---- code items (#123) ------------------------------------------------

    /// The code items the syntect scan finds in `lines`, read from a file
    /// named `name`: also where `code_items` reads a tree-sitter tree.
    fn scanned(name: &str, lines: &Lines) -> CodeItems {
        syntect_items(
            detect(Path::new(name), lines).expect("a bundled grammar"),
            lines,
        )
    }

    /// The rows of `text` that start `kind`, by index.
    fn rows_of(kind: Kind, name: &str, text: &str) -> Vec<usize> {
        let lines = lines(text);
        scanned(name, &lines)
            .kinds
            .iter()
            .enumerate()
            .filter(|(_, set)| set.contains(kind))
            .map(|(row, _)| row)
            .collect()
    }

    /// The syntect scan finds a lead comment too (#789): the lines
    /// directly above a code item whose every token that is not white
    /// space is in a comment. An attribute line is code there, so it stops
    /// the lead, as a blank line does.
    #[test]
    fn the_syntect_scan_finds_the_comment_lines_above_a_code_item() {
        let rust = lines(
            "\
// One.
/* Two
   three. */
fn draw() {}
/// Four.
#[inline]
fn fill() {}

x(); // five
fn stroke() {}
",
        );
        assert_eq!(
            scanned("a.rs", &rust).leads,
            vec![Lead {
                row: 3,
                first: 0,
                comments: vec![0, 1, 2],
                docstring: None,
            }]
        );
        let ruby = lines("# Draws it.\ndef draw\nend\n");
        assert_eq!(
            scanned("a.rb", &ruby).leads,
            vec![Lead {
                row: 1,
                first: 0,
                comments: vec![0],
                docstring: None,
            }]
        );
    }

    const RUST: &str = "\
pub fn top() {}
struct Point { x: i32 }
enum Shape { Circle, Square }
impl Point {
    fn method(&self) -> i32 {
        let double = |v: i32| v * 2;
        double(self.x)
    }
}
";

    /// Functions, structs and enums by their `entity.name.*` scopes; a
    /// function inside an impl is a method (#769); a closure binding is
    /// neither.
    #[test]
    fn rust_code_items_by_scope() {
        assert_eq!(rows_of(Kind::Function, "a.rs", RUST), vec![0]);
        assert_eq!(rows_of(Kind::Method, "a.rs", RUST), vec![4]);
        assert_eq!(rows_of(Kind::Struct, "a.rs", RUST), vec![1]);
        assert_eq!(rows_of(Kind::Enum, "a.rs", RUST), vec![2]);
        assert_eq!(rows_of(Kind::Class, "a.rs", RUST), Vec::<usize>::new());
    }

    const PYTHON: &str = "\
class Canvas:
    def draw(self):
        pass

async def main():
    pass
";

    #[test]
    fn python_code_items_by_scope() {
        assert_eq!(rows_of(Kind::Class, "a.py", PYTHON), vec![0]);
        assert_eq!(rows_of(Kind::Function, "a.py", PYTHON), vec![4]);
        assert_eq!(rows_of(Kind::Method, "a.py", PYTHON), vec![1]);
        assert_eq!(rows_of(Kind::Struct, "a.py", PYTHON), Vec::<usize>::new());
    }

    const C: &str = "\
struct point { int x; };
int main(void) {
    struct point p;
    return 0;
}
";

    /// The C grammar names struct code items, so the `storage.type`
    /// fallback stays off for structs and `struct point p;` is not one.
    #[test]
    fn c_struct_declarations_are_not_code_items() {
        assert_eq!(rows_of(Kind::Struct, "a.c", C), vec![0]);
        assert_eq!(rows_of(Kind::Function, "a.c", C), vec![1]);
    }

    const SWIFT: &str = "\
class Canvas {
    func draw() {}
    static func make() -> Canvas { Canvas() }
}
struct Point { var x: Int }
enum Shape { case circle }
func topLevel() {}
";

    /// bat's Swift grammar names nothing, so every kind comes from the
    /// keyword fallback — and nothing spurious comes with it.
    #[test]
    fn swift_code_items_by_keyword_fallback() {
        assert_eq!(rows_of(Kind::Class, "a.swift", SWIFT), vec![0]);
        assert_eq!(rows_of(Kind::Function, "a.swift", SWIFT), vec![6]);
        assert_eq!(rows_of(Kind::Method, "a.swift", SWIFT), vec![1, 2]);
        assert_eq!(rows_of(Kind::Struct, "a.swift", SWIFT), vec![4]);
        assert_eq!(rows_of(Kind::Enum, "a.swift", SWIFT), vec![5]);
    }

    const SWIFT_MEMBERS: &str = "\
final class Store {
    init(names: [String]) {
        self.names = names
    }
    deinit {
        print(\"gone\")
    }
    subscript(index: Int) -> String {
        names[index]
    }
}
";

    /// The grammar scopes `init`, `deinit` and `subscript` as
    /// `keyword.declaration`, not `storage.type` (#758). They are functions
    /// all the same, and in a class they are methods (#769).
    #[test]
    fn swift_initializers_and_subscripts_are_methods() {
        assert_eq!(
            rows_of(Kind::Method, "a.swift", SWIFT_MEMBERS),
            vec![1, 4, 7]
        );
        assert_eq!(
            extents_of("a.swift", SWIFT_MEMBERS),
            vec![(1, 3), (4, 6), (7, 9), (0, 10)]
        );
    }

    /// The grammar scopes `init` after a `.` as a declaration too, but
    /// `super.init(…)` and `.init(…)` call an initializer: a keyword right
    /// after a `.` is a member's name.
    #[test]
    fn a_swift_initializer_call_is_no_function() {
        let text = "\
final class View: NSView {
    init(found: Int) {
        super.init(frame: .zero)
        let ids = names.compactMap(UUID.init(uuidString:))
        let entry: Entry = .init(title: x)
    }
    convenience init(bundle: Bundle) { self.init(info: [:]) }
}
";
        assert_eq!(rows_of(Kind::Method, "a.swift", text), vec![1, 6]);
        assert_eq!(
            names_of("a.swift", text),
            named(&[
                (0, Kind::Class, "View"),
                (1, Kind::Method, "init"),
                (6, Kind::Method, "init"),
            ])
        );
    }

    /// The example in #758: a closure and a one-line `if` in a body, then an
    /// initializer, a deinitializer and a subscript. `methods` keeps rows
    /// 4, 11, 13, 17, 19, 22, 24, 26, 28, 30, 32 and 34, counted from 1.
    #[test]
    fn the_swift_example_in_758_ends_each_function_on_its_brace() {
        let text = "\
final class Store {
    var names: [String] = []

    func perform(_ body: () throws -> Int) -> Int? {
        do {
            return try run { try body() }
        } catch {
            print(error)
            return nil
        }
    }

    func refresh(_ new: [String]) {
        let old = names
        if new != old { names = new }
        print(old.count)
    }

    func plain() {
        print(1)
        print(2)
    }

    init(names: [String]) {
        self.names = names
    }

    deinit {
        print(\"gone\")
    }

    subscript(index: Int) -> String {
        names[index]
    }
}
";
        assert_eq!(
            rows_of(Kind::Method, "demo.swift", text),
            vec![3, 12, 18, 23, 27, 31]
        );
        assert_eq!(
            extents_of("demo.swift", text),
            vec![
                (3, 10),
                (12, 16),
                (18, 21),
                (23, 25),
                (27, 29),
                (31, 33),
                (0, 34)
            ]
        );
    }

    // ---- names (#736) -----------------------------------------------------

    /// Each named code item of `text`, as `(row, kind, name)`.
    fn names_of(file: &str, text: &str) -> Vec<(usize, Kind, String)> {
        names_in(&scanned(file, &lines(text)))
    }

    /// Each named code item of `items`, as `(row, kind, name)`.
    fn names_in(items: &CodeItems) -> Vec<(usize, Kind, String)> {
        items
            .names
            .iter()
            .map(|name| (name.row, name.kind, name.text.clone()))
            .collect()
    }

    fn named(items: &[(usize, Kind, &str)]) -> Vec<(usize, Kind, String)> {
        items
            .iter()
            .map(|&(row, kind, text)| (row, kind, text.to_string()))
            .collect()
    }

    /// The name under each `entity.name.*` scope. The closure binding on
    /// row 5 starts no function, so it has no name either.
    #[test]
    fn rust_code_items_keep_their_names() {
        assert_eq!(
            names_of("a.rs", RUST),
            named(&[
                (0, Kind::Function, "top"),
                (1, Kind::Struct, "Point"),
                (2, Kind::Enum, "Shape"),
                (3, Kind::Impl, "Point"),
                (4, Kind::Method, "method"),
            ])
        );
    }

    #[test]
    fn python_code_items_keep_their_names() {
        assert_eq!(
            names_of("a.py", PYTHON),
            named(&[
                (0, Kind::Class, "Canvas"),
                (1, Kind::Method, "draw"),
                (4, Kind::Function, "main"),
            ])
        );
    }

    /// `struct point p;` on row 2 starts no struct, so its `point` is no
    /// name: the keyword fallback stays off where the grammar names.
    #[test]
    fn c_code_items_keep_their_names() {
        assert_eq!(
            names_of("a.c", C),
            named(&[(0, Kind::Struct, "point"), (1, Kind::Function, "main")])
        );
    }

    /// A C++ header gets the C++ grammar for its code items too (#768).
    /// The Objective-C grammar found none of these.
    #[test]
    fn cpp_header_code_items_keep_their_names() {
        let header = "\
#pragma once

namespace store {

class Db {
 public:
  int open(const char *path);
};

int count();

}  // namespace store
";
        assert_eq!(
            names_of("include/db.h", header),
            named(&[
                (2, Kind::Module, "store"),
                (4, Kind::Class, "Db"),
                (6, Kind::Method, "open"),
                (9, Kind::Function, "count"),
            ])
        );
    }

    /// Swift names nothing, so each name is the identifier after its
    /// declaration keyword.
    #[test]
    fn swift_code_items_are_named_after_their_keywords() {
        assert_eq!(
            names_of("a.swift", SWIFT),
            named(&[
                (0, Kind::Class, "Canvas"),
                (1, Kind::Method, "draw"),
                (2, Kind::Method, "make"),
                (4, Kind::Struct, "Point"),
                (5, Kind::Enum, "Shape"),
                (6, Kind::Function, "topLevel"),
            ])
        );
    }

    /// No name comes after `init`, `deinit` or `subscript`, so each takes
    /// its keyword as its name, as tree-sitter's Swift tags do (#758).
    #[test]
    fn swift_initializers_and_subscripts_are_named_after_their_keyword() {
        assert_eq!(
            names_of("a.swift", SWIFT_MEMBERS),
            named(&[
                (0, Kind::Class, "Store"),
                (1, Kind::Method, "init"),
                (4, Kind::Method, "deinit"),
                (7, Kind::Method, "subscript"),
            ])
        );
    }

    /// A line that starts two code items keeps both names. The Rust grammar
    /// names only the type of `impl Area for Point`, so that line has one.
    #[test]
    fn a_line_keeps_each_name_it_starts() {
        assert_eq!(
            names_of("b.rs", RUST_MORE),
            named(&[
                (0, Kind::Type, "Alias"),
                (1, Kind::Interface, "Area"),
                (1, Kind::Function, "area"),
                (2, Kind::Impl, "Point"),
                (3, Kind::Method, "area"),
                (5, Kind::Module, "inner"),
                (6, Kind::Constant, "LIMIT"),
                (7, Kind::Macro, "say"),
            ])
        );
        assert_eq!(
            names_of("b.swift", SWIFT_MORE),
            named(&[
                (0, Kind::Interface, "Drawable"),
                (0, Kind::Function, "draw"),
                (1, Kind::Impl, "Canvas"),
                (1, Kind::Function, "clear"),
                (2, Kind::Type, "Handler"),
                (3, Kind::Struct, "Point"),
            ])
        );
    }

    /// The Markdown grammar splits a heading at its inline code, but the
    /// tokens under one name scope are one name.
    #[test]
    fn a_name_in_several_tokens_is_one_name() {
        let text = "\
# Hello world
## The `code` item
";
        assert_eq!(
            names_of("a.md", text),
            named(&[
                (0, Kind::Section, "Hello world"),
                (1, Kind::Section, "The `code` item"),
            ])
        );
    }

    /// A Markdown line that is not a heading in `CommonMark` gives no name,
    /// so the project index does not offer it as a definition (#756).
    #[test]
    fn a_false_markdown_heading_has_no_name() {
        let text = "#520 adds the command palette\n# Real\n";
        assert_eq!(names_of("a.md", text), named(&[(1, Kind::Section, "Real")]));
    }

    /// A keyword with no identifier after it on its line starts a code item
    /// with no name: an operator, a second keyword, or the end of the line.
    #[test]
    fn a_keyword_with_no_identifier_after_it_names_nothing() {
        let text = "\
func +(a: Int, b: Int) -> Int { a }
class Canvas {
    class func shared() -> Canvas { Canvas() }
}
struct
Point {}
";
        assert_eq!(rows_of(Kind::Function, "c.swift", text), vec![0]);
        assert_eq!(rows_of(Kind::Method, "c.swift", text), vec![2]);
        assert_eq!(rows_of(Kind::Struct, "c.swift", text), vec![4]);
        assert_eq!(
            names_of("c.swift", text),
            named(&[(1, Kind::Class, "Canvas"), (2, Kind::Method, "shared")])
        );
    }

    // ---- the seven kinds #141 added -------------------------------------

    const RUST_MORE: &str = "\
type Alias = u32;
trait Area { fn area(&self) -> f64; }
impl Area for Point {
    fn area(&self) -> f64 { 0.0 }
}
mod inner {}
const LIMIT: u32 = 10;
macro_rules! say { () => {} }
";

    #[test]
    fn rust_types_traits_impls_modules_constants_and_macros() {
        assert_eq!(rows_of(Kind::Type, "b.rs", RUST_MORE), vec![0]);
        assert_eq!(rows_of(Kind::Interface, "b.rs", RUST_MORE), vec![1]);
        assert_eq!(rows_of(Kind::Impl, "b.rs", RUST_MORE), vec![2]);
        assert_eq!(rows_of(Kind::Module, "b.rs", RUST_MORE), vec![5]);
        assert_eq!(rows_of(Kind::Constant, "b.rs", RUST_MORE), vec![6]);
        assert_eq!(rows_of(Kind::Macro, "b.rs", RUST_MORE), vec![7]);
        // The one-line trait starts a function too: it has no extent to
        // hold a method. The impl's function is a method and not an impl.
        assert_eq!(rows_of(Kind::Function, "b.rs", RUST_MORE), vec![1]);
        assert_eq!(rows_of(Kind::Method, "b.rs", RUST_MORE), vec![3]);
    }

    const GO: &str = "\
package main
type Point struct { X int }
type Shape interface { Area() float64 }
const Limit = 10
func main() {}
";

    /// Go names functions and types; structs and interfaces arrive under
    /// `type`, and the keyword fallback adds the struct and trait rows.
    /// `package` is not `storage.type` in the Go grammar, and a file's one
    /// package clause is not the kind of code item the row is for.
    #[test]
    fn go_types_cover_struct_and_interface_declarations() {
        assert_eq!(rows_of(Kind::Type, "a.go", GO), vec![1, 2]);
        assert_eq!(rows_of(Kind::Struct, "a.go", GO), vec![1]);
        assert_eq!(rows_of(Kind::Interface, "a.go", GO), vec![2]);
        let rows = rows_of(Kind::Module, "a.go", GO);
        assert!(rows.is_empty(), "{rows:?}");
        assert_eq!(rows_of(Kind::Constant, "a.go", GO), vec![3]);
        // The interface's method requirement is a function declaration too,
        // as a one-line Rust trait's is.
        assert_eq!(rows_of(Kind::Function, "a.go", GO), vec![2, 4]);
    }

    const SWIFT_MORE: &str = "\
protocol Drawable { func draw() }
extension Canvas { func clear() {} }
typealias Handler = (Int) -> Void
struct Point {}
";

    /// Swift names nothing, so each of these rides the keyword fallback.
    #[test]
    fn swift_protocols_extensions_and_typealiases_by_keyword() {
        assert_eq!(rows_of(Kind::Interface, "b.swift", SWIFT_MORE), vec![0]);
        assert_eq!(rows_of(Kind::Impl, "b.swift", SWIFT_MORE), vec![1]);
        assert_eq!(rows_of(Kind::Type, "b.swift", SWIFT_MORE), vec![2]);
        assert_eq!(rows_of(Kind::Struct, "b.swift", SWIFT_MORE), vec![3]);
    }

    // ---- methods (#769) ---------------------------------------------------

    /// A function whose innermost code item is an impl is a method. A free
    /// function stays a function, and so does a function in a method: its
    /// innermost code item is a function.
    #[test]
    fn a_function_in_an_impl_is_a_method() {
        let text = "\
pub fn top() {}
impl Point {
    fn area(&self) -> f64 {
        fn helper() {}
        0.0
    }
}
";
        assert_eq!(
            names_of("a.rs", text),
            named(&[
                (0, Kind::Function, "top"),
                (1, Kind::Impl, "Point"),
                (2, Kind::Method, "area"),
                (3, Kind::Function, "helper"),
            ])
        );
        assert_eq!(rows_of(Kind::Method, "a.rs", text), vec![2]);
        assert_eq!(rows_of(Kind::Function, "a.rs", text), vec![0, 3]);
    }

    /// The functions of a trait are methods, those with a body and those
    /// without. On the line of a one-line trait, a function stays a
    /// function: that trait has no extent to hold it.
    #[test]
    fn a_function_in_an_interface_is_a_method() {
        let text = "\
trait Area {
    fn area(&self) -> f64;
    fn name(&self) -> String {
        String::new()
    }
}
trait Small { fn size(&self) -> u8; }
";
        assert_eq!(
            names_of("a.rs", text),
            named(&[
                (0, Kind::Interface, "Area"),
                (1, Kind::Method, "area"),
                (2, Kind::Method, "name"),
                (6, Kind::Interface, "Small"),
                (6, Kind::Function, "size"),
            ])
        );
    }

    /// Python's extents come from its indentation: a `def` in a class is a
    /// method, and a `def` in that method is a function.
    #[test]
    fn a_python_def_in_a_class_is_a_method() {
        let text = "\
class Canvas:
    def draw(self):
        def inner():
            pass
        return inner

def main():
    pass
";
        assert_eq!(
            names_of("a.py", text),
            named(&[
                (0, Kind::Class, "Canvas"),
                (1, Kind::Method, "draw"),
                (2, Kind::Function, "inner"),
                (6, Kind::Function, "main"),
            ])
        );
    }

    /// Swift's extents come from its braces: a `func` in a class, a struct
    /// or an extension is a method, and so are `init` and `subscript`.
    #[test]
    fn a_swift_func_in_a_type_is_a_method() {
        let text = "\
class Store {
    init() {}
    func load() {
        func step() {}
    }
}
extension Store {
    subscript(i: Int) -> Int { i }
}
func main() {}
";
        assert_eq!(
            names_of("a.swift", text),
            named(&[
                (0, Kind::Class, "Store"),
                (1, Kind::Method, "init"),
                (2, Kind::Method, "load"),
                (3, Kind::Function, "step"),
                (6, Kind::Impl, "Store"),
                (7, Kind::Method, "subscript"),
                (9, Kind::Function, "main"),
            ])
        );
    }

    // ---- the code item at a row (#797) ------------------------------------

    /// The qualified name of the code item that holds each row of `text`.
    #[cfg(feature = "tree-sitter")]
    fn names_at(name: &str, text: &str) -> Vec<String> {
        let lines = Lines::from_text(text.to_string());
        let items = code_items(Path::new(name), &lines).expect("a grammar claims the file");
        (0..lines.len())
            .map(|row| {
                items
                    .name_at(row)
                    .map(|name| format!("{}{}", name.parent, name.text))
                    .unwrap_or_default()
            })
            .collect()
    }

    /// The innermost code item holds a row, a code item on one line holds
    /// its own line, and nothing holds a row between code items.
    #[test]
    #[cfg(feature = "tree-sitter")]
    fn the_innermost_code_item_holds_a_row() {
        let text = "\
use std::fmt;

struct Circle;

impl Circle {
    const SIDES: u8 = 0;

    fn draw(&self) {
        fn dot() {
            todo!()
        }
        dot();
    }
}

fn main() {
}
";
        assert_eq!(
            names_at("a.rs", text),
            [
                "",
                "",
                "Circle",
                "",
                "Circle",
                "Circle::SIDES",
                "Circle",
                "Circle::draw",
                "draw::dot",
                "draw::dot",
                "draw::dot",
                "Circle::draw",
                "Circle::draw",
                "Circle",
                "",
                "main",
                "main",
            ]
        );
    }

    /// Two code items that start on one line: each row gets the name of
    /// the one that holds it, not of the other.
    #[test]
    #[cfg(feature = "tree-sitter")]
    fn code_items_that_start_on_one_line_keep_their_own_names() {
        let text = "\
class A { func b() {
    work()
  }
  func c() {}
}
";
        assert_eq!(names_at("a.swift", text), ["A.b", "A.b", "A.b", "A.c", "A"]);
    }

    /// A Markdown heading has no extent: its own line does not name it,
    /// as the text under it would then have no name.
    #[test]
    fn a_heading_holds_no_row() {
        let lines = Lines::from_text("# Title\n\ntext\n".to_string());
        let items = code_items(Path::new("a.md"), &lines).expect("a grammar claims the file");
        assert!((0..lines.len()).all(|row| items.name_at(row).is_none()));
    }

    // ---- extents (#610) ---------------------------------------------------

    /// Each extent of `text`, as `(start, end)` rows.
    fn extents_of(name: &str, text: &str) -> Vec<(usize, usize)> {
        let lines = lines(text);
        scanned(name, &lines)
            .extents
            .iter()
            .map(|extent| (extent.start, extent.end))
            .collect()
    }

    /// The issue's own example: an impl and its two methods each end on
    /// their closing brace, and the outer extent holds the inner ones.
    #[test]
    fn rust_extents_end_on_the_closing_brace() {
        let text = "\
impl ProcessClipboard {
    pub fn new(template: &str) -> Self {
        Self { template }
    }
    fn argv(&self) -> Vec<String> {
        vec![]
    }
}
";
        assert_eq!(extents_of("a.rs", text), vec![(1, 3), (4, 6), (0, 7)]);
    }

    #[test]
    fn c_extents_for_a_struct_and_a_function() {
        let text = "\
struct point {
    int x;
};
int main(void) {
    return 0;
}
";
        assert_eq!(extents_of("a.c", text), vec![(0, 2), (3, 5)]);
    }

    #[test]
    fn go_extents_for_a_type_and_a_function() {
        let text = "\
package main
type Point struct {
    X int
}
func main() {
    println()
}
";
        assert_eq!(extents_of("a.go", text), vec![(1, 3), (4, 6)]);
    }

    #[test]
    fn typescript_extents_for_a_class_and_its_method() {
        let text = "\
class Canvas {
    draw(): void {
        return;
    }
}
";
        assert_eq!(extents_of("a.ts", text), vec![(1, 3), (0, 4)]);
    }

    /// A signature in a trait opens nothing, so it has no extent; the trait
    /// around it has one.
    #[test]
    fn a_code_item_with_no_body_has_no_extent() {
        let text = "\
trait Area {
    fn area(&self) -> f64;
}
";
        assert_eq!(extents_of("a.rs", text), vec![(0, 2)]);
    }

    /// bat's Swift grammar opens a scope for a `func` but none for a
    /// `class`. The braces give both an extent (#758), and the class holds
    /// its method.
    #[test]
    fn a_swift_class_holds_its_func() {
        let text = "\
class Canvas {
    func draw() {
        print()
    }
}
";
        assert_eq!(extents_of("a.swift", text), vec![(1, 3), (0, 4)]);
    }

    /// bat's Swift grammar closes a function's scope at the first `}` in
    /// its body, here the closure's (#758). The function ends on its own
    /// closing brace.
    #[test]
    fn a_swift_function_with_a_one_line_closure_ends_on_its_brace() {
        let text = "\
func perform(_ body: () throws -> Int) -> Int? {
    do {
        return try run { try body() }
    } catch {
        return nil
    }
}
";
        assert_eq!(extents_of("a.swift", text), vec![(0, 6)]);
    }

    /// A parameter list on two lines: the body opens on the second line,
    /// and the extent starts on the `func` line.
    #[test]
    fn a_swift_signature_on_two_lines_stays_in_the_function() {
        let text = "\
func settingsChange(_ title: String = \"Cannot\",
                    _ body: (Repository) throws -> Void) {
    try body(repository)
}
";
        assert_eq!(extents_of("a.swift", text), vec![(0, 3)]);
    }

    /// A signature goes on in a line that starts with `->`, `throws`,
    /// `async`, `where` or `{`, after its parameter list closed.
    #[test]
    fn a_swift_result_type_on_its_own_line_stays_in_the_function() {
        let text = "\
func center(_ center: Center,
            willPresent note: Note) async
    -> Options {
    [.banner]
}
func resolve(defaults: Defaults? = nil)
    -> Sort {
    .rank
}
func first<T>(_ items: [T]) -> T?
    where T: Equatable
{
    items.first
}
";
        assert_eq!(extents_of("a.swift", text), vec![(0, 4), (5, 8), (9, 13)]);
    }

    /// A protocol requirement has no body, so it has no extent, and the
    /// requirement after it is not its body.
    #[test]
    fn a_swift_requirement_has_no_extent() {
        let text = "\
protocol Store {
    func load(
        id: Int) throws
    var count: Int { get }
}
";
        assert_eq!(extents_of("a.swift", text), vec![(0, 4)]);
    }

    /// A one-line `if` in the body closes the grammar's function scope too.
    #[test]
    fn a_swift_function_with_a_one_line_if_ends_on_its_brace() {
        let text = "\
func refresh(_ new: [String]) {
    let old = names
    if new != old { names = new }
    print(old.count)
}
";
        assert_eq!(extents_of("a.swift", text), vec![(0, 4)]);
    }

    /// A brace in a string or a comment is no block. A closure in an
    /// interpolation is, but it closes on its line.
    #[test]
    fn a_brace_in_a_swift_string_or_comment_does_not_count() {
        let text = r##"func a() {
    let s = "{ not a brace"
    // a } in a comment
    let t = "\(items.map { $0 }) }"
    /* a { in a block */
    let r = #"raw { "#
}
"##;
        assert_eq!(extents_of("a.swift", text), vec![(0, 6)]);
    }

    // ---- Python extents by indentation (#612) ------------------------------

    /// A function ends on its last indented line; the blank line and the
    /// module code after it are outside.
    #[test]
    fn a_python_function_ends_on_its_last_indented_line() {
        let text = "\
def area(r):
    x = r * r

    return x

print(area(2))
";
        assert_eq!(extents_of("a.py", text), vec![(0, 3)]);
    }

    /// The class holds its methods, and its last method ends where the
    /// class does, before the module code that follows. The inner extent
    /// comes first when the two end on one line.
    #[test]
    fn a_python_class_holds_its_methods() {
        let text = "\
class Canvas:
    def draw(self):
        pass

    def clear(self):
        pass
canvas = Canvas()
";
        assert_eq!(extents_of("a.py", text), vec![(1, 2), (4, 5), (0, 5)]);
    }

    #[test]
    fn a_nested_python_function_ends_inside_its_outer_one() {
        let text = "\
def outer():
    def inner():
        return 1
    return inner
";
        assert_eq!(extents_of("a.py", text), vec![(1, 2), (0, 3)]);
    }

    /// The extent starts on the `def`, not on its decorator, and the next
    /// method's decorator is outside it.
    #[test]
    fn a_decorated_python_method_ends_before_the_next_decorator() {
        let text = "\
class Circle:
    @property
    def area(self):
        return 3

    @property
    def size(self):
        return 1
";
        assert_eq!(extents_of("a.py", text), vec![(2, 3), (6, 7), (0, 7)]);
    }

    /// A docstring line at column 0 does not end the function.
    #[test]
    fn a_python_docstring_at_column_0_stays_in_the_function() {
        let text = "\
def area(r):
    \"\"\"The area.
at column 0
    \"\"\"
    return r * r
x = 1
";
        assert_eq!(extents_of("a.py", text), vec![(0, 4)]);
    }

    /// The `):` that closes a signature can sit at the `def`'s own column.
    #[test]
    fn a_python_signature_on_several_lines_stays_in_the_function() {
        let text = "\
def area(
    r,
) -> int:
    return r * r
x = 1
";
        assert_eq!(extents_of("a.py", text), vec![(0, 3)]);
    }

    #[test]
    fn a_python_function_on_one_line_has_no_extent() {
        assert_eq!(extents_of("a.py", "def f(): pass\nx = 1\n"), Vec::new());
    }

    const MARKDOWN: &str = "\
# ADR 0011: Command names
prose
#520 adds the command palette
## Context
- a list

### Third
#idea a tag
####### seven is too many
";

    /// Headings are sections: a document outline for free. The blank line
    /// before the third heading matters: the grammar reads a heading right
    /// under a list item as the item's continuation, as `CommonMark`'s lazy
    /// continuation does. A line with no space after its `#` characters, or
    /// with more than 6 of them, is not a heading in `CommonMark`, though the
    /// grammar makes it one (#756).
    #[test]
    fn markdown_headings_are_sections() {
        assert_eq!(rows_of(Kind::Section, "README.md", MARKDOWN), vec![0, 3, 6]);
        let rows = rows_of(Kind::Function, "README.md", MARKDOWN);
        assert!(rows.is_empty(), "{rows:?}");
    }

    const C_MORE: &str = "\
typedef struct point point_t;
#define LIMIT 10
int main(void) { return 0; }
";

    #[test]
    fn c_typedefs_and_defines() {
        assert_eq!(rows_of(Kind::Type, "b.c", C_MORE), vec![0]);
        assert_eq!(rows_of(Kind::Constant, "b.c", C_MORE), vec![1]);
    }

    /// Eleven kinds fit the set, and the highest bit round-trips.
    #[test]
    fn kind_set_holds_every_kind() {
        let all = KindSet::of(&Kind::ALL);
        assert!(Kind::ALL.iter().all(|&kind| all.contains(kind)));
        assert!(!KindSet::of(&[Kind::Section]).contains(Kind::Function));
    }

    /// No grammar, no answer: a log file starts nothing.
    #[test]
    fn a_log_file_has_no_code_items() {
        assert!(code_items(Path::new("app.log"), &lines("fn main() {}\n")).is_none());
    }

    // ---- code items from tree-sitter (#773) -------------------------------

    /// The code items that `code_items` finds where recon has a tree-sitter
    /// grammar.
    #[cfg(feature = "tree-sitter")]
    mod from_tree {
        use super::*;
        use crate::syntax::Lead;

        /// The code items `code_items` finds in `text`, read from a file named
        /// `name`: from tree-sitter where recon has the grammar.
        fn parsed(name: &str, text: &str) -> CodeItems {
            code_items(Path::new(name), &lines(text)).expect("a bundled grammar")
        }

        /// The qualified name of each code item of `text`, read from a file
        /// named `name`: its parent, then its name.
        fn qualified(name: &str, text: &str) -> Vec<String> {
            parsed(name, text)
                .names
                .iter()
                .map(|name| format!("{}{}", name.parent, name.text))
                .collect()
        }

        /// The parent of a Rust code item is the nearest one around it
        /// (#796). A method has the type of its impl, with the trait when
        /// there is one.
        #[test]
        fn a_rust_code_item_has_its_type_and_trait_as_its_parent() {
            assert_eq!(
                qualified(
                    "a.rs",
                    "\
fn main() {}
mod store {
    impl<T> App<T> {
        const LIMIT: u32 = 1;
        fn draw(&self) {
            fn helper() {}
        }
    }
    impl fmt::Display for App<u8> {
        fn fmt(&self) {}
    }
    impl Area for (u8, u8) {
        fn area(&self) {}
    }
}
trait Area {
    fn area(&self);
}
",
                ),
                [
                    "main",
                    "store",
                    "store::App",
                    "App::LIMIT",
                    "App::draw",
                    "draw::helper",
                    "store::App",
                    "<App as Display>::fmt",
                    "area",
                    "Area",
                    "Area::area",
                ]
            );
        }

        /// A C++ method that is defined out of its class has the class as its
        /// parent, not the namespace around it (#796).
        #[test]
        fn a_cpp_method_out_of_its_class_has_the_class_as_its_parent() {
            assert_eq!(
                qualified(
                    "a.cpp",
                    "\
namespace store {
class Db {
    void close() {}
    void open();
};
void Db::open() {}
void free_one() {}
}
void store::Db::flush() {}
template <class T> void Stack<T>::push(T t) {}
void ::reset() {}
",
                ),
                [
                    "store",
                    "store::Db",
                    "Db::close",
                    "Db::open",
                    "Db::open",
                    "store::free_one",
                    "Db::flush",
                    "Stack::push",
                    "reset",
                ]
            );
        }

        /// A Go method has the type of its receiver as its parent, and a
        /// method of an interface has the interface (#796).
        #[test]
        fn a_go_method_has_the_type_of_its_receiver_as_its_parent() {
            assert_eq!(
                qualified(
                    "a.go",
                    "\
package web
type Server struct{}
func (s *Server) Start() {}
func (s Server) Stop() {}
func (l *List[T]) Push(t T) {}
func (Server) Name() {}
func main() {}
type Runner interface {
	Run()
}
",
                ),
                [
                    "web",
                    "Server",
                    "Server.Start",
                    "Server.Stop",
                    "List.Push",
                    "Server.Name",
                    "main",
                    "Runner",
                    "Runner.Run",
                ]
            );
        }

        /// In the other languages the parent is the nearest code item around
        /// a code item that has a name (#796). A Swift extension has the name
        /// of the type it extends.
        #[test]
        fn a_method_has_its_type_as_its_parent_in_each_language() {
            for (file, text, expected) in [
                (
                    "a.c",
                    "struct Outer {\n  struct Inner { int x; } in;\n};\nint main() {}\n",
                    &["Outer", "Outer.Inner", "main"][..],
                ),
                (
                    "a.py",
                    "class Store:\n    class Row:\n        def get(self): pass\ndef f(): pass\n",
                    &["Store", "Store.Row", "Row.get", "f"],
                ),
                (
                    "a.java",
                    "package p;\nclass Store {\n  static final int MAX = 1;\n  Store() {}\n  void open() {}\n}\n",
                    &["p", "Store", "Store.MAX", "Store.Store", "Store.open"],
                ),
                (
                    "a.js",
                    "class Store {\n  open() {}\n}\nconst api = {\n  get() {},\n};\nconst outer = function same() {\n  function inner() {}\n};\n",
                    &[
                        "Store",
                        "Store.open",
                        "api",
                        "api.get",
                        "outer",
                        "outer.inner",
                    ],
                ),
                (
                    "b.js",
                    "export default class {\n  open() {}\n}\n",
                    &["open"],
                ),
                (
                    "a.ts",
                    "namespace ui {\n  interface Area { size(): number }\n}\nabstract class Shape {\n  abstract draw(): void;\n}\n",
                    &["ui", "ui.Area", "Area.size", "Shape", "Shape.draw"],
                ),
                (
                    "a.tsx",
                    "class View {\n  render() { return <p/>; }\n}\n",
                    &["View", "View.render"],
                ),
                (
                    "a.swift",
                    "extension AppStore {\n  func perform() {}\n  init(x: Int) {}\n}\nprotocol Area {\n  func size()\n}\nextension Grid.Row {\n  func draw() {}\n}\n",
                    &[
                        "AppStore",
                        "AppStore.perform",
                        "AppStore.init",
                        "Area",
                        "Area.size",
                        "Row",
                        "Row.draw",
                    ],
                ),
                // No tree-sitter grammar: the name alone.
                (
                    "a.rb",
                    "class Store\n  def open\n  end\nend\n",
                    &["Store", "open"],
                ),
            ] {
                assert_eq!(qualified(file, text), expected, "{file}");
            }
        }

        /// A Rust `const fn` is a function and not a constant (decision 9 of
        /// #757). The syntect scan makes it both, from its `const` keyword.
        #[test]
        fn a_rust_const_fn_is_only_a_function() {
            let items = parsed(
                "a.rs",
                "const fn limit() -> u32 { 10 }\nconst LIMIT: u32 = 10;\n",
            );
            assert_eq!(
                names_in(&items),
                named(&[(0, Kind::Function, "limit"), (1, Kind::Constant, "LIMIT")])
            );
            assert_eq!(items.kinds[0], KindSet::of(&[Kind::Function]));
        }

        /// The lead comment of a code item (#783) is the run of comment and
        /// attribute lines directly above it. A blank line or a code line
        /// stops it, and a comment after code on its line is not one. A
        /// Rust doc comment, which takes its newline, ends on its own line.
        #[test]
        fn a_code_item_has_the_comment_lines_above_it_as_its_lead() {
            let items = parsed(
                "a.rs",
                "\
use std::fmt;
// not this one

/// One.
/// Two.
#[derive(Debug)]
// Three.
struct Point;
let x = 1; // not a lead
fn draw() {}
",
            );
            assert_eq!(
                items.leads,
                vec![Lead {
                    row: 7,
                    first: 3,
                    comments: vec![3, 4, 6],
                    docstring: None,
                }]
            );

            let items = parsed(
                "a.c",
                "/* Open\n   the file. */\nint open(void) { return 0; }\n",
            );
            assert_eq!(
                items.leads,
                vec![Lead {
                    row: 2,
                    first: 0,
                    comments: vec![0, 1],
                    docstring: None,
                }]
            );
        }

        /// A Python def or class with a docstring (#788) has it in its
        /// lead, also with no comment above. A line with only the quotes
        /// does not count. A string that is not the first statement, and
        /// a module docstring, are not docstrings of a code item.
        #[test]
        fn a_python_docstring_is_in_the_lead() {
            let items = parsed(
                "a.py",
                "\
\"\"\"Module.\"\"\"
# Opens it.
def open(path):
    \"\"\"
    Open the file.

    Return it.
    \"\"\"
    return path

class Shape:
    \"\"\"One line.\"\"\"

def close():
    x = 1
    \"\"\"Not a docstring.\"\"\"
",
            );
            assert_eq!(
                items.leads,
                vec![
                    Lead {
                        row: 2,
                        first: 1,
                        comments: vec![1],
                        docstring: Some(Docstring {
                            first: 3,
                            last: 7,
                            counted: vec![4, 5, 6],
                        }),
                    },
                    Lead {
                        row: 10,
                        first: 10,
                        comments: vec![],
                        docstring: Some(Docstring {
                            first: 11,
                            last: 11,
                            counted: vec![11],
                        }),
                    },
                ]
            );
        }

        /// Each Rust code item has the kind #757 gives it, and the name after
        /// its keyword. An `impl` is named by its type: the last segment of a
        /// path, without a reference or generic arguments.
        #[test]
        fn rust_code_items_have_their_kinds_and_names() {
            let items = parsed(
                "a.rs",
                "\
    struct Point { x: u32 }
    union Bits { word: u32 }
    enum Shape { Dot }
    trait Area {}
    type Alias = u32;
    mod inner {}
    static COUNT: u32 = 0;
    macro_rules! say { () => {} }
    impl Area for Point {}
    impl Widget for &mut App<'_> {}
    impl Clipboard for std::rc::Rc<Recording> {}
    ",
            );
            assert_eq!(
                names_in(&items),
                named(&[
                    (0, Kind::Struct, "Point"),
                    (1, Kind::Struct, "Bits"),
                    (2, Kind::Enum, "Shape"),
                    (3, Kind::Interface, "Area"),
                    (4, Kind::Type, "Alias"),
                    (5, Kind::Module, "inner"),
                    (6, Kind::Constant, "COUNT"),
                    (7, Kind::Macro, "say"),
                    (8, Kind::Impl, "Point"),
                    (9, Kind::Impl, "App"),
                    (10, Kind::Impl, "Rc"),
                ])
            );
        }

        /// A function in an `impl` or a trait is a method, also a trait's
        /// signature with no body and one on the line of its trait. A function
        /// in a function or in a module stays a function.
        #[test]
        fn a_rust_function_in_an_impl_or_a_trait_is_a_method() {
            let items = parsed(
                "a.rs",
                "\
    trait Area { fn area(&self) -> f64; }
    impl Point {
        fn new() -> Self {
            fn helper() {}
            Point
        }
    }
    mod inner {
        fn free() {}
    }
    ",
            );
            assert_eq!(
                names_in(&items),
                named(&[
                    (0, Kind::Interface, "Area"),
                    (0, Kind::Method, "area"),
                    (1, Kind::Impl, "Point"),
                    (2, Kind::Method, "new"),
                    (3, Kind::Function, "helper"),
                    (7, Kind::Module, "inner"),
                    (8, Kind::Function, "free"),
                ])
            );
            assert_eq!(
                items.kinds[0],
                KindSet::of(&[Kind::Interface, Kind::Method])
            );
        }

        /// A Rust code item starts on the line of its name, not on the line of
        /// its attribute or of its `pub`. Its extent goes from there to its last
        /// line, an inner extent before the one that holds it. A one-line code
        /// item has no extent; a code item with no body over more than one
        /// line has one.
        #[test]
        fn rust_code_items_start_on_their_name_and_end_on_their_last_line() {
            let items = parsed(
                "a.rs",
                "\
    #[derive(Debug)]
    pub(crate)
    struct Point {
        x: u32,
    }
    impl Point {
        fn new() -> Self {
            Point { x: 0 }
        }
        fn zero() {}
    }
    const LIMITS: [u32; 2] = [
        1, 2,
    ];
    ",
            );
            assert_eq!(
                names_in(&items),
                named(&[
                    (2, Kind::Struct, "Point"),
                    (5, Kind::Impl, "Point"),
                    (6, Kind::Method, "new"),
                    (9, Kind::Method, "zero"),
                    (11, Kind::Constant, "LIMITS"),
                ])
            );
            assert!(items.kinds[0].is_empty() && items.kinds[1].is_empty());
            let extents: Vec<_> = items
                .extents
                .iter()
                .map(|extent| (extent.start, extent.end))
                .collect();
            assert_eq!(extents, vec![(2, 4), (6, 8), (5, 10), (11, 13)]);
            assert!(items.keeps_end_lines);
        }

        /// A file over 10 MiB keeps the syntect scan. The two scans differ on a
        /// `const fn`: syntect makes it a constant too. The long comment that
        /// takes the file over the limit is a line syntect does not read.
        #[test]
        fn a_rust_file_over_ten_mib_keeps_the_syntect_scan() {
            let pad = crate::views::read::MAX_PREVIEW_BYTES as usize;
            let at_limit = format!("const fn f() {{}}\n//{}\n", "x".repeat(pad - 19));
            let over = format!("const fn f() {{}}\n//{}\n", "x".repeat(pad - 18));
            assert_eq!(at_limit.len() as u64, crate::views::read::MAX_PREVIEW_BYTES);
            assert_eq!(
                parsed("a.rs", &at_limit).kinds[0],
                KindSet::of(&[Kind::Function])
            );
            assert_eq!(
                parsed("a.rs", &over).kinds[0],
                KindSet::of(&[Kind::Function, Kind::Constant])
            );
        }

        /// A line over 10,000 bytes, line end not counted, starts no code
        /// item, as no line over it is coloured: none in the kinds or the
        /// names, and no extent.
        #[test]
        fn a_rust_line_over_ten_thousand_bytes_starts_no_code_item() {
            let padded =
                |code: &str, len: usize| format!("{code} //{}", "x".repeat(len - code.len() - 3));
            let text = format!(
                "{}\n{}\n}}\nfn short() {{}}\n",
                padded("fn at_limit() {}", MAX_LINE_BYTES),
                padded("fn long() {", MAX_LINE_BYTES + 1),
            );
            let items = parsed("a.rs", &text);
            assert_eq!(
                names_in(&items),
                named(&[
                    (0, Kind::Function, "at_limit"),
                    (3, Kind::Function, "short")
                ])
            );
            assert!(items.kinds[1].is_empty());
            assert_eq!(items.extents, Vec::new());
        }

        /// A Rust file with a syntax error keeps the code items of its tree
        /// (decision 7 of #757): tree-sitter recovers past the error, and the
        /// syntect scan is not a fallback.
        #[test]
        fn a_rust_syntax_error_keeps_the_tree_sitter_items() {
            let items = parsed(
                "a.rs",
                "const fn first() {}\nfn broken( {\nstruct After {}\n",
            );
            assert_eq!(items.kinds[0], KindSet::of(&[Kind::Function]));
            assert!(names_in(&items).contains(&(2, Kind::Struct, "After".to_owned())));
        }

        /// Each C code item has the kind #757 gives it. A function-like
        /// `#define` is only a macro, and a prototype with no body is no code
        /// item, `extern` or not (#774). `typedef struct named {…} Named;`
        /// gives a struct and a type; a struct with no body gives neither.
        #[test]
        fn c_code_items_have_their_kinds_and_names() {
            let items = parsed(
                "a.c",
                "\
#define LIMIT 10
#define MAX(a, b) ((a) > (b) ? (a) : (b))
struct point { int x; };
union bits { int word; };
enum shape { DOT };
typedef struct named { int x; } Named;
typedef int (*handler)(int);
typedef struct point point_t;
extern int proto(void);
int count(void);
int main(void) { struct point p; return 0; }
",
            );
            assert_eq!(
                names_in(&items),
                named(&[
                    (0, Kind::Macro, "LIMIT"),
                    (1, Kind::Macro, "MAX"),
                    (2, Kind::Struct, "point"),
                    (3, Kind::Struct, "bits"),
                    (4, Kind::Enum, "shape"),
                    (5, Kind::Struct, "named"),
                    (5, Kind::Type, "Named"),
                    (6, Kind::Type, "handler"),
                    (7, Kind::Type, "point_t"),
                    (10, Kind::Function, "main"),
                ])
            );
            assert_eq!(items.kinds[1], KindSet::of(&[Kind::Macro]));
            assert!(items.kinds[8].is_empty() && items.kinds[9].is_empty());
        }

        /// A C function starts on the row of its name, not on the row of a
        /// GNU-style return type (decision 6 of #757). A `#define` ends on
        /// its last continuation line, though its node takes the newline
        /// after it.
        #[test]
        fn c_code_items_start_on_their_name_and_end_on_their_last_line() {
            let items = parsed(
                "a.c",
                "\
static int
gnu_style(int a)
{
    return a;
}
#define SWAP(a, b) \\
    do { int t = a; a = b; b = t; } while (0)
#define ONE 1
struct point {
    int x;
};
",
            );
            assert_eq!(
                names_in(&items),
                named(&[
                    (1, Kind::Function, "gnu_style"),
                    (5, Kind::Macro, "SWAP"),
                    (7, Kind::Macro, "ONE"),
                    (8, Kind::Struct, "point"),
                ])
            );
            assert!(items.kinds[0].is_empty());
            let extents: Vec<_> = items.extents.iter().map(|e| (e.start, e.end)).collect();
            assert_eq!(extents, vec![(1, 4), (5, 6), (8, 10)]);
        }

        /// A struct, union or enum with a body but no name is a code item
        /// with no name, from its keyword to its last row (decided
        /// 2026-12-29 for #774). `typedef struct {…} Point;` so gives two
        /// items, as the named form does: the struct and `Point`.
        #[test]
        fn a_c_struct_or_enum_with_no_name_is_a_code_item() {
            let items = parsed(
                "a.c",
                "\
typedef struct {
    int x;
} Point;
enum { RED, GREEN };
static const struct {
    int key;
} table[] = {
    { 1 },
};
struct outer {
    struct {
        int y;
    } inner;
};
union { int word; } bits;
",
            );
            assert_eq!(
                names_in(&items),
                named(&[
                    (2, Kind::Type, "Point"),
                    (6, Kind::Constant, "table"),
                    (9, Kind::Struct, "outer"),
                ])
            );
            let structs = KindSet::of(&[Kind::Struct]);
            assert_eq!(items.kinds[0], structs);
            assert_eq!(items.kinds[3], KindSet::of(&[Kind::Enum]));
            assert_eq!(items.kinds[4], structs);
            assert_eq!(items.kinds[10], structs);
            assert_eq!(items.kinds[14], structs);
            let extents: Vec<_> = items.extents.iter().map(|e| (e.start, e.end)).collect();
            assert_eq!(extents, vec![(0, 2), (4, 6), (6, 8), (10, 12), (9, 13)]);
        }

        /// A `const` with a value at file level is a constant, one for each
        /// name it gives (decision 10 of #757). A `const` in a function is
        /// local, and an `extern` one with no value is a declaration only.
        #[test]
        fn a_c_constant_is_at_file_level_and_has_a_value() {
            let items = parsed(
                "a.c",
                "\
static const int LIMIT = 10;
const int A = 1, B = 2;
const char *const NAMES[] = {
    \"a\",
};
static volatile int ticks = 0;
extern const int SHARED;
const char *label(void);
int main(void) {
    const int local = 1;
    return local;
}
",
            );
            assert_eq!(
                names_in(&items),
                named(&[
                    (0, Kind::Constant, "LIMIT"),
                    (1, Kind::Constant, "A"),
                    (1, Kind::Constant, "B"),
                    (2, Kind::Constant, "NAMES"),
                    (8, Kind::Function, "main"),
                ])
            );
            let extents: Vec<_> = items.extents.iter().map(|e| (e.start, e.end)).collect();
            assert_eq!(extents, vec![(2, 4), (8, 11)]);
        }

        /// Code in an `#if 0` branch gives no code items, and code in the
        /// `#elif` or `#else` after `#if 1` gives none (decision 5 of
        /// #757). The `#elif` and `#else` after `#if 0` are live, and so
        /// are `#if (0)`, `#if FOO && 0` and `#ifdef`: only a bare `0` or
        /// `1` is read.
        #[test]
        fn c_code_in_a_dead_branch_is_no_code_item() {
            let items = parsed(
                "a.c",
                "\
#if 0
int dead_if(void) { return 0; }
#elif 1
int live_elif(void) { return 0; }
#else
int live_else(void) { return 0; }
#endif
#if 1
int live_if(void) { return 0; }
#elif X
int dead_elif(void) { return 0; }
#else
int dead_else(void) { return 0; }
#endif
#if (0)
int live_parens(void) { return 0; }
#endif
#if FOO && 0
int live_and(void) { return 0; }
#endif
#ifdef FOO
int live_ifdef(void) { return 0; }
#endif
#if 0
#if 1
int dead_inner(void) { return 0; }
#endif
#endif
",
            );
            assert_eq!(
                names_in(&items),
                named(&[
                    (3, Kind::Function, "live_elif"),
                    (5, Kind::Function, "live_else"),
                    (8, Kind::Function, "live_if"),
                    (15, Kind::Function, "live_parens"),
                    (18, Kind::Function, "live_and"),
                    (21, Kind::Function, "live_ifdef"),
                ])
            );
        }

        /// Each C++ code item has the kind #757 gives it, and starts on the
        /// row of its name, not on a `template` row. A function declared or
        /// defined in a class is a method, a constructor, a destructor and
        /// an operator too, and so is `Db::open` out of the class. A
        /// function pointer in a class is no method.
        #[test]
        fn cpp_code_items_have_their_kinds_names_and_starts() {
            let items = parsed(
                "a.cpp",
                "\
namespace store {
template <typename T>
class Db {
public:
    Db();
    ~Db();
    int open(const char *path);
    bool operator==(const Db &other) const;
    int size() const { return 0; }
    int (*callback)(int);
};
struct Point { int x; };
using Id = int;
constexpr int Limit = 4;
}
template <typename T>
Db<T>::Db()
{
}
int Db::open(const char *path) { return 0; }
int free_fn(void) { return 0; }
#if 0
int dead_cpp(void) { return 0; }
#endif
",
            );
            assert_eq!(
                names_in(&items),
                named(&[
                    (0, Kind::Module, "store"),
                    (2, Kind::Class, "Db"),
                    (4, Kind::Method, "Db"),
                    (5, Kind::Method, "~Db"),
                    (6, Kind::Method, "open"),
                    (7, Kind::Method, "operator=="),
                    (8, Kind::Method, "size"),
                    (11, Kind::Struct, "Point"),
                    (12, Kind::Type, "Id"),
                    (13, Kind::Constant, "Limit"),
                    (16, Kind::Method, "Db"),
                    (19, Kind::Method, "open"),
                    (20, Kind::Function, "free_fn"),
                ])
            );
            assert!(items.kinds[1].is_empty() && items.kinds[15].is_empty());
            assert!(items.kinds[9].is_empty());
            let extents: Vec<_> = items.extents.iter().map(|e| (e.start, e.end)).collect();
            assert_eq!(extents, vec![(2, 10), (0, 14), (16, 18)]);
        }

        /// More C++ forms of a code item. A cast operator is named
        /// `operator bool`, and a nested namespace by its last name. A
        /// constant with two qualifiers is one code item. A friend is no
        /// method, and a constant in a class is no constant.
        #[test]
        fn cpp_cast_operators_templates_and_qualifiers() {
            let items = parsed(
                "a.cpp",
                "\
namespace a::b {
constexpr const char *Name = \"x\";
}
class Wrap {
    operator bool() const;
    int &ref();
    template <typename U> int get(U u);
    friend bool same(Wrap, Wrap);
    static constexpr int N = 3;
};
Wrap::operator bool() const { return true; }
",
            );
            assert_eq!(
                names_in(&items),
                named(&[
                    (0, Kind::Module, "b"),
                    (1, Kind::Constant, "Name"),
                    (3, Kind::Class, "Wrap"),
                    (4, Kind::Method, "operator bool"),
                    (5, Kind::Method, "ref"),
                    (6, Kind::Method, "get"),
                    (10, Kind::Method, "operator bool"),
                ])
            );
        }

        /// A C++ class with a body but no name is a code item with no name,
        /// as a C struct is, and a function in it is a method.
        #[test]
        fn a_cpp_class_with_no_name_is_a_code_item() {
            let items = parsed(
                "a.cpp",
                "\
class {
public:
    int get() { return 1; }
} single;
",
            );
            assert_eq!(names_in(&items), named(&[(2, Kind::Method, "get")]));
            assert_eq!(items.kinds[0], KindSet::of(&[Kind::Class]));
            let extents: Vec<_> = items.extents.iter().map(|e| (e.start, e.end)).collect();
            assert_eq!(extents, vec![(0, 3)]);
        }

        /// A `.h` file gets the tree of the grammar #768 chooses for it: a
        /// C++ header the C++ tree, a C header the C tree. An Objective-C
        /// header keeps the syntect scan, which makes a function-like
        /// `#define` a function.
        #[test]
        fn a_header_gets_the_tree_of_its_grammar() {
            let cpp = parsed(
                "include/db.h",
                "\
#pragma once
namespace store {
class Db {
 public:
  int open(const char *path);
};
int count();
}
",
            );
            assert_eq!(
                names_in(&cpp),
                named(&[
                    (1, Kind::Module, "store"),
                    (2, Kind::Class, "Db"),
                    (4, Kind::Method, "open"),
                ])
            );
            let max = "#define MAX(a, b) ((a) > (b) ? (a) : (b))\n";
            let c = parsed("include/api.h", &format!("{max}int api_open(void);\n"));
            assert_eq!(names_in(&c), named(&[(0, Kind::Macro, "MAX")]));
            let objective_c = parsed(
                "include/shape.h",
                &format!("{max}@interface Shape : NSObject\n@end\n"),
            );
            assert_eq!(
                names_in(&objective_c)[0],
                (0, Kind::Function, "MAX".to_owned())
            );
        }

        /// A Python `def` or `async def` is a function, and a method in a
        /// class. A `def` in a `def` stays a function. An assignment at
        /// module level is a constant, and a named lambda a function. A code
        /// item starts on the line of its `def` or `class`, not on the line
        /// of a decorator.
        #[test]
        fn python_code_items_have_their_kinds_names_and_starts() {
            let items = parsed(
                "a.py",
                "\
LIMIT = 10
square = lambda x: x * x
def free():
    def helper():
        pass
async def fetch():
    pass
@dataclass
class Point:
    @property
    def x(self):
        pass
    async def load(self):
        pass
",
            );
            assert_eq!(
                names_in(&items),
                named(&[
                    (0, Kind::Constant, "LIMIT"),
                    (1, Kind::Function, "square"),
                    (2, Kind::Function, "free"),
                    (3, Kind::Function, "helper"),
                    (5, Kind::Function, "fetch"),
                    (8, Kind::Class, "Point"),
                    (10, Kind::Method, "x"),
                    (12, Kind::Method, "load"),
                ])
            );
            assert_eq!(items.kinds[1], KindSet::of(&[Kind::Function]));
            assert!(items.kinds[7].is_empty() && items.kinds[9].is_empty());
        }

        /// Only an assignment to one name at module level, with a value, is a
        /// Python constant: not one in a class, a `def` or an `if` block. A
        /// named lambda is a code item at each level, as a `def` there is: a
        /// method in a class, a function in a `def`.
        #[test]
        fn a_python_constant_is_at_module_level_and_a_lambda_at_each() {
            let items = parsed(
                "a.py",
                "\
import os
NAMES: list[str] = [\"a\"]
a, b = 1, 2
os.environ[\"X\"] = \"1\"
total: int
x = y = 3
class Shape:
    sides = 4
    area = lambda self: 0
def make():
    scale = 2
    double = lambda v: v * scale
    return double
if __name__ == \"__main__\":
    DEBUG = True
",
            );
            assert_eq!(
                names_in(&items),
                named(&[
                    (1, Kind::Constant, "NAMES"),
                    (5, Kind::Constant, "x"),
                    (6, Kind::Class, "Shape"),
                    (8, Kind::Method, "area"),
                    (9, Kind::Function, "make"),
                    (11, Kind::Function, "double"),
                ])
            );
            for row in [2, 3, 4, 7, 10, 14] {
                assert!(items.kinds[row].is_empty(), "row {row}");
            }
        }

        /// A Python extent goes from the line of its `def`, `class` or name to
        /// its last line, from the tree: a string at column 0 in a `def` does
        /// not end it. Python has no line that closes a code item, so a code
        /// filter keeps no end line (#612).
        #[test]
        fn python_extents_come_from_the_tree_and_keep_no_end_lines() {
            let items = parsed(
                "a.py",
                "\
class Point:
    def x(self):
        return 1

    def y(self):
        return 2
def free(): pass
def usage():
    return \"\"\"
usage: a.py
\"\"\"
LIMITS = [
    1,
]
",
            );
            let extents: Vec<_> = items.extents.iter().map(|e| (e.start, e.end)).collect();
            assert_eq!(extents, vec![(1, 2), (4, 5), (0, 5), (7, 10), (11, 13)]);
            assert!(!items.keeps_end_lines);
        }

        /// A Go `package` is a module, a `func` a function, and one with a
        /// receiver a method, as is a method of an interface. A `struct` or
        /// `interface` type has only that kind; any other type, or an alias,
        /// is a type, also in a `type (…)` block. A `var`, and the function
        /// literal it holds, is no code item.
        #[test]
        fn go_code_items_have_their_kinds_and_names() {
            let items = parsed(
                "a.go",
                "\
package store

import \"fmt\"

func Open(path string) error { return nil }
func (d *Db) Close() error { return nil }
func Map[T any](xs []T) []T { return xs }
type Db struct {
	path string
}
type Shape interface {
	Area() float64
}
type ID int
type Alias = string
type (
	Pair struct{ a, b int }
	Name string
)
var cache = map[string]int{}
var handler = func() {}
",
            );
            assert_eq!(
                names_in(&items),
                named(&[
                    (0, Kind::Module, "store"),
                    (4, Kind::Function, "Open"),
                    (5, Kind::Method, "Close"),
                    (6, Kind::Function, "Map"),
                    (7, Kind::Struct, "Db"),
                    (10, Kind::Interface, "Shape"),
                    (11, Kind::Method, "Area"),
                    (13, Kind::Type, "ID"),
                    (14, Kind::Type, "Alias"),
                    (16, Kind::Struct, "Pair"),
                    (17, Kind::Type, "Name"),
                ])
            );
            assert_eq!(items.kinds[7], KindSet::of(&[Kind::Struct]));
            assert_eq!(items.kinds[10], KindSet::of(&[Kind::Interface]));
            assert!(items.kinds[19].is_empty() && items.kinds[20].is_empty());
        }

        /// Each Go constant is a code item with its name, on its own line:
        /// one in a `const (…)` block too, and each name of `C, D = 5, 6`.
        /// The line of `const (` starts none. A constant in a `func` is one
        /// too, as the syntect scan finds it.
        #[test]
        fn each_go_constant_is_a_code_item() {
            let items = parsed(
                "a.go",
                "\
package store

const Limit = 10
const (
	Small = iota
	Large
	C, D = 5, 6
)
func run() {
	const local = 1
}
",
            );
            assert_eq!(
                names_in(&items),
                named(&[
                    (0, Kind::Module, "store"),
                    (2, Kind::Constant, "Limit"),
                    (4, Kind::Constant, "Small"),
                    (5, Kind::Constant, "Large"),
                    (6, Kind::Constant, "C"),
                    (6, Kind::Constant, "D"),
                    (8, Kind::Function, "run"),
                    (9, Kind::Constant, "local"),
                ])
            );
            assert!(items.kinds[3].is_empty());
        }

        /// A Go code item starts on the line of its name, not on the line of
        /// its doc comment, and its extent goes to its last line: the closing
        /// brace, which a code filter keeps, or the end of a raw string. A
        /// one-line code item has no extent.
        #[test]
        fn go_code_items_end_on_their_last_line() {
            let items = parsed(
                "a.go",
                "\
package store

type Db struct {
	path string
}
// Close closes the store.
func (d *Db) Close() error {
	return nil
}
const usage = `
usage: a.go
`
type Shape interface {
	Area() float64
}
func one() {}
",
            );
            assert_eq!(
                names_in(&items),
                named(&[
                    (0, Kind::Module, "store"),
                    (2, Kind::Struct, "Db"),
                    (6, Kind::Method, "Close"),
                    (9, Kind::Constant, "usage"),
                    (12, Kind::Interface, "Shape"),
                    (13, Kind::Method, "Area"),
                    (15, Kind::Function, "one"),
                ])
            );
            assert!(items.kinds[5].is_empty());
            let extents: Vec<_> = items.extents.iter().map(|e| (e.start, e.end)).collect();
            assert_eq!(extents, vec![(2, 4), (6, 8), (9, 11), (12, 14)]);
            assert!(items.keeps_end_lines);
        }

        /// A Java `package` is a module named by its last part. A class or a
        /// record is a class, an interface or an annotation type an
        /// interface, and an enum an enum: each only that kind. Each method
        /// and constructor is a method, one with no body too, and one in an
        /// anonymous class, which is no code item. A `static final` field
        /// is a constant, as each field of an interface is, one for each
        /// name. An enum constant is no code item. A code item starts on the
        /// line of its name, not on the line of an annotation.
        #[test]
        fn java_code_items_have_their_kinds_names_and_starts() {
            let items = parsed(
                "Store.java",
                "\
package com.example.store;

import java.util.List;

@Deprecated
public class Store<T> extends Base implements Runnable {
    public static final int MAX = 1, MIN = 0;
    private final String name;
    static final Gson GSON =
        new Gson();

    @Override
    public Store(String name) {
        this.name = name;
    }

    public <R> R apply(T t) {
        Runnable r = new Runnable() {
            public void run() {}
        };
        return null;
    }

    interface Listener {
        int LIMIT = 5;
        void call();
    }

    enum Color {
        RED, GREEN;
        int code() { return 1; }
    }

    record Point(int x, int y) {
        Point {
            assert x > 0;
        }
    }

    public @interface Marker {
        String value() default \"\";
    }
}
",
            );
            assert_eq!(
                names_in(&items),
                named(&[
                    (0, Kind::Module, "store"),
                    (5, Kind::Class, "Store"),
                    (6, Kind::Constant, "MAX"),
                    (6, Kind::Constant, "MIN"),
                    (8, Kind::Constant, "GSON"),
                    (12, Kind::Method, "Store"),
                    (16, Kind::Method, "apply"),
                    (18, Kind::Method, "run"),
                    (23, Kind::Interface, "Listener"),
                    (24, Kind::Constant, "LIMIT"),
                    (25, Kind::Method, "call"),
                    (28, Kind::Enum, "Color"),
                    (30, Kind::Method, "code"),
                    (33, Kind::Class, "Point"),
                    (34, Kind::Method, "Point"),
                    (39, Kind::Interface, "Marker"),
                    (40, Kind::Method, "value"),
                ])
            );
            assert_eq!(items.kinds[23], KindSet::of(&[Kind::Interface]));
            assert_eq!(items.kinds[28], KindSet::of(&[Kind::Enum]));
            assert_eq!(items.kinds[39], KindSet::of(&[Kind::Interface]));
            for row in [4, 7, 11, 17, 29] {
                assert!(items.kinds[row].is_empty(), "row {row}");
            }
        }

        /// The module of a `module-info.java` file is a module, named by its
        /// last part as a package is.
        #[test]
        fn a_java_module_declaration_is_a_module() {
            let items = parsed(
                "module-info.java",
                "@Deprecated\nmodule com.example.store {\n  requires java.sql;\n}\n",
            );
            assert_eq!(names_in(&items), named(&[(1, Kind::Module, "store")]));
            let extents: Vec<_> = items.extents.iter().map(|e| (e.start, e.end)).collect();
            assert_eq!(extents, vec![(1, 3)]);
        }

        /// A Java extent goes from the line of its name to its last line:
        /// the closing brace, which a code filter keeps, or the `;` of a
        /// field over two lines. A one-line code item has no extent.
        #[test]
        fn java_code_items_end_on_their_last_line() {
            let items = parsed(
                "Store.java",
                "\
/** A store. */
@Deprecated
class Store {
    static final Gson GSON =
        new Gson();

    @Override
    void close() {
        open = false;
    }
    void one() {}
}
",
            );
            let extents: Vec<_> = items.extents.iter().map(|e| (e.start, e.end)).collect();
            assert_eq!(extents, vec![(3, 4), (7, 9), (2, 11)]);
            assert!(items.keeps_end_lines);
        }

        /// A JavaScript function, and an arrow or function value with a name,
        /// is a function at each level: in a `const`, `let` or `var`, an
        /// assignment to a name or a member, or a key of an object. A named
        /// function passed as an argument is one too. In a class, each is a
        /// method, a field with a function value too, also in an anonymous
        /// class, which is no code item. A `const` at file level with one
        /// name and a value that is no function is a constant; a local one,
        /// or a destructure, is not. A default export with no name is an
        /// unnamed code item.
        #[test]
        fn javascript_code_items_have_their_kinds_and_names() {
            let items = parsed(
                "a.js",
                "\
const MAX = 10;
export const VERSION = \"1\";
const { a, b } = require(\"x\");
let state = 0;
const add = (x, y) => x + y;
export const sub = function (x) { return x; };
var old = function named() {};
function* gen() {}
async function load() {
  const local = 1;
  const inner = () => {};
}
export default function () {}
class Shape extends Base {
  #count = 0;
  static create() {}
  get area() { return 1; }
  #handle = () => {};
  constructor() { super(); }
}
module.exports.parse = function parse() {};
obj.run = async () => {};
done = () => {};
const api = {
  get: (u) => u,
  post: function () {},
  put() {},
  \"del\": () => {},
};
app.use(function logger() {});
window.X = class extends Y { go() {} };
",
            );
            assert_eq!(
                names_in(&items),
                named(&[
                    (0, Kind::Constant, "MAX"),
                    (1, Kind::Constant, "VERSION"),
                    (4, Kind::Function, "add"),
                    (5, Kind::Function, "sub"),
                    (6, Kind::Function, "old"),
                    (7, Kind::Function, "gen"),
                    (8, Kind::Function, "load"),
                    (10, Kind::Function, "inner"),
                    (13, Kind::Class, "Shape"),
                    (15, Kind::Method, "create"),
                    (16, Kind::Method, "area"),
                    (17, Kind::Method, "#handle"),
                    (18, Kind::Method, "constructor"),
                    (20, Kind::Function, "parse"),
                    (21, Kind::Function, "run"),
                    (22, Kind::Function, "done"),
                    (23, Kind::Constant, "api"),
                    (24, Kind::Function, "get"),
                    (25, Kind::Function, "post"),
                    (26, Kind::Function, "put"),
                    (27, Kind::Function, "del"),
                    (29, Kind::Function, "logger"),
                    (30, Kind::Method, "go"),
                ])
            );
            assert_eq!(items.kinds[4], KindSet::of(&[Kind::Function]));
            assert_eq!(items.kinds[12], KindSet::of(&[Kind::Function]));
            assert_eq!(items.kinds[30], KindSet::of(&[Kind::Method]));
            for row in [2, 3, 9, 14] {
                assert!(items.kinds[row].is_empty(), "row {row}");
            }
        }

        /// A JavaScript function or class value with a name of its own is a
        /// code item where no pattern above names it: returned, in an array,
        /// in an expression, or assigned to an index. As the value of a named
        /// function it is only that function, but a class in a constant is
        /// a class and the constant stays.
        #[test]
        fn a_javascript_value_with_its_own_name_is_a_code_item() {
            let items = parsed(
                "a.js",
                "\
function make() {
  return function wrap() {};
}
const steps = [
  function first() {},
];
export default ok && function adapter() {};
validators[type] = function validator() {};
const req = new (class Mock extends Base {});
var old = function named() {};
const Shape = class Inner {};
",
            );
            assert_eq!(
                names_in(&items),
                named(&[
                    (0, Kind::Function, "make"),
                    (1, Kind::Function, "wrap"),
                    (3, Kind::Constant, "steps"),
                    (4, Kind::Function, "first"),
                    (6, Kind::Function, "adapter"),
                    (7, Kind::Function, "validator"),
                    (8, Kind::Constant, "req"),
                    (8, Kind::Class, "Mock"),
                    (9, Kind::Function, "old"),
                    (10, Kind::Constant, "Shape"),
                    (10, Kind::Class, "Inner"),
                ])
            );
        }

        /// A JavaScript code item starts on the line of its name, not on the
        /// line of a doc comment or a decorator, and its extent goes to its
        /// last line, the closing brace, which a code filter keeps.
        #[test]
        fn javascript_code_items_end_on_their_last_line() {
            let items = parsed(
                "a.js",
                "\
/** Adds. */
export function add(a, b) {
  return a + b;
}
const handlers = {
  open() {
    return 1;
  },
};
class Shape {
  @bound
  area() {
    return 0;
  }
}
",
            );
            assert_eq!(
                names_in(&items),
                named(&[
                    (1, Kind::Function, "add"),
                    (4, Kind::Constant, "handlers"),
                    (5, Kind::Function, "open"),
                    (9, Kind::Class, "Shape"),
                    (11, Kind::Method, "area"),
                ])
            );
            let extents: Vec<_> = items.extents.iter().map(|e| (e.start, e.end)).collect();
            assert_eq!(extents, vec![(1, 3), (5, 7), (4, 8), (11, 13), (9, 14)]);
            assert!(items.keeps_end_lines);
        }

        /// A script that starts with `#!/usr/bin/env bun` gets the plain
        /// JavaScript grammar of syntect, not JavaScript (Babel), and the
        /// same code items from the tree.
        #[test]
        fn a_bun_script_gets_the_javascript_tree() {
            let items = parsed(
                "serve",
                "#!/usr/bin/env bun\nconst add = (x, y) => x + y;\n",
            );
            assert_eq!(names_in(&items), named(&[(1, Kind::Function, "add")]));
            assert_eq!(items.kinds[1], KindSet::of(&[Kind::Function]));
        }

        /// TypeScript has each JavaScript code item, and its own: an
        /// interface, a `type`, an `enum` and a namespace or module, each
        /// only that kind. `namespace A.B` is named `B`, and `declare module
        /// "store"` is named `store`; `declare global` is no code item. A
        /// method with no body in an interface or a class is a method, but
        /// an overload or a `declare` of a function is no code item, and
        /// neither is a method of a type literal. A `const` with a value in
        /// a namespace is a constant, and a `declare const` is not.
        #[test]
        fn typescript_code_items_have_their_kinds_and_names() {
            let items = parsed(
                "a.ts",
                "\
import { z } from \"zod\";
export interface Shape extends Base {
  area(): number;
  name: string;
  new (x: number): Shape;
}
type ID = string | number;
export type Pair<T> = [T, T];
enum Color { Red, Green }
export const enum Dir { Up }
const LIMIT: number = 10;
declare const VERSION: string;
function parse(a: string): number;
function parse(a: number): number;
function parse(a: any): number { return 0; }
declare function log(msg: string): void;
export const make = <T,>(x: T): T => x;
namespace App.Models {
  export const MAX = 5;
  const local = 1;
  export function load() {}
}
declare module \"store\" {
  export function open(): void;
}
declare global {
  interface Window { app: App }
}
module Legacy {}
@Component({})
export abstract class View<T> implements Shape {
  static readonly KIND = \"view\";
  private count = 0;
  abstract area(): number;
  render(): void;
  render(x?: number): void {}
  handle = (e: Event): void => {};
  get size(): number { return 1; }
  constructor(private readonly id: ID) {}
}
type Handler = { on(e: Event): void };
export default function () {}
",
            );
            assert_eq!(
                names_in(&items),
                named(&[
                    (1, Kind::Interface, "Shape"),
                    (2, Kind::Method, "area"),
                    (6, Kind::Type, "ID"),
                    (7, Kind::Type, "Pair"),
                    (8, Kind::Enum, "Color"),
                    (9, Kind::Enum, "Dir"),
                    (10, Kind::Constant, "LIMIT"),
                    (14, Kind::Function, "parse"),
                    (16, Kind::Function, "make"),
                    (17, Kind::Module, "Models"),
                    (18, Kind::Constant, "MAX"),
                    (19, Kind::Constant, "local"),
                    (20, Kind::Function, "load"),
                    (22, Kind::Module, "store"),
                    (26, Kind::Interface, "Window"),
                    (28, Kind::Module, "Legacy"),
                    (30, Kind::Class, "View"),
                    (33, Kind::Method, "area"),
                    (34, Kind::Method, "render"),
                    (35, Kind::Method, "render"),
                    (36, Kind::Method, "handle"),
                    (37, Kind::Method, "size"),
                    (38, Kind::Method, "constructor"),
                    (40, Kind::Type, "Handler"),
                ])
            );
            assert_eq!(items.kinds[1], KindSet::of(&[Kind::Interface]));
            assert_eq!(items.kinds[8], KindSet::of(&[Kind::Enum]));
            assert_eq!(items.kinds[16], KindSet::of(&[Kind::Function]));
            assert_eq!(items.kinds[17], KindSet::of(&[Kind::Module]));
            assert_eq!(items.kinds[41], KindSet::of(&[Kind::Function]));
            for row in [3, 4, 11, 12, 13, 15, 23, 25, 29, 31, 32] {
                assert!(items.kinds[row].is_empty(), "row {row}");
            }
            let extents: Vec<_> = items.extents.iter().map(|e| (e.start, e.end)).collect();
            assert_eq!(extents, vec![(1, 5), (17, 21), (22, 24), (30, 39)]);
            assert!(items.keeps_end_lines);
        }

        /// A property of an interface with a function type is a method, as a
        /// method signature is. In a type literal or a class it is no code
        /// item: there a method needs a signature or a function value.
        #[test]
        fn a_typescript_interface_property_of_a_function_type_is_a_method() {
            let items = parsed(
                "a.ts",
                "\
interface Scenario {
  label: string;
  run: (i: number) => void;
  readonly done?: () => boolean;
}
type Graph = { count: () => number };
class Job {
  cb: () => void;
}
",
            );
            assert_eq!(
                names_in(&items),
                named(&[
                    (0, Kind::Interface, "Scenario"),
                    (2, Kind::Method, "run"),
                    (3, Kind::Method, "done"),
                    (5, Kind::Type, "Graph"),
                    (6, Kind::Class, "Job"),
                ])
            );
        }

        /// A `.tsx` file gets the TSX tree, which reads JSX in TypeScript:
        /// a component in a `const` is a function, and its extent goes to
        /// its last line.
        #[test]
        fn tsx_code_items_have_their_kinds_and_end_lines() {
            let items = parsed(
                "a.tsx",
                "\
import React from \"react\";
interface Props {
  title: string;
}
export const Card = ({ title }: Props) => (
  <div className=\"card\">{title}</div>
);
export function List<T>({ items }: { items: T[] }) {
  const render = (item: T) => <li>{String(item)}</li>;
  return <ul>{items.map(render)}</ul>;
}
export default class App extends React.Component<Props> {
  state = { open: false };
  toggle = () => this.setState({ open: true });
  render() {
    return <Card title=\"x\" />;
  }
}
",
            );
            assert_eq!(
                names_in(&items),
                named(&[
                    (1, Kind::Interface, "Props"),
                    (4, Kind::Function, "Card"),
                    (7, Kind::Function, "List"),
                    (8, Kind::Function, "render"),
                    (11, Kind::Class, "App"),
                    (13, Kind::Method, "toggle"),
                    (14, Kind::Method, "render"),
                ])
            );
            assert_eq!(items.kinds[4], KindSet::of(&[Kind::Function]));
            assert!(items.kinds[12].is_empty());
            let extents: Vec<_> = items.extents.iter().map(|e| (e.start, e.end)).collect();
            assert_eq!(extents, vec![(1, 3), (4, 6), (7, 10), (14, 16), (11, 17)]);
            assert!(items.keeps_end_lines);
        }

        /// A Swift class or actor is a class, a struct a struct, an enum an
        /// enum, a protocol an interface, an extension an impl named by its
        /// type, and a typealias a type: each only that kind. A func is a
        /// function, and a method in a type.
        #[test]
        fn swift_code_items_have_their_kinds_and_names() {
            let items = parsed(
                "Store.swift",
                "\
import Foundation

@MainActor
final class Store {
    func open() {}
}
struct Point {}
enum Shape { case dot }
actor Counter {}
protocol Drawable {}
extension Point: Drawable {}
typealias Pair = (Int, Int)
func main() {}
",
            );
            assert_eq!(
                names_in(&items),
                named(&[
                    (3, Kind::Class, "Store"),
                    (4, Kind::Method, "open"),
                    (6, Kind::Struct, "Point"),
                    (7, Kind::Enum, "Shape"),
                    (8, Kind::Class, "Counter"),
                    (9, Kind::Interface, "Drawable"),
                    (10, Kind::Impl, "Point"),
                    (11, Kind::Type, "Pair"),
                    (12, Kind::Function, "main"),
                ])
            );
            assert_eq!(items.kinds[3], KindSet::of(&[Kind::Class]));
            assert_eq!(items.kinds[10], KindSet::of(&[Kind::Impl]));
            assert!(items.kinds[2].is_empty());
        }

        /// A Swift init, deinit and subscript are methods named by their
        /// keyword, also in a protocol, where each signature with no body is
        /// a method too. A `class func` is a method and not a class.
        #[test]
        fn swift_initializers_subscripts_and_signatures_are_methods() {
            let items = parsed(
                "Store.swift",
                "\
class Store {
    init(name: String) {}
    deinit {}
    subscript(index: Int) -> Int { 0 }
    class func make() -> Store { Store(name: \"\") }
}
protocol Source {
    init(path: String)
    func read() -> String
    subscript(index: Int) -> Int { get }
}
",
            );
            assert_eq!(
                names_in(&items),
                named(&[
                    (0, Kind::Class, "Store"),
                    (1, Kind::Method, "init"),
                    (2, Kind::Method, "deinit"),
                    (3, Kind::Method, "subscript"),
                    (4, Kind::Method, "make"),
                    (6, Kind::Interface, "Source"),
                    (7, Kind::Method, "init"),
                    (8, Kind::Method, "read"),
                    (9, Kind::Method, "subscript"),
                ])
            );
            assert_eq!(items.kinds[4], KindSet::of(&[Kind::Method]));
        }

        /// A Swift operator func is a code item named by its operator, also
        /// a custom one, and a signature of one in a protocol. The line that
        /// declares a custom operator is no code item.
        #[test]
        fn a_swift_operator_func_is_named_by_its_operator() {
            let items = parsed(
                "Vector.swift",
                "\
infix operator <*>: MultiplicationPrecedence
struct Vector {
    static func + (a: Vector, b: Vector) -> Vector { a }
    static prefix func ! (a: Vector) -> Vector { a }
    static func == (a: Vector, b: Vector) -> Bool { true }
}
func <*> (a: Vector, b: Vector) -> Vector { a }
protocol Addable {
    static func + (a: Self, b: Self) -> Self
}
",
            );
            assert_eq!(
                names_in(&items),
                named(&[
                    (1, Kind::Struct, "Vector"),
                    (2, Kind::Method, "+"),
                    (3, Kind::Method, "!"),
                    (4, Kind::Method, "=="),
                    (6, Kind::Function, "<*>"),
                    (7, Kind::Interface, "Addable"),
                    (8, Kind::Method, "+"),
                ])
            );
            assert!(items.kinds[0].is_empty());
        }

        /// A Swift extent goes from the line of its name to its closing
        /// brace, which a code filter keeps: also for a signature over more
        /// than one line, and an init. A one-line code item has no extent.
        #[test]
        fn swift_code_items_end_on_their_closing_brace() {
            let items = parsed(
                "Store.swift",
                "\
/// A store.
@MainActor
final class Store {
    @Published var count = 0

    func open(
        path: String
    ) -> Bool {
        return true
    }
    func one() {}
    init() {
        count = 1
    }
}
",
            );
            assert_eq!(
                names_in(&items),
                named(&[
                    (2, Kind::Class, "Store"),
                    (5, Kind::Method, "open"),
                    (10, Kind::Method, "one"),
                    (11, Kind::Method, "init"),
                ])
            );
            let extents: Vec<_> = items.extents.iter().map(|e| (e.start, e.end)).collect();
            assert_eq!(extents, vec![(5, 9), (11, 13), (2, 14)]);
            assert!(items.keeps_end_lines);
        }

        /// A Swift `let` at file level is a constant for each name it gives
        /// a value, also a value that a closure call makes. A destructure, a
        /// `var`, and a `static let` in a type are no code item.
        #[test]
        fn a_swift_file_level_let_is_a_constant() {
            let items = parsed(
                "Package.swift",
                "\
import Foundation

let limit = 10
public let name = \"x\"
let typed: Int = 5
let x = 1, y = 2
let (a, b) = (1, 2)
var count = 0
let formatter: DateFormatter = {
    DateFormatter()
}()
let package = Package(
    name: \"rem\"
)
struct S {
    static let shared = S()
}
",
            );
            assert_eq!(
                names_in(&items),
                named(&[
                    (2, Kind::Constant, "limit"),
                    (3, Kind::Constant, "name"),
                    (4, Kind::Constant, "typed"),
                    (5, Kind::Constant, "x"),
                    (5, Kind::Constant, "y"),
                    (8, Kind::Constant, "formatter"),
                    (11, Kind::Constant, "package"),
                    (14, Kind::Struct, "S"),
                ])
            );
            for row in [6, 7, 15] {
                assert!(items.kinds[row].is_empty(), "row {row}");
            }
            let extents: Vec<_> = items.extents.iter().map(|e| (e.start, e.end)).collect();
            assert_eq!(extents, vec![(8, 10), (11, 13), (14, 16)]);
        }

        /// A Swift `let` or `var` with a closure value is a function at each
        /// level, and a method in a type; at file level it is not also a
        /// constant.
        #[test]
        fn a_swift_closure_with_a_name_is_a_function() {
            let items = parsed(
                "View.swift",
                "\
let paint = { (code: Int) in
    print(code)
}
struct Panel {
    let render = { 1 }
    var onTap: () -> Void = {}
    func load() {
        let done = { print(\"done\") }
    }
}
",
            );
            assert_eq!(
                names_in(&items),
                named(&[
                    (0, Kind::Function, "paint"),
                    (3, Kind::Struct, "Panel"),
                    (4, Kind::Method, "render"),
                    (5, Kind::Method, "onTap"),
                    (6, Kind::Method, "load"),
                    (7, Kind::Function, "done"),
                ])
            );
            assert_eq!(items.kinds[0], KindSet::of(&[Kind::Function]));
            let extents: Vec<_> = items.extents.iter().map(|e| (e.start, e.end)).collect();
            assert_eq!(extents, vec![(0, 2), (6, 8), (3, 9)]);
        }

        /// An extension of a qualified or a generic Swift type is named by
        /// the type's last part, without its arguments. A type in a type is
        /// its own kind, a func in a func a function, and a func in an `#if`
        /// block a code item. An `associatedtype`, a property, a computed
        /// property and an enum case are no code item: they are members.
        #[test]
        fn swift_extension_names_nested_items_and_members() {
            let items = parsed(
                "Store.swift",
                "\
protocol Store {
    associatedtype Item
    var count: Int { get }
}
extension Array where Element == Int {
    var total: Int { reduce(0, +) }
}
extension Foo.Bar {}
extension Dictionary<String, Int> {}
enum Mode {
    case on, off
    struct Inner {}
}
class Box {
    var body: some View {
        Text(\"\")
    }
    func outer() {
        func inner() {}
    }
}
#if os(macOS)
func mac() {}
#endif
",
            );
            assert_eq!(
                names_in(&items),
                named(&[
                    (0, Kind::Interface, "Store"),
                    (4, Kind::Impl, "Array"),
                    (7, Kind::Impl, "Bar"),
                    (8, Kind::Impl, "Dictionary"),
                    (9, Kind::Enum, "Mode"),
                    (11, Kind::Struct, "Inner"),
                    (13, Kind::Class, "Box"),
                    (17, Kind::Method, "outer"),
                    (18, Kind::Function, "inner"),
                    (22, Kind::Function, "mac"),
                ])
            );
            for row in [1, 2, 5, 10, 14, 21] {
                assert!(items.kinds[row].is_empty(), "row {row}");
            }
        }
    }

    /// One line can start two kinds, and a `KindSet` says both.
    #[test]
    fn kind_set_holds_more_than_one_kind() {
        let mut set = KindSet::EMPTY;
        assert!(set.is_empty());
        set.insert(Kind::Function);
        set.insert(Kind::Enum);
        assert!(set.contains(Kind::Function));
        assert!(set.contains(Kind::Enum));
        assert!(!set.contains(Kind::Class));
    }

    #[test]
    fn kinds_display_as_their_plural() {
        assert_eq!(Kind::Function.to_string(), "functions");
        assert_eq!(Kind::Class.to_string(), "classes");
    }

    fn rust(theme: Theme, text: &str) -> (Highlighter, Lines) {
        let lines = lines(text);
        let highlighter = Highlighter::for_file(theme, Path::new("main.rs"), &lines)
            .expect("Rust is a bundled grammar");
        (highlighter, lines)
    }

    #[test]
    fn the_default_theme_is_bundled() {
        assert!(bundled_names().any(|name| name == DEFAULT_THEME));
        assert!(matches!(Theme::builtin(), Theme::On(_)));
    }

    #[test]
    fn none_and_off_turn_colouring_off_in_any_case() {
        for spec in ["none", "NONE", "off", "Off"] {
            assert_eq!(spec.parse::<Theme>().unwrap(), Theme::Off, "{spec}");
        }
    }

    #[test]
    fn a_bundled_name_is_matched_case_insensitively() {
        let theme: Theme = "dracula".parse().unwrap();
        assert_eq!(theme.name(), Some("Dracula"));
        assert_eq!(theme, "Dracula".parse().unwrap());
    }

    #[test]
    fn an_unknown_spelling_lists_the_bundled_themes() {
        let err = "no-such-theme".parse::<Theme>().unwrap_err();
        let message = err.to_string();
        assert!(message.contains("\"no-such-theme\""), "{message}");
        assert!(message.contains("Dracula"), "{message}");
        assert!(message.contains("\"none\""), "{message}");
    }

    #[test]
    fn a_tmtheme_file_is_loaded_by_path() {
        let dir = Path::new("target/test-themes");
        std::fs::create_dir_all(dir).unwrap();
        let path = dir.join("loaded-by-path.tmTheme");
        std::fs::write(
            &path,
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>name</key><string>Test Theme</string>
  <key>settings</key>
  <array>
    <dict><key>settings</key><dict>
      <key>foreground</key><string>#00000001</string>
    </dict></dict>
    <dict>
      <key>scope</key><string>storage, keyword</string>
      <key>settings</key><dict><key>foreground</key><string>#FF0000</string></dict>
    </dict>
  </array>
</dict>
</plist>
"#,
        )
        .unwrap();
        let theme: Theme = path.to_str().unwrap().parse().unwrap();
        assert_eq!(theme.name(), Some("Test Theme"));

        let (mut highlighter, lines) = {
            let lines = lines("fn main() {}");
            let highlighter = Highlighter::for_file(theme, Path::new("x.rs"), &lines).unwrap();
            (highlighter, lines)
        };
        assert!(highlighter.ensure(&lines, 0, &mut 10));
        let spans = highlighter.spans(0);
        assert_eq!(
            spans,
            [Span {
                start: 0,
                end: 2,
                style: Style::default().fg(Color::Rgb(255, 0, 0)),
            }],
            "only `fn` is storage, and the file's default foreground is the terminal's"
        );
    }

    #[test]
    fn a_file_that_is_not_a_theme_is_reported_with_its_path() {
        let dir = Path::new("target/test-themes");
        std::fs::create_dir_all(dir).unwrap();
        let path = dir.join("not-a-theme.tmTheme");
        std::fs::write(&path, "this is not a plist").unwrap();
        let err = path.to_str().unwrap().parse::<Theme>().unwrap_err();
        assert!(matches!(err, ThemeError::Unreadable { .. }), "{err}");
        assert!(err.to_string().contains("not-a-theme.tmTheme"), "{err}");
    }

    #[test]
    fn terminal_palette_slots_decode_to_named_colours() {
        let slot = |r| SynColor {
            r,
            g: 0,
            b: 0,
            a: 0,
        };
        assert_eq!(colour(slot(1)), Some(Color::Red));
        assert_eq!(colour(slot(9)), Some(Color::LightRed));
        assert_eq!(colour(slot(15)), Some(Color::White));
        assert_eq!(colour(slot(208)), Some(Color::Indexed(208)));
        assert_eq!(
            colour(SynColor {
                r: 0,
                g: 0,
                b: 0,
                a: 1
            }),
            None,
            "alpha 1 is the terminal's default colour"
        );
        assert_eq!(
            colour(SynColor {
                r: 1,
                g: 2,
                b: 3,
                a: 255
            }),
            Some(Color::Rgb(1, 2, 3))
        );
    }

    #[test]
    fn a_theme_off_or_an_unknown_file_yields_no_highlighter() {
        let lines = lines("fn main() {}");
        assert!(Highlighter::for_file(Theme::Off, Path::new("main.rs"), &lines).is_none());
        let theme = Theme::builtin();
        assert!(Highlighter::for_file(theme, Path::new("notes.txt"), &lines).is_none());
        assert!(Highlighter::for_file(theme, Path::new("data.xyz123"), &lines).is_none());
    }

    #[test]
    fn a_grammar_is_found_by_mime_type_and_plain_text_has_none() {
        let theme = Theme::builtin();
        let lines = lines("{}");
        let name = |mime: &str| {
            Highlighter::for_mime(theme, mime, &lines).map(|h| h.syntax_name().to_string())
        };
        assert_eq!(name("application/json").as_deref(), Some("JSON"));
        assert_eq!(
            name("Application/JSON; charset=utf-8").as_deref(),
            Some("JSON")
        );
        assert_eq!(name("application/ld+json").as_deref(), Some("JSON"));
        assert_eq!(name("text/x-yaml").as_deref(), Some("YAML"));
        assert_eq!(name("text/markdown").as_deref(), Some("Markdown"));
        assert_eq!(name("text/plain"), None);
        assert_eq!(name("application/x-no-such-type"), None);
        assert_eq!(name("nonsense"), None);
    }

    #[test]
    fn a_grammar_is_found_by_extension_by_file_name_and_by_shebang() {
        let theme = Theme::builtin();
        let name = |path: &str, first: &str| {
            Highlighter::for_file(theme, Path::new(path), &lines(first))
                .map(|highlighter| highlighter.syntax_name().to_string())
        };
        assert_eq!(name("src/lib.rs", "use std;").as_deref(), Some("Rust"));
        assert_eq!(name("Cargo.toml", "[package]").as_deref(), Some("TOML"));
        assert_eq!(
            name("App.swift", "import Foundation").as_deref(),
            Some("Swift")
        );
        assert_eq!(name("Makefile", "all:").as_deref(), Some("Makefile"));
        assert_eq!(name("Dockerfile", "FROM x").as_deref(), Some("Dockerfile"));
        assert!(name(".zshrc", "export X=1").is_some());
        assert!(name("run", "#!/bin/sh").is_some(), "found by shebang");
        assert_eq!(name("run", "no shebang here"), None);
    }

    /// The grammar that colours a `.h` file with `text` in it (#768).
    fn header_grammar(text: &str) -> Option<String> {
        Highlighter::for_file(Theme::builtin(), Path::new("include/api.h"), &lines(text))
            .map(|highlighter| highlighter.syntax_name().to_string())
    }

    /// C, C++ and Objective-C all use `.h`: a header with a C++ form in it
    /// is C++, whatever the extension says.
    #[test]
    fn a_header_with_a_cpp_form_gets_the_cpp_grammar() {
        let header = "\
#pragma once
#include <string>

namespace store {

class Db {
 public:
  virtual ~Db();
};

}  // namespace store
";
        assert_eq!(header_grammar(header).as_deref(), Some("C++"));
    }

    /// A header with no C++ form and no Objective-C one is C. The
    /// `extern "C"` block that C headers keep for C++ readers is not a C++
    /// form.
    #[test]
    fn a_header_with_no_cpp_or_objective_c_form_gets_the_c_grammar() {
        let header = "\
#ifndef API_H
#define API_H
#ifdef __cplusplus
extern \"C\" {
#endif

typedef struct point { int x, y; } Point;
int api_open(const char *path);

#ifdef __cplusplus
}
#endif
#endif
";
        assert_eq!(header_grammar(header).as_deref(), Some("C"));
    }

    /// A C++ form in a comment or in a string is not code, so it does not
    /// make a C header C++.
    #[test]
    fn a_cpp_form_in_a_comment_or_a_string_does_not_count() {
        let header = "\
/* Port of std::string_view.
 * template <class T> is not used.
 */
// Like Db::open in the C++ API.
#define USAGE \"usage: tool::run\"
static const char *name = \"ns::name\";
static const char sep = ':';
int api_open(const char *path); /* class Db { */
";
        assert_eq!(header_grammar(header).as_deref(), Some("C"));
    }

    /// A C header can hold C++ in its macros for C++ readers. A
    /// preprocessor line, and each line that a `\` continues it onto, is
    /// not a C++ form.
    #[test]
    fn a_cpp_form_in_a_preprocessor_line_does_not_count() {
        let header = "\
#if defined(__cplusplus)
#  define API_BEGIN namespace api {
#  define API_CAST(type, value) \\
     static_cast<type>(value); \\
     api::check(value)
#endif

int api_open(const char *path);
";
        assert_eq!(header_grammar(header).as_deref(), Some("C"));
    }

    /// A line that starts with `#import`, `@interface` or `@protocol`
    /// makes a header Objective-C.
    #[test]
    fn a_header_with_an_objective_c_line_gets_the_objective_c_grammar() {
        for header in [
            "#import <Foundation/Foundation.h>\n\nint count(void);\n",
            "// Shapes.\n\n@interface Shape : NSObject\n@end\n",
            "  @protocol Drawing\n- (void)draw;\n@end\n",
        ] {
            assert_eq!(
                header_grammar(header).as_deref(),
                Some("Objective-C"),
                "{header}"
            );
        }
    }

    /// An Objective-C++ header has C++ forms too. The Objective-C line
    /// wins, also when the C++ form comes first.
    #[test]
    fn an_objective_c_line_wins_over_an_earlier_cpp_form() {
        let header = "\
namespace bridge {
int count();
}

@interface Bridge : NSObject
@end
";
        assert_eq!(header_grammar(header).as_deref(), Some("Objective-C"));
    }

    /// The rule reads only the first lines of a header, so that a very
    /// large file costs no more than a small one. A C++ form after them is
    /// not seen.
    #[test]
    fn a_cpp_form_after_the_first_two_thousand_lines_is_not_seen() {
        let c_part = "int api_open(const char *path);\n".repeat(1_999);
        let near = format!("{c_part}namespace api {{\n}}\n");
        assert_eq!(header_grammar(&near).as_deref(), Some("C++"));
        let far = format!("{c_part}\nnamespace api {{\n}}\n");
        assert_eq!(header_grammar(&far).as_deref(), Some("C"));
    }

    /// The bundle *has* a `log` grammar — this pins that it is refused, and
    /// refused before the shebang fallback could claim the file either.
    #[test]
    fn a_log_file_is_left_plain_although_the_bundle_has_a_grammar_for_it() {
        assert!(
            syntaxes().find_syntax_by_extension("log").is_some(),
            "if bat dropped its log grammar, PLAIN_EXTENSIONS can drop \"log\""
        );
        let theme = Theme::builtin();
        for path in ["deploy.log", "/var/log/system.LOG", "app.log"] {
            let lines = lines("#!/bin/sh\n2024-03-22 07:10:38 error=1");
            assert!(
                Highlighter::for_file(theme, Path::new(path), &lines).is_none(),
                "{path} should be plain"
            );
        }
    }

    #[test]
    fn keywords_and_comments_take_the_theme_s_colours() {
        let (mut highlighter, lines) = rust(Theme::builtin(), "fn main() {} // hi");
        assert!(highlighter.ensure(&lines, 0, &mut 10));
        let spans = highlighter.spans(0);
        let keyword = spans
            .iter()
            .find(|span| span.start == 0)
            .expect("`fn` is coloured");
        assert_eq!(keyword.end, 2);
        assert_eq!(
            keyword.style.fg,
            Some(Color::Magenta),
            "ansi maps keywords to slot 5"
        );
        let comment = spans
            .iter()
            .find(|span| span.start == 13)
            .expect("`// hi` is coloured");
        assert_eq!(
            comment.end,
            lines.line(0).len(),
            "the synthetic newline is dropped"
        );
        assert_eq!(
            comment.style.fg,
            Some(Color::Green),
            "ansi maps comments to slot 2"
        );
    }

    #[test]
    fn a_line_that_needs_no_colour_has_no_spans_but_counts_as_coloured() {
        let (mut highlighter, lines) = rust(Theme::builtin(), "\nmain();");
        assert!(highlighter.ensure(&lines, 0, &mut 10));
        let spans = highlighter.spans(0);
        assert!(spans.is_empty(), "{spans:?}");
        assert!(highlighter.ensure(&lines, 1, &mut 10));
    }

    #[test]
    fn lines_are_coloured_forward_from_the_last_one_asked_for() {
        let (mut highlighter, lines) = rust(Theme::builtin(), &"let x = 1;\n".repeat(10));
        let mut budget = 100;
        assert!(highlighter.ensure(&lines, 4, &mut budget));
        assert_eq!(budget, 95, "lines 0 through 4");
        assert!(highlighter.ensure(&lines, 6, &mut budget));
        assert_eq!(budget, 93, "lines 5 and 6, continuing");
        assert!(highlighter.ensure(&lines, 2, &mut budget));
        assert_eq!(budget, 93, "already coloured: free");
        assert!(
            highlighter
                .spans(3)
                .iter()
                .any(|span| span.style.fg.is_some())
        );
    }

    #[test]
    fn a_far_jump_resyncs_from_a_short_lookback_rather_than_parsing_the_gap() {
        let text = "let x = 1;\n".repeat(RESYNC_GAP * 4);
        let (mut highlighter, lines) = rust(Theme::builtin(), &text);
        let mut budget = usize::MAX;
        let far = RESYNC_GAP * 3;
        assert!(highlighter.ensure(&lines, far, &mut budget));
        assert_eq!(usize::MAX - budget, RESYNC_LOOKBACK + 1);
        assert!(
            highlighter
                .spans(far - RESYNC_LOOKBACK)
                .iter()
                .any(|s| s.style.fg.is_some())
        );
        assert!(
            highlighter.spans(far - RESYNC_LOOKBACK - 1).is_empty(),
            "the gap was skipped"
        );
        let spans = highlighter.spans(far);
        assert!(!spans.is_empty(), "{spans:?}");
    }

    #[test]
    fn scrolling_back_into_a_skipped_region_resyncs_there() {
        let text = "let x = 1;\n".repeat(RESYNC_GAP * 4);
        let (mut highlighter, lines) = rust(Theme::builtin(), &text);
        let mut budget = usize::MAX;
        assert!(highlighter.ensure(&lines, RESYNC_GAP * 3, &mut budget));
        let back = RESYNC_GAP * 2;
        assert!(highlighter.ensure(&lines, back, &mut budget));
        let spans = highlighter.spans(back);
        assert!(!spans.is_empty(), "{spans:?}");
        assert_eq!(usize::MAX - budget, 2 * (RESYNC_LOOKBACK + 1));
    }

    #[test]
    fn a_resync_carries_a_multi_line_construct_across_the_lookback() {
        // A block comment opened inside the lookback is still seen as one.
        let mut text = String::from("/* open\n");
        text.push_str(&"still a comment\n".repeat(RESYNC_LOOKBACK / 2));
        text.push_str("*/\nfn after() {}\n");
        let (mut highlighter, lines) = rust(Theme::builtin(), &text);
        // Colour the tail first, so the head is reached by a resync.
        let last = lines.len() - 1;
        let mut budget = usize::MAX;
        assert!(highlighter.ensure(&lines, last, &mut budget));
        let mid = RESYNC_LOOKBACK / 4;
        let spans = highlighter.spans(mid);
        assert_eq!(spans.len(), 1, "{spans:?}");
        assert_eq!(
            spans[0].style.fg,
            Some(Color::Green),
            "coloured as a comment"
        );
    }

    /// A resync writes a range that can reach rows which are already exact.
    /// Those must survive: colour from the top is correct, and colour from a
    /// 64-line lookback is a guess (#183).
    ///
    /// The fixture is one long block comment, so the two answers differ. A row
    /// inside it is comment-coloured when the parse came from the top, and is
    /// coloured as ordinary code when a fresh parser started below the `/*`.
    #[test]
    fn a_resync_keeps_the_spans_that_are_already_exact() {
        let mut text = String::from("/*\n");
        text.push_str(&"still inside the comment\n".repeat(RESYNC_GAP * 4));
        text.push_str("*/\nlet x = 1;\n");
        let (mut highlighter, lines) = rust(Theme::builtin(), &text);
        let mut budget = usize::MAX;

        // Colour 0..=exact from the top, so `exact` is right by construction.
        let exact = RESYNC_LOOKBACK * 2;
        assert!(highlighter.ensure(&lines, exact, &mut budget));
        let before = highlighter.spans(exact).first().map(|span| span.style.fg);
        assert!(before.is_some(), "the fixture coloured nothing");

        // Jump far away. This resyncs and moves `next` past the gap.
        let far = RESYNC_GAP * 3;
        assert!(highlighter.ensure(&lines, far, &mut budget));

        // Come back. `start` is `back - RESYNC_LOOKBACK`, which is below
        // `exact`, so the write range covers rows that are already exact.
        let back = exact + RESYNC_LOOKBACK / 2;
        assert!(highlighter.ensure(&lines, back, &mut budget));

        assert_eq!(
            highlighter.spans(exact).first().map(|span| span.style.fg),
            before,
            "an already-exact row was overwritten by the resync"
        );
    }

    #[test]
    fn a_row_that_would_overspend_the_budget_is_left_for_next_time() {
        let (mut highlighter, lines) = rust(Theme::builtin(), &"let x = 1;\n".repeat(10));
        let mut budget = 3;
        assert!(
            !highlighter.ensure(&lines, 5, &mut budget),
            "six lines wanted, three allowed"
        );
        assert_eq!(budget, 3, "nothing spent");
        let spans = highlighter.spans(5);
        assert!(spans.is_empty(), "{spans:?}");
        assert!(highlighter.ensure(&lines, 2, &mut budget));
        assert_eq!(budget, 0);
    }

    #[test]
    fn a_row_past_the_end_is_refused() {
        let (mut highlighter, lines) = rust(Theme::builtin(), "fn a() {}");
        assert!(!highlighter.ensure(&lines, 1, &mut 10));
        let spans = highlighter.spans(1);
        assert!(spans.is_empty(), "{spans:?}");
    }

    #[test]
    fn an_overlong_line_is_left_plain() {
        let long = format!("let x = \"{}\";", "a".repeat(MAX_LINE_BYTES));
        let (mut highlighter, lines) = rust(Theme::builtin(), &long);
        assert!(highlighter.ensure(&lines, 0, &mut 10));
        let spans = highlighter.spans(0);
        assert!(spans.is_empty(), "{spans:?}");
    }

    #[test]
    fn adjacent_regions_of_one_colour_are_merged() {
        let (mut highlighter, lines) = rust(Theme::builtin(), "let s = \"a b c\";");
        assert!(highlighter.ensure(&lines, 0, &mut 10));
        let spans = highlighter.spans(0);
        for pair in spans.windows(2) {
            assert!(
                pair[0].end < pair[1].start || pair[0].style != pair[1].style,
                "{pair:?} should have been one span"
            );
        }
    }

    #[test]
    fn spans_use_byte_offsets_so_wide_glyphs_do_not_shift_them() {
        let (mut highlighter, lines) = rust(Theme::builtin(), "let s = \"日本\"; // c");
        assert!(highlighter.ensure(&lines, 0, &mut 10));
        let comment_at = lines.line(0).find("//").unwrap();
        let comment = highlighter
            .spans(0)
            .iter()
            .find(|span| span.start == comment_at)
            .expect("the comment starts at its byte offset");
        assert_eq!(comment.end, lines.line(0).len());
    }
}
