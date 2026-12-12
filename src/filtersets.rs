//! `filters.toml`: the schema, its validation, and where it lives (#128).
//!
//! The full reasoning is in
//! `docs/specs/2026-09-03-saved-filter-sets-design.md`, *The file*. The
//! short version: `filters.toml` beside `config.toml` (with any
//! `<name>.filters.toml` there, #309), one `[sets.<name>]` table
//! per set, single-quoted regexes so nothing is escaped, and every way the
//! file can be wrong is refused **before the terminal is taken** — a warning
//! printed and then overwritten by the alternate screen is a warning nobody
//! reads, the same policy `config.toml` follows and for the same reason.
//!
//! This module produces [`LoadedSet`]s; what a set *is* — the scratch set,
//! effective-enabled, profiles as actions — belongs to the `filter` module.

use crate::config::parse_colour;
use crate::filter::{
    ALL_ITEM, Engine, Example, LoadedFilter, LoadedSet, NONE_ITEM, Neighbor, Predicate, Sense,
};
use crate::syntax::Kind;
use crate::views::command::Commands;
use crate::views::pack::Pack;
use crate::views::{FileType, Glob};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

/// The file, beside `config.toml`.
const FILE: &str = "filters.toml";

/// The end of a set file's name in the config directory or a
/// `RECON_FILTER_PATH` directory, beside a bare [`FILE`] (#46, #309).
const SUFFIX: &str = ".filters.toml";

/// A set's position in the pane when the file does not say. Lower is
/// nearer the top; the scratch set is always first regardless.
pub const DEFAULT_PRIORITY: i32 = 50;

/// The one `mode` the reserved key accepts. `mode` exists so that #40 (AND
/// within a set) has a key waiting; until then any other value is refused
/// rather than silently meaning OR.
const ONLY_MODE: &str = "or";

#[derive(Deserialize, Debug, Default)]
#[serde(deny_unknown_fields)]
struct FileSchema {
    #[serde(default)]
    sets: BTreeMap<String, SetSchema>,
    /// A pack's command views (#602), with the keys of `[commands]` in
    /// `config.toml`.
    #[serde(default)]
    commands: Commands,
    /// A pack's rows (#602), with the keys of `[[filetype]]` in
    /// `config.toml`.
    #[serde(default)]
    filetype: Vec<FileType>,
    /// A pack's palette aliases (#627), with the keys of `[aliases]` in
    /// `config.toml`.
    #[serde(default)]
    aliases: BTreeMap<String, String>,
}

#[derive(Deserialize, Debug, Default)]
#[serde(deny_unknown_fields)]
struct SetSchema {
    priority: Option<i32>,
    autoload: Option<bool>,
    /// Listed at startup (#282). `true` when absent; `false` wins over
    /// `autoload = true` rather than refusing the file (ADR 0002).
    listed: Option<bool>,
    /// One line of plain text for the set picker (#284). No default: a set
    /// without one shows a blank, except the built-in set, which recon
    /// describes itself.
    description: Option<String>,
    mode: Option<String>,
    #[serde(default)]
    profiles: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    filters: Vec<FilterSchema>,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
struct FilterSchema {
    pattern: String,
    name: Option<String>,
    sense: Option<SenseSchema>,
    colour: Option<String>,
    /// Why the filter exists, for people (#317). One line.
    description: Option<String>,
    /// What the filter's lines look like, for a model (#317). One line.
    prompt: Option<String>,
    /// Lines the pattern must match (#318), one string each.
    must_match: Option<Vec<String>>,
    /// Lines the pattern must not match (#318), one string each.
    must_not_match: Option<Vec<String>>,
    /// The hash of `prompt` and `pattern` when the model wrote the pattern
    /// (#321). Any text loads: one that does not agree with the two only
    /// means the filter is not shown as generated.
    generated_from: Option<String>,
    /// Which engine reads `pattern` (#474): `advanced` for Oniguruma, with
    /// lookaround. Absent is `standard`.
    engine: Option<EngineSchema>,
    /// A require row's extra text (#548): a line must match `pattern` and
    /// this, in either order. Read by the advanced engine.
    also: Option<String>,
    /// The neighbor lines an include filter shows around each match (ADR
    /// 0016). Each key is omitted at `0`; an include filter only.
    before: Option<u32>,
    after: Option<u32>,
}

/// `engine` as the file spells it, for the reason `SenseSchema` gives.
#[derive(Deserialize, Debug, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum EngineSchema {
    Standard,
    Advanced,
}

impl From<EngineSchema> for Engine {
    fn from(engine: EngineSchema) -> Self {
        match engine {
            EngineSchema::Standard => Self::Standard,
            EngineSchema::Advanced => Self::Advanced,
        }
    }
}

/// `sense` as the file spells it. A separate enum rather than deriving
/// `Deserialize` on `filter::Sense`, so the file format is decided here and
/// a rename in the model cannot silently change what a file means.
#[derive(Deserialize, Debug, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum SenseSchema {
    Include,
    Context,
    Exclude,
    Require,
}

impl From<SenseSchema> for Sense {
    fn from(sense: SenseSchema) -> Self {
        match sense {
            SenseSchema::Include => Self::Include,
            SenseSchema::Context => Self::Context,
            SenseSchema::Exclude => Self::Exclude,
            SenseSchema::Require => Self::Require,
        }
    }
}

/// Why `filters.toml` could not be loaded.
///
/// Every variant carries the path: with `$XDG_CONFIG_HOME` in play, *which*
/// file recon found is the first question when a set does not appear.
#[derive(Debug)]
pub enum Error {
    /// The file exists but could not be read. A missing file is not an error
    /// and never reaches here.
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    /// A `RECON_FILTER_PATH` directory exists but could not be listed. A
    /// missing one is not an error and never reaches here.
    ReadDir {
        path: PathBuf,
        source: std::io::Error,
    },
    /// A line of a `.include` or `.ignore` file that is not a glob (#603).
    /// `line` counts from 1.
    Pattern {
        path: PathBuf,
        line: usize,
        message: String,
    },
    /// Not valid TOML, or a key the schema does not define.
    Parse {
        path: PathBuf,
        source: toml::de::Error,
    },
    /// Parsed, but says something recon cannot use. `filter` names the
    /// offending filter — by its name, or its pattern — when there is one.
    Invalid {
        path: PathBuf,
        set: String,
        filter: Option<String>,
        message: String,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Read { path, source } => {
                write!(
                    f,
                    "could not read filter sets file {}: {source}",
                    path.display()
                )
            }
            Self::ReadDir { path, source } => {
                write!(
                    f,
                    "could not read filter sets directory {}: {source}",
                    path.display()
                )
            }
            Self::Pattern {
                path,
                line,
                message,
            } => write!(f, "invalid pattern at {}:{line}: {message}", path.display()),
            // On its own line, as `ConfigError::Parse` does: toml's error is a
            // multi-line snippet with a caret, and reads badly after a colon.
            Self::Parse { path, source } => {
                write!(f, "invalid filter sets file {}\n{source}", path.display())
            }
            Self::Invalid {
                path,
                set,
                filter,
                message,
            } => {
                write!(
                    f,
                    "invalid filter sets file {}: [sets.{set}]",
                    path.display()
                )?;
                if let Some(filter) = filter {
                    write!(f, " filter '{filter}'")?;
                }
                write!(f, ": {message}")
            }
        }
    }
}

/// No `source()`, for the reason `ConfigError` gives: `Display` already
/// renders the underlying error, and `color_eyre` would print it twice.
impl std::error::Error for Error {}

/// Parse and validate one file's text. Pure: `path` is only for messages.
///
/// The built-in set is always in the result, whether or not the file names
/// it (#220); see [`LoadedSet::builtin_default`].
///
/// The result is sorted by `(priority, name)`, which is the pane's order.
/// Everything the spec lists as rejected is rejected here, with the set and
/// filter named, so that a user reading the message in a hurry can go
/// straight to the line.
pub fn parse(text: &str, path: &Path) -> Result<Vec<LoadedSet>, Error> {
    Ok(finish(parse_file(text, path)?.0))
}

/// One file's sets as the file wrote them, and its pack when it has
/// commands, rows (#602) or aliases (#627).
fn parse_file(text: &str, path: &Path) -> Result<(Vec<LoadedSet>, Option<Pack>), Error> {
    let FileSchema {
        sets,
        commands,
        filetype,
        aliases,
    } = toml::from_str(text).map_err(|source| Error::Parse {
        path: path.to_path_buf(),
        source,
    })?;
    let pack =
        (!commands.0.is_empty() || !filetype.is_empty() || !aliases.is_empty()).then(|| Pack {
            name: pack_name(path),
            path: path.to_path_buf(),
            commands,
            filetypes: filetype,
            aliases,
        });
    Ok((parse_sets(sets, path)?, pack))
}

/// A pack's name: the file's name without [`SUFFIX`], so
/// `mpegpack.filters.toml` gives `mpegpack` and needs no key to say so.
/// A bare [`FILE`] gives `filters`.
fn pack_name(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    name.strip_suffix(SUFFIX)
        .or_else(|| name.strip_suffix(".toml"))
        .unwrap_or(&name)
        .to_string()
}

