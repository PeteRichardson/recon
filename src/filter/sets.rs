//! Filter sets: the set, solo, reset and adopt state machine over
//! [`ActiveFilters`], and the types the loader hands it.

use super::{ActiveFilters, Example, Filter, FilterId, Neighbor, Predicate, Sense};
use crate::syntax::Kind;
use ratatui::style::{Color, Style};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// Where a set came from, which decides what may be done to it (#128).
///
/// `File` carries its path from day one so that "unload this file" (#46) is
/// a filter over origins later, not a new field then.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Origin {
    /// The unnamed set typed filters land in. Always index 0, never in a file.
    Scratch,
    File(PathBuf),
    /// A set recon ships (#127): always present, its filters never in the
    /// file. A `[sets.<name>]` table may set its `priority`, `autoload`,
    /// `listed`, `description` and `profiles` and nothing else. Its filters take no number and no palette colour.
    BuiltIn,
}

/// The name of the one built-in set: code filters — functions,
/// classes, structs, enums — answered by the grammar pass in
/// `syntax::code_items` (#127).
pub const CODE_SET: &str = "code";

/// What the set picker says about the built-in set when the file's
/// `[sets.code]` table gives no `description` of its own (#284).
pub const CODE_DESCRIPTION: &str =
    "Functions, types and other code items, found by the syntax grammar";

/// What the built-in set was called before #625. No set file may use it,
/// and a refusal that meets it gives the new name.
const RETIRED_BUILTIN_NAME: &str = "definitions";

/// The note a refusal adds when `name` is the built-in set's old name, so
/// that a file or an alias written for it says what to type now.
#[must_use]
pub fn retired_name_hint(name: &str) -> Option<String> {
    (name == RETIRED_BUILTIN_NAME)
        .then(|| format!("the built-in set `{RETIRED_BUILTIN_NAME}` is now `{CODE_SET}`"))
}

/// Write [`retired_name_hint`] for `name`, in brackets after an
/// "unknown set" message, or nothing when `name` is not the old name.
///
/// # Errors
///
/// The error of the formatter.
pub fn write_retired_hint(f: &mut std::fmt::Formatter<'_>, name: &str) -> std::fmt::Result {
    match retired_name_hint(name) {
        Some(hint) => write!(f, " ({hint})"),
        None => Ok(()),
    }
}

/// Whether `name` is a set recon ships, which the file may position and
/// switch but not fill.
#[must_use]
pub fn is_builtin_name(name: &str) -> bool {
    name == CODE_SET
}

/// A named group of filters, toggled as a unit (#128).
///
/// The filters themselves are not here: a listed set's are in
/// `ActiveFilters::filters`, the flat list, each carrying the index of its
/// set; an unlisted set's wait in `ActiveFilters::as_loaded` (#305). Keeping the list
/// flat is what leaves `Verdict::Included(index)`, `Matcher` and the scan
/// cache untouched by sets. A filter takes effect only when it is enabled
/// *and* its set is — see `ActiveFilters::effective`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilterSet {
    pub name: String,
    pub origin: Origin,
    /// Pane position, lower first. The scratch set ignores it and is always first.
    pub priority: i32,
    /// Enabled at startup, and what a reset returns the flag to — for a
    /// set that is listed.
    pub autoload: bool,
    /// Has a row in the pane (#282). An unlisted set has none and is never
    /// enabled: `enabled` implies `listed`, and the methods that set either
    /// flag keep it so. The file's `listed` is the startup value only (ADR
    /// 0002); `set_listed` changes it for the session.
    pub listed: bool,
    pub enabled: bool,
    /// One line for the set picker (#284), or `None` for a blank.
    pub description: Option<String>,
    /// Named subsets of this set's filters, by `Filter::display_name`.
    pub profiles: BTreeMap<String, Vec<String>>,
    /// The names `--set NAME:LIST` may give for single filters (#441): each
    /// filter's own `name`, and none for a filter that has no `name`, so a
    /// pattern never has to go on a command line. See
    /// [`LoadedSet::item_filter_names`].
    pub filter_names: Vec<String>,
}

impl FilterSet {
    /// What a `--set NAME:LIST` list can name in this set: its profiles,
    /// then its named filters.
    pub(crate) fn list_items(&self) -> impl Iterator<Item = &String> {
        self.profiles.keys().chain(&self.filter_names)
    }

    pub(super) fn scratch() -> Self {
        Self {
            name: String::new(),
            origin: Origin::Scratch,
            priority: i32::MIN,
            autoload: true,
            listed: true,
            enabled: true,
            description: None,
            profiles: BTreeMap::new(),
            filter_names: Vec::new(),
        }
    }
}

/// A solo in force: which set, and what every set's flag was before it.
///
/// From audio mixers. The snapshot is aligned to `ActiveFilters::sets` by
/// index and is taken once, on the first `s`; moving the solo to another set
/// keeps it, so un-soloing returns to the world before the *first* `s` and
/// not to an intermediate one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Solo {
    set: usize,
    snapshot: Vec<bool>,
}

/// One filter as read from `filters.toml`, before it has a colour or a
/// position. The loader's output and the model's input; the model owns the
/// type because the model decides what a set *is*.
#[derive(Debug, Clone)]
pub struct LoadedFilter {
    pub name: String,
    /// The file gave a `name` (#441). `false` when `name` is the pattern,
    /// and then `--set` cannot name the filter.
    pub named: bool,
    pub predicate: Predicate,
    pub sense: Sense,
    /// The file's `colour`, or `None` for the next palette colour.
    pub colour: Option<Color>,
    /// The file's `description` and `prompt` (#317), carried to the
    /// `Filter` unchanged.
    pub description: Option<String>,
    pub prompt: Option<String>,
    /// The file's `must_match` and `must_not_match` lines (#318).
    pub examples: Vec<Example>,
    /// The file's `generated_from` (#321), carried to the `Filter`
    /// unchanged. Only read: loading never asks a model anything.
    pub generated_from: Option<String>,
    /// The file's `before` and `after` (ADR 0016), carried to the `Filter`
    /// unchanged. An include filter only.
    pub neighbor: Neighbor,
}

/// One set as read from `filters.toml`.
#[derive(Debug, Clone)]
pub struct LoadedSet {
    pub name: String,
    pub path: PathBuf,
    pub priority: i32,
    pub autoload: bool,
    /// The file's `listed`, `true` when absent. Wins over `autoload`.
    pub listed: bool,
    /// The file's `description`, `None` when absent (#284).
    pub description: Option<String>,
    pub profiles: BTreeMap<String, Vec<String>>,
    pub filters: Vec<LoadedFilter>,
    /// A `[sets.<name>]` table naming a built-in set: `priority`,
    /// `autoload` and `profiles` are the file's, the filters are recon's,
    /// and `filters` above is empty.
    pub builtin: bool,
}

impl LoadedSet {
    /// The built-in code set as it is when `filters.toml` has no
    /// table for it: collapsed, at the default priority, no profiles.
    ///
    /// The loader appends this to every file that does not name the set,
    /// so the list `Config::check_sets` validates `--set` against and the
    /// list `with_sets` builds from are the same list (#220). `with_sets`
    /// falls back to it too, for a caller that never ran the loader.
    #[must_use]
    pub fn builtin_default() -> Self {
        Self {
            name: CODE_SET.to_string(),
            path: PathBuf::new(),
            priority: crate::filtersets::DEFAULT_PRIORITY,
            autoload: false,
            listed: true,
            description: None,
            profiles: BTreeMap::new(),
            filters: Vec::new(),
            builtin: true,
        }
    }

    /// The names `--set NAME:LIST` may give for single filters (#441): the
    /// kinds' plural names for the built-in set, and every filter that has
    /// its own `name` for a file set.
    #[must_use]
    pub fn item_filter_names(&self) -> Vec<String> {
        if self.builtin {
            return Kind::ALL
                .iter()
                .map(|kind| kind.plural().to_string())
                .collect();
        }
        self.filters
            .iter()
            .filter(|filter| filter.named)
            .map(|filter| filter.name.clone())
            .collect()
    }
}

/// One item of `--set NAME:LIST` without its sign (#538): whether it turns
/// its filters on, and the name. A `+` only marks an item as one that turns
/// on, so `+-x` is the filter `-x`.
fn signed(item: &str) -> (bool, &str) {
    if let Some(name) = item.strip_prefix('+') {
        (true, name)
    } else if let Some(name) = item.strip_prefix('-') {
        (false, name)
    } else {
        (true, item)
    }
}

/// The filters the item `name` stands for (#441, #538): all the members of a
/// profile, one of `filter_names`, or `all` for [`ALL_ITEM`]. A loaded set
/// never has a name that is two of these. `None` when it is none of them.
fn item_filters<'a>(
    profiles: &'a BTreeMap<String, Vec<String>>,
    filter_names: &'a [String],
    all: &'a [String],
    name: &str,
) -> Option<&'a [String]> {
    if name == ALL_ITEM {
        return Some(all);
    }
    if let Some(profile) = profiles.get(name) {
        return Some(profile);
    }
    filter_names
        .iter()
        .find(|filter| *filter == name)
        .map(std::slice::from_ref)
}

/// The first of `items` that is not a profile, a named filter or
/// [`ALL_ITEM`], after its sign: what `Config::check_sets` refuses before
/// the terminal comes up. It asks only whether an item names something, so
/// it needs no list of the set's filters.
#[must_use]
pub fn unknown_item<'a>(
    profiles: &BTreeMap<String, Vec<String>>,
    filter_names: &[String],
    items: &'a [String],
) -> Option<&'a String> {
    items.iter().find(|item| {
        !clears(item) && item_filters(profiles, filter_names, &[], signed(item).1).is_none()
    })
}

/// Whether `item` is [`NONE_ITEM`], which turns every filter off (#726).
/// Only as an item that turns on: `-@none` would turn off nothing, so it is
/// left to be refused as an item that names nothing.
fn clears(item: &str) -> bool {
    signed(item) == (true, NONE_ITEM)
}

/// The filters `--set NAME:LIST` turns on (#441, #538): from `start`, each
/// item, from left to right, turns its filters on, or off when it starts
/// with `-`. `Err` holds the first item that names nothing.
fn list_members(
    profiles: &BTreeMap<String, Vec<String>>,
    filter_names: &[String],
    all: &[String],
    start: Vec<String>,
    items: &[String],
) -> Result<Vec<String>, String> {
    let mut members = start;
    for item in items {
        if clears(item) {
            members.clear();
            continue;
        }
        let (on, name) = signed(item);
        let named = item_filters(profiles, filter_names, all, name).ok_or_else(|| item.clone())?;
        members.retain(|member| !named.contains(member));
        if on {
            members.extend_from_slice(named);
        }
    }
    Ok(members)
}

/// The `--set` item for every filter of the set, named or not (#538). The
/// loader refuses it as a profile or filter name. Every set at once is
/// [`ALL_SETS`].
pub const ALL_ITEM: &str = "@all";

/// The `--set` item that turns every filter of the set off (#726), so
/// `--set NAME:@none` is the set on with no filter on. The loader refuses it
/// as a profile or filter name, as it does [`ALL_ITEM`].
pub const NONE_ITEM: &str = "@none";

/// The `unlist` argument for every known set (#563), as `--clear` is at
/// startup. The loader refuses a set name that starts with `@`, so no file
/// can name a set this. The same spelling as [`ALL_ITEM`], which is every
/// filter of one set rather than every set.
pub const ALL_SETS: &str = "@all";

/// One `[+]NAME[:ITEMS]` of `--set` or of the palette's `set` (#538): the
/// set's name, whether a `+` before it keeps the set's earlier state, and
/// the items after the first colon, each still with its sign.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetSpec {
    pub name: String,
    pub keep: bool,
    pub items: Option<Vec<String>>,
}

