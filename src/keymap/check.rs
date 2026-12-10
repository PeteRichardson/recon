//! Does the keymap the user asked for make sense?
//!
//! `config.toml` is a layer over the defaults: the built-in table is layer 0
//! and the file is layer 1, and a later layer wins. So a line the user wrote
//! beats a default the user did not touch. Two lines in one file are in the
//! same layer and nothing orders them, so they cannot resolve and recon
//! refuses the file.
//!
//! Two verdicts come out of that one rule. A key the user **wrote** that can
//! never be reached is an **error**: recon would do something other than what
//! the file says. A **default** the user did not write that goes dark is a
//! **warning**: recon does what the file says, and something else pays.
//!
//! This module is pure. It reads a built `Keymap` and the list of actions the
//! file named, and it returns findings. It opens no file, touches no terminal
//! and logs nothing, which is what makes every rule directly testable.

use std::fmt;

use super::label::{self, Chord};
use super::{ActionId, Keymap, Scope};

/// What claims a key: an action, or a user alias (#559).
///
/// An alias's key is in the global scope only, and every alias key is a
/// written line: no default binds one. So an alias can win a key or tie
/// for one, and it never loses one. That is why only the winning sides of a
/// `Problem` are a `Claimant`, and a loser stays an `ActionId`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Claimant {
    Action(ActionId),
    Alias(String),
}

impl Claimant {
    /// The name its `[keymap]` line has.
    fn name(&self) -> &str {
        match self {
            Self::Action(action) => action.name(),
            Self::Alias(name) => name,
        }
    }

    /// Whether a `[keymap]` line gave it the key, which every alias's key
    /// is.
    fn is_written(&self, written: &[ActionId]) -> bool {
        match self {
            Self::Action(action) => written.contains(action),
            Self::Alias(_) => true,
        }
    }
}

/// Two different actions that claim one key.
///
/// An action that merely replaces its own keys is never a `Problem`: that is
/// the ordinary operation a `[keymap]` line performs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Problem {
    /// Two or more written lines claim one key in one scope. An error: they
    /// are one layer, so nothing chooses between them.
    ///
    /// Every claimant, not the first two. "Every fault is reported together,
    /// so one run tells you everything to correct" is what the README
    /// promises, and reporting every error at once rather than one at a time
    /// is the answer the project owner gave when asked directly. An error
    /// naming two of three claimants would send a user back to the file a
    /// second time for a fault recon had already seen.
    Ambiguous {
        scope: Scope,
        key: String,
        actions: Vec<Claimant>,
    },
    /// A written pane line sits under a global binding. An error: the global
    /// scope is read first, so the line could never be reached.
    ///
    /// The scopes and keys are **lists**, because one written line meeting
    /// one global claim is one fault, however many keys and scopes it spans
    /// (#256, #260): `hit.next = '1-3'` meets the global `0-9` in two scopes
    /// at once, and six errors for three faults told a reader to correct the
    /// same line six times. Stored canonical — scopes in [`in_order`], keys
    /// by chord — so two reports of one keymap compare equal.
    Unreachable {
        scopes: Vec<Scope>,
        keys: Vec<Chord>,
        written: ActionId,
        global: Claimant,
    },
    /// A written line took a key that a default held. A warning: `winner` is
    /// what the user asked for, and `loser` is what it cost. `remaining` is
    /// what `loser` still answers to, which is empty when it now has no key.
    ///
    /// Two different facts, kept apart rather than apportioned, and each field
    /// named for the one it holds. `taken_in` is where **this winner** took
    /// the key. `lost_in` is every scope the loser lost it in, whoever took it
    /// there.
    ///
    /// `keys` is a list because one line can take several keys from one loser
    /// — `'global.editor.project' = '1-9'` takes nine digits from
    /// `global.filters.toggle` — and a panel that truncates must not spend
    /// nine rows saying one thing (#256). Stored sorted by chord, so the
    /// sentence never depends on the order the keys were raised in.
    ///
    /// They differ whenever eviction is widened: `hit.next` losing `n` to a
    /// file-view line loses it in the filter pane too, which nothing
    /// contested. And they differ again when two lines take one key from one
    /// two-scope action — `'view.line.end' = 'n'` beside `'filters.solo' =
    /// 'n'` — where crediting either winner with both scopes says it took a
    /// key the *other* line took. A user who then deleted one line would
    /// expect `n` back in a pane that never gets it.
    ///
    /// One list serving both is what produced that, and a field called
    /// `scopes` holding the loser's losses is what made the wrong sentence
    /// feel right. Two fields, two names, two facts.
    Displaced {
        taken_in: Vec<Scope>,
        keys: Vec<Chord>,
        winner: Claimant,
        loser: ActionId,
        remaining: Vec<String>,
        lost_in: Vec<Scope>,
    },
    /// A written line binds a plain character in a text-field scope (#363).
    /// A warning: the binding works, but the character it holds can no
    /// longer be typed into the field, and no default or rival ever made a
    /// claim on the key, so no other pass could see the loss.
    StealsTyping {
        scope: Scope,
        action: ActionId,
        keys: Vec<String>,
    },
}

/// `scope` or `scopes`, to agree with how many are named.
fn scope_noun(count: usize) -> &'static str {
    if count == 1 { "scope" } else { "scopes" }
}

/// The scopes in `Scope`'s own order, each once.
///
/// A list of scopes is a **set**. Which order the rows happened to be evicted
/// in says nothing about the keymap, so it must not reach the sentence:
/// `'filters.solo' = 'n'` evicted the filter pane first and the file view
/// second and said "the filters and view scopes", while `'view.line.end' =
/// 'n'` reported the identical loss the other way round.
///
/// Sorting into the discriminant order is what makes it canonical, and that
/// order is already the precedence this whole module reasons in. Comparing two
/// sorted lists is then the set comparison the second clause actually wants —
/// which also makes the sentence safe against anything that ever sorts
/// `evict`, where a `Vec` comparison would start printing a clause that merely
/// restates the first.
fn in_order(scopes: &[Scope]) -> Vec<Scope> {
    let mut ordered = scopes.to_vec();
    ordered.sort_unstable();
    ordered.dedup();
    ordered
}