/// One file's sets as the file wrote them: no built-in default added and
/// not yet sorted, so that [`load_all`] can tell a file that names the
/// built-in set from one that does not.
fn parse_sets(sets: BTreeMap<String, SetSchema>, path: &Path) -> Result<Vec<LoadedSet>, Error> {
    let invalid = |set: &str, filter: Option<&str>, message: String| Error::Invalid {
        path: path.to_path_buf(),
        set: set.to_string(),
        filter: filter.map(str::to_string),
        message,
    };

    let mut loaded = Vec::with_capacity(sets.len());
    for (name, schema) in sets {
        if name.is_empty() {
            return Err(invalid(&name, None, "a set's name cannot be empty".into()));
        }
        // `--set +NAME` keeps the set's state (#538).
        if name.starts_with('+') {
            return Err(invalid(
                &name,
                None,
                "a set's name cannot start with `+`; `--set +NAME` reads it as a change".into(),
            ));
        }
        // `unlist @all` is every known set (#563), and a name that starts
        // with `@` is kept for variable expansion later, so a file may not
        // take one.
        if name.starts_with('@') {
            return Err(invalid(
                &name,
                None,
                "a set's name cannot start with `@`; `@all` after `unlist` means every set".into(),
            ));
        }
        // The built-in set's name before #625. A table for it is a file
        // written for the old name, so the refusal gives the new one: the
        // usual "a set with no filters" would make it an ordinary set.
        if let Some(hint) = crate::filter::retired_name_hint(&name) {
            return Err(invalid(
                &name,
                None,
                format!(
                    "{hint}; rename the table to [sets.{}]",
                    crate::filter::CODE_SET
                ),
            ));
        }
        // An alias chains commands with `;` (#555).
        if name.contains(';') {
            return Err(invalid(
                &name,
                None,
                "a set's name cannot contain a `;`".into(),
            ));
        }
        // One line (#284): the picker gives each set one row, and a line
        // break would draw over the next set's row.
        if schema.description.as_deref().is_some_and(holds_line_break) {
            return Err(invalid(
                &name,
                None,
                "`description` must be one line of text".into(),
            ));
        }
        if let Some(mode) = &schema.mode
            && mode != ONLY_MODE
        {
            return Err(invalid(
                &name,
                None,
                format!("mode {mode:?} is not supported; only {ONLY_MODE:?} is"),
            ));
        }
        // A table naming a built-in set (#127) positions and switches it
        // and may give it profiles (#220); what it may not do is add
        // filters, which are recon's. A profile's members are the kinds'
        // plural names — `functions`, `types` — which the file never shows,
        // so a refusal lists them.
        if crate::filter::is_builtin_name(&name) {
            if !schema.filters.is_empty() {
                return Err(invalid(
                    &name,
                    None,
                    format!(
                        "{name:?} is a built-in set; its table may set `priority`, \
                         `autoload`, `listed`, `description` and `profiles` only"
                    ),
                ));
            }
            for (profile, members) in &schema.profiles {
                if let Some(missing) = members
                    .iter()
                    .find(|member| !Kind::ALL.iter().any(|kind| kind.plural() == *member))
                {
                    let kinds: Vec<&str> = Kind::ALL.iter().map(|kind| kind.plural()).collect();
                    return Err(invalid(
                        &name,
                        None,
                        format!(
                            "profile {profile:?} names {missing:?}, which is not a filter in \
                             this set; the built-in filters are {}",
                            kinds.join(", ")
                        ),
                    ));
                }
            }
            let set = LoadedSet {
                name,
                path: path.to_path_buf(),
                priority: schema.priority.unwrap_or(DEFAULT_PRIORITY),
                autoload: schema.autoload.unwrap_or(false),
                listed: schema.listed.unwrap_or(true),
                description: schema.description,
                profiles: schema.profiles,
                filters: Vec::new(),
                builtin: true,
            };
            check_item_names(&set).map_err(|message| invalid(&set.name, None, message))?;
            loaded.push(set);
            continue;
        }
        if schema.filters.is_empty() {
            return Err(invalid(
                &name,
                None,
                "a set with no filters; add at least one [[sets.<name>.filters]]".into(),
            ));
        }

        let mut filters: Vec<LoadedFilter> = Vec::with_capacity(schema.filters.len());
        for entry in schema.filters {
            // What the pane will call it, and so what a message calls it
            // (#200): the `name` when there is one, the pattern otherwise.
            let named = entry.name.is_some();
            let display = entry
                .name
                .unwrap_or_else(|| crate::filter::label(&entry.pattern, entry.also.as_deref()));
            let predicate = match (&entry.also, entry.engine) {
                (Some(_), Some(EngineSchema::Standard)) => {
                    return Err(invalid(
                        &name,
                        Some(&display),
                        "`also` is read by the advanced engine; remove `engine`".into(),
                    ));
                }
                (Some(also), _) => Predicate::parse_also(&entry.pattern, Some(also)),
                (None, engine) => Predicate::parse_as(
                    &entry.pattern,
                    engine.map_or(Engine::Standard, Engine::from),
                ),
            }
            .map_err(|err| invalid(&name, Some(&display), err.to_string()))?;
            let colour = entry
                .colour
                .as_deref()
                .map(parse_colour)
                .transpose()
                .map_err(|message| invalid(&name, Some(&display), message))?;
            // One line each (#317), as a set's `description` is: the editor
            // and the status row give each one row.
            for (key, text) in [
                ("description", &entry.description),
                ("prompt", &entry.prompt),
            ] {
                if text.as_deref().is_some_and(holds_line_break) {
                    return Err(invalid(
                        &name,
                        Some(&display),
                        format!("`{key}` must be one line of text"),
                    ));
                }
            }
            let examples = examples(entry.must_match, entry.must_not_match)
                .map_err(|message| invalid(&name, Some(&display), message))?;
            if filters.iter().any(|filter| filter.name == display) {
                return Err(invalid(
                    &name,
                    Some(&display),
                    format!("two filters named {display:?}; give one a distinct `name`"),
                ));
            }
            // A pattern is not a name, so it may hold one of these.
            if let Some(what) = named.then(|| refused_item_char(&display)).flatten() {
                return Err(invalid(
                    &name,
                    Some(&display),
                    format!("a filter's `name` cannot contain {what}"),
                ));
            }
            let sense = entry.sense.map_or(Sense::Include, Into::into);
            let neighbor = Neighbor {
                before: entry.before.unwrap_or(0),
                after: entry.after.unwrap_or(0),
            };
            // A neighbor count is an include-only idea (ADR 0016); a file
            // that puts one on another sense is wrong, not silently different.
            if neighbor != Neighbor::default() && sense != Sense::Include {
                return Err(invalid(
                    &name,
                    Some(&display),
                    "a neighbor count belongs on an include filter".into(),
                ));
            }
            filters.push(LoadedFilter {
                name: display,
                named,
                predicate,
                sense,
                neighbor,
                colour,
                description: entry.description,
                prompt: entry.prompt,
                examples,
                generated_from: entry.generated_from,
            });
        }

        for (profile, members) in &schema.profiles {
            if let Some(missing) = members
                .iter()
                .find(|member| !filters.iter().any(|filter| &filter.name == *member))
            {
                return Err(invalid(
                    &name,
                    None,
                    format!(
                        "profile {profile:?} names {missing:?}, which is not a filter in this set"
                    ),
                ));
            }
        }

        let set = LoadedSet {
            name,
            path: path.to_path_buf(),
            priority: schema.priority.unwrap_or(DEFAULT_PRIORITY),
            autoload: schema.autoload.unwrap_or(false),
            listed: schema.listed.unwrap_or(true),
            description: schema.description,
            profiles: schema.profiles,
            filters,
            builtin: false,
        };
        check_item_names(&set).map_err(|message| invalid(&set.name, None, message))?;
        loaded.push(set);
    }
    Ok(loaded)
}

/// The characters a profile or named filter name cannot hold, each with
/// its words for the message: `--set NAME:A,B` splits on the comma (#441),
/// and an alias chains commands with `;` (#555).
const REFUSED_ITEM_CHARS: [(char, &str); 2] = [(',', "a comma"), (';', "a `;`")];

/// The words for the first of [`REFUSED_ITEM_CHARS`] in `name`, if any.
fn refused_item_char(name: &str) -> Option<&'static str> {
    REFUSED_ITEM_CHARS
        .iter()
        .find(|(ch, _)| name.contains(*ch))
        .map(|(_, what)| *what)
}

/// Whether `text` holds a line break: a set description, a filter field,
/// and an example each draw on one row, so each must be one line of text
/// (#284, #359). The save-side authority for the rule — the mark guard
/// in the filter editor asks this same predicate before a mark exists.
#[must_use]
pub(crate) fn holds_line_break(text: &str) -> bool {
    text.contains(['\n', '\r'])
}

/// Refuse a set whose names `--set NAME:A,B` or an alias could not read
/// (#441, #555): a profile name with a comma or a `;`, or a name that is
/// both a profile and a named filter of this set — every such name, so one
/// edit fixes them all. The built-in set's filter names are its kinds'.
/// Names in other sets never clash, and run on every set, whether or not a
/// `--set` names it.
fn check_item_names(set: &LoadedSet) -> Result<(), String> {
    if let Some((profile, what)) = set
        .profiles
        .keys()
        .find_map(|profile| refused_item_char(profile).map(|what| (profile, what)))
    {
        return Err(format!(
            "profile {profile:?}: a profile name cannot contain {what}"
        ));
    }
    let filters = set.item_filter_names();
    for (item, what) in [(ALL_ITEM, "every filter"), (NONE_ITEM, "no filter")] {
        if set.profiles.contains_key(item) || filters.iter().any(|name| name == item) {
            return Err(format!(
                "{item:?} is the item for {what} in `--set`; rename the profile or filter"
            ));
        }
    }
    let clashes: Vec<String> = set
        .profiles
        .keys()
        .filter(|profile| filters.contains(profile))
        .map(|profile| format!("{profile:?}"))
        .collect();
    if clashes.is_empty() {
        return Ok(());
    }
    Err(format!(
        "{} both a profile and a filter in this set; rename one so `--set` can tell them apart",
        if clashes.len() == 1 {
            format!("{} is", clashes[0])
        } else {
            format!("{} are each", clashes.join(", "))
        }
    ))
}

/// Make a list of loaded sets the pane's list: the built-in set present
/// and everything in `(priority, name)` order.
fn finish(mut sets: Vec<LoadedSet>) -> Vec<LoadedSet> {
    // The built-in set is always among the loaded sets (#220), so the
    // `--set` check in `main` and `with_sets` read one list. A file that
    // names it has already pushed it; one that does not gets the default.
    if !sets.iter().any(|set| set.builtin) {
        sets.push(LoadedSet::builtin_default());
    }
    sets.sort_by(|a, b| {
        a.priority
            .cmp(&b.priority)
            .then_with(|| a.name.cmp(&b.name))
    });
    sets
}

/// A filter's `must_match` and `must_not_match` lines as examples (#318),
/// the must-match lines first, each array in the file's order. A line is one
/// line of a log, so a line break in one is refused; so is a line in both
/// arrays, which no pattern can pass. A line twice in one array is kept
/// once. The pattern is not checked against them here: a filter that fails
/// its examples still loads, and the filter editor shows which fail.
fn examples(
    must_match: Option<Vec<String>>,
    must_not_match: Option<Vec<String>>,
) -> Result<Vec<Example>, String> {
    let mut examples: Vec<Example> = Vec::new();
    for (key, lines, must) in [
        ("must_match", must_match, true),
        ("must_not_match", must_not_match, false),
    ] {
        for line in lines.unwrap_or_default() {
            if holds_line_break(&line) {
                return Err(format!(
                    "a line in `{key}` must be one line of text: {line:?}"
                ));
            }
            match examples.iter().find(|example| example.line == line) {
                Some(example) if example.must_match != must => {
                    return Err(format!(
                        "{line:?} is in both `must_match` and `must_not_match`"
                    ));
                }
                Some(_) => {}
                None => examples.push(Example {
                    line,
                    must_match: must,
                }),
            }
        }
    }
    Ok(examples)
}

/// What `S` writes: the scratch set, under a name (#131).
///
/// What the user gave each filter and nothing else: its pattern and sense,
/// and its name, description and prompt when the filter editor gave it one
/// (#317), its examples (#318), and `generated_from` for a filter the model
/// wrote (#321). No `priority`, `autoload` or `colour`: each is a one-line hand
/// edit to a file `S` has just shown the shape of, and a default the user
/// did not ask for is a thing to delete later.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetToSave<'a> {
    pub name: &'a str,
    /// Each filter, in pane order.
    pub filters: Vec<FilterToSave>,
    /// The patterns of the filters enabled right now, which become the
    /// set's `default` profile so it opens the way it was saved.
    pub default: Vec<String>,
}

/// One filter of a [`SetToSave`]. A key whose value is `None` is not
/// written: without a `name` the pattern is the name, which is what the
/// `default` profile then refers to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilterToSave {
    pub pattern: String,
    pub sense: Sense,
    pub name: Option<String>,
    pub description: Option<String>,
    pub prompt: Option<String>,
    /// Written as `must_match` and `must_not_match`; an empty one is not.
    pub examples: Vec<Example>,
    /// Written only for a filter the model wrote (#321).
    pub generated_from: Option<String>,
    /// Written only for an advanced filter (#474) with no `also`.
    pub engine: Engine,
    /// A require row's extra text (#548), written as `also`.
    pub also: Option<String>,
    /// The neighbor lines to show (ADR 0016), written as `before` and
    /// `after`, each omitted at `0`. An include filter only.
    pub neighbor: Neighbor,
}

impl FilterToSave {
    /// A filter with only a pattern and a sense.
    #[must_use]
    pub fn new(pattern: impl Into<String>, sense: Sense) -> Self {
        Self {
            pattern: pattern.into(),
            sense,
            name: None,
            description: None,
            prompt: None,
            examples: Vec::new(),
            generated_from: None,
            engine: Engine::Standard,
            also: None,
            neighbor: Neighbor::default(),
        }
    }
}

/// Append `set` to the file's `text`, touching nothing else.
///
/// A `[sets.<name>]` already in `text` is refused, not replaced (#154):
/// `Table::insert` would overwrite it, comment and all, and the caller's
/// name check runs over the sets it *loaded*, which is not the file as it
/// is now — a table added by hand since startup is exactly what it cannot
/// see.
///
/// `toml_edit` rather than `toml`'s serializer, which stays off in
/// `Cargo.toml`: a hand-edited file's comments, key order and whitespace all
/// survive, and the new tables go at the end. A pattern goes in as a
/// single-quoted literal string wherever TOML allows one — no `\\` tax on
/// the way out, matching the way in — and as a basic string only when it
/// holds a `'` or a control character other than a tab, which a literal
/// cannot.
pub fn append_set(text: &str, set: &SetToSave<'_>) -> Result<String, String> {
    use toml_edit::{Array, ArrayOfTables, DocumentMut, Item, Table, value};

    let mut doc: DocumentMut = text
        .parse()
        .map_err(|err: toml_edit::TomlError| err.to_string())?;
    let sets = doc
        .as_table_mut()
        .entry("sets")
        .or_insert_with(|| {
            let mut table = Table::new();
            // `[sets]` on its own says nothing; only `[sets.<name>]` should
            // appear, which is what implicit means.
            table.set_implicit(true);
            Item::Table(table)
        })
        .as_table_mut()
        .ok_or_else(|| "`sets` is not a table".to_string())?;
    sets.set_implicit(true);
    if sets.contains_key(set.name) {
        return Err(format!(
            "a set named {:?} is already in filters.toml; it was added since recon started",
            set.name
        ));
    }

    let mut table = Table::new();
    if !set.default.is_empty() {
        let mut profiles = Table::new();
        let mut members = Array::new();
        for member in &set.default {
            members.push(member.as_str());
        }
        profiles.insert("default", value(members));
        table.insert("profiles", Item::Table(profiles));
    }
    let mut filters = ArrayOfTables::new();
    for entry in &set.filters {
        let mut filter = Table::new();
        // The keys in the order a person reads a filter: what it is called
        // and why, then what it matches.
        if let Some(name) = &entry.name {
            filter.insert("name", value(name.as_str()));
        }
        if let Some(description) = &entry.description {
            filter.insert("description", value(description.as_str()));
        }
        if let Some(prompt) = &entry.prompt {
            filter.insert("prompt", value(prompt.as_str()));
        }
        filter.insert("pattern", literal_string(&entry.pattern)?);
        // Under the pattern, as the second half of it (#548). It implies
        // the advanced engine, so that key is left out.
        if let Some(also) = &entry.also {
            filter.insert("also", literal_string(also)?);
        } else if entry.engine == Engine::Advanced {
            // Beside the pattern, as it says how the pattern is read.
            filter.insert("engine", value(Engine::Advanced.name()));
        }
        // Beside the pattern, as it is a hash of the pattern and the prompt.
        if let Some(hash) = &entry.generated_from {
            filter.insert("generated_from", value(hash.as_str()));
        }
        // Include is the default, and is left out.
        if entry.sense != Sense::Include {
            filter.insert("sense", value(entry.sense.name()));
        }
        // Neighbors are off by default, and each key is left out at 0 (ADR
        // 0016): beside the sense, as they say how the matches read.
        for (key, count) in [
            ("before", entry.neighbor.before),
            ("after", entry.neighbor.after),
        ] {
            if count != 0 {
                filter.insert(key, value(i64::from(count)));
            }
        }
        // The examples last: they are the longest lines in the file.
        for (key, must) in [("must_match", true), ("must_not_match", false)] {
            let lines = example_lines(&entry.examples, must)?;
            if !lines.is_empty() {
                filter.insert(key, value(lines));
            }
        }
        filters.push(filter);
    }
    table.insert("filters", Item::ArrayOfTables(filters));
    sets.insert(set.name, Item::Table(table));
    Ok(doc.to_string())
}