impl SetSpec {
    /// Read one `[+]NAME[:ITEMS]` (#441, #525, #538). A set name holding a
    /// colon is misparsed here; the unknown-set error then lists the real
    /// names, so it is found rather than hidden. The loader refuses a comma
    /// in a profile or filter name, so the split is exact.
    #[must_use]
    pub fn parse(text: &str) -> Self {
        let (keep, text) = match text.strip_prefix('+') {
            Some(rest) => (true, rest),
            None => (false, text),
        };
        let (name, items) = match text.split_once(':') {
            Some((name, list)) => (name, Some(list.split(',').map(str::to_string).collect())),
            None => (text, None),
        };
        Self {
            name: name.to_string(),
            keep,
            items,
        }
    }

    /// A hint for a list with no `+` that starts with a `-` item (#538).
    /// The list starts with all filters off, so that item changes nothing;
    /// the user probably meant the `default` profile without it, or a change
    /// to the earlier state.
    #[must_use]
    pub fn hint(&self) -> Option<String> {
        let items = self.items.as_ref()?;
        let first = items.first()?;
        if self.keep || !first.starts_with('-') {
            return None;
        }
        let (name, list) = (&self.name, items.join(","));
        Some(format!(
            "the list starts with all filters off, so `{first}` changes nothing; \
             for the default profile without it, write `{name}:default,{list}`; \
             to change the earlier state, write `+{name}:{list}`"
        ))
    }
}

/// Why [`ActiveFilters::enable_spec`] could not apply a `--set` (#143).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EnableError {
    /// No set of that name — or the scratch set, which has none.
    UnknownSet(String),
    /// An item of `--set NAME:LIST` that is neither a profile of the set
    /// nor one of its named filters (#441).
    UnknownItem { set: String, item: String },
}

impl std::fmt::Display for EnableError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownSet(name) => {
                write!(f, "unknown set {name:?}")?;
                write_retired_hint(f, name)
            }
            Self::UnknownItem { set, item } => {
                write!(
                    f,
                    "{item:?} is not a profile or a named filter of set {set:?}"
                )
            }
        }
    }
}

impl std::error::Error for EnableError {}

impl ActiveFilters {
    /// Build the startup set (#128): the scratch set, then `sets` in the
    /// order given — the loader has already sorted them by priority and
    /// name — every file filter disabled, then each `autoload` set that is
    /// also listed enabled, which applies its `default` profile if it has one.
    ///
    /// A file filter's colour is the first one no known filter has, the
    /// same rule `add` uses (#355), unless the file named one. Assigned
    /// here, once, and stored on the filter: toggling a set later changes
    /// what is shown and what matches, never a colour.
    #[must_use]
    pub fn with_sets(palette: Option<Vec<Color>>, sets: &[LoadedSet]) -> Self {
        let mut this = Self::bare(palette);
        // The built-in set is always present. The loader supplies it — a
        // `[sets.code]` table passed through with its `priority`,
        // `autoload` and `profiles` and no filters, or the default when the
        // file has no such table — so a caller that ran the loader never
        // reaches the fallback. It is here for the ones that did not:
        // `new`, `with_palette` and the tests.
        let mut ordered: Vec<&LoadedSet> = sets.iter().collect();
        let default_builtin = LoadedSet::builtin_default();
        if !ordered.iter().any(|set| set.builtin) {
            ordered.push(&default_builtin);
        }
        ordered.sort_by(|a, b| {
            a.priority
                .cmp(&b.priority)
                .then_with(|| a.name.cmp(&b.name))
        });

        for loaded in ordered {
            let index = this.sets.len();
            if loaded.builtin {
                // The profiles are the file's, over the kinds' plural
                // names; the loader has checked every member is one.
                this.sets.push(FilterSet {
                    name: loaded.name.clone(),
                    origin: Origin::BuiltIn,
                    priority: loaded.priority,
                    autoload: loaded.autoload,
                    listed: loaded.listed,
                    enabled: false,
                    // Recon describes its own set; the table can override.
                    description: Some(
                        loaded
                            .description
                            .clone()
                            .unwrap_or_else(|| CODE_DESCRIPTION.to_string()),
                    ),
                    profiles: loaded.profiles.clone(),
                    filter_names: loaded.item_filter_names(),
                });
                // No palette colour: a built-in filter wears the terminal's
                // default, so the pane's colours stay the user's own.
                let filters = Kind::ALL
                    .into_iter()
                    .map(|kind| Filter {
                        id: FilterId::fresh(),
                        predicate: Predicate::CodeItem(kind),
                        sense: Sense::Include,
                        enabled: false,
                        style: Style::default(),
                        neighbor: Neighbor::default(),
                        name: Some(kind.plural().to_string()),
                        description: None,
                        prompt: None,
                        examples: Vec::new(),
                        generated_from: None,
                        set: index,
                    })
                    .collect();
                this.load_set(filters);
                continue;
            }
            this.sets.push(FilterSet {
                name: loaded.name.clone(),
                origin: Origin::File(loaded.path.clone()),
                priority: loaded.priority,
                autoload: loaded.autoload,
                listed: loaded.listed,
                enabled: false,
                description: loaded.description.clone(),
                profiles: loaded.profiles.clone(),
                filter_names: loaded.item_filter_names(),
            });
            // Colours are given over the known list, listed or not, so a
            // filter's colour never depends on which sets are listed.
            let mut filters = Vec::with_capacity(loaded.filters.len());
            for filter in &loaded.filters {
                let style = match filter.colour {
                    Some(colour) => Style::default().fg(colour),
                    None => Style::default().fg(this.next_colour(&filters)),
                };
                filters.push(Filter {
                    id: FilterId::fresh(),
                    predicate: filter.predicate.clone(),
                    sense: filter.sense,
                    enabled: false,
                    style,
                    neighbor: filter.neighbor,
                    name: Some(filter.name.clone()),
                    description: filter.description.clone(),
                    prompt: filter.prompt.clone(),
                    examples: filter.examples.clone(),
                    generated_from: filter.generated_from.clone(),
                    set: index,
                });
            }
            this.load_set(filters);
        }
        this.recompile();
        // `listed = false` wins over `autoload = true` (ADR 0002).
        for index in 1..this.sets.len() {
            if this.sets[index].autoload && this.sets[index].listed {
                this.set_enabled_set(index, true);
            }
        }
        this
    }

    /// Record the last set pushed onto `sets` as loaded, and put its filters
    /// in the list when it is listed. The set is always the last one, so its
    /// filters go at the end and the list stays contiguous by set.
    fn load_set(&mut self, filters: Vec<Filter>) {
        if self.sets.last().is_some_and(|set| set.listed) {
            self.filters.extend(filters.iter().cloned());
        }
        self.as_loaded.push(filters);
    }

    /// Every set, scratch first, then in pane order.
    #[must_use]
    pub fn sets(&self) -> &[FilterSet] {
        &self.sets
    }

    /// The filters in `set`, with their known-list indices.
    pub fn filters_in(&self, set: usize) -> impl Iterator<Item = (usize, &Filter)> {
        self.filters
            .iter()
            .enumerate()
            .filter(move |(_, filter)| filter.set == set)
    }

    /// Enable or disable a named set. Enabling applies the set's `default`
    /// profile if it has one; otherwise, and on disable, no filter flag
    /// moves — a set re-enabled without a `default` shows the toggles it
    /// had.
    ///
    /// Returns `false` for the scratch set, which is never toggled by hand,
    /// for an index that names no set, and for enabling an unlisted set —
    /// enabled implies listed (#282), so `set_listed` comes first.
    pub fn set_enabled_set(&mut self, set: usize, enabled: bool) -> bool {
        if set == 0 || set >= self.sets.len() || (enabled && !self.sets[set].listed) {
            return false;
        }
        self.sets[set].enabled = enabled;
        if enabled && self.sets[set].profiles.contains_key("default") {
            self.apply_item(set, "default");
        }
        true
    }

    /// Flip a named set, reporting its new state — or `None` for the
    /// scratch set, for an index that names no set, and for an unlisted set.
    pub fn toggle_set(&mut self, set: usize) -> Option<bool> {
        let now = !self.sets.get(set)?.enabled;
        self.set_enabled_set(set, now).then_some(now)
    }

    /// List or unlist a named set for this session (#282).
    ///
    /// An unlisted set is known and has no other effect (#305): unlisting
    /// disables the set and takes its filters out of the list, so they are
    /// in no compiled set, no scan and no pattern limit. Unlisting the
    /// soloed set ends the solo. Listing puts a fresh copy of its filters
    /// back, as they were loaded — all off — in its `priority` position,
    /// which it never left, and gives a disabled set: the state its file
    /// describes, not the state it was unlisted in. `autoload` is a startup
    /// value and does not apply here.
    ///
    /// Either way the patterns change, so the set is compiled again and a
    /// full rescan follows; filter indices move, so a pending `!` capture is
    /// dropped. Listing a listed set, or unlisting an unlisted one, changes
    /// nothing.
    ///
    /// Returns `false`, changing nothing, for the scratch set — which is
    /// always listed — and for an index that names no set.
    pub fn set_listed(&mut self, set: usize, listed: bool) -> bool {
        if set == 0 || set >= self.sets.len() {
            return false;
        }
        if self.sets[set].listed == listed {
            return true;
        }
        self.sets[set].listed = listed;
        if listed {
            let at = self
                .filters
                .iter()
                .position(|filter| filter.set > set)
                .unwrap_or(self.filters.len());
            let fresh: Vec<Filter> = self.fresh_from_file(set).collect();
            self.filters.splice(at..at, fresh);
        } else {
            self.sets[set].enabled = false;
            if let Some(solo) = self.solo.take_if(|solo| solo.set == set) {
                self.restore(solo.snapshot);
            }
            self.filters.retain(|filter| filter.set != set);
        }
        self.recompile();
        self.forget_capture();
        true
    }