/// `'a'`, `'b'` and `'c'` — a list a sentence can hold.
fn join_and(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [only] => only.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Ambiguous {
                scope,
                key,
                actions,
            } => {
                let names: Vec<String> = actions
                    .iter()
                    .map(|action| format!("'{}'", action.name()))
                    .collect();
                // Two read as a pair. Three or more need different advice:
                // "give one of them another key" would leave the file still
                // ambiguous between the two that remain.
                if let [first, second] = names.as_slice() {
                    write!(
                        f,
                        "{first} and {second} both bind '{key}' in the {} scope. \
                         Nothing chooses between them: give one of them another key.",
                        scope.name(),
                    )
                } else {
                    write!(
                        f,
                        "{} all bind '{key}' in the {} scope. Nothing chooses between \
                         them: leave the key to one of them and give the rest another key.",
                        join_and(&names),
                        scope.name(),
                    )
                }
            }
            Self::Unreachable {
                scopes,
                keys,
                written,
                global,
            } => {
                let listed = label::key_list(keys);
                let ordered = in_order(scopes);
                let names: Vec<String> = ordered
                    .iter()
                    .map(|scope| scope.name().to_string())
                    .collect();
                let pronoun = if keys.len() == 1 {
                    "the key"
                } else {
                    "those keys"
                };
                write!(
                    f,
                    "'{}' binds {listed} in the {} {}, but '{}' binds {listed} in the \
                     global scope, which recon reads first. '{}' would never get {pronoun}. \
                     Give '{}' another key, or take {pronoun} away with '{}' = [].",
                    written.name(),
                    join_and(&names),
                    scope_noun(names.len()),
                    global.name(),
                    written.name(),
                    global.name(),
                    global.name(),
                )
            }
            Self::Displaced {
                taken_in,
                keys,
                winner,
                loser,
                remaining,
                lost_in,
            } => {
                // Canonical before a word is said about either, so the
                // sentence cannot depend on which line provoked the loss.
                let taken = in_order(taken_in);
                let lost = in_order(lost_in);
                let listed = label::key_list(keys);
                let names: Vec<String> =
                    taken.iter().map(|scope| scope.name().to_string()).collect();
                write!(
                    f,
                    "'{}' takes {listed} from '{}'",
                    winner.name(),
                    loser.name(),
                )?;
                // The same guard the second clause carries, for the same
                // reason: `taken_in` is unreachable-empty by construction, and
                // `Display` is a release build's only protection if that ever
                // stops being true. Without it an empty list renders "in the
                // scopes" with a doubled space, exactly as `lost_in` did.
                if !names.is_empty() {
                    write!(
                        f,
                        " in the {} {}",
                        join_and(&names),
                        scope_noun(names.len()),
                    )?;
                }
                // Only when the loser lost the key somewhere this winner did
                // not take it. A set comparison, not a `Vec` one: the same
                // scopes in another order are not a second fact, and saying
                // them again would only restate the clause above. Equal sets
                // are the overwhelmingly common case — one winner, one scope
                // — and read as they always did, with nothing appended.
                //
                // The emptiness test belongs here, where the text is produced,
                // and not beside the assignment that fills `lost_in`. An empty
                // list there is indistinguishable from the empty list the
                // warning was built with, so a guard at that end cannot tell
                // the two apart; here it is the difference between saying
                // nothing and printing "in the  scopes" with a doubled space,
                // an empty `join_and` and a pluralised `scope_noun`.
                if !lost.is_empty() && lost != taken {
                    let all: Vec<String> =
                        lost.iter().map(|scope| scope.name().to_string()).collect();
                    write!(
                        f,
                        "; '{}' loses {listed} in the {} {}",
                        loser.name(),
                        join_and(&all),
                        scope_noun(all.len()),
                    )?;
                }
                write!(f, ". ")?;
                if remaining.is_empty() {
                    write!(
                        f,
                        "'{}' now has no key. To choose for yourself, give '{}' \
                         another key, or [] for none.",
                        loser.name(),
                        loser.name(),
                    )
                } else {
                    write!(
                        f,
                        "'{}' now has: {}. To choose for yourself, give '{}' \
                         another key, or [] for none.",
                        loser.name(),
                        remaining.join(", "),
                        loser.name(),
                    )
                }
            }
            Self::StealsTyping {
                scope,
                action,
                keys,
            } => {
                let listed = join_and(keys);
                write!(
                    f,
                    "'{}' binds {listed} in the {} scope. Plain keys are typed into \
                     prompt and pattern fields, so they cannot be typed there. Give \
                     '{}' a Ctrl or Alt combination, a named key, or [] for none.",
                    action.name(),
                    scope.name(),
                    action.name(),
                )
            }
        }
    }
}

/// Everything `check` found, and what the build must do about it.
///
/// `evict` is the working half. A row named here loses its key, and removing
/// it is what makes a written line actually win — without it the built-in
/// table's row order decides, because `Keymap::resolve` takes the first
/// matching row and `Keymap::rebind` leaves every action at its original
/// position.
///
/// Each row names one concrete key as a `Chord`, so a row holding a range
/// loses only the key it lost, not the whole range, and `Keymap::evict`
/// re-spells the keys it keeps with `Chord::label`.
/// `a_chord_renders_to_a_label_no_other_chord_shares` pins that every
/// rendered label reads back as its chord, function keys included (#251).
///
/// The three fields are **private**, which constrains the rest of the crate:
/// the fields are read through accessors, and a `Report` cannot be built by
/// struct literal outside this module.
///
/// That is defence in depth, and not what makes the pairing true. Privacy is
/// only module-deep: the
/// `tests` child module below still reaches these fields directly, and the
/// writer most likely to break the pairing is a new checking pass added beside
/// `check`, `widen_evictions` and `fill_scopes`, which is precisely where
/// passes live and precisely where privacy does nothing.
///
/// What carries the invariant is `displace`, the only place in **non-test**
/// code that creates a `Displaced` warning, together with the `debug_assert!`
/// in `fill_scopes` that catches a pass raising one without its eviction. That
/// assert is debug-only, which is why the emptiness test in `Display` matters:
/// it is a release build's whole protection against the malformed sentence.
///
/// The qualifier "non-test" is load-bearing: this module's tests reach these
/// fields directly, and build `Displaced` values by struct literal on purpose: that is the only way to hand `Display` a state
/// the passes cannot produce, which is exactly what
/// `an_empty_taken_in_prints_no_scope_phrase` and
/// `an_empty_lost_in_prints_no_second_clause` exist to pin. The exception is
/// the mechanism, not a hole in it.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Report {
    errors: Vec<Problem>,
    warnings: Vec<Problem>,
    evict: Vec<(Scope, Chord, ActionId)>,
}

impl Report {
    /// The faults that stop recon starting.
    pub(crate) fn errors(&self) -> &[Problem] {
        &self.errors
    }

    /// What the file cost, which recon reports and then carries on.
    pub(crate) fn warnings(&self) -> &[Problem] {
        &self.warnings
    }

    /// The rows `Keymap::evict` has to remove for a written line to win.
    pub(crate) fn evict(&self) -> &[(Scope, Chord, ActionId)] {
        &self.evict
    }

    /// Record a default losing a key: the row that must go, and the warning
    /// that says so.
    ///
    /// One method because the two must always happen together, and saying so
    /// by construction is better than checking for it afterwards. An eviction
    /// with no warning takes a key in silence; a warning with no eviction
    /// reports a loss that never happened, and `fill_scopes` would then find
    /// no scope to name it in.
    fn displace(&mut self, scope: Scope, key: Chord, winner: Claimant, loser: ActionId) {
        self.evict.push((scope, key, loser));
        self.warnings.push(Problem::Displaced {
            taken_in: vec![scope],
            keys: vec![key],
            winner,
            loser,
            // Both filled once every eviction is known.
            remaining: Vec::new(),
            lost_in: Vec::new(),
        });
    }
}

/// One key in one scope, and every action that claims it, in table order.
struct Claim {
    scope: Scope,
    key: Chord,
    actions: Vec<Claimant>,
}

/// Group the built table's rows by scope and concrete key, keeping table
/// order.
///
/// A group of one is the ordinary case and the overwhelming majority. A group
/// of two or more is a contest, and every rule in this module is about one.
///
/// **By key, not by label text.** `resolve` answers a keypress through
/// `Label::matches`, which compares a key with every chord a label names, so `5` and
/// `0-9` are two spellings that the same keypress reaches. Grouping by the
/// label string could not see that, and the contest it missed is exactly the
/// one this module exists to report: a written `'explorer.up' = '5'` that the
/// global `0-9` answers first was accepted in silence.
///
/// Each entry is therefore expanded to the keys it actually names and indexed
/// by each of them. An equivalence class over labels would not do: `1-3` and
/// `3-5` contest while `1-3` and `5-7` do not, so contesting is not
/// transitive and cannot define a grouping.
fn claims(built: &Keymap) -> Vec<Claim> {
    let mut groups: Vec<Claim> = Vec::new();
    // A user alias's keys (#559) are rows of the global scope, as a
    // written global action's are.
    //
    // The tour controls' rows (#673) are in no contest at all: `resolve`
    // skips them, so a key they hold is never ambiguous with a regular
    // binding and never shadows a pane scope — the two keymaps, the
    // everyday one and the tour's, are read through different lookups.
    // Letting them into `claims` would report every contest they are not
    // part of.
    let actions = built
        .entries
        .iter()
        .filter(|(_, _, action)| !action.is_demo())
        .map(|(scope, label, action)| (*scope, label, Claimant::Action(*action)));
    let aliases = built.aliases.iter().flat_map(|(name, labels)| {
        labels
            .iter()
            .map(|label| (Scope::Global, label, Claimant::Alias(name.clone())))
    });
    for (scope, label, claimant) in actions.chain(aliases) {
        for &key in label.chords() {
            match groups
                .iter_mut()
                .find(|claim| claim.scope == scope && claim.key == key)
            {
                Some(claim) => {
                    // An action bound to one key two times in one scope cannot
                    // happen through `rebind`, but de-duplicating costs one
                    // line and keeps a group's length meaning "how many
                    // actions". Two labels of one action reaching one key —
                    // `'global.quit' = ['1-9', '5']` — is the shape that now
                    // arrives here, and it is not a contest with itself.
                    if !claim.actions.contains(&claimant) {
                        claim.actions.push(claimant.clone());
                    }
                }
                None => groups.push(Claim {
                    scope,
                    key,
                    actions: vec![claimant.clone()],
                }),
            }
        }
    }
    groups
}