/// The lines of `examples` that must match, or must not, as a TOML array
/// with one line of the log on each line of the file (#318): a log line is
/// long, and side by side in one row they could not be read.
fn example_lines(examples: &[Example], must_match: bool) -> Result<toml_edit::Array, String> {
    let mut array = toml_edit::Array::new();
    for example in examples
        .iter()
        .filter(|example| example.must_match == must_match)
    {
        let mut line = literal_string(&example.line)?
            .into_value()
            .map_err(|_| "a string is not a value".to_string())?;
        line.decor_mut().set_prefix("\n    ");
        array.push_formatted(line);
    }
    array.set_trailing_comma(true);
    array.set_trailing("\n");
    Ok(array)
}

/// `pattern` as a TOML string value, single-quoted when it can be.
///
/// `toml_edit` exposes no way to choose a value's quoting, so the literal
/// form is made by parsing one and moving the value across; its
/// representation travels with it.
fn literal_string(pattern: &str) -> Result<toml_edit::Item, String> {
    use toml_edit::{DocumentMut, value};

    // A literal string holds no `'` and no control character but a tab: a
    // log line with a colour escape in it goes in as a basic string.
    if pattern
        .chars()
        .any(|c| c == '\'' || (c.is_control() && c != '\t'))
    {
        return Ok(value(pattern));
    }
    let mut one: DocumentMut = format!("pattern = '{pattern}'\n")
        .parse()
        .map_err(|err: toml_edit::TomlError| err.to_string())?;
    Ok(one
        .as_table_mut()
        .remove("pattern")
        .expect("the snippet defines `pattern`"))
}

/// Where `filters.toml` lives: beside `config.toml`, by the same rules.
/// Takes the environment as arguments for the reason `config_path_from`
/// gives — tests must not set real variables.
#[must_use]
pub fn path_from(xdg_config_home: Option<&str>, home: Option<&str>) -> Option<PathBuf> {
    Some(crate::config::config_home_from(xdg_config_home, home)?.join(FILE))
}

/// Where recon looks for `filters.toml`, or `None` when the environment
/// names no home to look in.
#[must_use]
pub fn path() -> Option<PathBuf> {
    path_from(
        std::env::var("XDG_CONFIG_HOME").ok().as_deref(),
        std::env::var("HOME").ok().as_deref(),
    )
}

/// The directories `RECON_FILTER_PATH` names, in order (#46).
///
/// Takes the environment as arguments, as [`path_from`] does. An empty
/// entry is skipped rather than read as the current directory, as `PATH`
/// would: a repository's sets are read only when the user names its
/// directory. A leading `~` is expanded against `home`, since a shell does
/// not reliably expand one after a colon. A directory named twice is read
/// once, at its first position.
#[must_use]
pub fn search_path_from(filter_path: Option<&str>, home: Option<&str>) -> Vec<PathBuf> {
    let entries = filter_path
        .map(|list| std::env::split_paths(list).collect::<Vec<_>>())
        .unwrap_or_default();
    let mut dirs: Vec<PathBuf> = Vec::new();
    for dir in entries {
        if dir.as_os_str().is_empty() {
            continue;
        }
        let dir = crate::config::expand_tilde(&dir, home);
        let key = dir_key(&dir, home);
        if dirs.iter().any(|seen| dir_key(seen, home) == key) {
            continue;
        }
        dirs.push(dir);
    }
    dirs
}

/// Which directory `dir` names: `~` expanded against `home`, then made
/// absolute without a look at the disk, so `~/team/` and `~/team` are one
/// directory, on the path and in `[filter_dirs]` alike.
fn dir_key(dir: &Path, home: Option<&str>) -> PathBuf {
    crate::path::lexical_absolute(&crate::config::expand_tilde(dir, home))
}

/// Every file recon reads sets from, highest precedence first: `own`, the
/// user's `filters.toml`, then the other set files beside it, then each of
/// `dirs`' set files (#46, #309).
///
/// `own` is always first, so a personal set shadows a team set of the same
/// name wherever the path puts the team's directory — and it is also the
/// one file `S` writes, so a saved set is found again by the next start.
/// It is listed whether or not it exists, since a missing one is no sets
/// and one that cannot be read must be an error, not skipped.
///
/// A set file is `filters.toml` or `<name>.filters.toml`, so a directory
/// can hold one file or one per group of sets — `deploy.filters.toml`,
/// `triage.filters.toml`. The config directory is read by the same rule
/// as a directory on the path. In each directory `filters.toml` comes
/// first, for the reason `own` does, and the rest follow in file-name
/// order, so the name decides which set shadows which, as in a `conf.d`
/// directory. Not `*filters.toml`, which would take `oldfilters.toml` too;
/// and not `.filters.toml`, which has no name and is a hidden file
/// besides. A directory that does not exist is skipped, as a missing
/// `PATH` entry is no error to a shell; one that cannot be read is an
/// error. A file is listed once, at its first position, so the config
/// directory named on the path as well is not read twice.
///
/// Each directory's `.include` and `.ignore` files, with its `personal`
/// lists added, select which set files are listed (#603); see [`Lists`].
/// A file they do not select is never opened. `own` is always listed.
pub fn set_files(
    own: Option<PathBuf>,
    dirs: &[PathBuf],
    personal: &DirLists,
) -> Result<Vec<PathBuf>, Error> {
    let walk = walk(own, dirs, personal, false);
    crate::config::first_error(walk.files, walk.errors)
}

/// A file or directory on the filter path that recon did not read, and why
/// (#628).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skipped {
    pub path: PathBuf,
    pub reason: &'static str,
}

/// What [`walk`] found.
struct Walk {
    /// As [`set_files`] returns them.
    files: Vec<PathBuf>,
    skipped: Vec<Skipped>,
    /// One per directory recon could not list, or whose `.include` or
    /// `.ignore` file it could not read. It reads no set file of that
    /// directory, and goes on to the next one (#630).
    errors: Vec<Error>,
}

/// [`set_files`], and with `report` the set files and directories it
/// passed over. Only `--print-startup` asks for those, so a normal start
/// keeps no record of a file it does not read.
fn walk(own: Option<PathBuf>, dirs: &[PathBuf], personal: &DirLists, report: bool) -> Walk {
    let mut skipped = Vec::new();
    let mut errors = Vec::new();
    let own_dir = own.as_deref().and_then(Path::parent).map(Path::to_path_buf);
    let mut files: Vec<PathBuf> = own.into_iter().collect();
    let mut seen: std::collections::HashSet<PathBuf> = files
        .iter()
        .map(|file| crate::path::lexical_absolute(file))
        .collect();
    for dir in own_dir.iter().chain(dirs) {
        let personal = personal.get(&dir_key(dir, None));
        match dir_set_files(dir, personal, report.then_some(&mut skipped)) {
            Ok(found) => {
                for file in found {
                    if seen.insert(crate::path::lexical_absolute(&file)) {
                        files.push(file);
                    }
                }
            }
            Err(err) => errors.push(err),
        }
    }
    Walk {
        files,
        skipped,
        errors,
    }
}

/// The personal lists of `config.toml`'s `[filter_dirs]`, by directory
/// (#603).
pub type DirLists = BTreeMap<PathBuf, Lists>;

/// `[filter_dirs]` keyed as [`set_files`] looks a directory up, by
/// [`dir_key`]: `~` expanded against `home`.
fn keyed(personal: &DirLists, home: Option<&str>) -> DirLists {
    personal
        .iter()
        .map(|(dir, lists)| (dir_key(dir, home), lists.clone()))
        .collect()
}

/// Which set files of one directory recon reads (#603): a directory's
/// `.include` and `.ignore` files, or its `[filter_dirs]` table.
#[derive(Deserialize, Debug, Default, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Lists {
    /// When there is a list, only a file a pattern here matches is read.
    /// An empty list reads no file; no list reads every file.
    pub include: Option<Vec<Glob>>,
    /// A file a pattern here matches is not read, even when `include`
    /// matches it too.
    #[serde(default)]
    pub ignore: Vec<Glob>,
}

impl Lists {
    /// These lists and `more`'s together: a pattern in either counts.
    fn and(mut self, more: &Self) -> Self {
        if let Some(include) = &more.include {
            self.include
                .get_or_insert_with(Vec::new)
                .extend(include.iter().cloned());
        }
        self.ignore.extend(more.ignore.iter().cloned());
        self
    }

    /// Whether the set file named `name` is read. A pattern matches the
    /// name alone, so one with a `/` matches no file.
    fn selects(&self, name: &str) -> bool {
        let name = Path::new(name);
        let included = self
            .include
            .as_ref()
            .is_none_or(|include| include.iter().any(|glob| glob.matches(name)));
        included && !self.ignore.iter().any(|glob| glob.matches(name))
    }
}

/// A directory's own lists: its `.include` and `.ignore` files.
fn dir_lists(dir: &Path) -> Result<Lists, Error> {
    Ok(Lists {
        include: read_patterns(&dir.join(".include"))?,
        ignore: read_patterns(&dir.join(".ignore"))?.unwrap_or_default(),
    })
}

/// The globs of a `.include` or `.ignore` file, one per line, or `None`
/// when there is no such file.
fn read_patterns(path: &Path) -> Result<Option<Vec<Glob>>, Error> {
    let Some(text) = read_optional(path)? else {
        return Ok(None);
    };
    let mut globs = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        globs.push(line.parse().map_err(|message| Error::Pattern {
            path: path.to_path_buf(),
            line: index + 1,
            message,
        })?);
    }
    Ok(Some(globs))
}

/// One directory's set files, `filters.toml` first and the rest in name
/// order, as [`set_files`] describes: those that its lists, with
/// `personal` added, select. Each set file they do not select, and the
/// directory itself when it is not there, go into `skipped`.
fn dir_set_files(
    dir: &Path,
    personal: Option<&Lists>,
    mut skipped: Option<&mut Vec<Skipped>>,
) -> Result<Vec<PathBuf>, Error> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(source) if source.kind() == std::io::ErrorKind::NotFound => {
            log::debug!(target: crate::config::LOAD_LOG, "no filter sets directory at {}", dir.display());
            if let Some(skipped) = skipped {
                skipped.push(Skipped {
                    path: dir.to_path_buf(),
                    reason: "no such directory",
                });
            }
            return Ok(Vec::new());
        }
        Err(source) => {
            return Err(Error::ReadDir {
                path: dir.to_path_buf(),
                source,
            });
        }
    };
    // After the listing, so a file in the directory's place is a `ReadDir`
    // error, as before #603.
    let mut lists = dir_lists(dir)?;
    if let Some(personal) = personal {
        lists = lists.and(personal);
    }
    let mut found = Vec::new();
    let first_skip = skipped.as_ref().map_or(0, |skipped| skipped.len());
    for entry in entries {
        let entry = entry.map_err(|source| Error::ReadDir {
            path: dir.to_path_buf(),
            source,
        })?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if name != FILE && !(name.len() > SUFFIX.len() && name.ends_with(SUFFIX)) {
            continue;
        }
        // Before the `stat` below: a file the lists do not select costs
        // nothing, in a directory of thousands.
        if !lists.selects(name) {
            log::debug!(target: crate::config::LOAD_LOG, "{name} in {} is not selected; not read", dir.display());
            if let Some(skipped) = skipped.as_deref_mut() {
                skipped.push(Skipped {
                    path: entry.path(),
                    reason: "not selected by .include or .ignore",
                });
            }
            continue;
        }
        // `Path::is_file` follows a symlink, so a linked file counts;
        // a directory that happens to carry the suffix does not.
        let path = entry.path();
        if path.is_file() {
            found.push(path);
        }
    }
    found.sort_by_key(|path| (path.file_name() != Some(FILE.as_ref()), path.clone()));
    if let Some(skipped) = skipped {
        skipped[first_skip..].sort_by(|a, b| a.path.cmp(&b.path));
    }
    if found.is_empty() {
        log::debug!(target: crate::config::LOAD_LOG, "no *{SUFFIX} files in {}", dir.display());
    }
    Ok(found)
}