    /// A copy of the filters of `set` as its file loaded them, all off, as
    /// listing and `R` give them. New ids: a copy from the file is a new
    /// filter, so a capture taken before it does not reach it.
    fn fresh_from_file(&self, set: usize) -> impl Iterator<Item = Filter> + '_ {
        self.as_loaded[set]
            .iter()
            .cloned()
            .map(move |filter| Filter {
                id: FilterId::fresh(),
                set,
                ..filter
            })
    }

    /// Put every set's flag back from a solo's snapshot, except that an
    /// unlisted set stays disabled: a snapshot does not bring a set back
    /// (ADR 0002).
    fn restore(&mut self, snapshot: Vec<bool>) {
        for (meta, was) in self.sets.iter_mut().zip(snapshot) {
            meta.enabled = was && meta.listed;
        }
    }

    /// Enable exactly the filters one `--set` item names within `set` — a
    /// profile's members, one named filter, or every filter for `@all` — and
    /// disable the set's others, as `--set NAME:ITEM` does (#539). The name is
    /// taken as it is, with no sign. An action, not a binding: nothing
    /// remembers that it was applied, and later toggles are the user's to
    /// make. `false` when `item` names nothing in the set.
    pub fn apply_item(&mut self, set: usize, item: &str) -> bool {
        let Some(meta) = self.sets.get(set) else {
            return false;
        };
        let all = self.display_names(set);
        let Some(members) =
            item_filters(&meta.profiles, &meta.filter_names, &all, item).map(<[String]>::to_vec)
        else {
            return false;
        };
        self.apply_members(set, &members);
        true
    }

    /// Enable exactly the filters of `set` whose display names are in
    /// `members`, and disable the set's others.
    fn apply_members(&mut self, set: usize, members: &[String]) {
        for filter in self.filters.iter_mut().filter(|f| f.set == set) {
            filter.enabled = members.contains(&filter.display_name());
        }
    }

    /// `enable_spec` for `NAME[:ITEMS]` with no `+`, for the tests.
    #[cfg(test)]
    pub fn enable_named(&mut self, set: &str, items: Option<&[String]>) -> Result<(), EnableError> {
        self.enable_spec(&SetSpec {
            name: set.to_string(),
            keep: false,
            items: items.map(<[String]>::to_vec),
        })
    }

    /// Apply one `[+]NAME[:ITEMS]` (#143, #441, #538): list and enable the
    /// set, then set its filters as [`Self::resolve_named`] gives them. Every
    /// name is checked before anything moves, so a refused call changes
    /// nothing. `Config::check_sets` refuses the same names in `main` before
    /// the terminal comes up; this is the same lookup, so a name that passed
    /// there cannot fail here.
    pub fn enable_spec(&mut self, spec: &SetSpec) -> Result<(), EnableError> {
        let (index, members) = self.resolve_named(spec)?;
        self.enable_resolved(index, members.as_deref());
        Ok(())
    }

    /// `enable_spec` for what `resolve_named` gave: for a caller with a
    /// step to take after the names are known good and before the change.
    pub(crate) fn enable_resolved(&mut self, index: usize, members: Option<&[String]>) {
        self.set_listed(index, true);
        self.set_enabled_set(index, true);
        if let Some(members) = members {
            self.apply_members(index, members);
        }
    }

    /// The index of the set `spec` names and the filters to turn on in it,
    /// or the first name that is not there. `None` is the `default`
    /// profile, as `Enter` on the header gives it.
    ///
    /// The items apply from all filters off; with `keep` (a `+` before the
    /// name), from the flags of the set if it is enabled, else from its
    /// `default` profile, so a set that was off comes on as `--set NAME`
    /// would bring it.
    pub(crate) fn resolve_named(
        &self,
        spec: &SetSpec,
    ) -> Result<(usize, Option<Vec<String>>), EnableError> {
        let index = self.named(&spec.name)?;
        let meta = &self.sets[index];
        let kept = spec.keep && meta.listed && meta.enabled;
        let start = if kept {
            self.enabled_names(index)
        } else if spec.keep {
            meta.profiles.get("default").cloned().unwrap_or_default()
        } else {
            Vec::new()
        };
        let Some(items) = &spec.items else {
            return Ok((index, kept.then_some(start)));
        };
        // An unlisted set has no filters in the pane; listing it gives the
        // file's filters, so `@all` is those (#533).
        let all = if meta.listed {
            self.display_names(index)
        } else {
            self.as_loaded[index]
                .iter()
                .map(Filter::display_name)
                .collect()
        };
        let members = list_members(&meta.profiles, &meta.filter_names, &all, start, items)
            .map_err(|item| EnableError::UnknownItem {
                set: spec.name.clone(),
                item,
            })?;
        Ok((index, Some(members)))
    }

    /// The display names of the filters of `set`, in pane order.
    pub(crate) fn display_names(&self, set: usize) -> Vec<String> {
        self.filters_in(set)
            .map(|(_, filter)| filter.display_name())
            .collect()
    }

    /// The display names of the enabled filters of `set`, in pane order.
    pub(crate) fn enabled_names(&self, set: usize) -> Vec<String> {
        self.filters_in(set)
            .filter(|(_, filter)| filter.enabled)
            .map(|(_, filter)| filter.display_name())
            .collect()
    }

    /// Unlist the set called `set`, as `set_listed` does (#283). The same
    /// lookup as `enable_spec`, so `Config::check_sets` refuses in `main`
    /// every name that would fail here.
    pub fn unlist_named(&mut self, set: &str) -> Result<(), EnableError> {
        let index = self.named(set)?;
        self.set_listed(index, false);
        Ok(())
    }

    /// Apply the startup set flags of `config` in their one order (#545):
    /// `--clear` unlists every set, then each `--list` lists its set
    /// disabled, each `--set` enables its set — so it wins over `--list`,
    /// and a `+NAME` changes what an earlier `--set` gave (#538) — and each
    /// `--unlist` unlists its set. `Config::check_sets` refused `--set X` or
    /// `--list X` with `--unlist X`, so the last step undoes nothing asked.
    ///
    /// A flag that fails does not stop the others. Returns one message per
    /// failure, `--set X: why`; the TUI logs them and batch mode stops.
    pub fn apply_startup(&mut self, config: &crate::config::Config) -> Vec<String> {
        let mut failed = Vec::new();
        if config.clear {
            self.unlist_all();
        }
        for set in &config.list {
            if let Err(err) = self.list_named(set) {
                failed.push(format!("--list {set}: {err}"));
            }
        }
        for spec in config.sets_to_enable() {
            if let Err(err) = self.enable_spec(&spec) {
                failed.push(format!("--set {}: {err}", spec.name));
            }
        }
        for set in &config.unlist {
            if let Err(err) = self.unlist_named(set) {
                failed.push(format!("--unlist {set}: {err}"));
            }
        }
        failed
    }

    /// List the set called `set` and leave it disabled, as `--list` asks
    /// (#545): the state its file gives with `listed = true` and no
    /// `autoload`. A set that is already listed is unlisted first, so an
    /// enabled one comes back disabled, with its filters as loaded.
    pub fn list_named(&mut self, set: &str) -> Result<(), EnableError> {
        let index = self.named(set)?;
        self.set_listed(index, false);
        self.set_listed(index, true);
        Ok(())
    }

    /// Unlist every set but the scratch set, which is always listed, as
    /// `--clear` asks (#533).
    pub fn unlist_all(&mut self) {
        for set in 1..self.sets.len() {
            self.set_listed(set, false);
        }
    }

    /// The index of the named set called `set`. The scratch set has no name
    /// a flag can give, so it is never found.
    pub(crate) fn named(&self, set: &str) -> Result<usize, EnableError> {
        self.sets
            .iter()
            .position(|meta| meta.name == set)
            .filter(|&index| index != 0)
            .ok_or_else(|| EnableError::UnknownSet(set.to_string()))
    }

    /// Every set but the scratch set, which has no name to give.
    pub(crate) fn named_sets(&self) -> &[FilterSet] {
        &self.sets[1..]
    }

    /// Solo `set` (#132): snapshot every set's flag — the scratch set's
    /// included — and enable only `set`. On the soloed set, restore the
    /// snapshot instead. On another set while soloed, move the solo there
    /// and keep the original snapshot. Returns whether a solo is now on.
    ///
    /// Filter flags are untouched throughout: the soloed set shows exactly
    /// the toggles it had. A set that was off comes on the way `Enter`
    /// brings it on, `default` profile and all. Toggling a set by hand while
    /// soloed is drift, as toggling a filter during `!` is; un-solo restores
    /// the snapshot regardless.
    pub fn solo(&mut self, set: usize) -> bool {
        if set == 0 || set >= self.sets.len() || !self.sets[set].listed {
            return self.solo.is_some();
        }
        if let Some(current) = self.solo.take() {
            if current.set == set {
                self.restore(current.snapshot);
                return false;
            }
            self.solo = Some(Solo {
                set,
                snapshot: current.snapshot,
            });
        } else {
            self.solo = Some(Solo {
                set,
                snapshot: self.sets.iter().map(|meta| meta.enabled).collect(),
            });
        }
        let was_enabled = self.sets[set].enabled;
        for (index, meta) in self.sets.iter_mut().enumerate() {
            meta.enabled = index == set;
        }
        if !was_enabled && self.sets[set].profiles.contains_key("default") {
            self.apply_item(set, "default");
        }
        true
    }

    /// The soloed set, if any.
    #[must_use]
    pub fn soloed(&self) -> Option<usize> {
        self.solo.as_ref().map(|solo| solo.set)
    }

    /// Every set back to its startup state (#132): enabled iff `autoload`
    /// and listed now — the listed state itself is left alone (#282) —
    /// each listed set's filters a fresh copy of the ones its file loaded,
    /// as listing gives them (#401), so a filter removed with `d` or changed
    /// with `c` comes back as the file has it, from its set's `default`
    /// profile if there is one and off otherwise, no solo, no pending `!`
    /// capture.
    ///
    /// Scratch filters are not deleted and their flags are left alone: a
    /// reset must never destroy something the user typed. One key to redo
    /// from any state, so it asks no confirmation.
    pub fn reset(&mut self) {
        self.solo = None;
        self.forget_capture();
        self.sets[0].enabled = true;
        // Rebuilt only when a set differs from its file, so a plain `R`
        // keeps the compiled patterns and the scan they gave.
        let rebuild = (1..self.sets.len()).any(|set| self.is_unsaved(set));
        if rebuild {
            // The scratch filters lead the list, and listed sets follow in
            // index order, so rebuilding in that order keeps it contiguous.
            self.filters.retain(|filter| filter.set == 0);
        }
        for set in 1..self.sets.len() {
            if rebuild && self.sets[set].listed {
                let fresh: Vec<Filter> = self.fresh_from_file(set).collect();
                self.filters.extend(fresh);
            }
            for filter in self.filters.iter_mut().filter(|f| f.set == set) {
                filter.enabled = false;
            }
            self.sets[set].enabled = false;
            if self.sets[set].autoload && self.sets[set].listed {
                self.set_enabled_set(set, true);
            }
        }
        if rebuild {
            self.recompile();
        }
    }

    /// Every scratch filter deleted, and nothing else (#673). The tour's
    /// step back resets demo state to before the first act, and the
    /// scratch set is where a tour's steps put their filters: a replay
    /// over the filters the run left behind would stack them. The sets
    /// and their filters are untouched, as in [`reset`](Self::reset) —
    /// only what was typed, which here means what the tour typed, goes.
    pub fn clear_scratch(&mut self) {
        self.forget_capture();
        self.filters.retain(|filter| filter.set != 0);
        self.recompile();
    }

    /// Whether the filters of the file set `set` differ from the ones its
    /// file loaded (#348): a filter changed with `c` or the filter editor,
    /// or deleted. Only `S` writes a set, and only the scratch set, so a
    /// change like this ends with the session. `false` for the scratch set,
    /// the built-in set and an unlisted set, whose filters are not in
    /// memory.
    #[must_use]
    pub fn is_unsaved(&self, set: usize) -> bool {
        let Some(meta) = self.sets.get(set) else {
            return false;
        };
        if !matches!(meta.origin, Origin::File(_)) || !meta.listed {
            return false;
        }
        let loaded = &self.as_loaded[set];
        self.filters_in(set).count() != loaded.len()
            || !self
                .filters_in(set)
                .zip(loaded)
                .all(|((_, now), then)| now.same_text(then))
    }

    /// The names of the sets `is_unsaved` says yes to, in the pane's order.
    #[must_use]
    pub fn unsaved_sets(&self) -> Vec<&str> {
        (0..self.sets.len())
            .filter(|&set| self.is_unsaved(set))
            .map(|set| self.sets[set].name.as_str())
            .collect()
    }

    /// Turn the scratch set into a named, enabled set (#131), in memory.
    ///
    /// The new set takes the default priority and a `default` profile of
    /// the scratch filters that are on right now, so it opens the way it
    /// is. Its filters keep their colours — colour is a property of the
    /// filter — and their flags. Other sets keep whatever state they are
    /// in: this is not a reload. Returns `false`, changing nothing, when
    /// the scratch set is empty or a set of that name already exists.
    pub fn adopt_scratch_as(&mut self, name: &str, path: PathBuf) -> bool {
        let count = self.scratch_end();
        if count == 0 || self.sets.iter().any(|meta| meta.name == name) {
            return false;
        }
        let priority = crate::filtersets::DEFAULT_PRIORITY;
        let default: Vec<String> = self.filters[..count]
            .iter()
            .filter(|filter| filter.enabled)
            .map(Filter::display_name)
            .collect();
        // What `S` writes a `name` for, and so what the file will give
        // `--set` when it is read again.
        let filter_names: Vec<String> = self.filters[..count]
            .iter()
            .filter_map(|filter| filter.name.clone())
            .collect();
        let mut profiles = BTreeMap::new();
        if !default.is_empty() {
            profiles.insert("default".to_string(), default);
        }
        // Its place among the named sets: after every set that sorts before
        // it by (priority, name), which is the loader's order.
        let at = self
            .sets
            .iter()
            .enumerate()
            .skip(1)
            .find(|(_, meta)| (meta.priority, meta.name.as_str()) > (priority, name))
            .map_or(self.sets.len(), |(index, _)| index);
        self.sets.insert(
            at,
            FilterSet {
                name: name.to_string(),
                origin: Origin::File(path),
                priority,
                autoload: false,
                listed: true,
                enabled: true,
                // `S` writes no description (#284), so the session has none.
                description: None,
                profiles,
                filter_names,
            },
        );
        if let Some(solo) = self.solo.as_mut() {
            solo.snapshot.insert(at, false);
            if solo.set >= at {
                solo.set += 1;
            }
        }
        // Renumber: every filter in a set at or past the insertion point
        // moves up one; the scratch filters take the new index and move to
        // the end of the sets before it, keeping the known list contiguous.
        for filter in &mut self.filters {
            if filter.set >= at {
                filter.set += 1;
            }
        }
        let mut adopted: Vec<Filter> = self.filters.drain(..count).collect();
        for filter in &mut adopted {
            filter.set = at;
        }
        // As its file will load it: the same filters, all off.
        self.as_loaded.insert(
            at,
            adopted
                .iter()
                .cloned()
                .map(|filter| Filter {
                    enabled: false,
                    ..filter
                })
                .collect(),
        );
        let splice_at = self
            .filters
            .iter()
            .position(|filter| filter.set > at)
            .unwrap_or(self.filters.len());
        self.filters.splice(splice_at..splice_at, adopted);
        self.recompile();
        self.forget_capture();
        true
    }

    /// Where the scratch set's filters end: the first filter not in set 0.
    fn scratch_end(&self) -> usize {
        self.filters
            .iter()
            .position(|filter| filter.set != 0)
            .unwrap_or(self.filters.len())
    }

    /// Put a typed filter at the end of the scratch range.
    ///
    /// An insert, not a push: file filters follow the scratch set in the
    /// known list, and the list must stay contiguous by set. Every cached
    /// `Verdict::Included` is a position, so callers re-evaluate — which
    /// they already did, since a push had the same effect on the compiled
    /// set. A pending `!` capture describes a set that no longer exists and
    /// is dropped for the same reason it always was.
    pub(super) fn insert_scratch(&mut self, filter: Filter) {
        self.insert_scratch_at(self.scratch_end(), filter);
    }

    /// `insert_scratch` at `at`, which must be in the scratch range: a
    /// require row goes before the scratch set's other filters (#548).
    pub(super) fn insert_scratch_at(&mut self, at: usize, filter: Filter) {
        self.filters.insert(at, filter);
        self.recompile();
        self.forget_capture();
    }

    /// Rows the filter pane numbers: the user-authored filters. The status
    /// row's "N filters" is about what the user built, and a built-in row
    /// nobody turned on is not that.
    ///
    /// Distinct from `filters().len()`, which counts every filter, built-in
    /// ones too, and is what `Verdict::Included` indexes into.
    ///
    /// An unlisted set's filters are not in the list at all (#305); the
    /// `listed` test stays as a guard, since the pane has no row for them
    /// (#282).
    #[must_use]
    pub fn row_count(&self) -> usize {
        self.filters
            .iter()
            .filter(|filter| {
                let set = &self.sets[filter.set];
                set.origin != Origin::BuiltIn && set.listed
            })
            .count()
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::{builtin_override, builtin_with_profiles, loaded};
    use super::super::tests::set_with;
    use super::super::*;
    use std::path::PathBuf;

    // ---- sets (#128) -------------------------------------------------------

    fn flags(set: &ActiveFilters, of: usize) -> Vec<bool> {
        set.filters_in(of).map(|(_, f)| f.enabled).collect()
    }

    fn with_default_profile() -> ActiveFilters {
        let mut a = loaded("a", 50, false, &["x", "y", "z"]);
        a.profiles
            .insert("default".into(), vec!["x".into(), "z".into()]);
        a.profiles
            .insert("loud".into(), vec!["x".into(), "y".into(), "z".into()]);
        ActiveFilters::with_sets(None, &[a])
    }

    /// A fresh `ActiveFilters` already has one set: the scratch set, so that
    /// every filter lives in a set and nothing needs a "loose filter" case.
    #[test]
    fn a_new_set_has_the_scratch_set_and_the_built_in_one() {
        let set = ActiveFilters::new();
        assert_eq!(set.sets().len(), 2, "scratch, and the built-in code set");
        assert_eq!(set.sets()[0].origin, Origin::Scratch);
        assert!(set.sets()[0].enabled);
        assert_eq!(set.sets()[0].name, "");
    }

    #[test]
    fn typed_filters_belong_to_the_scratch_set_and_are_named_by_their_pattern() {
        let set = set_with(&["foo", "bar"]);
        assert_eq!(set.filters_in(0).count(), 2);
        assert_eq!(set.filters()[0].display_name(), "foo");
    }

    /// Loaded filters follow the scratch set in the known list, contiguous
    /// by set, and start disabled.
    #[test]
    fn loaded_sets_follow_scratch_in_the_known_list() {
        let set = ActiveFilters::with_sets(None, &[loaded("a", 50, false, &["x", "y"])]);
        assert_eq!(set.sets().len(), 3, "scratch, a, code");
        assert_eq!(set.sets()[1].name, "a");
        assert_eq!(
            set.sets()[1].origin,
            Origin::File(PathBuf::from("test/filters.toml"))
        );
        assert_eq!(set.len(), 2);
        assert!(set.filters_in(1).all(|(_, f)| !f.enabled));
        assert_eq!(set.filters()[0].display_name(), "x");
    }

    /// A loaded filter's colour is its known-list position in the palette —
    /// the same rule `add` uses — unless the file named one.
    #[test]
    fn loaded_filters_are_coloured_by_position_or_by_the_file() {
        let mut one = loaded("a", 50, false, &["x", "y"]);
        one.filters[1].colour = Some(Color::Red);
        let set = ActiveFilters::with_sets(None, &[one]);
        assert_eq!(
            set.filters()[0].style,
            Style::default().fg(DEFAULT_PALETTE[0])
        );
        assert_eq!(set.filters()[1].style, Style::default().fg(Color::Red));
    }

    // ---- enable_named (#143) ----------------------------------------------

    /// One file set `a` with filters `x`, `y`, `z`; `default` = `x`,
    /// `p` = `y`, `z`.
    fn with_profiles() -> ActiveFilters {
        let mut set = loaded("a", 50, false, &["x", "y", "z"]);
        set.profiles
            .insert("default".to_string(), vec!["x".to_string()]);
        set.profiles
            .insert("p".to_string(), vec!["y".to_string(), "z".to_string()]);
        ActiveFilters::with_sets(None, &[set])
    }

    fn enabled_names(set: &ActiveFilters) -> Vec<String> {
        set.enabled_names(1)
    }

    #[test]
    fn enable_named_turns_the_set_on_and_applies_default() {
        let mut set = with_profiles();

        set.enable_named("a", None).expect("known set");

        assert!(set.sets()[1].enabled);
        assert_eq!(enabled_names(&set), ["x"]);
    }

    #[test]
    fn enable_named_without_a_default_moves_no_flag() {
        let mut set = ActiveFilters::with_sets(None, &[loaded("a", 50, false, &["x", "y"])]);

        set.enable_named("a", None).expect("known set");

        assert!(set.sets()[1].enabled);
        assert!(
            enabled_names(&set).is_empty(),
            "no default profile: the set comes on with the toggles it had"
        );
    }

    #[test]
    fn enable_named_applies_the_named_profile_instead_of_default() {
        let mut set = with_profiles();

        set.enable_named("a", Some(&items(&["p"])))
            .expect("known set and profile");

        assert!(set.sets()[1].enabled);
        assert_eq!(enabled_names(&set), ["y", "z"]);
    }

    fn items(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_string()).collect()
    }

    /// `--set a:default,z` turns on the union of a profile and a filter,
    /// and nothing else (#441).
    #[test]
    fn enable_named_applies_the_union_of_profiles_and_filters() {
        let mut set = with_profiles();

        set.enable_named("a", Some(&items(&["default", "z"])))
            .expect("known items");

        assert_eq!(enabled_names(&set), ["x", "z"]);
    }

    /// A single filter needs no profile (#441), and the list replaces the
    /// `default` profile rather than adding to it.
    #[test]
    fn enable_named_applies_one_filter_alone() {
        let mut set = with_profiles();

        set.enable_named("a", Some(&items(&["y"])))
            .expect("known filter");

        assert_eq!(enabled_names(&set), ["y"]);
    }

    /// `--set a:p,-z`: a `-` item turns off what the items before it
    /// turned on (#538).
    #[test]
    fn enable_named_turns_off_a_minus_item() {
        let mut set = with_profiles();

        set.enable_named("a", Some(&items(&["p", "-z"])))
            .expect("known items");

        assert_eq!(enabled_names(&set), ["y"]);
    }

    /// The items apply from left to right, so a later item wins; and `+`
    /// reaches a filter whose name starts with `-` (#538).
    #[test]
    fn enable_named_applies_items_in_order_and_plus_escapes_a_sign() {
        let mut set = ActiveFilters::with_sets(None, &[loaded("a", 50, false, &["x", "-w"])]);

        set.enable_named("a", Some(&items(&["-x", "x", "+-w"])))
            .expect("known items");

        assert_eq!(enabled_names(&set), ["x", "-w"]);
    }

    /// `@all` turns on every filter of the set, also one with no name
    /// (#538).
    #[test]
    fn enable_named_turns_on_every_filter_for_at_all() {
        let mut loaded = loaded("a", 50, false, &["x", "y", "z"]);
        loaded.filters[2].named = false;
        let mut set = ActiveFilters::with_sets(None, &[loaded]);

        set.enable_named("a", Some(&items(&["@all", "-y"])))
            .expect("known items");

        assert_eq!(enabled_names(&set), ["x", "z"]);
    }

    /// `@none` turns every filter of the set off at its place in the list,
    /// and the items after it apply as usual (#726).
    #[test]
    fn enable_named_turns_every_filter_off_for_at_none() {
        let mut set = ActiveFilters::with_sets(None, &[loaded("a", 50, false, &["x", "y"])]);

        set.enable_named("a", Some(&items(&["@none"])))
            .expect("known item");
        assert!(enabled_names(&set).is_empty(), "{:?}", enabled_names(&set));

        set.enable_named("a", Some(&items(&["@all", "@none", "y"])))
            .expect("known items");
        assert_eq!(enabled_names(&set), ["y"]);
    }

    fn spec(text: &str) -> SetSpec {
        SetSpec::parse(text)
    }

    /// `+a:ITEMS` on an enabled set starts from the flags it has now, and
    /// `+a` alone changes nothing (#538).
    #[test]
    fn enable_spec_with_keep_starts_from_an_enabled_sets_flags() {
        let mut set = with_profiles();
        set.enable_named("a", Some(&items(&["p"]))).expect("known");

        set.enable_spec(&spec("+a")).expect("known");
        assert_eq!(enabled_names(&set), ["y", "z"]);

        set.enable_spec(&spec("+a:x,-z")).expect("known");
        assert_eq!(enabled_names(&set), ["x", "y"]);
    }

    /// A disabled set has no state to keep: `+a:ITEMS` starts from its
    /// `default` profile, as `--set a` does (#538).
    #[test]
    fn enable_spec_with_keep_starts_a_disabled_set_from_default() {
        let mut set = with_profiles();
        set.enable_named("a", Some(&items(&["p"]))).expect("known");
        set.set_enabled_set(1, false);

        set.enable_spec(&spec("+a:-x,z")).expect("known");

        assert!(set.sets()[1].enabled);
        assert_eq!(enabled_names(&set), ["z"]);
    }

    /// An unlisted set has no filters in the pane, but `@all` is still every
    /// filter of its file: `--set` lists it with those (#533).
    #[test]
    fn enable_spec_reads_all_from_the_file_for_an_unlisted_set() {
        let mut set = with_profiles();
        set.set_listed(1, false);
        set.enable_spec(&spec("+a:-@all")).expect("known");
        assert!(set.sets()[1].enabled);
        assert!(enabled_names(&set).is_empty(), "{:?}", enabled_names(&set));

        set.set_listed(1, false);
        set.enable_spec(&spec("a:@all")).expect("known");
        assert_eq!(enabled_names(&set), ["x", "y", "z"]);
    }

    /// A filter whose name is its pattern cannot be a list item (#441).
    #[test]
    fn enable_named_refuses_a_filter_that_has_no_name() {
        let mut loaded = loaded("a", 50, false, &["x"]);
        loaded.filters[0].named = false;
        let mut set = ActiveFilters::with_sets(None, &[loaded]);

        assert_eq!(
            set.enable_named("a", Some(&items(&["x"]))),
            Err(EnableError::UnknownItem {
                set: "a".to_string(),
                item: "x".to_string(),
            })
        );
        assert!(!set.sets()[1].enabled, "a refused call enables nothing");
    }

    #[test]
    fn enable_named_refuses_an_unknown_name_and_changes_nothing() {
        let mut set = with_profiles();

        assert_eq!(
            set.enable_named("b", None),
            Err(EnableError::UnknownSet("b".to_string()))
        );
        assert_eq!(
            set.enable_named("a", Some(&items(&["p", "nope"]))),
            Err(EnableError::UnknownItem {
                set: "a".to_string(),
                item: "nope".to_string(),
            })
        );
        assert_eq!(
            set.enable_named("", None),
            Err(EnableError::UnknownSet(String::new())),
            "the scratch set has no name and is never enabled this way"
        );
        assert!(!set.sets()[1].enabled, "a refused call enables nothing");
        let names = enabled_names(&set);
        assert!(names.is_empty(), "{names:?}");
    }

    #[test]
    fn autoload_sets_start_enabled() {
        let set = ActiveFilters::with_sets(
            None,
            &[
                loaded("a", 50, true, &["x"]),
                loaded("b", 50, false, &["y"]),
            ],
        );
        assert!(set.sets()[1].enabled);
        assert!(!set.sets()[2].enabled);
    }

    /// A filter typed after loading is inserted at the end of the scratch
    /// range, ahead of every file filter, and takes the next colour after
    /// every known filter so it does not repeat a file filter's colour.
    #[test]
    fn a_typed_filter_lands_after_scratch_and_before_file_filters() {
        let mut set = ActiveFilters::with_sets(None, &[loaded("a", 50, true, &["x", "y"])]);
        set.add("typed").expect("valid");
        set.add_excluding("second").expect("valid");
        assert_eq!(set.filters()[0].display_name(), "typed");
        assert_eq!(set.filters()[1].display_name(), "second");
        assert_eq!(set.filters()[0].set, 0);
        assert_eq!(set.filters()[2].set, 1);
        assert_eq!(
            set.filters()[0].style,
            Style::default().fg(DEFAULT_PALETTE[2])
        );
        // The compiled set follows the new order: `typed` is index 0.
        set.set_enabled(0, true);
        assert_eq!(set.verdict("typed", KindSet::EMPTY), Verdict::Included(0));
    }

    /// The rule: a filter takes effect when it is enabled *and* its set is.
    #[test]
    fn a_filter_in_a_disabled_set_matches_nothing() {
        let mut set = ActiveFilters::with_sets(None, &[loaded("a", 50, true, &["foo"])]);
        set.set_enabled(0, true);
        assert_eq!(set.verdict("foo", KindSet::EMPTY), Verdict::Included(0));
        set.set_enabled_set(1, false);
        assert_eq!(set.verdict("foo", KindSet::EMPTY), Verdict::Unmatched);
        assert_eq!(
            set.verdict_by_scanning("foo", KindSet::EMPTY),
            Verdict::Unmatched
        );
        assert!(
            set.filters()[0].enabled,
            "the filter's own flag is untouched"
        );
    }

    /// Exclusion follows the rule too: an exclude in a disabled set removes
    /// nothing.
    #[test]
    fn an_exclude_in_a_disabled_set_removes_nothing() {
        let mut a = loaded("a", 50, true, &["foo", "skip"]);
        a.filters[1].sense = Sense::Exclude;
        let mut set = ActiveFilters::with_sets(None, &[a]);
        set.set_all_enabled(true);
        assert_eq!(set.verdict("foo skip", KindSet::EMPTY), Verdict::Excluded);
        set.set_enabled_set(1, false);
        assert_eq!(set.verdict("foo skip", KindSet::EMPTY), Verdict::Unmatched);
        assert!(!set.any_excluding());
    }

    /// The explorer's masks and dimming follow the same rule.
    #[test]
    fn the_matcher_and_dimming_ignore_filters_in_disabled_sets() {
        let mut set = ActiveFilters::with_sets(None, &[loaded("a", 50, true, &["foo"])]);
        set.set_enabled(0, true);
        assert!(set.matcher().is_some());
        assert_eq!(set.style_for(Verdict::Unmatched), Some(DIM_STYLE));
        set.set_enabled_set(1, false);
        assert!(
            set.matcher().is_none(),
            "nothing selects, so no scan to run"
        );
        assert_eq!(set.style_for(Verdict::Unmatched), None);
    }

    /// `!` is flag-level: it disables and restores across every known filter
    /// and never touches a set's flag.
    #[test]
    fn bang_acts_on_filter_flags_across_sets_and_leaves_set_flags_alone() {
        let mut set = ActiveFilters::with_sets(None, &[loaded("a", 50, true, &["x"])]);
        set.add("typed").expect("valid");
        set.set_enabled(1, true); // x
        set.disable_all_remembering();
        assert_eq!(flags(&set, 0), vec![false]);
        assert_eq!(flags(&set, 1), vec![false]);
        assert!(set.sets()[1].enabled);
        set.restore_remembered();
        assert_eq!(flags(&set, 0), vec![true]);
        assert_eq!(flags(&set, 1), vec![true]);
    }

    /// Enabling a set with a `default` profile applies it.
    #[test]
    fn enabling_a_set_applies_its_default_profile() {
        let mut set = with_default_profile();
        assert!(set.set_enabled_set(1, true));
        assert_eq!(flags(&set, 1), vec![true, false, true]);
    }

    /// `autoload` with no `default` starts the set enabled and every filter
    /// off: `autoload` names the sets that are live at startup, `default`
    /// names their filters, and a set without one names none. Decided on
    /// #161 and documented in the README's `autoload` and `Reset`
    /// paragraphs; pinned here so the alternative that issue offered —
    /// switching every filter on — cannot arrive by accident.
    #[test]
    fn autoload_without_a_default_starts_enabled_with_every_filter_off() {
        let set = ActiveFilters::with_sets(None, &[loaded("a", 50, true, &["x", "y"])]);
        assert!(set.sets()[1].enabled, "the set is enabled");
        assert_eq!(
            flags(&set, 1),
            vec![false, false],
            "and its filters are off"
        );
        assert!(!set.any_enabled(), "nothing filters until a row is toggled");
    }

    /// `autoload` goes through the same path, so `default` applies at startup.
    #[test]
    fn autoload_applies_default() {
        let mut a = loaded("a", 50, true, &["x", "y"]);
        a.profiles.insert("default".into(), vec!["y".into()]);
        let set = ActiveFilters::with_sets(None, &[a]);
        assert_eq!(flags(&set, 1), vec![false, true]);
    }

    /// Without `default`, enabling keeps whatever flags the filters had, and
    /// disabling touches none.
    #[test]
    fn enabling_a_set_without_default_keeps_the_flags() {
        let mut set = ActiveFilters::with_sets(None, &[loaded("a", 50, false, &["x", "y"])]);
        set.set_enabled(1, true);
        set.set_enabled_set(1, true);
        assert_eq!(flags(&set, 1), vec![false, true]);
        set.set_enabled_set(1, false);
        assert_eq!(flags(&set, 1), vec![false, true]);
        assert_eq!(set.toggle_set(1), Some(true));
        assert_eq!(flags(&set, 1), vec![false, true]);
    }

    /// A profile enables exactly its members and disables the rest of the set.
    #[test]
    fn a_profile_is_exact_and_touches_one_set() {
        let mut set = with_default_profile();
        set.add("typed").expect("valid");
        set.set_enabled_set(1, true);
        assert!(set.apply_item(1, "loud"));
        assert_eq!(flags(&set, 1), vec![true, true, true]);
        assert!(set.apply_item(1, "default"));
        assert_eq!(flags(&set, 1), vec![true, false, true]);
        assert!(!set.apply_item(1, "nope"));
        assert_eq!(flags(&set, 0), vec![true], "the scratch set is untouched");
    }

    /// The scratch set cannot be toggled through this path.
    #[test]
    fn the_scratch_set_is_not_toggleable() {
        let mut set = set_with(&["foo"]);
        assert!(!set.set_enabled_set(0, false));
        assert_eq!(set.toggle_set(0), None);
        assert_eq!(set.toggle_set(7), None);
        assert!(set.sets()[0].enabled);
    }

    // ---- solo and reset (#132) ---------------------------------------------

    fn three_sets() -> ActiveFilters {
        let mut set = ActiveFilters::with_sets(
            None,
            &[
                loaded("a", 10, true, &["x"]),
                loaded("b", 20, true, &["y"]),
                loaded("c", 30, false, &["z"]),
            ],
        );
        set.add("scratch").expect("valid");
        set
    }

    fn set_flags(set: &ActiveFilters) -> Vec<bool> {
        set.sets().iter().map(|meta| meta.enabled).collect()
    }

    #[test]
    fn solo_enables_one_set_and_suspends_the_rest_including_scratch() {
        let mut set = three_sets();
        assert!(set.solo(2));
        assert_eq!(set_flags(&set), vec![false, false, true, false, false]);
        assert_eq!(set.soloed(), Some(2));
        assert!(
            set.filters().iter().all(|f| f.enabled || f.set != 0),
            "scratch filter flags are untouched"
        );
        assert_eq!(
            set.verdict("scratch", KindSet::EMPTY),
            Verdict::Unmatched,
            "the scratch set is suspended, not just hidden"
        );
    }

    #[test]
    fn solo_again_restores_the_snapshot() {
        let mut set = three_sets();
        set.solo(2);
        assert!(!set.solo(2));
        assert_eq!(set_flags(&set), vec![true, true, true, false, false]);
        assert_eq!(set.soloed(), None);
    }

    #[test]
    fn moving_the_solo_keeps_the_first_snapshot() {
        let mut set = three_sets();
        set.solo(2);
        assert!(set.solo(3));
        assert_eq!(set_flags(&set), vec![false, false, false, true, false]);
        assert!(!set.solo(3));
        assert_eq!(set_flags(&set), vec![true, true, true, false, false]);
    }

    #[test]
    fn soloing_a_disabled_set_applies_its_default() {
        let mut c = loaded("c", 30, false, &["z", "w"]);
        c.profiles.insert("default".into(), vec!["w".into()]);
        let mut set = ActiveFilters::with_sets(None, &[c]);
        set.solo(1);
        assert_eq!(flags(&set, 1), vec![false, true]);
    }

    #[test]
    fn solo_refuses_the_scratch_set_and_bad_indices() {
        let mut set = three_sets();
        assert!(!set.solo(0));
        assert!(!set.solo(9));
        assert_eq!(set_flags(&set), vec![true, true, true, false, false]);
        set.solo(1);
        assert!(set.solo(0), "still soloed after a refused press");
    }

    /// `!` and solo are independent: `!` inside a solo acts on filter flags,
    /// and restores them, while the set flags stay soloed.
    #[test]
    fn bang_inside_a_solo_acts_on_filter_flags_only() {
        let mut set = three_sets();
        set.set_enabled(1, true); // x
        set.solo(1);
        set.disable_all_remembering();
        assert_eq!(flags(&set, 1), vec![false]);
        assert_eq!(set.soloed(), Some(1));
        set.restore_remembered();
        assert_eq!(flags(&set, 1), vec![true]);
        assert_eq!(set_flags(&set), vec![false, true, false, false, false]);
    }

    #[test]
    fn reset_returns_every_set_to_startup_and_leaves_scratch_alone() {
        let mut a = loaded("a", 10, true, &["x", "y"]);
        a.profiles.insert("default".into(), vec!["x".into()]);
        let mut set = ActiveFilters::with_sets(None, &[a, loaded("b", 20, false, &["z"])]);
        set.add("scratch").expect("valid");
        set.set_enabled(0, false); // scratch off, by hand
        set.solo(2);
        set.set_enabled(3, true); // z
        set.set_enabled(1, false); // x, contrary to default
        set.disable_all_remembering();
        set.reset();
        assert_eq!(set_flags(&set), vec![true, true, false, false]);
        assert_eq!(flags(&set, 1), vec![true, false]);
        assert_eq!(flags(&set, 2), vec![false]);
        assert!(!set.filters()[0].enabled, "scratch flag untouched");
        assert_eq!(set.filters_in(0).count(), 1, "scratch filter not deleted");
        assert_eq!(set.soloed(), None);
        assert!(!set.has_remembered());
    }

    #[test]
    fn reset_brings_back_a_file_filter_removed_with_d() {
        let mut a = loaded("a", 10, true, &["x", "y"]);
        a.profiles.insert("default".into(), vec!["x".into()]);
        let mut set = ActiveFilters::with_sets(None, &[a]);
        set.add("scratch").expect("valid");
        assert!(set.remove(1), "x is a file filter, so d removes it");
        assert_eq!(set.display_names(1), ["y"]);
        set.reset();
        assert_eq!(
            set.display_names(1),
            ["x", "y"],
            "as the file loads it (#401)"
        );
        assert_eq!(
            flags(&set, 1),
            vec![true, false],
            "from the default profile"
        );
        assert_eq!(set.filters_in(0).count(), 1, "scratch filter not deleted");
    }

    // ---- adopting the scratch set (#131) -----------------------------------

    #[test]
    fn adopt_moves_scratch_into_a_new_enabled_set_with_default_from_the_flags() {
        let mut set = ActiveFilters::with_sets(
            None,
            &[
                loaded("m", 10, true, &["q"]),
                loaded("z", 90, false, &["r"]),
            ],
        );
        set.add("a").expect("valid");
        set.add("b").expect("valid");
        set.set_enabled(1, false); // b off
        let a_style = set.filters()[0].style;
        assert!(set.adopt_scratch_as("new", PathBuf::from("t")));
        assert_eq!(set.filters_in(0).count(), 0);
        let names: Vec<&str> = set.sets().iter().map(|s| s.name.as_str()).collect();
        assert_eq!(
            names,
            ["", "m", "code", "new", "z"],
            "priority 50 sorts between 10 and 90"
        );
        let new = 3;
        assert!(set.sets()[new].enabled);
        assert_eq!(set.sets()[new].priority, 50);
        assert_eq!(set.sets()[new].profiles["default"], vec!["a".to_string()]);
        assert_eq!(flags(&set, new), vec![true, false]);
        // Known list stays contiguous by set: m's q, then a, b, then z's r.
        // The built-in set's rows sit between m's and new's; count them
        // rather than name them, since the kinds may grow.
        let order: Vec<(usize, String)> = set
            .filters()
            .iter()
            .filter(|f| set.sets()[f.set].origin != Origin::BuiltIn)
            .map(|f| (f.set, f.display_name()))
            .collect();
        assert_eq!(set.filters_in(2).count(), Kind::ALL.len());
        assert_eq!(
            order,
            vec![
                (1, "q".into()),
                (3, "a".into()),
                (3, "b".into()),
                (4, "r".into())
            ]
        );
        assert_eq!(
            set.filters()[1 + Kind::ALL.len()].style,
            a_style,
            "colour travels with the filter"
        );
        assert_eq!(
            set.verdict("a", KindSet::EMPTY),
            Verdict::included(1 + Kind::ALL.len())
        );
        assert!(
            !set.adopt_scratch_as("new", PathBuf::from("t")),
            "name taken"
        );
        assert!(
            !set.adopt_scratch_as("other", PathBuf::from("t")),
            "scratch is empty now"
        );
    }

    /// A live solo's snapshot stays aligned with the set list.
    #[test]
    fn adopt_keeps_a_live_solo_aligned() {
        let mut set = ActiveFilters::with_sets(None, &[loaded("z", 90, true, &["r"])]);
        set.add("a").expect("valid");
        set.solo(2); // z: the sets are "", code, z
        assert!(set.adopt_scratch_as("new", PathBuf::from("t")));
        assert_eq!(set.soloed(), Some(3), "z moved from 2 to 3");
        set.solo(3);
        let flags: Vec<bool> = set.sets().iter().map(|s| s.enabled).collect();
        assert_eq!(
            flags,
            vec![true, false, false, true],
            "the snapshot restored z as it was and new as off"
        );
    }

    // ---- the built-in code set (#127) --------------------------------------

    fn builtin_index(set: &ActiveFilters) -> usize {
        set.sets()
            .iter()
            .position(|meta| meta.origin == Origin::BuiltIn)
            .expect("the built-in set is always present")
    }

    #[test]
    fn the_code_set_is_always_present_and_collapsed_by_default() {
        let set = ActiveFilters::new();
        assert_eq!(set.sets().len(), 2, "scratch and code");
        let index = builtin_index(&set);
        let meta = &set.sets()[index];
        assert_eq!(meta.name, CODE_SET);
        assert!(!meta.enabled);
        assert!(!meta.autoload);
        assert_eq!(meta.priority, crate::filtersets::DEFAULT_PRIORITY);
        let kinds: Vec<String> = set
            .filters_in(index)
            .map(|(_, f)| f.display_name())
            .collect();
        let expected: Vec<&str> = Kind::ALL.iter().map(|kind| kind.plural()).collect();
        assert_eq!(kinds, expected);
        assert_eq!(kinds[..4], ["functions", "methods", "classes", "structs"]);
        assert!(set.filters_in(index).all(|(_, f)| !f.enabled));
        assert!(
            set.filters_in(index)
                .all(|(_, f)| f.predicate.is_code_item())
        );
    }

    /// Built-in filters take no palette colour and do not move the next one.
    #[test]
    fn builtin_filters_do_not_consume_the_palette() {
        let mut set = ActiveFilters::new();
        set.add("typed").expect("valid");
        assert_eq!(
            set.filters()[0].style,
            Style::default().fg(DEFAULT_PALETTE[0])
        );
        let index = builtin_index(&set);
        assert!(
            set.filters_in(index)
                .all(|(_, f)| f.style == Style::default())
        );
        assert!(set.is_user_authored(0));
        assert!(!set.is_user_authored(1));
    }

    /// The built-in set sorts among file sets by priority and name.
    #[test]
    fn the_code_set_sorts_among_file_sets() {
        let set = ActiveFilters::with_sets(
            None,
            &[
                loaded("alpha", 50, false, &["a"]),
                loaded("zeta", 50, false, &["z"]),
            ],
        );
        let names: Vec<&str> = set.sets().iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["", "alpha", "code", "zeta"]);
    }

    /// A `[sets.code]` table positions and switches it, and nothing
    /// else: its filters are still recon's four.
    #[test]
    fn a_file_override_positions_and_switches_the_code_set() {
        let set = ActiveFilters::with_sets(
            None,
            &[
                loaded("alpha", 50, false, &["a"]),
                builtin_override(10, true),
            ],
        );
        let index = builtin_index(&set);
        assert_eq!(index, 1, "priority 10 sorts before alpha");
        assert!(set.sets()[index].enabled, "autoload");
        assert_eq!(set.filters_in(index).count(), Kind::ALL.len());
        assert_eq!(set.sets().len(), 3, "no second code set");
    }

    /// A `[sets.code]` table's profiles are the set's (#220): the
    /// `default` one applies on autoload, another applies by name, and the
    /// members are the kinds' plural names.
    #[test]
    fn a_file_override_gives_the_code_set_profiles() {
        let mut set = ActiveFilters::with_sets(
            None,
            &[builtin_with_profiles(
                true,
                &[
                    ("default", &["functions"]),
                    ("typedefs", &["types", "structs", "enums"]),
                ],
            )],
        );
        let index = builtin_index(&set);
        assert_eq!(set.sets()[index].profiles.len(), 2);
        let on = |set: &ActiveFilters| -> Vec<String> {
            set.filters_in(index)
                .filter(|(_, f)| f.enabled)
                .map(|(_, f)| f.display_name())
                .collect()
        };
        assert_eq!(on(&set), ["functions"], "autoload applied `default`");
        assert!(set.apply_item(index, "typedefs"));
        assert_eq!(
            on(&set),
            ["structs", "enums", "types"],
            "in Kind::ALL order"
        );
        assert_eq!(
            set.enable_named(CODE_SET, Some(&["nope".to_string()])),
            Err(EnableError::UnknownItem {
                set: CODE_SET.to_string(),
                item: "nope".to_string(),
            })
        );
        set.enable_named(
            CODE_SET,
            Some(&["functions".to_string(), "structs".to_string()]),
        )
        .expect("kinds are the built-in set's filter names (#441)");
        assert_eq!(on(&set), ["functions", "structs"]);
        // #769: `traits` is now `interfaces`, and `methods` is new.
        assert_eq!(
            set.enable_named(CODE_SET, Some(&["traits".to_string()])),
            Err(EnableError::UnknownItem {
                set: CODE_SET.to_string(),
                item: "traits".to_string(),
            })
        );
        set.enable_named(
            CODE_SET,
            Some(&["methods".to_string(), "interfaces".to_string()]),
        )
        .expect("the names of #769");
        assert_eq!(on(&set), ["methods", "interfaces"]);
    }

    /// The grammar pass is paid only once a code filter takes effect.
    #[test]
    fn needs_kinds_is_false_until_a_code_filter_is_effective() {
        let mut set = ActiveFilters::new();
        assert!(!set.needs_kinds(), "present is not effective");
        let index = builtin_index(&set);
        set.set_enabled(0, true); // functions, but the set is collapsed
        assert!(!set.needs_kinds());
        set.set_enabled_set(index, true);
        assert!(set.needs_kinds());
    }

    /// The regex pass is paid only once a regex filter of any sense takes
    /// effect. The built-in set alone never asks for it.
    #[test]
    fn needs_regex_is_false_until_a_regex_filter_is_effective() {
        let mut set = ActiveFilters::new();
        assert!(!set.needs_regex(), "the built-in set is all code items");

        set.add("foo").expect("valid pattern");
        assert!(set.needs_regex());
        set.set_all_enabled(false);
        assert!(!set.needs_regex(), "present is not effective");

        // An excluding filter selects nothing, and `matcher` says so with
        // `None`; it still runs over every line, so it counts here.
        set.add_excluding("noise").expect("valid pattern");
        assert!(set.needs_regex());
        set.set_all_enabled(false);
        assert!(!set.needs_regex());
    }

    /// With no regex to run, a code filter is still answered from the
    /// kinds, and the code filters the user left off still say
    /// nothing — the guard changes what is asked, not what is answered.
    #[test]
    fn a_code_filter_alone_is_answered_without_the_regex_pass() {
        let mut set = ActiveFilters::new();
        let index = builtin_index(&set);
        set.set_enabled(0, true); // functions
        set.set_enabled_set(index, true);
        assert!(!set.needs_regex());

        let functions = KindSet::of(&[Kind::Function]);
        assert_eq!(
            set.verdict("anything at all", functions),
            Verdict::Included(0)
        );
        let structs = KindSet::of(&[Kind::Struct]);
        assert_eq!(set.verdict("a struct line", structs), Verdict::Unmatched);
        assert_eq!(
            set.verdict("plain text", KindSet::EMPTY),
            Verdict::Unmatched
        );
    }

    /// Solo, reset and `!` treat it as any set.
    #[test]
    fn the_code_set_is_an_ordinary_set_to_solo_and_reset() {
        let mut set = ActiveFilters::new();
        set.add("typed").expect("valid");
        let index = builtin_index(&set);
        assert!(set.solo(index));
        assert!(set.sets()[index].enabled);
        assert!(!set.sets()[0].enabled);
        set.reset();
        assert!(!set.sets()[index].enabled, "autoload is off");
        assert!(set.sets()[0].enabled);
    }

    /// #355: a file filter that names its own colour holds that colour. The
    /// next filter with no colour takes a free one, not the one the count
    /// names.
    #[test]
    fn a_file_filter_with_no_colour_skips_a_colour_the_file_named() {
        let red = Color::Indexed(1);
        let blue = Color::Indexed(4);
        let mut web = loaded("web", 10, true, &["a", "b"]);
        web.filters[0].colour = Some(blue);

        let set = ActiveFilters::with_sets(Some(vec![red, blue]), &[web]);

        let colours: Vec<_> = set.filters_in(1).map(|(_, f)| f.style.fg).collect();
        assert_eq!(colours, [Some(blue), Some(red)]);
    }

    // ---- listed and unlisted sets (#282) -----------------------------------

    fn unlisted(mut set: LoadedSet) -> LoadedSet {
        set.listed = false;
        set
    }

    #[test]
    fn a_set_is_listed_unless_the_file_says_otherwise() {
        let set = ActiveFilters::with_sets(None, &[loaded("a", 50, true, &["x"])]);
        assert!(
            set.sets().iter().all(|meta| meta.listed),
            "scratch, a, code"
        );
        assert!(set.sets()[1].enabled);
    }

    /// `listed = false` wins over `autoload = true` (ADR 0002): the set is
    /// known, and decides nothing.
    #[test]
    fn an_unlisted_autoload_set_starts_unlisted_and_disabled() {
        let set = ActiveFilters::with_sets(None, &[unlisted(loaded("a", 50, true, &["x"]))]);
        assert!(!set.sets()[1].listed);
        assert!(!set.sets()[1].enabled);
        assert!(set.matcher().is_none(), "its filter selects nothing");
        assert_eq!(set.row_count(), 0, "and has no row");
    }

    /// #305: an unlisted set is known and has no other effect. Its filters
    /// leave the list, the compiled set and the scan's pattern key; listing
    /// it again brings them back as its file describes them — all off —
    /// not as they were when it was unlisted.
    #[test]
    fn unlisting_a_set_takes_its_filters_out_and_listing_gives_the_file_state() {
        let mut set = ActiveFilters::with_sets(
            None,
            &[
                loaded("a", 10, true, &["x", "y"]),
                loaded("b", 20, false, &["z"]),
            ],
        );
        set.set_enabled(0, true);
        set.set_enabled(1, true);
        assert!(set.needs_regex());
        let colours: Vec<_> = set.filters_in(1).map(|(_, f)| f.style).collect();
        let generation = set.generation;

        assert!(set.set_listed(1, false));
        assert!(!set.sets()[1].listed);
        assert!(!set.sets()[1].enabled);
        assert!(!set.needs_regex(), "the visible lines change at once");
        assert_eq!(set.filters_in(1).count(), 0, "no filter left in the list");
        assert!(
            !set.pattern_key().iter().any(|p| p == "x" || p == "y"),
            "an unlisted set's patterns are in no compiled set"
        );
        assert_ne!(set.generation, generation, "a rescan follows");

        assert!(set.set_listed(1, true));
        assert_eq!(set.sets()[1].name, "a", "back in its priority position");
        assert!(set.sets()[1].listed);
        assert!(!set.sets()[1].enabled, "listing again gives a disabled set");
        assert_eq!(flags(&set, 1), vec![false, false], "the file's state");
        let again: Vec<_> = set.filters_in(1).map(|(_, f)| f.style).collect();
        assert_eq!(again, colours, "the same colours");
        assert_eq!(
            set.filters().iter().map(|f| f.set).collect::<Vec<_>>(),
            {
                let mut sets = vec![1, 1, 2];
                sets.extend(std::iter::repeat_n(3, Kind::ALL.len()));
                sets
            },
            "contiguous by set"
        );
    }

    /// Listing a listed set, or unlisting an unlisted one, changes nothing:
    /// no filter is duplicated, and no rescan starts.
    #[test]
    fn listing_twice_changes_nothing() {
        let mut set = ActiveFilters::with_sets(None, &[loaded("a", 10, false, &["x"])]);
        let generation = set.generation;
        assert!(set.set_listed(1, true));
        assert_eq!(set.filters_in(1).count(), 1);
        assert_eq!(set.generation, generation);
        set.set_listed(1, false);
        let generation = set.generation;
        assert!(set.set_listed(1, false));
        assert_eq!(set.generation, generation);
    }

    /// An unlisted set's patterns do not count toward the scan's limit:
    /// a set too large to scan with, unlisted, lets the rest scan (#305).
    #[test]
    fn an_unlisted_set_does_not_count_toward_the_pattern_limit() {
        let many: Vec<String> = (0..crate::filter::MAX_PATTERNS)
            .map(|i| format!("p{i}"))
            .collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        let mut set = ActiveFilters::with_sets(
            None,
            &[
                loaded("big", 10, false, &many),
                loaded("small", 20, true, &["hit"]),
            ],
        );
        assert!(set.matcher().is_none(), "sanity: over the limit");

        set.unlist_named("big").expect("known set");
        let small = set.sets().iter().position(|meta| meta.name == "small");
        let hit = set
            .filters_in(small.expect("small"))
            .map(|(index, _)| index)
            .next();
        set.set_enabled(hit.expect("hit"), true);

        assert!(set.matcher().is_some(), "the unlisted set still counted");
        assert_eq!(set.scan_off(), None);
    }

    /// Colours run over the known list, so a typed filter never takes the
    /// colour an unlisted set's filter will have when it is listed again.
    #[test]
    fn a_typed_filter_does_not_take_an_unlisted_sets_colour() {
        let mut set = ActiveFilters::with_sets(None, &[loaded("a", 10, false, &["x"])]);
        let a_colour = set.filters_in(1).map(|(_, f)| f.style).next();
        set.set_listed(1, false);
        set.add("typed").expect("valid");
        let typed = set.filters_in(0).map(|(_, f)| f.style).next();
        assert_ne!(typed, a_colour);
    }

    #[test]
    fn an_unlisted_set_cannot_be_enabled_toggled_or_soloed() {
        let mut set = ActiveFilters::with_sets(None, &[unlisted(loaded("a", 50, false, &["x"]))]);
        assert!(!set.set_enabled_set(1, true));
        assert_eq!(set.toggle_set(1), None);
        assert!(!set.solo(1));
        assert_eq!(set.soloed(), None);
        assert!(!set.sets()[1].enabled);
        assert!(set.set_enabled_set(1, false), "disabling is always allowed");
    }

    #[test]
    fn the_scratch_set_cannot_be_unlisted() {
        let mut set = ActiveFilters::new();
        assert!(!set.set_listed(0, false));
        assert!(set.sets()[0].listed);
        assert!(!set.set_listed(99, false), "no such set");
    }

    /// `--set NAME` lists the set and enables it, `default` profile and all,
    /// whatever the file says.
    #[test]
    fn enable_named_lists_an_unlisted_set() {
        let mut a = unlisted(loaded("a", 50, false, &["x", "y"]));
        a.profiles.insert("default".into(), vec!["x".into()]);
        let mut set = ActiveFilters::with_sets(None, &[a]);

        set.enable_named("a", None).expect("known set");

        assert!(set.sets()[1].listed);
        assert!(set.sets()[1].enabled);
        assert_eq!(enabled_names(&set), ["x"]);
    }

    /// `--unlist NAME` (#283): the set has no row and decides nothing, even
    /// with `autoload`.
    #[test]
    fn unlist_named_unlists_an_autoload_set() {
        let mut a = loaded("a", 50, true, &["x"]);
        a.profiles.insert("default".into(), vec!["x".into()]);
        let mut set = ActiveFilters::with_sets(None, &[a]);
        assert!(set.matcher().is_some(), "autoload turned `x` on");

        set.unlist_named("a").expect("known set");

        assert!(!set.sets()[1].listed);
        assert!(!set.sets()[1].enabled);
        assert!(set.matcher().is_none(), "its filter selects nothing");
        assert_eq!(set.row_count(), 0, "and has no row");
    }

    #[test]
    fn unlist_named_refuses_an_unknown_name_and_the_scratch_set() {
        let mut set = ActiveFilters::with_sets(None, &[loaded("a", 50, true, &["x"])]);
        let scratch = set.sets()[0].name.clone();

        assert_eq!(
            set.unlist_named("b"),
            Err(EnableError::UnknownSet("b".to_string()))
        );
        assert_eq!(
            set.unlist_named(&scratch),
            Err(EnableError::UnknownSet(scratch.clone()))
        );
        assert!(set.sets().iter().all(|meta| meta.listed), "nothing moved");
    }

    #[test]
    fn un_solo_restores_only_sets_that_are_still_listed() {
        let mut set = ActiveFilters::with_sets(
            None,
            &[loaded("a", 10, true, &["x"]), loaded("b", 20, true, &["y"])],
        );
        set.solo(1);
        assert!(set.set_listed(2, false));
        assert!(!set.solo(1), "un-solo");
        assert!(set.sets()[1].enabled);
        assert!(!set.sets()[2].listed, "the snapshot does not list it");
        assert!(!set.sets()[2].enabled, "and so does not enable it");
    }

    #[test]
    fn unlisting_the_soloed_set_ends_the_solo() {
        let mut set = ActiveFilters::with_sets(
            None,
            &[loaded("a", 10, true, &["x"]), loaded("b", 20, true, &["y"])],
        );
        set.solo(1);
        assert!(set.set_listed(1, false));
        assert_eq!(set.soloed(), None);
        assert!(!set.sets()[1].enabled);
        assert!(
            set.sets()[2].enabled,
            "the rest come back from the snapshot"
        );
    }

    /// `R` does not change the listed state, and enables an autoload set
    /// only if it is listed now.
    #[test]
    fn reset_keeps_the_listed_state_and_autoloads_only_listed_sets() {
        let mut set = ActiveFilters::with_sets(
            None,
            &[
                loaded("a", 10, true, &["x"]),
                unlisted(loaded("b", 20, true, &["y"])),
            ],
        );
        set.set_listed(1, false);
        set.set_listed(2, true);
        set.reset();
        assert!(!set.sets()[1].listed, "still unlisted");
        assert!(!set.sets()[1].enabled, "so autoload does not apply");
        assert!(set.sets()[2].listed, "still listed");
        assert!(set.sets()[2].enabled, "listed now, so autoload applies");
    }

    #[test]
    fn the_code_set_can_be_unlisted() {
        let set = ActiveFilters::with_sets(
            None,
            &[unlisted(builtin_override(
                crate::filtersets::DEFAULT_PRIORITY,
                true,
            ))],
        );
        assert_eq!(set.sets()[1].origin, Origin::BuiltIn);
        assert!(!set.sets()[1].listed);
        assert!(!set.sets()[1].enabled);
        assert!(!set.needs_kinds());

        let mut set = ActiveFilters::new();
        assert!(set.set_listed(1, false), "and unlisted in a session");
        assert!(!set.sets()[1].listed);
    }

    // ---- descriptions (#284) -----------------------------------------------

    #[test]
    fn the_code_set_has_a_builtin_description_the_table_can_override() {
        let set = ActiveFilters::new();
        assert_eq!(set.sets()[1].description.as_deref(), Some(CODE_DESCRIPTION));

        let mut table = builtin_override(crate::filtersets::DEFAULT_PRIORITY, false);
        table.description = Some("mine".into());
        let set = ActiveFilters::with_sets(None, &[table]);
        assert_eq!(set.sets()[1].description.as_deref(), Some("mine"));
    }

    #[test]
    fn a_file_set_carries_its_description() {
        let mut a = loaded("a", 50, false, &["x"]);
        a.description = Some("logs".into());
        let set = ActiveFilters::with_sets(None, &[a, loaded("b", 60, false, &["y"])]);
        let described = |name: &str| {
            let meta = set.sets().iter().find(|meta| meta.name == name);
            meta.expect("known").description.clone()
        };
        assert_eq!(described("a").as_deref(), Some("logs"));
        assert_eq!(described("b"), None);
    }

    // ---- a filter's description and prompt (#317) --------------------------

    #[test]
    fn a_file_filter_carries_its_description_and_prompt() {
        let mut a = loaded("a", 50, false, &["x", "y"]);
        a.filters[0].description = Some("why".into());
        a.filters[0].prompt = Some("what".into());
        let set = ActiveFilters::with_sets(None, &[a]);
        let filters: Vec<&Filter> = set.filters_in(1).map(|(_, filter)| filter).collect();
        assert_eq!(filters[0].description.as_deref(), Some("why"));
        assert_eq!(filters[0].prompt.as_deref(), Some("what"));
        assert_eq!(filters[1].description, None);
        assert_eq!(filters[1].prompt, None);
    }

    #[test]
    fn leaving_include_clears_a_neighbor_count() {
        let count = Neighbor {
            before: 1,
            after: 2,
        };
        for leave in [
            (|set, i| set.set_sense(i, Sense::Exclude)) as fn(&mut ActiveFilters, usize) -> bool,
            |set, i| set.toggle_context(i),
        ] {
            let mut set = with_default_profile();
            let (x, _) = set.filters_in(1).next().expect("x");
            set.set_details(
                x,
                Details {
                    neighbor: count,
                    ..Details::default()
                },
            );
            assert!(leave(&mut set, x));
            assert_eq!(set.filters()[x].neighbor, Neighbor::default());
        }
    }

    #[test]
    fn a_changed_neighbor_count_is_an_unsaved_change() {
        let set = with_default_profile();
        let (_, one) = set.filters_in(1).next().expect("x");
        let mut two = one.clone();
        two.neighbor.after = 1;
        assert!(!one.same_text(&two));
    }

    #[test]
    fn set_details_renames_the_filter_in_its_sets_profiles() {
        let mut set = with_default_profile();
        let (x, _) = set.filters_in(1).next().expect("x");
        let details = Details {
            name: Some("ex".into()),
            description: Some("why".into()),
            prompt: Some("what".into()),
            examples: vec![Example {
                line: "a line".into(),
                must_match: true,
            }],
            ..Details::default()
        };
        assert!(set.set_details(x, details));
        let filter = &set.filters()[x];
        assert_eq!(filter.display_name(), "ex");
        assert_eq!(filter.description.as_deref(), Some("why"));
        assert_eq!(filter.prompt.as_deref(), Some("what"));
        assert_eq!(filter.examples.len(), 1);
        let profiles = &set.sets()[1].profiles;
        assert_eq!(profiles["default"], ["ex", "z"]);
        assert_eq!(profiles["loud"], ["ex", "y", "z"]);

        // An empty name gives the pattern back as the name.
        assert!(set.set_details(x, Details::default()));
        assert_eq!(set.sets()[1].profiles["default"], ["x", "z"]);
    }

    #[test]
    fn name_taken_looks_only_in_the_filters_own_set() {
        let mut set = ActiveFilters::with_sets(None, &[loaded("a", 50, false, &["x", "y"])]);
        set.add("s").expect("valid");
        let (x, _) = set.filters_in(1).next().expect("x");
        assert!(set.name_taken(Some(x), "y"), "y is in the same set");
        assert!(!set.name_taken(Some(x), "x"), "its own name is free");
        assert!(!set.name_taken(Some(x), "s"), "s is in the scratch set");
        assert!(
            set.name_taken(None, "s"),
            "a new filter goes in the scratch set"
        );
        assert!(!set.name_taken(None, "y"));
    }

    #[test]
    fn set_details_leaves_a_built_in_filter_alone() {
        let set_index = |set: &ActiveFilters| {
            set.filters()
                .iter()
                .position(|filter| filter.predicate.is_code_item())
                .expect("a built-in filter")
        };
        let mut set = ActiveFilters::new();
        let index = set_index(&set);
        let details = Details {
            name: Some("mine".into()),
            ..Details::default()
        };
        assert!(!set.set_details(index, details));
        assert_ne!(set.filters()[index].display_name(), "mine");
    }

    #[test]
    fn set_sense_gives_an_excluding_filter_a_colour_on_the_way_out() {
        let mut set = ActiveFilters::new();
        set.add_excluding("DEBUG").expect("valid");
        let (index, _) = set.filters_in(0).next().expect("DEBUG");
        assert_eq!(set.filters()[index].style, Style::default());

        assert!(set.set_sense(index, Sense::Context));
        let coloured = set.filters()[index].style;
        assert_ne!(coloured, Style::default(), "no colour");
        assert!(!set.set_sense(index, Sense::Context), "no change");

        assert!(set.set_sense(index, Sense::Exclude));
        assert!(set.set_sense(index, Sense::Include));
        assert_eq!(set.filters()[index].style, coloured, "the colour changed");
    }

    // ---- a filter's examples (#318) ------------------------------------------

    #[test]
    fn failed_examples_names_each_example_a_regex_fails() {
        let mut a = loaded("a", 50, false, &["x"]);
        a.filters[0].examples = vec![
            Example {
                line: "x one".into(),
                must_match: true,
            },
            Example {
                line: "two".into(),
                must_match: true,
            },
            Example {
                line: "x three".into(),
                must_match: false,
            },
        ];
        let set = ActiveFilters::with_sets(None, &[a]);
        let (x, filter) = set.filters_in(1).next().expect("x");
        assert_eq!(filter.examples.len(), 3, "the example went to the filter");
        let failed: Vec<&str> = set
            .failed_examples(x, &LineRegex::Standard(Regex::new("x").expect("valid")))
            .into_iter()
            .map(|example| example.line.as_str())
            .collect();
        assert_eq!(failed, ["two", "x three"]);
        let failed = set.failed_examples(
            x,
            &LineRegex::Standard(Regex::new("one|two").expect("valid")),
        );
        assert!(failed.is_empty(), "{failed:?}");
    }

    // ---- a filter's handle in its set's profiles (#356) ---------------------

    /// A new pattern is a new name for a filter with no `name`, and the
    /// set's profiles follow it, as they follow a new `name`.
    #[test]
    fn a_new_pattern_renames_an_unnamed_filter_in_its_profiles() {
        let mut set = set_with(&["foo"]);
        assert!(set.adopt_scratch_as("web", PathBuf::from("t")));
        let web = set
            .sets()
            .iter()
            .position(|s| s.name == "web")
            .expect("web");
        let (foo, _) = set.filters_in(web).next().expect("foo");

        assert!(set.set_pattern(foo, "foo2").expect("valid"));

        assert_eq!(set.sets()[web].profiles["default"], ["foo2"]);
    }

    /// A filter the file named keeps its name under a new pattern, so the
    /// profiles do not change.
    #[test]
    fn a_new_pattern_leaves_a_named_filter_in_its_profiles() {
        let mut set = with_default_profile();
        let names = |set: &ActiveFilters| set.sets()[1].profiles["default"].clone();
        let before = names(&set);
        let (first, _) = set.filters_in(1).next().expect("a filter");

        set.set_pattern(first, "changed").expect("valid");

        assert_eq!(names(&set), before);
    }

    /// Two filters, `foo` with no name and one named `foo2`, both in the
    /// profile. `foo` gets the pattern `foo2` and the name `n`: the profile
    /// names `n` and `foo2`. A rename through the pattern first would make
    /// both members `foo2` for a moment, and the rename to `n` would then
    /// take the other filter's member too.
    #[test]
    fn an_edit_renames_from_the_old_name_to_the_final_one_in_one_step() {
        let mut set = set_with(&["foo", "bar"]);
        set.set_details(
            1,
            Details {
                name: Some("foo2".into()),
                ..Details::default()
            },
        );
        assert!(set.adopt_scratch_as("web", PathBuf::from("t")));
        let web = set
            .sets()
            .iter()
            .position(|s| s.name == "web")
            .expect("web");
        let (foo, _) = set.filters_in(web).next().expect("foo");
        assert_eq!(set.sets()[web].profiles["default"], ["foo", "foo2"]);

        let edit = Details {
            name: Some("n".into()),
            ..Details::default()
        };
        assert!(
            set.edit(foo, "foo2", Engine::Standard, edit)
                .expect("valid")
        );

        assert_eq!(set.sets()[web].profiles["default"], ["n", "foo2"]);
        assert_eq!(set.filters()[foo].predicate.display(), "foo2");
    }

    /// The other way round: a filter named `x` loses its name and gets the
    /// pattern `bar`, next to a filter named `foo`, its old pattern. A
    /// rename through the name first would pass through `foo`.
    #[test]
    fn an_edit_that_drops_a_name_renames_to_the_new_pattern() {
        let mut a = loaded("a", 50, true, &["foo", "other"]);
        a.filters[0].name = "x".into();
        a.filters[1].name = "foo".into();
        a.profiles
            .insert("default".into(), vec!["x".into(), "foo".into()]);
        let mut set = ActiveFilters::with_sets(None, &[a]);
        let (x, _) = set.filters_in(1).next().expect("x");

        assert!(
            set.edit(x, "bar", Engine::Standard, Details::default())
                .expect("valid")
        );

        assert_eq!(set.sets()[1].profiles["default"], ["bar", "foo"]);
    }

    /// A pattern that does not compile changes nothing, the details
    /// included.
    #[test]
    fn an_edit_with_a_bad_pattern_changes_nothing() {
        let mut set = set_with(&["foo"]);
        let edit = Details {
            name: Some("n".into()),
            ..Details::default()
        };
        assert!(set.edit(0, "[", Engine::Standard, edit).is_err());
        assert_eq!(set.filters()[0].display_name(), "foo");
    }

    // ---- file sets changed in memory (#348) ---------------------------------

    /// A file set whose filters differ from what its file loaded is unsaved;
    /// a switch or a colour is not a difference, and the same text again
    /// is none.
    #[test]
    fn a_file_set_is_unsaved_while_its_filters_differ_from_the_file() {
        let mut set = ActiveFilters::with_sets(None, &[loaded("a", 50, true, &["x", "y"])]);
        set.add("typed").expect("valid");
        assert!(set.unsaved_sets().is_empty(), "a typed filter is scratch");
        let (x, _) = set.filters_in(1).next().expect("x");

        set.set_enabled(x, false);
        assert!(set.unsaved_sets().is_empty(), "a switch is not saved");

        set.set_pattern(x, "x2").expect("valid");
        assert_eq!(set.unsaved_sets(), ["a"]);
        assert!(set.is_unsaved(1));

        set.set_pattern(x, "x").expect("valid");
        assert!(set.unsaved_sets().is_empty(), "the same pattern again");

        set.set_details(
            x,
            Details {
                name: Some("x".into()),
                description: Some("why".into()),
                ..Details::default()
            },
        );
        assert_eq!(set.unsaved_sets(), ["a"], "a description");
    }

    /// A deleted file filter is an unsaved change too.
    #[test]
    fn a_deleted_file_filter_makes_its_set_unsaved() {
        let mut set = ActiveFilters::with_sets(None, &[loaded("a", 50, true, &["x", "y"])]);
        let (y, _) = set.filters_in(1).nth(1).expect("y");
        assert!(set.remove(y));
        assert_eq!(set.unsaved_sets(), ["a"]);
    }

    /// A set `S` just wrote is saved, and a change to it after that is not.
    #[test]
    fn a_set_just_saved_is_saved_until_it_changes() {
        let mut set = set_with(&["foo"]);
        assert!(set.adopt_scratch_as("web", PathBuf::from("t")));
        let unsaved = set.unsaved_sets();
        assert!(unsaved.is_empty(), "{unsaved:?}");
        let web = set
            .sets()
            .iter()
            .position(|s| s.name == "web")
            .expect("web");
        let (foo, _) = set.filters_in(web).next().expect("foo");
        set.set_pattern(foo, "foo2").expect("valid");
        assert_eq!(set.unsaved_sets(), ["web"]);
    }
}