/// Check the keymap the user asked for.
///
/// `written` is every action the `[keymap]` table named. It is the only thing
/// that tells a written claim from a default one, which is why the defaults
/// are not an argument: an action is in this list or it is not.
pub(crate) fn check(built: &Keymap, written: &[ActionId]) -> Report {
    let mut report = Report::default();
    let claims = claims(built);

    // Pass one: two actions claiming one key inside a single scope.
    for claim in &claims {
        if claim.actions.len() < 2 {
            continue;
        }
        let mine: Vec<Claimant> = claim
            .actions
            .iter()
            .filter(|claimant| claimant.is_written(written))
            .cloned()
            .collect();

        if mine.len() >= 2 {
            report.errors.push(Problem::Ambiguous {
                scope: claim.scope,
                key: claim.key.label(),
                actions: mine,
            });
            continue;
        }

        // Exactly one written claim: it wins, and every default claim loses.
        // No written claim at all cannot occur — no scope in `DEFAULT` holds
        // one key two times, and `the_defaults_hold_no_duplicate_key` proves
        // it — so the loop body simply does not run.
        if let [winner] = mine.as_slice() {
            for claimant in claim.actions.iter().filter(|a| *a != winner) {
                // Never an alias: every alias claim is written.
                if let Claimant::Action(loser) = claimant {
                    report.displace(claim.scope, claim.key, winner.clone(), *loser);
                }
            }
        }
    }

    // Pass two: the global scope against each pane.
    //
    // Only these four scopes can cross. `Prompt`, `Picker`, `Sets` and
    // `FilterEditor` take every key while they are open, so a key bound in
    // one of them and also globally is the design and not a contest. `Help`
    // binds nothing at all.
    let winner_in = |scope: Scope, key: Chord| -> Option<&Claimant> {
        let claim = claims
            .iter()
            .find(|claim| claim.scope == scope && claim.key == key)?;
        // The same rule pass one applied: a written claim wins, and otherwise
        // the single default claim does.
        claim
            .actions
            .iter()
            .find(|claimant| claimant.is_written(written))
            .or_else(|| claim.actions.first())
    };

    // The unreachable raisings gather by (written, global) instead of going
    // straight into the report: one written line meeting one global claim is
    // one fault however many keys and scopes it spans (#256, #260). A range
    // in a two-scope action used to raise every fault once per key per
    // scope, and a panel that truncates spent its rows repeating one fact.
    let mut unreachable: Vec<(ActionId, Claimant, Vec<Scope>, Vec<Chord>)> = Vec::new();
    for claim in &claims {
        if !matches!(claim.scope, Scope::Explorer | Scope::View | Scope::Filters) {
            continue;
        }
        let Some(global) = winner_in(Scope::Global, claim.key) else {
            continue;
        };
        // Never an alias: an alias's key is in the global scope only.
        let Some(Claimant::Action(pane)) = winner_in(claim.scope, claim.key) else {
            continue;
        };
        let pane = *pane;

        if written.contains(&pane) {
            // The user wrote a pane line that the global scope will always
            // answer first. recon would ignore what the file says.
            match unreachable
                .iter_mut()
                .find(|(written_id, global_claimant, _, _)| {
                    *written_id == pane && *global_claimant == *global
                }) {
                Some((_, _, scopes, keys)) => {
                    scopes.push(claim.scope);
                    keys.push(claim.key);
                }
                None => {
                    unreachable.push((pane, global.clone(), vec![claim.scope], vec![claim.key]));
                }
            }
        } else if global.is_written(written) {
            // The user wrote the global line and got what they asked for.
            // The pane default is what it cost.
            report.displace(claim.scope, claim.key, global.clone(), pane);
        }
        // Neither written: two defaults crossing, which `DEFAULT` does not do
        // and `no_default_key_is_in_both_global_and_a_pane` pins.
    }
    for (written, global, mut scopes, mut keys) in unreachable {
        scopes = in_order(&scopes);
        keys.sort_unstable();
        keys.dedup();
        report.errors.push(Problem::Unreachable {
            scopes,
            keys,
            written,
            global,
        });
    }

    // Pass three (#363): plain characters in the two text-field scopes.
    //
    // `Prompt` and `FilterEditor` take every key while they are open, but a
    // key the map does not claim falls through to the field: plain characters
    // are typed into the pattern. A written binding on a plain character
    // therefore makes that character untypeable, and no other pass sees a
    // contest — the key displaces no default and meets no rival. The claim is
    // the field's; saying so is the whole warning. No eviction: the binding
    // works as written, and unbinding it is the user's choice to make.
    //
    // A written line that restakes a key the action already holds there is
    // exempt. The field gave that key up when the default was built; the
    // line changes nothing to say, the same rule that makes an action
    // replacing its own keys no `Problem`.
    let defaults = Keymap::default();
    for (scope, label, action) in &built.entries {
        if !matches!(scope, Scope::Prompt | Scope::FilterEditor) || !written.contains(action) {
            continue;
        }
        let own: Vec<Chord> = defaults
            .entries
            .iter()
            .filter(|(s, _, a)| s == scope && a == action)
            .flat_map(|(_, own_label, _)| own_label.chords().iter().copied())
            .collect();
        let keys: Vec<String> = label
            .chords()
            .iter()
            .copied()
            .filter(|chord| chord.is_plain_printable() && !own.contains(chord))
            .map(|chord| format!("'{}'", chord.label()))
            .collect();
        if !keys.is_empty() {
            report.warnings.push(Problem::StealsTyping {
                scope: *scope,
                action: *action,
                keys,
            });
        }
    }

    widen_evictions(built, &mut report);
    fill_scopes(&mut report);
    fill_remaining(built, &mut report);
    report
}