/// A file's text, or `None` when it is not there. Only that one kind of
/// error is forgiven — a permission error or a directory in the file's
/// place is real.
fn read_optional(path: &Path) -> Result<Option<String>, Error> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(source) if source.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(source) => Err(Error::Read {
            path: path.to_path_buf(),
            source,
        }),
    }
}

/// What one set file holds: its sets, and its pack when it has one.
type FileParts = (Vec<LoadedSet>, Option<Pack>);

/// Read and parse one file, as [`parse_file`] leaves it, or `None` when
/// the file is not there: no sets and no pack.
fn read_file(path: &Path) -> Result<Option<FileParts>, Error> {
    // A missing file is the overwhelmingly common case, and not a failure:
    // recon runs with the scratch set and the built-in one.
    let Some(text) = read_optional(path)? else {
        log::debug!(target: crate::config::LOAD_LOG, "no filter sets file at {}", path.display());
        return Ok(None);
    };
    // Which file was read is the first thing anyone asks when a set does
    // not appear; absence is logged too, since "no file" and "the wrong
    // file" look identical from the pane (#83).
    log::debug!(target: crate::config::LOAD_LOG, "reading filter sets from {}", path.display());
    parse_file(&text, path).map(Some)
}

/// Read and parse one file. A file that is not there is no sets.
#[cfg(test)]
fn load_from(path: &Path) -> Result<Vec<LoadedSet>, Error> {
    Ok(load_all(&[path.to_path_buf()]).strict()?.sets)
}

/// What the set files hold: the sets, and the packs (#602).
#[derive(Debug, Default)]
pub struct Loaded {
    /// In pane order.
    pub sets: Vec<LoadedSet>,
    /// One per file with commands or rows, highest precedence first.
    pub packs: Vec<Pack>,
    /// Each set file read, highest precedence first (#628).
    pub files: Vec<PathBuf>,
    /// The directories of the filter path, in order (#628).
    pub dirs: Vec<PathBuf>,
    /// The set files and directories on the filter path not read, and why.
    /// Empty unless [`load_file`] was asked to report them.
    pub skipped: Vec<Skipped>,
    /// Every file or directory recon could not read, in the order of the
    /// filter path. Its sets and its pack are not in `sets` and `packs`;
    /// the rest of the load goes on, so that one run shows every error
    /// (#630).
    pub errors: Vec<Error>,
}

#[cfg(test)]
impl Loaded {
    /// `self`, or its first error.
    fn strict(mut self) -> Result<Self, Error> {
        let errors = std::mem::take(&mut self.errors);
        crate::config::first_error(self, errors)
    }
}

/// Read every file in `files`, highest precedence first, into one list.
///
/// A set whose name an earlier file already gave is shadowed, the way a
/// later `PATH` entry is: it is dropped whole, never merged, so what a set
/// holds can always be read from one file (#46). The built-in set's table
/// shadows the same way. Every file is still read and validated, shadowed
/// sets included — an error in any of them refuses to start, for the
/// reason `Config::load` gives, and a broken team file should not wait to
/// be found until the personal set shadowing it is deleted. A file with an
/// error is left out whole, and recorded in [`Loaded::errors`].
fn load_all(files: &[PathBuf]) -> Loaded {
    let mut sets: Vec<LoadedSet> = Vec::new();
    let mut packs = Vec::new();
    let mut read = Vec::new();
    let mut errors = Vec::new();
    for file in files {
        let (file_sets, pack) = match read_file(file) {
            Ok(Some(parts)) => parts,
            Ok(None) => continue,
            Err(err) => {
                errors.push(err);
                continue;
            }
        };
        read.push(file.clone());
        packs.extend(pack);
        for set in file_sets {
            if let Some(winner) = sets.iter().find(|seen| seen.name == set.name) {
                log::debug!(
                    target: crate::config::LOAD_LOG,
                    "set {:?} in {} is shadowed by the one in {}",
                    set.name,
                    set.path.display(),
                    winner.path.display()
                );
                continue;
            }
            sets.push(set);
        }
    }
    Loaded {
        sets: finish(sets),
        packs,
        files: read,
        errors,
        ..Loaded::default()
    }
}

/// The file layer. Call before the terminal is initialised: an error in
/// [`Loaded::errors`] refuses to start, for the reason `Config::load` gives. `filter_path` is
/// `--filter-path` or `RECON_FILTER_PATH`, as clap resolved it; `personal`
/// is `[filter_dirs]`, keyed as the file writes each directory. With
/// `report`, [`Loaded::skipped`] lists what the walk passed over.
#[must_use]
pub fn load_file(filter_path: Option<&str>, personal: &DirLists, report: bool) -> Loaded {
    let own = path();
    if own.is_none() {
        log::debug!(target: crate::config::LOAD_LOG, "no config home ($XDG_CONFIG_HOME, $HOME unset); no filters.toml read");
    }
    let home = std::env::var("HOME").ok();
    let dirs = search_path_from(filter_path, home.as_deref());
    let walk = walk(own, &dirs, &keyed(personal, home.as_deref()), report);
    let mut loaded = load_all(&walk.files);
    let mut errors = walk.errors;
    errors.append(&mut loaded.errors);
    Loaded {
        dirs,
        skipped: walk.skipped,
        errors,
        ..loaded
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(text: &str) -> Vec<LoadedSet> {
        parse(text, Path::new("t/filters.toml")).expect("valid file")
    }

    fn rejected(text: &str) -> String {
        parse(text, Path::new("t/filters.toml"))
            .expect_err("invalid file")
            .to_string()
    }

    const MINIMAL: &str = "[sets.a]\n[[sets.a.filters]]\npattern = 'foo'\n";

    // ---- names `--set NAME:LIST` reads (#441) -------------------------------

    /// Only a filter given a `name` can be named on the command line.
    #[test]
    fn a_filter_is_named_only_when_the_file_gives_a_name() {
        let sets = parsed(
            "[sets.a]\n[[sets.a.filters]]\npattern = 'x'\n\
             [[sets.a.filters]]\nname = 'warm'\npattern = 'y'\n",
        );
        assert!(!sets[0].filters[0].named);
        assert!(sets[0].filters[1].named);
        assert_eq!(sets[0].item_filter_names(), ["warm"]);
    }

    #[test]
    fn a_comma_in_a_filter_name_is_rejected() {
        let message = rejected("[sets.a]\n[[sets.a.filters]]\nname = 'a,b'\npattern = 'x'\n");
        assert_eq!(
            message,
            "invalid filter sets file t/filters.toml: [sets.a] filter 'a,b': \
             a filter's `name` cannot contain a comma"
        );
    }

    /// An alias chains commands with `;` (#555), so no name can hold one.
    #[test]
    fn a_semicolon_in_a_filter_name_is_rejected() {
        let message = rejected("[sets.a]\n[[sets.a.filters]]\nname = 'a;b'\npattern = 'x'\n");
        assert_eq!(
            message,
            "invalid filter sets file t/filters.toml: [sets.a] filter 'a;b': \
             a filter's `name` cannot contain a `;`"
        );
    }

    #[test]
    fn a_semicolon_in_a_set_name_is_rejected() {
        let message = rejected("[sets.'a;b']\n[[sets.'a;b'.filters]]\npattern = 'x'\n");
        assert_eq!(
            message,
            "invalid filter sets file t/filters.toml: [sets.a;b]: \
             a set's name cannot contain a `;`"
        );
    }

    #[test]
    fn a_semicolon_in_a_profile_name_is_rejected() {
        let message = rejected(
            "[sets.a]\n[sets.a.profiles]\n'p;q' = ['x']\n[[sets.a.filters]]\nname = 'x'\npattern = 'x'\n",
        );
        assert_eq!(
            message,
            "invalid filter sets file t/filters.toml: [sets.a]: \
             profile \"p;q\": a profile name cannot contain a `;`"
        );
    }

    /// A pattern is not a name `--set` reads, so a comma in it is fine.
    #[test]
    fn a_comma_in_a_pattern_is_accepted() {
        let sets = parsed("[sets.a]\n[[sets.a.filters]]\npattern = 'x{1,2}'\n");
        assert_eq!(sets[0].filters[0].name, "x{1,2}");
    }

    /// `--set +NAME` keeps a set's state (#538), so a set name cannot start
    /// with `+`; and `@all` is the item for every filter, so no profile or
    /// filter can have that name.
    #[test]
    fn a_plus_set_name_and_an_at_all_name_are_rejected() {
        let message = rejected("[sets.'+a']\n[[sets.'+a'.filters]]\npattern = 'x'\n");
        assert!(
            message.contains("a set's name cannot start with `+`"),
            "{message}"
        );

        let message = rejected(
            "[sets.a]\n[sets.a.profiles]\n'@all' = ['x']\n[[sets.a.filters]]\nname = 'x'\npattern = 'x'\n",
        );
        assert!(
            message.contains("\"@all\" is the item for every filter"),
            "{message}"
        );

        let message = rejected("[sets.a]\n[[sets.a.filters]]\nname = '@all'\npattern = 'x'\n");
        assert!(
            message.contains("\"@all\" is the item for every filter"),
            "{message}"
        );
    }

    /// `@none` is the item that turns every filter off (#726), so no
    /// profile or filter can have that name.
    #[test]
    fn an_at_none_profile_or_filter_name_is_rejected() {
        let message = rejected(
            "[sets.a]\n[sets.a.profiles]\n'@none' = ['x']\n[[sets.a.filters]]\nname = 'x'\npattern = 'x'\n",
        );
        assert!(
            message.contains("\"@none\" is the item for no filter"),
            "{message}"
        );

        let message = rejected("[sets.a]\n[[sets.a.filters]]\nname = '@none'\npattern = 'x'\n");
        assert!(
            message.contains("\"@none\" is the item for no filter"),
            "{message}"
        );
    }

    /// A set name cannot start with `@`: `@all` after `unlist` is every set
    /// (#563), and `@` at the start of a name is kept for variable
    /// expansion later.
    #[test]
    fn an_at_sign_at_the_start_of_a_set_name_is_rejected() {
        let message = rejected("[sets.'@all']\n[[sets.'@all'.filters]]\npattern = 'x'\n");
        assert!(
            message.contains("[sets.@all]"),
            "the message does not name the set: {message}"
        );
        assert!(
            message.contains("a set's name cannot start with `@`"),
            "{message}"
        );
    }

    #[test]
    fn a_comma_in_a_profile_name_is_rejected() {
        let message = rejected(
            "[sets.a]\n[sets.a.profiles]\n'p,q' = ['x']\n[[sets.a.filters]]\nname = 'x'\npattern = 'x'\n",
        );
        assert!(message.contains("[sets.a]"), "{message}");
        assert!(
            message.contains("profile \"p,q\": a profile name cannot contain a comma"),
            "{message}"
        );
    }

    /// Every name that is both a profile and a named filter of one set is
    /// listed, with the set and the file.
    #[test]
    fn a_profile_and_a_filter_of_one_name_are_rejected() {
        let message = rejected(
            "[sets.a]\n[sets.a.profiles]\nINFO = ['INFO']\nWARN = ['WARN']\nok = ['INFO']\n\
             [[sets.a.filters]]\nname = 'INFO'\npattern = 'i'\n\
             [[sets.a.filters]]\nname = 'WARN'\npattern = 'w'\n",
        );
        assert_eq!(
            message,
            "invalid filter sets file t/filters.toml: [sets.a]: \"INFO\", \"WARN\" are each \
             both a profile and a filter in this set; rename one so `--set` can tell them apart"
        );
    }

    /// A filter with no `name` is not a candidate: its pattern may equal a
    /// profile name. Names in different sets never clash, and case counts.
    #[test]
    fn only_a_named_filter_of_the_same_set_clashes() {
        let sets = parsed(
            "[sets.a]\n[sets.a.profiles]\ntriage = ['triage']\n\
             [[sets.a.filters]]\npattern = 'triage'\n\
             [sets.b]\n[sets.b.profiles]\nwarning = ['WARNING']\n\
             [[sets.b.filters]]\nname = 'triage'\npattern = 't'\n\
             [[sets.b.filters]]\nname = 'WARNING'\npattern = 'w'\n",
        );
        assert_eq!(sets.len(), 3, "a, b and the built-in set");
    }

    /// The built-in set's profiles must not reuse a kind name.
    #[test]
    fn a_builtin_profile_named_for_a_kind_is_rejected() {
        let message = rejected("[sets.code]\n[sets.code.profiles]\nfunctions = ['functions']\n");
        assert!(message.contains("[sets.code]"), "{message}");
        assert!(
            message.contains("\"functions\" is both a profile and a filter"),
            "{message}"
        );
    }

    /// The built-in set is the loader's to supply (#220): a file that never
    /// names it still yields it, at its defaults, so `--set code` is
    /// validated against the same list `with_sets` builds from.
    #[test]
    fn an_empty_file_has_only_the_builtin_set() {
        let sets = parsed("");
        assert_eq!(sets.len(), 1);
        let builtin = &sets[0];
        assert!(builtin.builtin);
        assert_eq!(builtin.name, crate::filter::CODE_SET);
        assert_eq!(builtin.priority, DEFAULT_PRIORITY);
        assert!(!builtin.autoload);
        assert!(builtin.profiles.is_empty());
        assert!(builtin.filters.is_empty());
    }

    #[test]
    fn a_minimal_set_takes_every_default() {
        let sets = parsed(MINIMAL);
        assert_eq!(sets.len(), 2, "the set and the built-in one");
        let a = &sets[0];
        assert_eq!(a.name, "a");
        assert_eq!(a.path, Path::new("t/filters.toml"));
        assert_eq!(a.priority, DEFAULT_PRIORITY);
        assert!(!a.autoload);
        assert!(a.profiles.is_empty());
        assert_eq!(a.filters[0].name, "foo", "name falls back to the pattern");
        assert_eq!(a.filters[0].sense, Sense::Include);
        assert_eq!(a.filters[0].colour, None);
    }

    #[test]
    fn every_key_is_read() {
        let sets = parsed(
            r#"
[sets.w]
priority = 10
autoload = true
mode = "or"
[sets.w.profiles]
default = ["assoc"]
[[sets.w.filters]]
name = "assoc"
pattern = 'wlan\d+: associated'
colour = "red"
[[sets.w.filters]]
pattern = 'retry'
sense = "exclude"
[[sets.w.filters]]
pattern = 'beacon'
sense = "context"
"#,
        );
        let w = &sets[0];
        assert_eq!((w.priority, w.autoload), (10, true));
        assert_eq!(w.profiles["default"], vec!["assoc".to_string()]);
        assert_eq!(w.filters[0].colour, Some(ratatui::style::Color::Red));
        assert_eq!(
            w.filters[0].predicate.display(),
            r"wlan\d+: associated",
            "a literal string keeps its backslashes"
        );
        assert_eq!(w.filters[1].sense, Sense::Exclude);
        assert_eq!(w.filters[1].name, "retry");
        assert_eq!(w.filters[2].sense, Sense::Context);
    }

    #[test]
    fn a_filters_neighbor_count_is_read_and_defaults_to_zero() {
        let sets = parsed(
            r"
[sets.n]
[[sets.n.filters]]
pattern = 'ok'
before = 2
after = 3
[[sets.n.filters]]
pattern = 'plain'
",
        );
        let n = sets.iter().find(|set| set.name == "n").expect("set n");
        assert_eq!(
            n.filters[0].neighbor,
            Neighbor {
                before: 2,
                after: 3
            }
        );
        assert_eq!(n.filters[1].neighbor, Neighbor::default());
    }

    #[test]
    fn a_neighbor_count_on_a_non_include_filter_is_refused() {
        let err = parse(
            "[sets.n]\n[[sets.n.filters]]\npattern = 'x'\nsense = 'exclude'\nafter = 3\n",
            Path::new("t/filters.toml"),
        )
        .expect_err("a count on exclude is invalid");
        assert!(err.to_string().contains("include"), "{err}");
    }

    #[test]
    fn append_set_writes_a_filters_neighbor_count_and_omits_it_at_default() {
        let after = append_set(
            "",
            &SetToSave {
                name: "s",
                filters: vec![
                    FilterToSave {
                        neighbor: Neighbor {
                            before: 0,
                            after: 3,
                        },
                        ..FilterToSave::new("after3", Sense::Include)
                    },
                    FilterToSave::new("plain", Sense::Include),
                ],
                default: vec![],
            },
        )
        .expect("edits");
        assert!(after.contains("after = 3"), "{after}");
        assert!(
            !after.contains("before"),
            "no before key at the default:\n{after}"
        );
        assert!(!after.contains("neighbor"), "no grouping key:\n{after}");
    }

    #[test]
    fn sets_sort_by_priority_then_name() {
        let sets = parsed(
            "[sets.zebra]\npriority = 10\n[[sets.zebra.filters]]\npattern = 'z'\n\
             [sets.beta]\n[[sets.beta.filters]]\npattern = 'b'\n\
             [sets.alpha]\n[[sets.alpha.filters]]\npattern = 'a'\n",
        );
        let names: Vec<&str> = sets.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(
            names,
            ["zebra", "alpha", "beta", "code"],
            "the built-in set sorts among the file's by the same rule"
        );
    }

    #[test]
    fn a_bad_pattern_names_the_file_set_and_filter() {
        let message = rejected("[sets.a]\n[[sets.a.filters]]\npattern = '('\n");
        assert!(message.contains("t/filters.toml"), "{message}");
        assert!(message.contains("[sets.a]"), "{message}");
        assert!(message.contains("filter '('"), "{message}");
    }

    /// A reference (#473) is not a regex, and a target that is missing is
    /// broken, not an error: one renamed filter in an org file must not
    /// stop recon (ADR 0008).
    #[test]
    fn a_reference_loads_even_when_its_target_is_missing() {
        let sets = parse(
            "[sets.team]\n[[sets.team.filters]]\nname = 'u'\npattern = '${org:Summary}.*Updates'\n",
            Path::new("t"),
        )
        .expect("loads");
        let team = sets.iter().find(|set| set.name == "team").expect("team");
        assert_eq!(
            team.filters[0].predicate.display(),
            "${org:Summary}.*Updates"
        );
    }

    #[test]
    fn a_bad_pattern_beside_a_reference_is_still_rejected() {
        let message = rejected("[sets.a]\n[[sets.a.filters]]\npattern = '${b:c}('\n");
        assert!(message.contains("filter '${b:c}('"), "{message}");
    }

    #[test]
    fn a_bad_colour_explains_the_forms() {
        let message = rejected("[sets.a]\n[[sets.a.filters]]\npattern = 'x'\ncolour = 'reddish'\n");
        assert!(message.contains("hex triple"), "{message}");
        assert!(message.contains("filter 'x'"), "{message}");
    }

    #[test]
    fn duplicate_names_are_rejected_after_the_fallback() {
        let message = rejected(
            "[sets.a]\n[[sets.a.filters]]\npattern = 'x'\n[[sets.a.filters]]\nname = 'x'\npattern = 'y'\n",
        );
        assert!(message.contains("two filters named \"x\""), "{message}");
    }

    #[test]
    fn a_profile_must_name_real_filters() {
        let message = rejected(
            "[sets.a]\n[sets.a.profiles]\ndefault = ['nope']\n[[sets.a.filters]]\npattern = 'x'\n",
        );
        assert!(message.contains("profile \"default\""), "{message}");
        assert!(message.contains("\"nope\""), "{message}");
    }

    /// `[sets.code]` positions and switches the built-in set (#127)
    /// and may carry profiles over its filters' display names (#220); what
    /// it may not do is add filters, which are recon's.
    #[test]
    fn a_builtin_set_table_carries_priority_autoload_and_profiles() {
        let sets = parsed("[sets.code]\npriority = 80\nautoload = true\n");
        assert_eq!(sets.len(), 1, "the table stands in for the default");
        assert!(sets[0].builtin);
        assert_eq!((sets[0].priority, sets[0].autoload), (80, true));
        assert!(sets[0].filters.is_empty());
        assert!(
            rejected("[sets.code]\n[[sets.code.filters]]\npattern = 'x'\n").contains("built-in")
        );
        let sets = parsed(
            "[sets.code]\n[sets.code.profiles]\ndefault = ['functions']\n\
             typedefs = ['types', 'structs', 'enums']\n",
        );
        assert_eq!(sets.len(), 1);
        assert_eq!(sets[0].profiles["default"], vec!["functions".to_string()]);
        assert_eq!(sets[0].profiles["typedefs"].len(), 3);
        // An empty table is fine: it names the set and changes nothing.
        assert!(parsed("[sets.code]\n")[0].builtin);
    }

    /// A built-in profile's members are checked against the kinds, the same
    /// way a file set's are checked against its filters, and the message
    /// lists what the names are — nothing in the file shows them.
    #[test]
    fn a_builtin_profile_must_name_code_item_kinds() {
        let message = rejected("[sets.code]\n[sets.code.profiles]\ntypedefs = ['types', 'nope']\n");
        assert!(message.contains("[sets.code]"), "{message}");
        assert!(message.contains("profile \"typedefs\""), "{message}");
        assert!(message.contains("\"nope\""), "{message}");
        assert!(message.contains("functions"), "lists the kinds: {message}");
        assert!(message.contains("sections"), "lists the kinds: {message}");
    }

    /// `Error::Invalid` names the filter by its `name` when it has one (#200);
    /// the pattern is the fallback, not the rule.
    #[test]
    fn a_bad_filter_is_named_by_its_name_when_it_has_one() {
        let message = rejected("[sets.a]\n[[sets.a.filters]]\nname = 'opener'\npattern = '('\n");
        assert!(message.contains("filter 'opener'"), "{message}");
        assert!(!message.contains("filter '('"), "{message}");
        let message = rejected(
            "[sets.a]\n[[sets.a.filters]]\nname = 'warm'\npattern = 'x'\ncolour = 'reddish'\n",
        );
        assert!(message.contains("filter 'warm'"), "{message}");
    }

    #[test]
    fn a_set_needs_a_filter() {
        assert!(rejected("[sets.a]\n").contains("no filters"));
    }

    #[test]
    fn mode_accepts_only_or() {
        assert!(
            parse(
                "[sets.a]\nmode = 'or'\n[[sets.a.filters]]\npattern = 'x'\n",
                Path::new("t")
            )
            .is_ok()
        );
        assert!(
            rejected("[sets.a]\nmode = 'and'\n[[sets.a.filters]]\npattern = 'x'\n")
                .contains("mode \"and\"")
        );
    }

    #[test]
    fn an_unknown_key_is_rejected() {
        assert!(
            rejected("[sets.a]\ncolor = 'red'\n[[sets.a.filters]]\npattern = 'x'\n")
                .contains("color")
        );
        assert!(
            rejected("[sets.a]\n[[sets.a.filters]]\npattern = 'x'\ncolor = 'red'\n")
                .contains("color")
        );
    }

    #[test]
    fn an_empty_set_name_is_rejected() {
        assert!(rejected("[sets.\"\"]\n[[sets.\"\".filters]]\npattern = 'x'\n").contains("empty"));
    }

    // ---- saving (#131) -----------------------------------------------------

    /// `engine = 'advanced'` (#474): Oniguruma reads the pattern, so
    /// lookaround loads; without the key the same pattern is refused.
    #[test]
    fn engine_advanced_loads_lookaround() {
        let sets = parsed(
            "[sets.a]\n[[sets.a.filters]]\npattern = '^(?=.*a)(?=.*b)'\nengine = 'advanced'\n\
             [[sets.a.filters]]\npattern = 'plain'\nengine = 'standard'\n",
        );
        assert_eq!(sets[0].filters[0].predicate.engine(), Engine::Advanced);
        assert_eq!(sets[0].filters[1].predicate.engine(), Engine::Standard);
        assert!(
            rejected("[sets.a]\n[[sets.a.filters]]\npattern = '(?=a)'\n").contains("(?=a)"),
            "the standard engine has no lookaround"
        );
    }

    #[test]
    fn an_unknown_engine_is_rejected() {
        let message = rejected("[sets.a]\n[[sets.a.filters]]\npattern = 'x'\nengine = 'pcre'\n");
        assert!(message.contains("advanced"), "{message}");
    }

    #[test]
    fn a_bad_advanced_pattern_names_the_filter() {
        let message = rejected(
            "[sets.a]\n[[sets.a.filters]]\nname = 'both'\npattern = '(?=a'\nengine = 'advanced'\n",
        );
        assert!(message.contains("both"), "{message}");
    }

    /// An advanced filter saves its engine; a standard one writes no key.
    #[test]
    fn append_set_writes_the_engine_of_an_advanced_filter() {
        let after = append_set(
            "",
            &SetToSave {
                name: "s",
                filters: vec![
                    FilterToSave {
                        engine: Engine::Advanced,
                        ..FilterToSave::new("(?<=a)b", Sense::Include)
                    },
                    FilterToSave::new("plain", Sense::Include),
                ],
                default: Vec::new(),
            },
        )
        .expect("edits");
        assert_eq!(after.matches("engine = \"advanced\"").count(), 1, "{after}");
        assert!(!after.contains("standard"), "{after}");
        let sets = parse(&after, Path::new("t")).expect("round-trips");
        let saved = sets.iter().find(|set| set.name == "s").expect("saved");
        assert_eq!(saved.filters[0].predicate.engine(), Engine::Advanced);
        assert_eq!(saved.filters[1].predicate.engine(), Engine::Standard);
    }

    /// The fourth sense (#547) reads, and saves back as it was read.
    #[test]
    fn a_require_filter_round_trips() {
        let after = append_set(
            "",
            &SetToSave {
                name: "hosts",
                filters: vec![FilterToSave::new("^Host: Zeus", Sense::Require)],
                default: vec![],
            },
        )
        .expect("edits");
        assert!(after.contains("sense = \"require\""), "{after}");

        let sets = parse(&after, Path::new("t")).expect("round-trips");
        let saved = sets.iter().find(|set| set.name == "hosts").expect("saved");
        assert_eq!(saved.filters[0].sense, Sense::Require);
    }

    /// A require row (#548) saves its base and its extra text as two
    /// keys, with no `engine`: `also` is always read by the advanced one.
    /// It reads back the same, with the profile naming it as the pane does.
    #[test]
    fn a_require_row_saves_its_base_and_text_as_two_keys() {
        let after = append_set(
            "",
            &SetToSave {
                name: "hosts",
                filters: vec![
                    FilterToSave {
                        also: Some("Zeus".into()),
                        engine: Engine::Advanced,
                        ..FilterToSave::new("^Host: ", Sense::Require)
                    },
                    FilterToSave {
                        also: Some(String::new()),
                        engine: Engine::Advanced,
                        ..FilterToSave::new("^Robot: ", Sense::Require)
                    },
                ],
                default: vec!["^Host:  & Zeus".into()],
            },
        )
        .expect("edits");
        assert!(
            after.contains("pattern = '^Host: '\nalso = 'Zeus'\n"),
            "{after}"
        );
        assert!(!after.contains("engine"), "{after}");

        let sets = parse(&after, Path::new("t")).expect("round-trips");
        let saved = sets.iter().find(|set| set.name == "hosts").expect("saved");
        let zeus = &saved.filters[0];
        assert_eq!(zeus.name, "^Host:  & Zeus");
        assert_eq!(zeus.predicate.typed(), Some("^Host: "));
        assert_eq!(zeus.predicate.also(), Some("Zeus"));
        assert_eq!(zeus.predicate.engine(), Engine::Advanced);
        assert_eq!(saved.filters[1].predicate.also(), Some(""));
    }

    #[test]
    fn also_with_the_standard_engine_is_rejected() {
        let message = rejected(
            "[sets.a]\n[[sets.a.filters]]\npattern = 'x'\nalso = 'y'\nengine = 'standard'\n",
        );
        assert!(message.contains("also"), "{message}");
    }

    #[test]
    fn append_set_preserves_comments_and_other_sets() {
        let before = "# my sets\n[sets.a]\n# keep me\n[[sets.a.filters]]\npattern = 'x'\n";
        let after = append_set(
            before,
            &SetToSave {
                name: "bug 57",
                filters: vec![
                    FilterToSave::new(r"\bERROR\b", Sense::Include),
                    FilterToSave::new("DEBUG", Sense::Exclude),
                    FilterToSave::new("ctx", Sense::Context),
                ],
                default: vec![r"\bERROR\b".into()],
            },
        )
        .expect("edits");
        assert!(
            after.starts_with(before),
            "existing text is untouched:\n{after}"
        );
        assert!(after.contains("[sets.\"bug 57\"]"), "{after}");
        assert!(
            after.contains(r"pattern = '\bERROR\b'"),
            "single-quoted literal:\n{after}"
        );
        assert!(after.contains("sense = \"exclude\""), "{after}");
        assert!(after.contains("sense = \"context\""), "{after}");
        assert!(
            after.contains(r"default = ['\bERROR\b']"),
            "the profile member is a literal string too:\n{after}"
        );
        assert!(!after.contains("autoload"), "{after}");
        assert!(
            !after.contains("\n[sets]\n"),
            "no bare [sets] header:\n{after}"
        );
        let sets = parse(&after, Path::new("t")).expect("round-trips");
        assert_eq!(sets.len(), 3, "a, bug 57 and the built-in set");
        assert_eq!(sets[1].name, "bug 57");
        assert_eq!(sets[1].filters[0].predicate.display(), r"\bERROR\b");
        assert_eq!(sets[1].profiles["default"], vec![r"\bERROR\b".to_string()]);
    }

    #[test]
    fn append_set_starts_an_empty_file() {
        let after = append_set(
            "",
            &SetToSave {
                name: "n",
                filters: vec![FilterToSave::new("x", Sense::Include)],
                default: vec![],
            },
        )
        .expect("edits");
        assert!(after.contains("[sets.n]"), "{after}");
        assert!(!after.contains("profiles"), "no empty default: {after}");
        assert!(parse(&after, Path::new("t")).is_ok());
    }

    /// `Table::insert` would replace an existing `[sets.<name>]`, comment
    /// and all. The caller checks the name against what it loaded, which is
    /// not the file as it is now (#154).
    #[test]
    fn append_set_refuses_a_name_the_file_already_holds() {
        let before = "# my file\n[sets.bug]\n[[sets.bug.filters]]\npattern = 'ORIGINAL'\n";
        let err = append_set(
            before,
            &SetToSave {
                name: "bug",
                filters: vec![FilterToSave::new("NEW", Sense::Include)],
                default: vec![],
            },
        )
        .expect_err("refused");
        assert!(
            err.contains("a set named \"bug\" is already in filters.toml"),
            "{err}"
        );
        assert!(err.contains("since recon started"), "{err}");
    }

    /// A pattern a literal string cannot hold falls back to a basic string,
    /// escaped, and still round-trips.
    #[test]
    fn a_pattern_with_a_quote_falls_back_to_a_basic_string() {
        let after = append_set(
            "",
            &SetToSave {
                name: "q",
                filters: vec![FilterToSave::new("it's", Sense::Include)],
                default: vec![],
            },
        )
        .expect("edits");
        assert!(after.contains("pattern = \"it's\""), "{after}");
        let sets = parse(&after, Path::new("t")).expect("round-trips");
        let q = sets
            .iter()
            .find(|set| set.name == "q")
            .expect("q was appended");
        assert_eq!(q.filters[0].predicate.display(), "it's");
    }

    #[test]
    fn the_path_sits_beside_config_toml() {
        assert_eq!(
            path_from(Some("/x"), Some("/h")),
            Some(PathBuf::from("/x/recon/filters.toml"))
        );
        assert_eq!(
            path_from(None, Some("/h")),
            Some(PathBuf::from("/h/.config/recon/filters.toml"))
        );
        assert_eq!(path_from(Some("relative"), None), None);
    }

    #[test]
    fn a_missing_file_is_the_builtin_set_alone() {
        // A claimed directory, so the path lives under the fixture root and
        // no other test can create the file behind this one's back (#343);
        // the file itself is never created — that is what the test is about.
        let dir = crate::fixtures::fixture_dir("missing-filters-parent");
        let sets = load_from(&dir.join("no-such-filters.toml")).expect("not an error");
        assert_eq!(sets.len(), 1);
        assert!(sets[0].builtin);
    }

    #[test]
    fn a_directory_in_the_files_place_is_an_error() {
        let dir = crate::fixtures::fixture_dir("filters-as-a-dir.toml");
        assert!(matches!(load_from(&dir), Err(Error::Read { .. })));
    }

    // ---- listed (#282) -----------------------------------------------------

    #[test]
    fn listed_defaults_to_true_and_can_be_false() {
        let file = "[sets.a]\n[[sets.a.filters]]\npattern = 'x'\n";
        let sets = parsed(file);
        assert!(
            sets.iter().all(|set| set.listed),
            "a, and the default built-in"
        );
        let sets = parsed(&format!(
            "{file}[sets.b]\nlisted = false\n[[sets.b.filters]]\npattern = 'y'\n"
        ));
        let b = sets.iter().find(|set| set.name == "b").expect("b");
        assert!(!b.listed);
    }

    /// The one contradiction the file is not refused for (ADR 0002).
    #[test]
    fn listed_false_with_autoload_true_is_accepted() {
        let sets = parsed(
            "[sets.a]\nlisted = false\nautoload = true\n[[sets.a.filters]]\npattern = 'x'\n",
        );
        assert_eq!((sets[0].listed, sets[0].autoload), (false, true));
    }

    #[test]
    fn a_builtin_set_table_accepts_listed() {
        let sets = parsed("[sets.code]\nlisted = false\n");
        assert!(sets[0].builtin);
        assert!(!sets[0].listed);
    }

    // ---- description (#284) ------------------------------------------------

    #[test]
    fn description_is_optional() {
        let sets = parsed(&format!(
            "{MINIMAL}[sets.b]\ndescription = 'Rust source'\n[[sets.b.filters]]\npattern = 'y'\n"
        ));
        let a = sets.iter().find(|set| set.name == "a").expect("a");
        let b = sets.iter().find(|set| set.name == "b").expect("b");
        assert_eq!(a.description, None);
        assert_eq!(b.description.as_deref(), Some("Rust source"));
    }

    #[test]
    fn a_builtin_set_table_accepts_description() {
        let sets = parsed("[sets.code]\ndescription = 'mine'\n");
        assert!(sets[0].builtin);
        assert_eq!(sets[0].description.as_deref(), Some("mine"));
    }

    #[test]
    fn a_description_of_more_than_one_line_is_refused() {
        let message = rejected(
            "[sets.a]\ndescription = \"\"\"one\ntwo\"\"\"\n[[sets.a.filters]]\npattern = 'x'\n",
        );
        assert!(message.contains("one line"), "{message}");
    }

    // ---- a filter's description and prompt (#317) --------------------------

    #[test]
    fn a_filter_reads_its_description_and_prompt() {
        let sets = parsed(
            "[sets.a]\n[[sets.a.filters]]\nname = 'bug57'\ndescription = 'Instances of bug #57'\n\
             prompt = 'Timeouts, except in DEMO runs'\npattern = 'ERROR.*timeout'\n\
             [[sets.a.filters]]\npattern = 'plain'\n",
        );
        let a = sets.iter().find(|set| set.name == "a").expect("a");
        assert_eq!(
            a.filters[0].description.as_deref(),
            Some("Instances of bug #57")
        );
        assert_eq!(
            a.filters[0].prompt.as_deref(),
            Some("Timeouts, except in DEMO runs")
        );
        assert_eq!(a.filters[1].description, None, "both keys are optional");
        assert_eq!(a.filters[1].prompt, None);
    }

    #[test]
    fn a_description_or_prompt_that_is_not_a_string_is_refused() {
        for key in ["description", "prompt"] {
            let message = rejected(&format!(
                "[sets.a]\n[[sets.a.filters]]\npattern = 'x'\n{key} = 3\n"
            ));
            assert!(message.contains("invalid filter sets file"), "{message}");
            assert!(message.contains(key), "{message}");
        }
    }

    #[test]
    fn a_filter_description_or_prompt_of_more_than_one_line_is_refused() {
        for key in ["description", "prompt"] {
            let message = rejected(&format!(
                "[sets.a]\n[[sets.a.filters]]\nname = 'n'\npattern = 'x'\n{key} = \"one\\ntwo\"\n"
            ));
            assert!(
                message.contains(&format!("filter 'n': `{key}` must be one line")),
                "{message}"
            );
        }
    }

    /// `S` writes what the editor gave a filter (#317), and the file loads
    /// back to the same fields; the `default` profile uses the name.
    #[test]
    fn append_set_writes_a_filters_name_description_and_prompt() {
        let after = append_set(
            "",
            &SetToSave {
                name: "s",
                filters: vec![
                    FilterToSave {
                        name: Some("bug57".into()),
                        description: Some("Instances of bug #57".into()),
                        prompt: Some("Timeouts, \"except\" in DEMO".into()),
                        ..FilterToSave::new("ERROR.*timeout", Sense::Include)
                    },
                    FilterToSave::new("plain", Sense::Include),
                ],
                default: vec!["bug57".into()],
            },
        )
        .expect("edits");
        assert!(after.contains("name = \"bug57\""), "{after}");
        assert!(
            !after.contains("name = \"plain\""),
            "no name key without a name:\n{after}"
        );
        let sets = parse(&after, Path::new("t")).expect("round-trips");
        let s = sets.iter().find(|set| set.name == "s").expect("s");
        assert_eq!(s.filters[0].name, "bug57");
        assert_eq!(
            s.filters[0].description.as_deref(),
            Some("Instances of bug #57")
        );
        assert_eq!(
            s.filters[0].prompt.as_deref(),
            Some("Timeouts, \"except\" in DEMO")
        );
        assert_eq!(s.filters[1].name, "plain");
        assert_eq!(s.filters[1].description, None);
        assert_eq!(s.profiles["default"], vec!["bug57".to_string()]);
    }

    // ---- generated_from (#321) ---------------------------------------------

    /// `generated_from` goes under the pattern, and loads back unchanged.
    #[test]
    fn append_set_writes_generated_from_and_parse_reads_it() {
        let after = append_set(
            "",
            &SetToSave {
                name: "s",
                filters: vec![
                    FilterToSave {
                        prompt: Some("timeouts".into()),
                        generated_from: Some("0123456789abcdef".into()),
                        ..FilterToSave::new("timeout", Sense::Include)
                    },
                    FilterToSave::new("plain", Sense::Include),
                ],
                default: Vec::new(),
            },
        )
        .expect("edits");
        assert!(
            after.contains("pattern = 'timeout'\ngenerated_from = \"0123456789abcdef\"\n"),
            "{after}"
        );
        assert_eq!(after.matches("generated_from").count(), 1, "{after}");
        let sets = parse(&after, Path::new("t")).expect("round-trips");
        let s = sets.iter().find(|set| set.name == "s").expect("s");
        assert_eq!(
            s.filters[0].generated_from.as_deref(),
            Some("0123456789abcdef")
        );
        assert_eq!(s.filters[1].generated_from, None);
    }

    /// Any text loads: a hash that does not agree only means the filter is
    /// not generated.
    #[test]
    fn any_generated_from_loads() {
        let sets =
            parsed("[sets.a]\n[[sets.a.filters]]\npattern = 'x'\ngenerated_from = 'not a hash'\n");
        let a = sets.iter().find(|set| set.name == "a").expect("a");
        assert_eq!(a.filters[0].generated_from.as_deref(), Some("not a hash"));
    }

    // ---- a filter's examples (#318) ----------------------------------------

    fn example(line: &str, must_match: bool) -> Example {
        Example {
            line: line.into(),
            must_match,
        }
    }

    #[test]
    fn a_filter_reads_its_examples_must_match_first() {
        let sets = parsed(
            "[sets.a]\n[[sets.a.filters]]\npattern = 'ERROR'\n\
             must_not_match = [\n    'INFO ok',\n]\n\
             must_match = [\n    'ERROR timeout',\n    'ERROR disk',\n    'ERROR disk',\n]\n\
             [[sets.a.filters]]\npattern = 'plain'\n",
        );
        let a = sets.iter().find(|set| set.name == "a").expect("a");
        assert_eq!(
            a.filters[0].examples,
            [
                example("ERROR timeout", true),
                example("ERROR disk", true),
                example("INFO ok", false),
            ],
            "a line twice in one array is one example"
        );
        assert!(a.filters[1].examples.is_empty(), "both keys are optional");
    }

    /// A pattern that fails its examples still loads: the filter editor is
    /// where the failure shows.
    #[test]
    fn a_filter_that_fails_its_examples_still_loads() {
        let sets = parsed("[sets.a]\n[[sets.a.filters]]\npattern = 'x'\nmust_match = ['y']\n");
        let a = sets.iter().find(|set| set.name == "a").expect("a");
        assert_eq!(a.filters[0].examples, [example("y", true)]);
    }

    #[test]
    fn an_example_line_in_both_arrays_is_refused() {
        let message = rejected(
            "[sets.a]\n[[sets.a.filters]]\nname = 'n'\npattern = 'x'\n\
             must_match = ['x y']\nmust_not_match = ['x y']\n",
        );
        assert!(
            message.contains("filter 'n': \"x y\" is in both `must_match` and `must_not_match`"),
            "{message}"
        );
    }

    #[test]
    fn an_example_of_more_than_one_line_or_not_a_string_is_refused() {
        let message = rejected(
            "[sets.a]\n[[sets.a.filters]]\nname = 'n'\npattern = 'x'\n\
             must_not_match = [\"one\\ntwo\"]\n",
        );
        assert!(
            message.contains("filter 'n': a line in `must_not_match` must be one line"),
            "{message}"
        );
        let message = rejected("[sets.a]\n[[sets.a.filters]]\npattern = 'x'\nmust_match = [3]\n");
        assert!(message.contains("invalid filter sets file"), "{message}");
        let message = rejected("[sets.a]\n[[sets.a.filters]]\npattern = 'x'\nmust_match = 'x'\n");
        assert!(message.contains("must_match"), "{message}");
    }

    /// #359: the refusal names the offending line, so a file to fix by
    /// hand does not require hunting for the entry first.
    #[test]
    fn a_refused_example_line_is_named() {
        let message = rejected(
            "[sets.a]\n[[sets.a.filters]]\nname = 'n'\npattern = 'x'\n\
             must_not_match = [\"one\\rtwo\"]\n",
        );
        assert!(
            message.contains(
                "filter 'n': a line in `must_not_match` must be one line of text: \"one\\rtwo\""
            ),
            "{message}"
        );
    }

    /// `S` writes each example on a line of its own, single-quoted where a
    /// literal string can hold it, and the file loads back to the same
    /// examples; the comments already in the file stay.
    #[test]
    fn append_set_writes_one_example_on_each_line_and_it_loads_again() {
        let before = "# my sets\n[sets.old]  # kept\n[[sets.old.filters]]\npattern = 'o'\n";
        let lines = [
            example(r"2026-09-28 ERROR [net] C:\temp timeout after 30s", true),
            example("it's a timeout", true),
            example("\u{1b}[31mcoloured\u{1b}[0m\ttabbed", true),
            example("INFO ok", false),
        ];
        let after = append_set(
            before,
            &SetToSave {
                name: "s",
                filters: vec![
                    FilterToSave {
                        examples: lines.to_vec(),
                        ..FilterToSave::new("timeout|coloured", Sense::Include)
                    },
                    FilterToSave::new("plain", Sense::Include),
                ],
                default: vec![],
            },
        )
        .expect("edits");
        assert!(after.starts_with(before), "{after}");
        assert!(
            after.contains(
                "must_match = [\n    '2026-09-28 ERROR [net] C:\\temp timeout after 30s',\n    \"it's a timeout\",\n"
            ),
            "{after}"
        );
        assert!(
            after.contains("must_not_match = [\n    'INFO ok',\n]\n"),
            "{after}"
        );
        assert_eq!(
            after.matches("must_match").count(),
            1,
            "no key for a filter without examples:\n{after}"
        );
        let sets = parse(&after, Path::new("t")).expect("round-trips");
        let s = sets.iter().find(|set| set.name == "s").expect("s");
        assert_eq!(s.filters[0].examples, lines);
        assert!(
            s.filters[1].examples.is_empty(),
            "{:?}",
            s.filters[1].examples
        );
    }

    // ---- RECON_FILTER_PATH (#46) -------------------------------------------

    /// A fresh directory under the one fixture root, so a rerun starts from
    /// what the test writes and nothing else. The `filter-path-` prefix keeps
    /// these names unique in the one registry: "ignore" alone is too generic
    /// to claim globally (#343).
    fn scratch_dir(name: &str) -> PathBuf {
        crate::fixtures::fixture_dir(&format!("filter-path-{name}"))
    }

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        std::fs::write(path, text).expect("write");
    }

    fn set_file(name: &str, pattern: &str) -> String {
        format!("[sets.{name}]\n[[sets.{name}.filters]]\npattern = '{pattern}'\n")
    }

    fn no_lists() -> DirLists {
        DirLists::new()
    }

    fn names(files: &[PathBuf]) -> Vec<&str> {
        files
            .iter()
            .map(|file| {
                file.file_name()
                    .and_then(|name| name.to_str())
                    .expect("a name")
            })
            .collect()
    }

    // ---- .include and .ignore (#603) ----------------------------------------

    #[test]
    fn an_ignore_file_drops_the_set_files_it_names() {
        let root = scratch_dir("ignore");
        let team = root.join("team");
        for name in ["a.filters.toml", "b.filters.toml", "broken.filters.toml"] {
            write(&team.join(name), "");
        }
        write(&team.join(".ignore"), "b.filters.toml\nbroken*\n");
        let files = set_files(None, std::slice::from_ref(&team), &no_lists()).expect("lists");
        assert_eq!(names(&files), ["a.filters.toml"]);
    }

    /// A community repository on the path: opt in to the packs you use.
    #[test]
    fn an_include_file_reads_only_the_set_files_it_names() {
        let root = scratch_dir("include");
        let team = root.join("team");
        for name in ["filters.toml", "bingrep.filters.toml", "other.filters.toml"] {
            write(&team.join(name), "");
        }
        write(&team.join(".include"), "# the one I use\n\n  bingrep.*  \n");
        let files = set_files(None, std::slice::from_ref(&team), &no_lists()).expect("lists");
        assert_eq!(names(&files), ["bingrep.filters.toml"]);
    }

    #[test]
    fn an_empty_include_file_reads_nothing() {
        let root = scratch_dir("include-empty");
        let team = root.join("team");
        write(&team.join("a.filters.toml"), "");
        write(&team.join(".include"), "# nothing yet\n");
        let files = set_files(None, std::slice::from_ref(&team), &no_lists()).expect("lists");
        assert!(files.is_empty(), "{files:?}");
    }

    #[test]
    fn ignore_wins_over_include() {
        let root = scratch_dir("ignore-wins");
        let team = root.join("team");
        for name in ["a.filters.toml", "b.filters.toml"] {
            write(&team.join(name), "");
        }
        write(&team.join(".include"), "*.filters.toml\n");
        write(&team.join(".ignore"), "b.filters.toml\n");
        let files = set_files(None, std::slice::from_ref(&team), &no_lists()).expect("lists");
        assert_eq!(names(&files), ["a.filters.toml"]);
    }

    /// The lists apply in the config directory too, but never to the file
    /// `S` writes: a saved set is always found again.
    #[test]
    fn the_config_directorys_lists_never_drop_filters_toml() {
        let root = scratch_dir("own-lists");
        let own = root.join("own").join(FILE);
        write(&own, "");
        write(&root.join("own/a.filters.toml"), "");
        write(&root.join("own/b.filters.toml"), "");
        write(&root.join("own/.ignore"), "filters.toml\na.*\n");
        let files = set_files(Some(own.clone()), &[], &no_lists()).expect("lists");
        assert_eq!(files, [own, root.join("own/b.filters.toml")]);
    }

    /// The gate runs before the read: a file no list selects costs nothing,
    /// and an error in it does not refuse to start.
    #[test]
    fn a_file_that_is_not_selected_is_never_read() {
        let root = scratch_dir("not-read");
        let team = root.join("team");
        write(&team.join("good.filters.toml"), &set_file("good", "x"));
        write(&team.join("broken.filters.toml"), "this is not toml [");
        write(&team.join(".ignore"), "broken*\n");
        let files = set_files(None, std::slice::from_ref(&team), &no_lists()).expect("lists");
        let sets = load_all(&files).strict().expect("loads").sets;
        assert!(sets.iter().any(|set| set.name == "good"));
    }

    #[test]
    fn a_bad_pattern_names_the_list_file_and_line() {
        let root = scratch_dir("bad-pattern");
        let team = root.join("team");
        write(&team.join("a.filters.toml"), "");
        write(&team.join(".include"), "# ok\na.*\n{a,b\n");
        let err = set_files(None, std::slice::from_ref(&team), &no_lists()).expect_err("refused");
        let text = err.to_string();
        assert!(text.contains(".include:3"), "{text}");
        assert!(text.contains("{a,b"), "{text}");
    }

    fn globs(texts: &[&str]) -> Vec<Glob> {
        texts
            .iter()
            .map(|text| text.parse().expect("a glob"))
            .collect()
    }

    /// `[filter_dirs]` adds to a shared directory's own lists: one more
    /// pack in, one broken pack out.
    #[test]
    fn personal_lists_add_to_the_directorys_lists() {
        let root = scratch_dir("personal");
        let team = root.join("team");
        for name in ["a.filters.toml", "b.filters.toml", "c.filters.toml"] {
            write(&team.join(name), "");
        }
        write(&team.join(".include"), "a.*\nb.*\n");
        let personal = DirLists::from([(
            dir_key(&team.join("x/.."), None),
            Lists {
                include: Some(globs(&["c.*"])),
                ignore: globs(&["b.*"]),
            },
        )]);
        let files = set_files(None, std::slice::from_ref(&team), &personal).expect("lists");
        assert_eq!(names(&files), ["a.filters.toml", "c.filters.toml"]);
    }

    /// A `[filter_dirs]` key names its directory as the path does: `~` is
    /// home, and a trailing `/` changes nothing.
    #[test]
    fn a_personal_key_finds_its_directory_by_tilde_and_trailing_slash() {
        let root = scratch_dir("personal-key");
        let home = crate::path::lexical_absolute(&root);
        let team = home.join("team");
        for name in ["a.filters.toml", "b.filters.toml"] {
            write(&team.join(name), "");
        }
        let personal = DirLists::from([(
            PathBuf::from("~/team/"),
            Lists {
                include: None,
                ignore: globs(&["a.*"]),
            },
        )]);
        let home = home.to_str().expect("a UTF-8 path");
        let dirs = search_path_from(Some("~/team"), Some(home));
        let files = set_files(None, &dirs, &keyed(&personal, Some(home))).expect("lists");
        assert_eq!(names(&files), ["b.filters.toml"]);
    }

    /// Patterns match the file name alone, as ADR 0019 says: one with a `/`
    /// matches no set file.
    #[test]
    fn a_pattern_matches_the_file_name_alone() {
        let root = scratch_dir("name-only");
        let team = root.join("team");
        write(&team.join("a.filters.toml"), "");
        write(&team.join(".ignore"), "**/a.filters.toml\n");
        let files = set_files(None, std::slice::from_ref(&team), &no_lists()).expect("lists");
        assert_eq!(names(&files), ["a.filters.toml"]);
    }

    /// A personal `include` alone gates a directory that has no `.include`.
    #[test]
    fn a_personal_include_gates_a_directory_with_no_include_file() {
        let root = scratch_dir("personal-only");
        let team = root.join("team");
        for name in ["a.filters.toml", "b.filters.toml"] {
            write(&team.join(name), "");
        }
        let personal = DirLists::from([(
            dir_key(&team, None),
            Lists {
                include: Some(globs(&["b.*"])),
                ignore: Vec::new(),
            },
        )]);
        let files = set_files(None, std::slice::from_ref(&team), &personal).expect("lists");
        assert_eq!(names(&files), ["b.filters.toml"]);
    }

    #[test]
    fn the_path_is_each_entry_in_order() {
        assert_eq!(
            search_path_from(Some("/team:/proj/.recon"), Some("/h")),
            [PathBuf::from("/team"), PathBuf::from("/proj/.recon")]
        );
        let path = search_path_from(None, Some("/h"));
        assert!(path.is_empty(), "{path:?}");
        let path = search_path_from(Some(""), Some("/h"));
        assert!(path.is_empty(), "{path:?}");
    }

    /// An empty entry means the current directory to `PATH`. Here it means
    /// nothing: a directory is read only when it is named.
    #[test]
    fn an_empty_entry_is_not_the_current_directory() {
        assert_eq!(
            search_path_from(Some(":/team::"), None),
            [PathBuf::from("/team")]
        );
    }

    /// Only a shell's first `~` in an assignment is expanded, and zsh
    /// expands none after a colon; recon expands each entry's itself.
    #[test]
    fn a_leading_tilde_is_home() {
        assert_eq!(
            search_path_from(Some("~/team:~"), Some("/h")),
            [PathBuf::from("/h/team"), PathBuf::from("/h")]
        );
        assert_eq!(
            search_path_from(Some("~/team"), None),
            [PathBuf::from("~/team")],
            "with no home, the entry is left as written"
        );
    }

    #[test]
    fn a_directory_named_twice_is_read_once() {
        assert_eq!(
            search_path_from(Some("/team:/other:/team/:/team/x/.."), None),
            [PathBuf::from("/team"), PathBuf::from("/other")]
        );
    }

    /// `filters.toml` first, then the `<name>.filters.toml` files in name
    /// order, in every directory (#309).
    #[test]
    fn a_directory_gives_filters_toml_then_its_set_files_in_name_order() {
        let root = scratch_dir("listing");
        let team = root.join("team");
        for name in [
            "triage.filters.toml",
            "deploy.filters.toml",
            "filters.toml",
            ".filters.toml",
            "notes.toml",
            "oldfilters.toml",
            "errors.filters.toml.bak",
        ] {
            write(&team.join(name), "");
        }
        std::fs::create_dir_all(team.join("dir.filters.toml")).expect("mkdir");
        let own = root.join("own").join(FILE);
        let files =
            set_files(Some(own.clone()), std::slice::from_ref(&team), &no_lists()).expect("lists");
        assert_eq!(
            files,
            [
                own,
                team.join("filters.toml"),
                team.join("deploy.filters.toml"),
                team.join("triage.filters.toml"),
            ]
        );
    }

    /// The config directory is read the way a directory on the path is,
    /// before the path, whether or not `filters.toml` is there (#309).
    #[test]
    fn the_config_directory_gives_its_set_files_too() {
        let root = scratch_dir("own-dir");
        let own = root.join("own").join(FILE);
        let team = root.join("team");
        write(&root.join("own/errors.filters.toml"), "");
        write(&root.join("own/config.toml"), "");
        write(&team.join("a.filters.toml"), "");
        let files =
            set_files(Some(own.clone()), std::slice::from_ref(&team), &no_lists()).expect("lists");
        assert_eq!(
            files,
            [
                own.clone(),
                root.join("own/errors.filters.toml"),
                team.join("a.filters.toml"),
            ]
        );
        write(&own, "");
        let again =
            set_files(Some(own.clone()), std::slice::from_ref(&team), &no_lists()).expect("lists");
        assert_eq!(again, files, "filters.toml is listed once, first");
    }

    /// The file `S` writes shadows its neighbors, so a saved set is the
    /// one found again by the next start (#309).
    #[test]
    fn filters_toml_shadows_a_set_file_beside_it() {
        let root = scratch_dir("own-first");
        let own = root.join("own").join(FILE);
        write(&own, &set_file("bug", "mine"));
        write(&root.join("own/a.filters.toml"), &set_file("bug", "theirs"));
        let sets = load_all(&set_files(Some(own.clone()), &[], &no_lists()).expect("lists"))
            .strict()
            .expect("loads")
            .sets;
        assert_eq!(sets[0].name, "bug");
        assert_eq!(sets[0].filters[0].predicate.display(), "mine");
        assert_eq!(sets[0].path, own);
    }

    /// The config directory named on the path as well is still read once.
    #[test]
    fn the_config_directory_on_the_path_is_read_once() {
        let root = scratch_dir("own-on-path");
        let own = root.join("own").join(FILE);
        write(&own, "");
        write(&root.join("own/x.filters.toml"), "");
        let files = set_files(
            Some(own.clone()),
            &[root.join("own"), root.join("own/"), root.join("own/../own")],
            &no_lists(),
        )
        .expect("lists");
        assert_eq!(files, [own, root.join("own/x.filters.toml")]);
    }

    #[test]
    fn a_missing_directory_on_the_path_is_no_files() {
        let root = scratch_dir("missing");
        let files = set_files(None, &[root.join("nowhere")], &no_lists()).expect("not an error");
        assert!(files.is_empty(), "{files:?}");
    }

    #[test]
    fn a_file_in_a_directorys_place_is_an_error() {
        let root = scratch_dir("not-a-dir");
        let file = root.join("team");
        write(&file, "");
        let err = set_files(None, std::slice::from_ref(&file), &no_lists()).expect_err("refused");
        assert!(matches!(err, Error::ReadDir { .. }));
        assert!(err.to_string().contains("directory"), "{err}");
    }

    #[test]
    fn an_earlier_file_shadows_a_later_one() {
        let root = scratch_dir("shadow");
        let own = root.join("own").join(FILE);
        let team = root.join("team");
        write(&own, &set_file("bug", "mine"));
        write(
            &team.join("a.filters.toml"),
            &format!("{}{}", set_file("bug", "theirs"), set_file("wifi", "wlan")),
        );
        write(&team.join("b.filters.toml"), &set_file("wifi", "later"));
        let files =
            set_files(Some(own.clone()), std::slice::from_ref(&team), &no_lists()).expect("lists");
        let sets = load_all(&files).strict().expect("loads").sets;
        let names: Vec<&str> = sets.iter().map(|set| set.name.as_str()).collect();
        assert_eq!(names, ["bug", "code", "wifi"]);
        assert_eq!(sets[0].filters[0].predicate.display(), "mine");
        assert_eq!(sets[0].path, own);
        assert_eq!(sets[2].filters[0].predicate.display(), "wlan");
        assert_eq!(sets[2].path, team.join("a.filters.toml"));
    }

    /// The built-in set's table shadows like any other, so the first file
    /// that names it decides it, and a file that does not name it does not
    /// hide a later one that does.
    #[test]
    fn the_builtin_table_comes_from_the_first_file_that_names_it() {
        let root = scratch_dir("builtin");
        let (own, team) = (root.join("own.toml"), root.join("team.toml"));
        write(&own, &set_file("a", "x"));
        write(&team, "[sets.code]\npriority = 7\n");
        let sets = load_all(&[own, team]).strict().expect("loads").sets;
        let builtins: Vec<&LoadedSet> = sets.iter().filter(|set| set.builtin).collect();
        assert_eq!(builtins.len(), 1);
        assert_eq!(builtins[0].priority, 7);
    }

    // ---- Packs (#602) ------------------------------------------------------

    #[test]
    fn a_set_file_is_a_pack_of_its_commands_and_rows() {
        let root = scratch_dir("pack");
        let file = root.join("mpegpack.filters.toml");
        write(
            &file,
            &format!(
                "{}[commands.beautiful]\nargv = ['mpegdump', '{{file}}']\n\n\
                 [[filetype]]\nglob = '*.mpg'\nviews = ['beautiful']\n",
                set_file("mpeg", "frame")
            ),
        );
        let loaded = load_all(std::slice::from_ref(&file))
            .strict()
            .expect("loads");
        assert!(loaded.sets.iter().any(|set| set.name == "mpeg"));
        assert_eq!(loaded.packs.len(), 1);
        let pack = &loaded.packs[0];
        assert_eq!(pack.name, "mpegpack");
        assert_eq!(pack.path, file);
        assert_eq!(pack.commands.0["beautiful"].argv, ["mpegdump", "{file}"]);
        assert_eq!(pack.filetypes.len(), 1);
        assert_eq!(pack.filetypes[0].label(), "*.mpg");
    }

    /// Saving a set into a pack file keeps the pack.
    #[test]
    fn a_set_saved_into_a_pack_file_keeps_its_commands_and_rows() {
        let path = Path::new("team/mpegpack.filters.toml");
        let before = "[commands.beautiful]\nargv = ['mpegdump', '{file}']\n\n\
                      [[filetype]]\nglob = '*.mpg'\nviews = ['beautiful']\n";
        let after = append_set(
            before,
            &SetToSave {
                name: "mine",
                filters: vec![FilterToSave::new("x", Sense::Include)],
                default: Vec::new(),
            },
        )
        .expect("appends");
        let (sets, pack) = parse_file(&after, path).expect("parses");
        assert!(sets.iter().any(|set| set.name == "mine"));
        let pack = pack.expect("still a pack");
        assert_eq!(pack.commands.0["beautiful"].argv, ["mpegdump", "{file}"]);
        assert_eq!(pack.filetypes.len(), 1);
    }

    /// A bare `filters.toml` is the pack `filters`.
    #[test]
    fn a_pack_is_named_by_its_file() {
        assert_eq!(pack_name(Path::new("a/mpegpack.filters.toml")), "mpegpack");
        assert_eq!(pack_name(Path::new("a/filters.toml")), "filters");
    }

    /// `pack:view` names a pack's view, so a colon in a command's own name
    /// would make that name mean two things.
    #[test]
    fn a_pack_command_name_with_a_colon_is_refused_with_its_file() {
        let root = scratch_dir("pack-colon");
        let file = root.join("mpegpack.filters.toml");
        write(&file, "[commands.'a:b']\nargv = ['x']\n");
        let err = load_all(std::slice::from_ref(&file))
            .strict()
            .expect_err("refused");
        let err = err.to_string();
        assert!(err.contains(&file.display().to_string()), "{err}");
        assert!(err.contains("`a:b`"), "{err}");
    }

    #[test]
    fn a_bad_file_on_the_path_refuses_with_its_own_path() {
        let root = scratch_dir("bad");
        let (own, team) = (root.join("own.toml"), root.join("team.toml"));
        write(&own, &set_file("a", "x"));
        write(&team, "[sets.b]\n");
        let err = load_all(&[own, team.clone()])
            .strict()
            .expect_err("refused");
        assert!(
            err.to_string().contains(&team.display().to_string()),
            "{err}"
        );
    }
}