/// Gather what each winner took onto one warning, then say what the loser lost
/// altogether.
///
/// Two steps, because the two facts come from different places.
///
/// **What a winner took is gathered from the warnings themselves.** Each
/// raising recorded the one scope where it saw that winner beat that loser,
/// so merging the raisings that share a **winner** and a loser rebuilds
/// exactly the set of scopes that winner took the key in, and the set of keys
/// it took them with.
///
/// Merging on the winner and the loser is what keeps both properties at once.
/// Two raisings of one loss still collapse, by either route — pass two
/// meeting a global line against each pane, or pass one meeting a two-scope
/// action's own groups — so a panel that truncates never spends two rows on
/// one loss. One line taking several keys from one loser collapses the same
/// way (#256): the keys are gathered into the one warning, and the sentence
/// spells a long run as a range. Two *different* lines taking keys from one
/// two-scope action still do not collapse, and neither is credited with the
/// scope the other took — a line names an action, and the action is the
/// winner, so different lines can never share a warning. Merging on the loser
/// alone gave the first properties by giving both warnings the same union,
/// and paid for it with the second.
///
/// **The loser's total loss comes from the evictions**, which is the one place
/// that knows every row that went: `widen_evictions` removes rows that no pass
/// reported, so no warning can know the total on its own.
fn fill_scopes(report: &mut Report) {
    let mut merged: Vec<Problem> = Vec::new();
    for problem in report.warnings.drain(..) {
        let Problem::Displaced {
            taken_in,
            keys,
            winner,
            loser,
            ..
        } = &problem
        else {
            merged.push(problem);
            continue;
        };
        let (keys, winner, loser) = (keys.clone(), winner.clone(), *loser);
        let raised_in = taken_in.clone();

        let same = merged.iter_mut().find(|seen| {
            matches!(
                seen,
                Problem::Displaced { winner: w, loser: l, .. }
                    if *w == winner && *l == loser
            )
        });
        if let Some(Problem::Displaced {
            taken_in,
            keys: seen,
            ..
        }) = same
        {
            for scope in raised_in {
                if !taken_in.contains(&scope) {
                    taken_in.push(scope);
                }
            }
            for key in keys {
                if !seen.contains(&key) {
                    seen.push(key);
                }
            }
        } else {
            merged.push(problem);
        }
    }
    report.warnings = merged;

    let evicted = report.evict.clone();
    for problem in &mut report.warnings {
        let Problem::Displaced {
            taken_in,
            keys,
            loser,
            lost_in,
            ..
        } = problem
        else {
            continue;
        };
        let (lost_keys, lost_by) = (keys.clone(), *loser);
        let lost: Vec<Scope> = evicted
            .iter()
            .filter(|(_, evicted_key, action)| {
                lost_keys.contains(evicted_key) && *action == lost_by
            })
            .map(|(scope, _, _)| *scope)
            .collect();
        // `Report::displace` pushes the eviction and the warning together, so
        // a warning always has at least the row it was raised for. Asserted
        // rather than guarded: a future path that raised one without the other
        // should fail here in a debug build. What protects a release build is
        // the emptiness test in `Display`, which is where the malformed
        // sentence would otherwise be written — a guard at this end could not
        // do it, because skipping the assignment leaves `lost_in` at the very
        // same empty value `Report::displace` built it with.
        debug_assert!(
            !lost.is_empty(),
            "a displaced warning with no eviction behind it: {lost_by:?} lost {lost_keys:?}"
        );
        // Stored in `Scope` order, not only rendered in it. `Problem` derives
        // `PartialEq`, so two reports describing one keymap have to compare
        // equal; leaving the lists in the order the rows happened to go would
        // revive the order bug inside any later dedup, snapshot or cache keyed
        // on that equality. The keys are stored in chord order for the same
        // reason: a merged warning gathered them from raisings that may have
        // come in any order.
        //
        // `Display` keeps its own `in_order` calls regardless, and they are
        // not redundant: they make the comparison set-based for **any**
        // `Problem`, including one built by hand that never passes through
        // here — which is exactly what
        // `equal_scope_sets_in_another_order_are_not_said_twice` constructs.
        let ordered = in_order(taken_in);
        *taken_in = ordered;
        *lost_in = in_order(&lost);
        keys.sort_unstable();
        keys.dedup();
    }
}

/// Take a key from every scope an action holds it in, once it is taken from
/// one of them.
///
/// `hit.next` and `hit.prev` are the only actions with a row in two scopes,
/// and a `[keymap]` line names an action with no scope in it. So "n reaches
/// `hit.next` in the filter pane but not in the file view" is a state the
/// config file has no way to write down — and evicting one scope at a time
/// built exactly that state. `'view.line.end' = ['n']` left `hit.next`
/// holding the filter pane's `n`; `--print-keymap` then printed
/// `'hit.next' = 'n'` with no comment, because `labels_for` deduplicates
/// across scopes, and pasting that line back bound `n` in both scopes again
/// and was refused as ambiguous. The README calls that output ready to copy
/// from, so the map it prints has to be a map a user can write down.
///
/// The eviction is therefore all or nothing. It costs the action a key in a
/// pane that contested nothing, which is a real cost and is not hidden: the
/// warning names what the action still answers to, and `fill_remaining` runs
/// after this, so it counts both scopes.
fn widen_evictions(built: &Keymap, report: &mut Report) {
    // Over a snapshot: a row added here is the widened one, in another scope
    // of the same action for the same key, so one pass reaches every scope.
    for (scope, key, action) in report.evict.clone() {
        for (entry_scope, label, entry_action) in &built.entries {
            if *entry_action != action || *entry_scope == scope {
                continue;
            }
            if label.chords().contains(&key) {
                let row = (*entry_scope, key, action);
                if !report.evict.contains(&row) {
                    report.evict.push(row);
                }
            }
        }
    }
}

/// Say what each displaced action still answers to, once every eviction is
/// known.
///
/// Done in a second pass rather than inline: an action can lose two keys in
/// one file, and a message naming what is left must count both losses.
///
/// Asked of a map with the evictions already applied rather than by filtering
/// the labels of the map without them. The two agreed while a key was a label,
/// and stopped agreeing when it became a concrete key: an action losing one
/// key of a range keeps the rest, which a filter comparing a lost `5` against
/// a held `0-9` would report as having lost nothing at all.
fn fill_remaining(built: &Keymap, report: &mut Report) {
    let mut after = built.clone();
    after.evict(&report.evict);
    for problem in &mut report.warnings {
        let Problem::Displaced {
            loser, remaining, ..
        } = problem
        else {
            continue;
        };
        *remaining = after
            .labels_for(*loser)
            .into_iter()
            .map(str::to_string)
            .collect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keymap::{ActionId, Keymap, Scope};

    /// One `[keymap]` line, as `Keymap::new` takes it.
    fn overlay(pairs: &[(&str, &[&str])]) -> crate::keymap::config::KeymapConfig {
        let mut bindings = std::collections::BTreeMap::new();
        for (action, keys) in pairs {
            bindings.insert(
                (*action).to_string(),
                keys.iter().map(|key| (*key).to_string()).collect(),
            );
        }
        crate::keymap::config::KeymapConfig { bindings }
    }

    /// The actions a `[keymap]` table names, resolved to ids — what `check`
    /// takes as `written`.
    fn written(pairs: &[(&str, &[&str])]) -> Vec<ActionId> {
        pairs
            .iter()
            .map(|(action, _)| crate::keymap::action_named(action).expect("a real action"))
            .collect()
    }

    fn report(pairs: &[(&str, &[&str])]) -> Report {
        let (built, _) = Keymap::new(&overlay(pairs)).expect("valid");
        check(&built, &written(pairs))
    }

    /// A user who has written nothing must be told nothing.
    ///
    /// Load-bearing rather than trivial since `claims` began expanding labels
    /// (the fix wave's item 1): `0-9` is a `DEFAULT` label, and an expansion
    /// that manufactured a collision between it and any other default would
    /// surface here as a report on a config file that does not exist.
    #[test]
    fn the_bare_defaults_say_nothing() {
        let report = check(&Keymap::default(), &[]);
        assert_eq!(report, Report::default(), "a clean config must stay silent");
    }

    #[test]
    fn replacing_an_actions_own_keys_is_not_a_collision() {
        // Pete's case: '=' is free and 'q' is global.quit's own default, so
        // adding '=' beside 'q' takes nothing from anybody.
        let report = report(&[("global.quit", &["q", "="])]);
        assert_eq!(report, Report::default());
    }

    #[test]
    fn unbinding_an_action_is_not_a_warning() {
        let report = report(&[("global.quit", &[])]);
        assert_eq!(report, Report::default(), "an empty list is deliberate");
    }

    #[test]
    fn a_plain_prompt_binding_warns_that_it_cannot_be_typed() {
        // #363: 'k' in the prompt scope displaces no default, so nothing
        // else in the check ever looks at it — yet a pattern field can no
        // longer receive the character.
        let report = report(&[("prompt.history.prev", &["k"])]);
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(report.warnings.len(), 1);
        let text = report.warnings[0].to_string();
        assert!(text.contains("prompt.history.prev"), "{text}");
        assert!(text.contains("'k'"), "{text}");
        assert!(text.contains("prompt"), "{text}");
    }

    #[test]
    fn a_plain_filter_editor_binding_warns_that_it_cannot_be_typed() {
        let report = report(&[("filtereditor.mark.match", &["x"])]);
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(report.warnings.len(), 1);
        let text = report.warnings[0].to_string();
        assert!(text.contains("filtereditor.mark.match"), "{text}");
        assert!(text.contains("'x'"), "{text}");
    }

    #[test]
    fn a_control_binding_in_a_text_scope_says_nothing() {
        // Ctrl keys are dispatched as commands everywhere and are never
        // typed into a field.
        let report = report(&[("prompt.history.prev", &["Ctrl-k"])]);
        assert_eq!(report.warnings, vec![]);
    }

    #[test]
    fn a_named_binding_in_a_text_scope_says_nothing() {
        // 'F9' names no character a field could have received.
        let report = report(&[("prompt.history.prev", &["F9"])]);
        assert_eq!(report.warnings, vec![]);
    }

    #[test]
    fn rewriting_a_default_printable_key_says_nothing() {
        // '+' is filtereditor.mark.match's own default there. Writing it
        // back changes nothing, so there is nothing new to say — the same
        // rule `replacing_an_actions_own_keys_is_not_a_collision` applies.
        let report = report(&[("filtereditor.mark.match", &["+"])]);
        assert_eq!(report.warnings, vec![]);
    }

    #[test]
    fn a_range_of_plain_keys_warns_once_naming_each_key() {
        let report = report(&[("prompt.history.prev", &["a-c"])]);
        assert_eq!(report.warnings.len(), 1);
        let text = report.warnings[0].to_string();
        for key in ["'a'", "'b'", "'c'"] {
            assert!(text.contains(key), "{text}");
        }
    }

    #[test]
    fn two_written_lines_on_one_key_in_one_scope_are_an_error() {
        let report = report(&[("global.quit", &["="]), ("global.reload", &["="])]);

        assert_eq!(report.warnings, vec![]);
        assert_eq!(report.evict, vec![]);
        assert_eq!(
            report.errors,
            vec![Problem::Ambiguous {
                scope: Scope::Global,
                key: "=".to_string(),
                actions: vec![
                    Claimant::Action(ActionId::GlobalQuit),
                    Claimant::Action(ActionId::GlobalReload)
                ],
            }],
            "one layer gives no order, so recon must refuse"
        );
    }

    /// Two function keys are two keys (#251), and a contest on one names it
    /// by its number, not as "any function key" (#257).
    #[test]
    fn a_contest_on_a_function_key_names_that_key() {
        assert_eq!(
            report(&[("global.quit", &["F5"]), ("global.reload", &["F6"])]),
            Report::default(),
            "F5 and F6 are two keys, so nothing is contested"
        );

        let report = report(&[("global.quit", &["F5"]), ("global.reload", &["F5"])]);
        assert_eq!(
            report.errors,
            vec![Problem::Ambiguous {
                scope: Scope::Global,
                key: "F5".to_string(),
                actions: vec![
                    Claimant::Action(ActionId::GlobalQuit),
                    Claimant::Action(ActionId::GlobalReload)
                ],
            }],
        );
        assert!(
            report.errors[0].to_string().contains("'F5'"),
            "the message must name F5: {}",
            report.errors[0]
        );
    }

    #[test]
    fn a_written_line_takes_a_key_from_another_actions_default() {
        // 'o' is global.handoff's only default key. global.quit asks for it,
        // so the hand-off binding is left with nothing at all.
        let report = report(&[("global.quit", &["o"])]);

        assert_eq!(report.errors, vec![]);
        assert_eq!(
            report.warnings,
            vec![Problem::Displaced {
                taken_in: vec![Scope::Global],
                keys: vec![chord("o")],
                winner: Claimant::Action(ActionId::GlobalQuit),
                loser: ActionId::GlobalHandOff,
                remaining: vec![],
                lost_in: vec![Scope::Global],
            }],
            "global.handoff has only 'o', so it is left with no key at all"
        );
        assert_eq!(
            evicted(&report),
            vec![(Scope::Global, "o".to_string(), ActionId::GlobalHandOff)],
            "the default's row must go, or the written line does not win"
        );
    }

    #[test]
    fn a_global_line_over_pane_defaults_warns_once_for_each_pane() {
        // 'j' is explorer.down, view.down and filters.down by default.
        let report = report(&[("global.quit", &["j"])]);

        assert_eq!(report.errors, vec![]);
        assert_eq!(
            report.warnings,
            vec![
                Problem::Displaced {
                    taken_in: vec![Scope::Explorer],
                    keys: vec![chord("j")],
                    winner: Claimant::Action(ActionId::GlobalQuit),
                    loser: ActionId::ExplorerDown,
                    remaining: vec!["Down".to_string()],
                    lost_in: vec![Scope::Explorer],
                },
                Problem::Displaced {
                    taken_in: vec![Scope::View],
                    keys: vec![chord("j")],
                    winner: Claimant::Action(ActionId::GlobalQuit),
                    loser: ActionId::ViewDown,
                    remaining: vec!["Down".to_string()],
                    lost_in: vec![Scope::View],
                },
                Problem::Displaced {
                    taken_in: vec![Scope::Filters],
                    keys: vec![chord("j")],
                    winner: Claimant::Action(ActionId::GlobalQuit),
                    loser: ActionId::FiltersDown,
                    remaining: vec!["Down".to_string()],
                    lost_in: vec![Scope::Filters],
                },
            ],
            "each pane loses 'j' and keeps 'Down'"
        );
        assert_eq!(report.evict.len(), 3);
    }

    #[test]
    fn a_pane_line_under_a_default_global_binding_is_an_error() {
        // 'q' is global.quit's default. explorer.up can never get it.
        let report = report(&[("explorer.up", &["q"])]);

        assert_eq!(report.warnings, vec![]);
        assert_eq!(report.evict, vec![]);
        assert_eq!(
            report.errors,
            vec![Problem::Unreachable {
                scopes: vec![Scope::Explorer],
                keys: vec![chord("q")],
                written: ActionId::ExplorerUp,
                global: Claimant::Action(ActionId::GlobalQuit),
            }]
        );
    }

    #[test]
    fn a_pane_line_under_a_written_global_binding_is_also_an_error() {
        // '=' is bound nowhere by default, so the only two claims on it are
        // the two this config writes.
        let report = report(&[("global.reload", &["="]), ("explorer.up", &["="])]);

        assert_eq!(
            report.errors,
            vec![Problem::Unreachable {
                scopes: vec![Scope::Explorer],
                keys: vec![chord("=")],
                written: ActionId::ExplorerUp,
                global: Claimant::Action(ActionId::GlobalReload),
            }],
            "who holds the global key does not change the verdict"
        );
    }

    #[test]
    fn a_modal_scope_never_crosses_with_global() {
        // 'Ctrl-a' is prompt.start, and the prompt scope is the only scope
        // that binds it. A global line claiming it is not a collision: while
        // a prompt is open it owns the whole keyboard, so the two never meet.
        // (`Enter` would be the wrong key to test with — it is bound in Explorer
        // and Filters as well, so it genuinely does cross.)
        let report = report(&[("global.reload", &["Ctrl-a"])]);
        assert_eq!(report.errors, vec![], "{report:?}");
        assert_eq!(report.warnings, vec![], "{report:?}");
    }

    #[test]
    fn a_pasted_effective_dump_says_nothing() {
        // Every action written explicitly, each with the keys it already has.
        // This is what `--print-keymap` emits, so pasting it back must be a
        // silent no-op or the flag's whole purpose fails.
        let defaults = Keymap::default();
        let pairs: Vec<(String, Vec<String>)> = crate::keymap::every_action()
            .map(|action| {
                (
                    action.name().to_string(),
                    defaults
                        .labels_for(action)
                        .into_iter()
                        .map(str::to_string)
                        .collect(),
                )
            })
            .collect();
        let mut bindings = std::collections::BTreeMap::new();
        for (name, keys) in &pairs {
            bindings.insert(name.clone(), keys.clone());
        }
        let overlay = crate::keymap::config::KeymapConfig { bindings };
        let (built, _) = Keymap::new(&overlay).expect("valid");
        let written: Vec<ActionId> = crate::keymap::every_action().collect();

        let report = check(&built, &written);
        assert_eq!(report, Report::default(), "{report:?}");
    }

    // ---- a key is a key, however it is spelled (fix wave, item 1) --------

    /// The defect the concrete-key grouping exists to remove. `resolve`
    /// expands a label before matching, so the global `0-9` answers `5` and
    /// answers it first; a written `explorer.up = '5'` can never fire. Comparing
    /// label strings saw `'5'` and `'0-9'` as unrelated and let the file
    /// through in silence.
    #[test]
    fn a_pane_line_under_a_default_range_is_an_error() {
        let report = report(&[("explorer.up", &["5"])]);

        assert_eq!(report.warnings, vec![]);
        assert_eq!(report.evict, vec![]);
        assert_eq!(
            report.errors,
            vec![Problem::Unreachable {
                scopes: vec![Scope::Explorer],
                keys: vec![chord("5")],
                written: ActionId::ExplorerUp,
                global: Claimant::Action(ActionId::GlobalFiltersToggle),
            }],
            "'5' and '0-9' are one key however differently they are spelled"
        );
    }

    /// Two written ranges that overlap on one key. The message must name the
    /// key they collide on and not the range either was written as: `1-3`
    /// against `3-5` is a fault about `3`, and telling the user about `1-3`
    /// would name two keys that are not in contest.
    #[test]
    fn two_written_ranges_are_ambiguous_on_the_key_they_share() {
        let report = report(&[("global.quit", &["1-3"]), ("global.reload", &["3-5"])]);

        assert_eq!(
            report.errors,
            vec![Problem::Ambiguous {
                scope: Scope::Global,
                key: "3".to_string(),
                actions: vec![
                    Claimant::Action(ActionId::GlobalQuit),
                    Claimant::Action(ActionId::GlobalReload)
                ],
            }],
            "1 and 2 are quit's alone, 4 and 5 are reload's: only 3 is contested"
        );
    }

    /// `Chord::matches` tests the two modifiers separately from the
    /// expansion, so `Ctrl-q` and `q` are two keys that share a character and
    /// contest nothing. An expansion-based identity would lose that, because
    /// `label::codes` strips the prefix before expanding — which is why
    /// `Chord` carries the flags alongside the key.
    #[test]
    fn a_modified_key_does_not_contest_with_the_plain_one() {
        let report = report(&[("global.quit", &["Ctrl-q"]), ("global.reload", &["q"])]);

        assert_eq!(
            report,
            Report::default(),
            "Ctrl-q and q must not be read as one key: {report:?}"
        );
    }

    /// A written line takes one key of a default range, and the range keeps
    /// the rest. What `global.filters.toggle` still answers to has to be the
    /// nine digits it kept — a message naming `0-9` would tell the user that
    /// `5` still toggles a filter, which is the thing that just stopped being
    /// true.
    #[test]
    fn taking_one_key_of_a_range_leaves_the_rest_of_it() {
        let report = report(&[("global.editor.project", &["5"])]);

        assert_eq!(report.errors, vec![]);
        assert_eq!(
            report.warnings,
            vec![Problem::Displaced {
                taken_in: vec![Scope::Global],
                keys: vec![chord("5")],
                winner: Claimant::Action(ActionId::GlobalEditorProject),
                loser: ActionId::GlobalFiltersToggle,
                remaining: ["0", "1", "2", "3", "4", "6", "7", "8", "9"]
                    .iter()
                    .map(ToString::to_string)
                    .collect(),
                lost_in: vec![Scope::Global],
            }]
        );
        assert_eq!(
            evicted(&report),
            vec![(
                Scope::Global,
                "5".to_string(),
                ActionId::GlobalFiltersToggle
            )],
            "one key of the row goes, not the row"
        );
    }

    /// A loss that spans two scopes reports both facts: where the winner took
    /// the key, and everywhere the loser lost it.
    ///
    /// `hit.next` holds a row in the file view and another in the filter
    /// pane. The file view is where the contest is; the filter pane loses `n`
    /// without ever contesting it, because eviction is all or nothing across
    /// an action's scopes. Naming only the file view left a user unable to
    /// tell why an uncontested filter-pane binding had gone — but crediting
    /// `view.line.end` with both scopes says it took a key in a pane it never
    /// touched, which is the fault the next test pins.
    #[test]
    fn a_two_scope_loss_names_every_scope_it_happened_in() {
        let report = report(&[("view.line.end", &["n"])]);

        assert_eq!(report.errors, vec![]);
        assert_eq!(
            report.warnings,
            vec![Problem::Displaced {
                taken_in: vec![Scope::View],
                keys: vec![chord("n")],
                winner: Claimant::Action(ActionId::ViewLineEnd),
                loser: ActionId::HitNext,
                remaining: vec![],
                lost_in: vec![Scope::View, Scope::Filters],
            }],
            "the winner took it in the view; the loser lost it in both"
        );

        let said = report.warnings[0].to_string();
        assert!(
            said.contains("takes 'n' from 'hit.next' in the view scope"),
            "the winner's own scope, alone: {said}"
        );
        assert!(
            said.contains("'hit.next' loses 'n' in the view and filters scopes"),
            "and everywhere the loser lost it: {said}"
        );
    }

    /// Two lines taking one key from one two-scope action: each names only
    /// the scope it took the key in.
    ///
    /// `fill_scopes` gathered scopes by key and loser alone, so both warnings
    /// were handed the union and each sentence credited its winner with the
    /// scope the *other* line took. The eviction data was right — `hit.next`
    /// really does lose `n` in both — so recon behaved correctly and only the
    /// sentence lied. A user who deleted the `view.line.end` line would expect
    /// `n` back in the filter pane, and it would not come back.
    #[test]
    fn two_winners_on_one_key_each_name_only_their_own_scope() {
        let report = report(&[("view.line.end", &["n"]), ("filters.solo", &["n"])]);

        assert_eq!(report.errors, vec![]);
        assert_eq!(
            report.warnings,
            vec![
                Problem::Displaced {
                    taken_in: vec![Scope::View],
                    keys: vec![chord("n")],
                    winner: Claimant::Action(ActionId::ViewLineEnd),
                    loser: ActionId::HitNext,
                    remaining: vec![],
                    lost_in: vec![Scope::View, Scope::Filters],
                },
                Problem::Displaced {
                    taken_in: vec![Scope::Filters],
                    keys: vec![chord("n")],
                    winner: Claimant::Action(ActionId::FiltersSolo),
                    loser: ActionId::HitNext,
                    remaining: vec![],
                    lost_in: vec![Scope::View, Scope::Filters],
                },
            ],
            "two winners, two warnings, neither crediting the other's scope"
        );

        let view = report.warnings[0].to_string();
        assert!(
            view.contains("'view.line.end' takes 'n' from 'hit.next' in the view scope;"),
            "{view}"
        );
        assert!(
            !view.contains("takes 'n' from 'hit.next' in the view and filters"),
            "view.line.end never took 'n' in the filter pane: {view}"
        );

        let filters = report.warnings[1].to_string();
        assert!(
            filters.contains("'filters.solo' takes 'n' from 'hit.next' in the filters scope;"),
            "{filters}"
        );
        // The total loss is still reported, by both, because both caused part
        // of it and either line is where a reader will be looking.
        for said in [&view, &filters] {
            assert!(
                said.contains("'hit.next' loses 'n' in the view and filters scopes"),
                "{said}"
            );
        }
    }

    /// One loss met in two scopes is one warning, not two — by both of the
    /// routes that reach the collapse.
    ///
    /// A panel that truncates must not spend two rows on one loss, so the
    /// merge matters; and it is reached by two different pieces of code, each
    /// of which must be guarded.
    ///
    /// **Pass two** meets a global line against each pane separately, so
    /// `'global.quit' = 'n'` raises `hit.next` once in the file view and again
    /// in the filter pane. **Pass one** gets there another way: `'hit.next' =
    /// 'N'` puts one winner and one loser in the View group and again in the
    /// Filters group. Both describe a single loss — same key, same winner,
    /// same loser — and merge into one warning carrying both scopes.
    ///
    /// The two-scope test above reaches neither: it raises only one warning to
    /// begin with.
    #[test]
    fn one_loss_met_in_two_scopes_is_one_warning() {
        // Named rather than shadowing the `report` helper, since this test
        // builds two reports.
        let displaced = |report: &Report, against: ActionId| -> Vec<Problem> {
            report
                .warnings
                .iter()
                .filter(|problem| {
                    matches!(problem, Problem::Displaced { loser, .. } if *loser == against)
                })
                .cloned()
                .collect()
        };

        // Pass two's route.
        let global = report(&[("global.quit", &["n"])]);
        assert_eq!(
            displaced(&global, ActionId::HitNext),
            vec![Problem::Displaced {
                taken_in: vec![Scope::View, Scope::Filters],
                keys: vec![chord("n")],
                winner: Claimant::Action(ActionId::GlobalQuit),
                loser: ActionId::HitNext,
                remaining: vec![],
                lost_in: vec![Scope::View, Scope::Filters],
            }],
            "one loss, one warning, naming both scopes: {:?}",
            global.warnings
        );

        // The explorer's `n` is a different action losing its own key, so it
        // stays a warning in its own right — collapsing must not swallow it.
        assert!(
            !displaced(&global, ActionId::ExplorerHitNext).is_empty(),
            "explorer.hit.next lost 'n' too and must still be reported: {:?}",
            global.warnings
        );

        // Pass one's route, which is different code reaching the same merge.
        let pane = report(&[("hit.next", &["N"])]);
        assert_eq!(
            displaced(&pane, ActionId::HitPrev),
            vec![Problem::Displaced {
                taken_in: vec![Scope::View, Scope::Filters],
                keys: vec![chord("N")],
                winner: Claimant::Action(ActionId::HitNext),
                loser: ActionId::HitPrev,
                remaining: vec![],
                lost_in: vec![Scope::View, Scope::Filters],
            }],
            "pass one reaches the collapse too: {:?}",
            pane.warnings
        );
        assert_eq!(
            pane.evict.len(),
            2,
            "the row goes from both scopes, though one warning says so: {:?}",
            pane.evict
        );
    }

    /// One loss, provoked three ways, said the same way each time.
    ///
    /// `hit.next` loses `n` in both scopes under every one of these, but the
    /// order the rows were evicted in differed: `'filters.solo' = 'n'` took
    /// the filter pane first and the file view second, and the sentence said
    /// "the filters and view scopes" while the other two said "the view and
    /// filters scopes". Same loss, same set, different words — the order rows
    /// happened to go in is not information about the keymap.
    #[test]
    fn the_sentence_does_not_depend_on_the_order_rows_were_evicted_in() {
        let sentences = |report: &Report| -> Vec<String> {
            report
                .warnings
                .iter()
                .filter(|problem| {
                    matches!(problem, Problem::Displaced { loser, .. } if *loser == ActionId::HitNext)
                })
                .map(ToString::to_string)
                .collect()
        };

        let filters = report(&[("filters.solo", &["n"])]);
        let view = report(&[("view.line.end", &["n"])]);
        let both = report(&[("view.line.end", &["n"]), ("filters.solo", &["n"])]);

        for report in [&filters, &view, &both] {
            let said = sentences(report);
            assert!(!said.is_empty(), "hit.next must be reported: {report:?}");
            for sentence in said {
                assert!(
                    sentence.contains("loses 'n' in the view and filters scopes"),
                    "one canonical order, whichever line provoked it: {sentence}"
                );
                assert!(
                    !sentence.contains("filters and view"),
                    "the eviction order leaked into the sentence: {sentence}"
                );
            }
        }
    }

    /// The same scopes in another order are one fact, not two.
    ///
    /// The second clause exists to add what the first did not say. Comparing
    /// the two lists as `Vec`s rather than as sets made that depend on their
    /// order, which is safe only while `evict` is built in one particular way:
    /// anything that later sorted it — a canonical scope order for
    /// `--print-keymap`, say — would produce a set-equal, order-different pair
    /// and the clause would print as a restatement of the one before it.
    #[test]
    fn equal_scope_sets_in_another_order_are_not_said_twice() {
        let problem = Problem::Displaced {
            taken_in: vec![Scope::View, Scope::Filters],
            keys: vec![chord("n")],
            winner: Claimant::Action(ActionId::ViewLineEnd),
            loser: ActionId::HitNext,
            remaining: vec![],
            lost_in: vec![Scope::Filters, Scope::View],
        };

        let said = problem.to_string();
        assert!(
            !said.contains("loses 'n'"),
            "the same set reordered is not a second fact: {said}"
        );
        assert!(
            said.contains("takes 'n' from 'hit.next' in the view and filters scopes"),
            "and the one clause it does print is canonical: {said}"
        );
    }

    /// A warning with no scopes on its loser says nothing about them.
    ///
    /// The state is unreachable — `Report::displace` gives every warning its
    /// eviction — and the `debug_assert!` in `fill_scopes` records that. This
    /// pins what a **release** build does if the fact ever stops being true.
    /// The guard must be in `Display`, not beside the assignment: skipping the
    /// assignment leaves `lost_in` at the same empty value `displace` built
    /// it with, so the malformed sentence would print anyway.
    #[test]
    fn an_empty_lost_in_prints_no_second_clause() {
        let problem = Problem::Displaced {
            taken_in: vec![Scope::View],
            keys: vec![chord("n")],
            winner: Claimant::Action(ActionId::ViewLineEnd),
            loser: ActionId::HitNext,
            remaining: vec![],
            lost_in: vec![],
        };

        let said = problem.to_string();
        assert!(
            !said.contains("loses 'n'"),
            "there is nothing to say about scopes that are not there: {said}"
        );
        assert!(
            !said.contains("in the  scopes"),
            "the doubled space is the malformed render this guards: {said}"
        );
        assert!(
            said.contains("'view.line.end' takes 'n' from 'hit.next' in the view scope."),
            "and the clause it can say is unharmed: {said}"
        );
    }

    /// The scope lists are stored in `Scope` order, not the order the rows
    /// happened to be evicted in.
    ///
    /// `in_order` runs inside `fmt`, so printing has been canonical since the
    /// order first leaked into a sentence — but the stored lists were left as
    /// they were built, and `Problem` derives `PartialEq`. Two reports
    /// describing one keymap would compare unequal, which is invisible today
    /// and would revive the order bug inside any later dedup, snapshot or
    /// cache keyed on that equality.
    ///
    /// `'filters.solo' = 'n'` is the case that shows it: pass one evicts the
    /// filter pane, and `widen_evictions` adds the file view afterwards, so
    /// the list is built in the opposite order to the one `Scope` defines.
    #[test]
    fn the_stored_scope_lists_are_canonical() {
        let report = report(&[("filters.solo", &["n"])]);

        let Some(Problem::Displaced {
            taken_in, lost_in, ..
        }) = report.warnings().iter().find(|problem| {
            matches!(problem, Problem::Displaced { loser, .. } if *loser == ActionId::HitNext)
        }) else {
            panic!("hit.next must be reported: {report:?}");
        };

        assert_eq!(
            *taken_in,
            vec![Scope::Filters],
            "filters.solo took the key in the filter pane alone"
        );
        assert_eq!(
            *lost_in,
            vec![Scope::View, Scope::Filters],
            "stored in Scope order, not the order the rows were evicted in"
        );
    }

    /// The first clause guards its scope list exactly as the second does.
    ///
    /// `taken_in` is unreachable-empty by construction, the same as `lost_in`,
    /// and is protected in a release build only here. Without the guard it
    /// renders `takes 'n' from 'hit.next' in the  scopes` — the identical
    /// doubled-space render that was removed from the second clause, left in
    /// place on the first only because nobody looked at the adjacent line.
    #[test]
    fn an_empty_taken_in_prints_no_scope_phrase() {
        let problem = Problem::Displaced {
            taken_in: vec![],
            keys: vec![chord("n")],
            winner: Claimant::Action(ActionId::ViewLineEnd),
            loser: ActionId::HitNext,
            remaining: vec![],
            lost_in: vec![Scope::View, Scope::Filters],
        };

        let said = problem.to_string();
        assert!(
            !said.contains("in the  "),
            "the doubled space is the malformed render this guards: {said}"
        );
        assert!(
            said.starts_with("'view.line.end' takes 'n' from 'hit.next';"),
            "the clause drops its scope phrase and stays a sentence: {said}"
        );
        assert!(
            said.contains("'hit.next' loses 'n' in the view and filters scopes"),
            "and what is known is still said: {said}"
        );
    }

    /// The rows a report evicts, each key spelled as a label, so a test can
    /// compare them with what a user would write.
    fn evicted(report: &Report) -> Vec<(Scope, String, ActionId)> {
        report
            .evict
            .iter()
            .map(|(scope, key, action)| (*scope, key.label(), *action))
            .collect()
    }

    /// One chord from its label, the way a `Problem` literal spells the keys
    /// it carries. The label must name exactly one key; a range label would
    /// make the test claim one key while meaning several.
    fn chord(label: &str) -> Chord {
        let chords = super::super::label::chords(label);
        assert_eq!(chords.len(), 1, "{label:?} must name one key");
        chords[0]
    }

    /// An impossible range over a two-scope action said once, not once per
    /// key per scope (#260).
    ///
    /// `hit.next` holds a row in the file view and another in the filter pane,
    /// so `'hit.next' = '1-3'` met the global `0-9` six times — three keys,
    /// two scopes, each fault stated twice. Warnings already collapse this
    /// shape; errors did not.
    #[test]
    fn an_impossible_range_over_two_scopes_reports_each_fault_once() {
        let report = report(&[("hit.next", &["1-3"])]);

        assert_eq!(
            report.errors.len(),
            1,
            "six raisings of one fault must be one error: {report:?}"
        );
        let said = report.errors[0].to_string();
        assert!(said.contains("'1' to '3'"), "the run as a range: {said}");
        assert!(
            said.contains("view and filters"),
            "both scopes the fault spans, in Scope order: {said}"
        );
    }

    /// Nine keys of one shape — one written line against one global claim —
    /// are one message (#256), however many keys the range holds.
    #[test]
    fn nine_impossible_keys_of_one_shape_are_one_error() {
        let report = report(&[("hit.next", &["1-9"])]);

        assert_eq!(
            report.errors.len(),
            1,
            "one line, one thief, said eighteen times: {report:?}"
        );
        let said = report.errors[0].to_string();
        assert!(said.contains("'1' to '9'"), "{said}");
    }

    /// A written range taking nine keys from one default action is one panel
    /// warning, not nine (#256): a panel that truncates must not spend nine
    /// rows on one fact.
    #[test]
    fn nine_displacements_of_one_winner_and_loser_are_one_warning() {
        let report = report(&[("global.editor.project", &["1-9"])]);

        assert_eq!(
            report.warnings.len(),
            1,
            "nine warnings saying one thing: {report:?}"
        );
        let said = report.warnings[0].to_string();
        assert!(
            said.contains("takes '1' to '9' from 'global.filters.toggle'"),
            "the nine keys as one range: {said}"
        );
        assert_eq!(report.evict.len(), 9, "every key still goes");
    }

    /// No two distinct chords render the same label.
    ///
    /// This is what makes every message round-trip: a key a warning or an
    /// eviction names re-spells to the chord it was raised from, and two
    /// chords sharing a label could not be told apart in a sentence about
    /// either.
    ///
    /// The property holds by an argument that lives in `keymap/label.rs` and is easy to
    /// lose, which is why it is pinned here, beside the code that relies on it.
    ///
    /// Three collisions exist inside `Chord::label`. One is closed by a
    /// carve-out, not by luck: `Char(' ')` renders `"space"` whatever its
    /// prefix, and a prefixed label would reach that arm two ways — `Ctrl- -!`
    /// through the range arm, and `Ctrl- ` through the single character arm.
    /// `label::chords` refuses `Char(' ')` to any prefixed label, and the
    /// corpus below carries those two labels so the carve-out stays pinned.
    ///
    /// The other two are unconstructible: `Ctrl-space` is unreadable,
    /// because `"space"` is matched as a whole word before any prefix is
    /// stripped; and a chord with both modifiers cannot be built, because
    /// `label::split_prefix` reads at most one prefix.
    ///
    /// Each chord also reads back as itself, so a label rendered for a
    /// message or for `Keymap::evict` names the key it was rendered from. That
    /// includes function keys: each one keeps its number and renders as
    /// `F5`, not as "any function key" (#251, #257).
    #[test]
    fn a_chord_renders_to_a_label_no_other_chord_shares() {
        // The whole built-in table, plus every other shape the grammar reads.
        let mut labels: Vec<String> = crate::keymap::DEFAULT
            .iter()
            .map(|(_, label, _)| (*label).to_string())
            .collect();
        for extra in [
            "q",
            "Q",
            "Ctrl-q",
            "Alt-q",
            "space",
            "Shift-Tab",
            "BackTab",
            "Ctrl-BackTab",
            "Alt-BackTab",
            "Enter",
            "Ctrl-Enter",
            "Alt-Enter",
            "F1",
            "F12",
            "Ctrl-F1",
            "Alt-F5",
            "1-9",
            "a-f",
            "*-/",
            "5-<",
            // The bare range that must keep its space. The two prefixed
            // spellings that would break injectivity are not here:
            // `label::chords` refuses them outright, so they expand to no
            // chords at all and this loop would never compare them. They are
            // in the `unreadable` list below, which is the assertion that
            // bites if either ever parses again.
            " -!",
        ] {
            labels.push(extra.to_string());
        }

        let mut chords: Vec<Chord> = labels
            .iter()
            .flat_map(|label| super::super::label::chords(label))
            .collect();
        chords.sort_unstable();
        chords.dedup();

        // Named rather than counted: a count tells you injectivity broke, and
        // the two chords tell you what to do about it — which is the whole
        // value of the test on the day it fails.
        let mut seen: Vec<(String, Chord)> = Vec::new();
        for chord in &chords {
            let label = chord.label();
            assert!(
                !seen.iter().any(|(taken, _)| *taken == label),
                "two distinct chords render {label:?}: {:?} and {chord:?} — \
                 a message naming one would name the other, and the two \
                 could not be told apart",
                seen.iter()
                    .find(|(taken, _)| *taken == label)
                    .map(|(_, other)| *other),
            );
            assert_eq!(
                super::super::label::chords(&label),
                vec![*chord],
                "{label:?} does not read back as the chord it was rendered from"
            );
            seen.push((label, *chord));
        }

        // The spellings the argument above turns on being unreadable. If any
        // of these ever parses, `Char(' ')` or `Named(\"BackTab\")` gains a
        // prefix it cannot render, and the collision becomes reachable.
        // `Ctrl- -!` and `Ctrl- ` reach `Char(' ')` through a prefix — the
        // range arm and the single character arm — and each rendered as the
        // plain space chord until they were refused by name.
        for unreadable in [
            "Ctrl-space",
            "Alt-space",
            "Ctrl-Shift-Tab",
            "Ctrl- -!",
            "Alt- -!",
            "Ctrl- ",
        ] {
            assert!(
                super::super::label::chords(unreadable).is_empty(),
                "{unreadable} must stay unreadable"
            );
        }
    }

    /// Three written lines on one key name all three.
    ///
    /// The README promises that one run tells you everything to correct, and
    /// an error naming two of three claimants breaks that promise: the user
    /// corrects the file, runs recon again and is told about the third. It
    /// matters more after the grouping became concrete, since one range can
    /// now put several written lines in one group.
    #[test]
    fn three_written_lines_on_one_key_name_every_one_of_them() {
        let report = report(&[
            ("global.quit", &["="]),
            ("global.reload", &["="]),
            ("global.peek", &["="]),
        ]);

        assert_eq!(report.errors.len(), 1, "{report:?}");
        let Problem::Ambiguous {
            scope,
            key,
            actions,
        } = &report.errors[0]
        else {
            panic!("a contested key is Ambiguous: {report:?}");
        };
        assert_eq!(*scope, Scope::Global);
        assert_eq!(key, "=");
        assert_eq!(actions.len(), 3, "{actions:?}");
        for claimant in [
            ActionId::GlobalQuit,
            ActionId::GlobalReload,
            ActionId::GlobalPeek,
        ] {
            assert!(actions.contains(&Claimant::Action(claimant)), "{actions:?}");
        }

        // The message is what a user actually sees, so it has to name them
        // all as well.
        let said = report.errors[0].to_string();
        for name in ["global.quit", "global.reload", "global.peek"] {
            assert!(said.contains(name), "{name} is missing from: {said}");
        }
    }
}
