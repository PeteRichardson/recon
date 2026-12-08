//! The tour file format and its loader (#671), the tours this build ships
//! (#674), and the sample file a tour carries (#674).
//!
//! A tour is one TOML file: `[demo]` for the tour, `[demo.file]` for its
//! own sample data, and `[[demo.acts]]` for the acts. The loader parses it
//! into a [`Tour`] and validates every step at load time, in the error
//! shape the keymap loader uses: an unknown name stops the tour before the
//! first act, and names the tour, the act, and the step.
//!
//! The built-in tours are compiled into the binary with `include_str!`, so
//! `recon --demo <name>` and `recon --list-demos` read no file on the
//! reader's machine. [`Demo`] is a tour whose sample file has been written
//! to a temporary directory, ready for the app to open. The three tours
//! this build ships live in `tours/` (#675).
//!
//! Design: `docs/specs/2026-12-07-guided-tours-design.md`, "A step is a
//! command, not a key", "Interactive acts: the reader types" and "A tour is
//! self-contained".

use std::collections::BTreeMap;
use std::fmt::{self, Write as _};
use std::path::PathBuf;
use std::sync::LazyLock;

use crate::commands::Argument;
use crate::filter::Sense;
use crate::keymap::ActionId;

/// One tour file, parsed and validated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tour {
    pub(crate) name: String,
    pub(crate) title: String,
    pub(crate) summary: String,
    /// The tour's own sample file, materialised to a temporary directory
    /// when the tour starts.
    pub(crate) file: TourFile,
    pub(crate) acts: Vec<Act>,
}

/// The tour's own sample data: a name for the file and its text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TourFile {
    pub(crate) path: String,
    pub(crate) text: String,
}

/// One act: a caption, and the steps the player runs before it freezes.
///
/// An act with an `ask` is one the reader types (#685): the player stands
/// at the act and waits, the reader's keys go to the normal dispatch, and
/// the act is done when every `expect` entry's effect holds. The steps
/// are the skip key's fallback — one key runs them for the reader — so an
/// asking act carries them too.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Act {
    pub(crate) caption: String,
    pub(crate) steps: Vec<String>,
    /// What the reader is told to type, in place of the frozen caption
    /// while the act waits (#685).
    pub(crate) ask: Option<String>,
    /// The commands whose effect must hold before the act is done (#685):
    /// state, not keystrokes. At v1 only a filter command's effect is
    /// verifiable, and the loader refuses an `expect` naming anything else.
    pub(crate) expect: Vec<String>,
    /// The act's key sequence as display text (#683): what the reader
    /// would type to do the act themselves, keys and typed text side by
    /// side — `f x /healthz <Enter>`. The frozen status line previews the
    /// next act with it.
    pub(crate) keys: Option<String>,
}

/// Why a tour file was refused.
#[derive(Debug)]
pub enum TourError {
    /// Not valid TOML, or a shape the schema does not define: an unknown
    /// key, a missing table or field.
    Parse { source: toml::de::Error },
    /// Parsed, but a step or a caption is wrong. Every fault is listed,
    /// not just the first, so one run is enough to correct the file — the
    /// keymap loader's `Inconsistent`, for a tour.
    Invalid { tour: String, problems: Vec<String> },
}

impl fmt::Display for TourError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Parse { source } => write!(f, "invalid tour file\n{source}"),
            // Each fault on its own line, for the reason `Inconsistent`
            // renders multi-line: a list jammed after a colon is
            // unreadable, and this is deliberately a list.
            Self::Invalid { tour, problems } => {
                writeln!(f, "tour {tour:?} cannot be used as written:")?;
                for problem in problems {
                    writeln!(f, "  {problem}")?;
                }
                write!(f, "Correct the tour file and run the tour again.")
            }
        }
    }
}

impl std::error::Error for TourError {}

/// Parse and validate a tour file. Validation refuses, before the first
/// act runs: a step that is not a command, an argument on something that
/// takes none, an argument of the wrong shape, and a caption two acts
/// share.
///
/// The file is text, not a path: built-in tours carry their text inside
/// the binary with `include_str!`, so the reader's machine reads no file
/// at all.
pub fn parse(text: &str) -> Result<Tour, TourError> {
    let raw: RawTour = toml::from_str(text).map_err(|source| TourError::Parse { source })?;
    let demo = raw.demo;

    let mut problems = Vec::new();
    if demo.acts.is_empty() {
        problems.push("the tour has no acts".to_string());
    }
    for (index, act) in demo.acts.iter().enumerate() {
        for step in &act.steps {
            if let Some(problem) = step_problem(index + 1, step) {
                problems.push(problem);
            }
        }
        for expect in &act.expect {
            if let Some(problem) = expect_problem(index + 1, expect) {
                problems.push(problem);
            }
        }
        // The asking act needs both halves (#685): `expect` without `ask`
        // would wait with nothing telling the reader what to type, and
        // `ask` without `expect` would wait for nothing.
        if act.expect.is_empty() && act.ask.is_some() {
            problems.push(format!(
                "act {}, ask needs an expect: an act the reader types must name what completes it",
                index + 1
            ));
        }
        if act.ask.is_none() && !act.expect.is_empty() {
            problems.push(format!(
                "act {}, expect needs an ask: an act that waits for the reader must have words to show them",
                index + 1
            ));
        }
        // And the skip key runs the act's own steps for the reader, so an
        // asking act needs steps to fall back to (#685).
        if act.ask.is_some() && act.steps.is_empty() {
            problems.push(format!(
                "act {}, ask needs steps: the skip key runs the act's own steps for the reader",
                index + 1
            ));
        }
        if let Some(problem) = act
            .keys
            .as_deref()
            .and_then(|keys| keys_problem(index + 1, keys))
        {
            problems.push(problem);
        }
    }
    let mut seen: BTreeMap<&str, usize> = BTreeMap::new();
    for (index, act) in demo.acts.iter().enumerate() {
        if let Some(first) = seen.insert(&act.caption, index + 1) {
            problems.push(format!(
                "act {}, caption {:?} repeats act {first}",
                index + 1,
                act.caption
            ));
        }
    }
    if !problems.is_empty() {
        return Err(TourError::Invalid {
            tour: demo.name,
            problems,
        });
    }

    Ok(Tour {
        name: demo.name,
        title: demo.title,
        summary: demo.summary,
        file: TourFile {
            path: demo.file.path,
            text: demo.file.text,
        },
        acts: demo
            .acts
            .into_iter()
            .map(|act| Act {
                caption: act.caption,
                steps: act.steps,
                keys: act.keys,
                ask: act.ask,
                expect: act.expect,
            })
            .collect(),
    })
}

/// Why step `step`, in act `act` (1-based), is refused: the message names
/// the act and the step, and the caller adds the tour's name. `None` when
/// the step is a command the player can run.
fn step_problem(act: usize, step: &str) -> Option<String> {
    let (name, argument) = step
        .split_once(char::is_whitespace)
        .map_or((step, ""), |(name, rest)| (name, rest.trim()));
    let Some(command) = crate::commands::find(crate::commands::catalog(), name) else {
        let mut problem = format!("act {act}, step {step:?} is not a command");
        let known = known_step_names();
        let near = crate::config::nearest(name, &known);
        if !near.is_empty() {
            problem.push_str("; did you mean ");
            let quoted: Vec<String> = near.iter().map(|name| format!("{name:?}")).collect();
            let _ = write!(problem, "{}?", quoted.join(" or "));
        }
        return Some(problem);
    };
    // The three add-a-filter actions take their pattern as the step's
    // text: the player commits the prompt's value directly, it never
    // synthesises keystrokes (#672). A step without the pattern would run
    // the action the way its key does and open the prompt mid-run, which
    // a step must not do, so it is refused here.
    if filter_sense(command.action()).is_some() {
        return if argument.is_empty() {
            Some(format!(
                "act {act}, step {step:?}: {name} takes a filter pattern"
            ))
        } else {
            None
        };
    }
    // `global.search <pattern>` takes its pattern as the step's text too
    // (#675): the player commits the search directly, the way a filter step
    // commits a filter, instead of the action's key opening the `/` prompt
    // mid-run. A step without the pattern would open that prompt, which a
    // step must not do, so it is refused here.
    if command.action() == Some(ActionId::GlobalSearch) {
        return if argument.is_empty() {
            Some(format!(
                "act {act}, step {step:?}: {name} takes a search pattern"
            ))
        } else {
            None
        };
    }
    // A tour runs on the reader's machine, and a step that acts on it there
    // is refused before the first act (#674).
    if let Some(problem) = hand_off_problem(act, step, command) {
        return Some(problem);
    }
    if command.argument == Argument::None {
        if argument.is_empty() {
            return None;
        }
        return Some(format!(
            "act {act}, step {step:?}: {name} takes no argument"
        ));
    }
    if argument.is_empty() {
        return Some(format!(
            "act {act}, step {step:?}: {name} takes an argument"
        ));
    }
    if command.argument == Argument::Number && argument.parse::<usize>().is_err() {
        return Some(format!(
            "act {act}, step {step:?}: {name} needs a line number, not {argument:?}"
        ));
    }
    None
}

/// Why `expect`, in act `act` (1-based), is refused, and `None` when the
/// player can verify the effect it names (#685). Every fault names the act
/// and the entry, in the loader's error shape.
///
/// At v1 an `expect` may name only one of the three add-a-filter actions:
/// its effect — an enabled scratch filter of the sense with the pattern —
/// is state the player can check after any of the reader's keys. A command
/// whose effect no check names would leave the act waiting forever, so it
/// is refused here, before the first act, rather than discovered at the
/// act.
fn expect_problem(act: usize, expect: &str) -> Option<String> {
    let (name, argument) = expect
        .split_once(char::is_whitespace)
        .map_or((expect, ""), |(name, rest)| (name, rest.trim()));
    let Some(command) = crate::commands::find(crate::commands::catalog(), name) else {
        let mut problem = format!("act {act}, expect {expect:?} is not a command");
        let known = known_step_names();
        let near = crate::config::nearest(name, &known);
        if !near.is_empty() {
            problem.push_str("; did you mean ");
            let quoted: Vec<String> = near.iter().map(|name| format!("{name:?}")).collect();
            let _ = write!(problem, "{}?", quoted.join(" or "));
        }
        return Some(problem);
    };
    if filter_sense(command.action()).is_none() {
        return Some(format!(
            "act {act}, expect {expect:?}: only a filter command can be expected — filters.include, filters.exclude or filters.context"
        ));
    }
    if argument.is_empty() {
        return Some(format!(
            "act {act}, expect {expect:?}: {name} takes a filter pattern"
        ));
    }
    None
}

/// The sense of the filter a command adds, when it is one of the three
/// add-a-filter actions — `filters.include`, `filters.exclude`,
/// `filters.context` — and `None` for every other command, including one
/// no key runs. The loader and the player (#672) both ask it, so a new
/// filter sense is added in one place: their steps must not disagree about
/// which ones commit a pattern.
pub(crate) fn filter_sense(action: Option<ActionId>) -> Option<Sense> {
    Some(match action? {
        ActionId::FiltersInclude => Sense::Include,
        ActionId::FiltersExclude => Sense::Exclude,
        ActionId::FiltersContext => Sense::Context,
        _ => return None,
    })
}

/// The actions a tour must not run (#674), each of them a step that would
/// act outside the tour's own session: the reader's editor, another app,
/// their clipboard, or a file that grows while they read it. The design's
/// "Demo mode is a mode of the app, not a second app" — a tour must not open
/// an editor or write to the clipboard on the reader's machine.
///
/// `--emit` and `--batch` need no row here: neither is a command the palette
/// can run, and `Config::check_demo` refuses both beside `--demo`. The
/// session's own emit is off with them, and `global.demo.quit` ends it
/// emitting nothing (#673).
const HANDED_OFF: &[ActionId] = &[
    ActionId::GlobalEditorProject,
    ActionId::GlobalHandOff,
    ActionId::GlobalYank,
    ActionId::GlobalFollow,
];

/// Why `command` is refused as a step of a tour, and `None` when it is one
/// a tour may run.
fn hand_off_problem(act: usize, step: &str, command: &crate::commands::Command) -> Option<String> {
    let action = command
        .action()
        .filter(|action| HANDED_OFF.contains(action))?;
    Some(format!(
        "act {act}, step {step:?}: a tour does not run {}, which acts on the machine the reader is on",
        action.name()
    ))
}

/// Every name a step may carry: the palette's commands, by each of their
/// names — the short names (`goto`, `include`) and the keymap action names
/// (`global.toggle.hide`, `filters.include`), one namespace (ADR 0011).
fn known_step_names() -> Vec<String> {
    crate::commands::catalog()
        .iter()
        .flat_map(|command| command.names.iter().map(ToString::to_string))
        .collect()
}

//===================================================================================
// The tours this build ships (#674)

/// Every tour file compiled into this binary, in the order `--list-demos`
/// lists them.
///
/// Each entry is one tour file, read with `include_str!`, so a tour travels
/// in the binary: no path to install, no config to read, no network. The
/// file's own `[demo] name` is the name `--demo` asks for.
///
/// The first three tours are #675, ported from the sample tapes in
/// `docs/book/tapes/`.
const BUILTIN: &[&str] = &[
    include_str!("../tours/filter-stack.toml"),
    include_str!("../tours/hide-mode.toml"),
    include_str!("../tours/search-promote.toml"),
];

/// Every tour this build ships, in the order `--list-demos` lists them.
///
/// # Panics
///
/// A built-in file that will not parse. That is a fault in this build and
/// not in the reader's data, so it fails as loudly as a fault here can; the
/// alternative is a `--list-demos` that silently drops a tour. A tour file
/// added to [`BUILTIN`] is checked by `demo_every_builtin_tour_loads`, so
/// this cannot reach a commit that passes the tests.
pub(crate) fn builtin_tours() -> &'static [Tour] {
    static TOURS: LazyLock<Vec<Tour>> = LazyLock::new(|| {
        BUILTIN
            .iter()
            .map(|text| parse(text).expect("a built-in tour must load"))
            .collect()
    });
    &TOURS
}

/// The tour named `name`, or `None` when this build ships no such tour.
pub(crate) fn builtin_named(name: &str) -> Option<Tour> {
    builtin_tours()
        .iter()
        .find(|tour| tour.name == name)
        .cloned()
}

/// What `--list-demos` prints (#674): each tour's name with its title and
/// summary under it, and one line when the build ships no tour at all.
///
/// The names are aligned, which is the one thing a list of names read down
/// a column needs; the text after them is not, and wrapping it to the
/// terminal's width would put the summary in a place no `--list-demos` can
/// see the width of.
pub(crate) fn print_list() -> String {
    let tours = builtin_tours();
    let Some(longest) = tours.iter().map(|tour| tour.name.len()).max() else {
        return "This build ships no tours.\n".to_string();
    };
    let mut out = String::new();
    for tour in tours {
        let _ = writeln!(
            out,
            "{:<width$}  {}",
            tour.name,
            tour.title,
            width = longest + 2
        );
        let _ = writeln!(out, "{:width$}  {}", "", tour.summary, width = longest + 2);
    }
    out
}

//===================================================================================
// A tour ready to run (#674)

/// A tour whose own sample file has been written to a temporary directory,
/// ready for the app to open.
///
/// The design's "A tour is self-contained": the `[demo.file]` text is
/// materialised when the tour starts, so the tour runs on its own data and
/// never on a file of the reader's.
pub struct Demo {
    /// The tour the reader asked for.
    pub tour: Tour,
    /// Where its sample file is. The app opens this.
    pub file: PathBuf,
    /// The directory `file` is in, and the only thing a session removes
    /// when it ends.
    pub dir: PathBuf,
}

/// Which call to [`Demo::start`] this is in this process. Two tours in one
/// process must not share the directory one of them removes when its session
/// ends.
static STARTED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

impl Demo {
    /// Write the tour's sample file to a directory of its own under the
    /// system's temporary directory, and hand back the pair.
    ///
    /// # Errors
    ///
    /// The directory could not be made, or the file not written. The session
    /// has not started, so this reaches a screen the reader can read.
    pub fn start(tour: Tour) -> color_eyre::Result<Demo> {
        // The number is for two tours started in one process, which is what
        // the test harness does: without it they would share a directory, and
        // the first one to finish would remove the file the second is reading.
        let nth = STARTED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "recon-demo-{}-{nth}-{}",
            std::process::id(),
            safe_name(&tour.name)
        ));
        std::fs::create_dir_all(&dir)?;
        // The name is the tour's own, and a tour file is written by someone
        // authoring a tour, not by the reader — but the path is joined here,
        // so `path = "../.zshrc"` in a tour file stops being a path out of
        // the directory this function made.
        let file = dir.join(safe_name(&tour.file.path));
        std::fs::write(&file, tour.file.text.as_bytes())?;
        Ok(Demo { tour, file, dir })
    }
}

/// Remove a tour's temporary directory, when the session that made it ends.
///
/// Every failure ignored: a directory left behind in the temporary directory
/// is not worth a second error on the way out, and the session is already
/// ending.
pub fn remove_demo_dir(dir: &std::path::Path) {
    let _ = std::fs::remove_dir_all(dir);
}

/// `text` as a single path component that keeps its extension: every
/// character that is not a letter, a digit, `-`, `_` or `.` becomes `-`. The
/// dot stays so a tour's `api.log` is still a log the file view can name a
/// grammar for; a name of nothing but dots, or one that starts with two of
/// them, would be the directory itself or a way out of it, so those become
/// `demo`.
fn safe_name(text: &str) -> String {
    let safe: String = text
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '-'
            }
        })
        .collect();
    if safe.is_empty() || safe.starts_with("..") || safe.trim_matches('.').is_empty() {
        "demo".to_string()
    } else {
        safe
    }
}

//===================================================================================

/// The file's shape, exactly as the schema defines it. Unknown keys are
/// refused, as `config.rs` refuses them: a typo in a tour the reader runs
/// should say so, not be ignored.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct RawTour {
    demo: RawDemo,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct RawDemo {
    name: String,
    title: String,
    summary: String,
    file: RawFile,
    acts: Vec<RawAct>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFile {
    path: String,
    text: String,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct RawAct {
    caption: String,
    steps: Vec<String>,
    #[serde(default)]
    keys: Option<String>,
    /// What the reader is told to type, while the act waits (#685).
    #[serde(default)]
    ask: Option<String>,
    /// The commands whose effect must hold before the act is done (#685).
    #[serde(default)]
    expect: Vec<String>,
}

/// Why the act's `keys` is refused, and `None` when it reads (#683).
///
/// `keys` is display text: key sequence and typed text side by side, the
/// way the tape captions wrote them. The check is on the tokens that claim
/// to be keys — a single character, or a `<Name>` — and each must name a
/// key the default keymap binds, so a tour cannot preview a key the build
/// does not answer. Longer tokens are text the reader types (`/healthz`,
/// `ERROR`): a pattern is not a key, and the grammar cannot tell a typed
/// word from a typo, so they pass through untouched.
fn keys_problem(act: usize, keys: &str) -> Option<String> {
    if keys.trim().is_empty() {
        return Some(format!("act {act}, keys is empty"));
    }
    let bound = default_bound_chords();
    for token in keys.split_whitespace() {
        let spelled = token
            .strip_prefix('<')
            .and_then(|rest| rest.strip_suffix('>'));
        let claims_to_be_a_key = token.chars().count() == 1 || spelled.is_some();
        if !claims_to_be_a_key {
            continue;
        }
        let Some(label) = crate::keymap::label::Label::parse(spelled.unwrap_or(token)) else {
            return Some(format!(
                "act {act}, keys {token:?} is not a key the grammar can read"
            ));
        };
        if !label.chords().iter().any(|chord| bound.contains(chord)) {
            return Some(format!(
                "act {act}, keys {token:?} names a key nothing binds by default"
            ));
        }
    }
    None
}

/// Every concrete key the default keymap binds, across every action — the
/// set a tour's `keys` tokens are checked against (#683). The default table,
/// not the reader's: a tour shows what recon does out of the box, and a
/// `[keymap]` rebind on the machine cannot re-script what a caption promises.
fn default_bound_chords() -> Vec<crate::keymap::label::Chord> {
    let keymap = crate::keymap::Keymap::default();
    crate::keymap::every_action()
        .flat_map(|action| keymap.labels_for(action))
        .filter_map(crate::keymap::label::Label::parse)
        .flat_map(|label| label.chords().to_vec())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{TourError, parse};

    /// The design's example tour, verbatim: every step in it must load.
    fn demo_filter_stack() -> &'static str {
        r#"
[demo]
name    = "filter-stack"
title   = "The filter stack"
summary = "Exclude the noise, include what matters, toggle a row."

[demo.file]
path = "api.log"
text = """
09:00:14 INFO  http GET /healthz 200 1ms
09:01:05 ERROR cache get order:7968 timed out after 500ms
"""

[[demo.acts]]
caption = "Open the log."
steps = ["global.focus.view"]

[[demo.acts]]
caption = "Exclude the health checks."
steps = ["filters.exclude /healthz"]

[[demo.acts]]
caption = "Include the errors; the rest dims."
steps = ["filters.include ERROR"]

[[demo.acts]]
caption = "Hide the dimmed lines. The gutter keeps the real numbers."
steps = ["global.toggle.hide"]
"#
    }

    fn demo_tour(step: &str) -> String {
        format!(
            r#"
[demo]
name = "one-step"
title = "One step"
summary = "A tour with a single step."

[demo.file]
path = "api.log"
text = "09:00:14 INFO  http GET /healthz 200 1ms"

[[demo.acts]]
caption = "Run the step."
steps = ["{step}"]
"#
        )
    }

    #[test]
    fn demo_the_designs_example_tour_loads() {
        let tour = parse(demo_filter_stack()).expect("the design's tour must load");
        assert_eq!(tour.name, "filter-stack");
        assert_eq!(tour.title, "The filter stack");
        assert_eq!(tour.file.path, "api.log");
        assert_eq!(tour.acts.len(), 4);
        assert_eq!(tour.acts[1].steps, ["filters.exclude /healthz"]);
    }

    /// `global.search <pattern>` commits the search the way the design's
    /// "a step is a command, not a key" fixes: the prompt's value directly,
    /// never a synthesised `/` (#675).
    #[test]
    fn demo_a_search_step_loads_with_its_pattern() {
        parse(&demo_tour("global.search timed out")).expect("the search step must load");
    }

    #[test]
    fn demo_a_search_step_without_a_pattern_fails() {
        let err = parse(&demo_tour("global.search")).expect_err("must refuse");
        assert!(
            err.to_string().contains("search pattern"),
            "names what is missing: {err}"
        );
    }

    /// `keys` is the act's key sequence as display text: keys and typed
    /// text side by side (`f x /healthz <Enter>`). Every single-character
    /// and `<Name>` token must name a key the default keymap binds; longer
    /// tokens are text the reader types, and are not checked (#683).
    #[test]
    fn demo_an_act_with_keys_loads() {
        let mut text = demo_tour("global.focus.view");
        text = text.replace(
            "caption = \"Run the step.\"",
            "caption = \"Run the step.\"\nkeys = \"t\"",
        );
        parse(&text).expect("the keys field must load");
    }

    #[test]
    fn demo_keys_mix_keys_and_typed_text() {
        let mut text = demo_tour("filters.exclude /healthz");
        text = text.replace(
            "caption = \"Run the step.\"",
            "caption = \"Run the step.\"\nkeys = \"f x /healthz <Enter>\"",
        );
        let tour = parse(&text).expect("the mixed keys must load");
        assert_eq!(
            tour.acts[0].keys.as_deref(),
            Some("f x /healthz <Enter>"),
            "the keys travel with the act"
        );
    }

    #[test]
    fn demo_empty_keys_fail_naming_the_act() {
        let mut text = demo_tour("global.focus.view");
        text = text.replace(
            "caption = \"Run the step.\"",
            "caption = \"Run the step.\"\nkeys = \"  \"",
        );
        let err = parse(&text).expect_err("must refuse");
        let message = err.to_string();
        assert!(message.contains("act 1"), "names the act: {message}");
        assert!(message.contains("keys"), "names the field: {message}");
    }

    #[test]
    fn demo_a_key_token_that_names_no_key_fails() {
        let mut text = demo_tour("global.focus.view");
        text = text.replace(
            "caption = \"Run the step.\"",
            "caption = \"Run the step.\"\nkeys = \"<NoSuchKey>\"",
        );
        let err = parse(&text).expect_err("must refuse");
        let message = err.to_string();
        assert!(
            message.contains("<NoSuchKey>"),
            "names the token: {message}"
        );
    }

    // ---- acts the reader types (#685) ---------------------------------------

    /// An act the reader types: `ask` gives the words, `expect` the state
    /// that completes it, and `steps` the fallback the skip key runs.
    #[test]
    fn demo_an_interactive_act_loads() {
        let mut text = demo_tour("filters.exclude /healthz");
        text = text.replace(
            "caption = \"Run the step.\"",
            "caption = \"Run the step.\"\nask = \"Type f x, then /healthz, then Enter.\"\nexpect = [\"filters.exclude /healthz\"]",
        );
        let tour = parse(&text).expect("the interactive act must load");
        assert_eq!(
            tour.acts[0].ask.as_deref(),
            Some("Type f x, then /healthz, then Enter.")
        );
        assert_eq!(tour.acts[0].expect, ["filters.exclude /healthz"]);
    }

    /// `expect` without `ask`: the act would wait with nothing on the
    /// screen telling the reader what to type.
    #[test]
    fn demo_an_expect_without_an_ask_fails() {
        let mut text = demo_tour("filters.exclude /healthz");
        text = text.replace(
            "caption = \"Run the step.\"",
            "caption = \"Run the step.\"\nexpect = [\"filters.exclude /healthz\"]",
        );
        let err = parse(&text).expect_err("must refuse");
        let message = err.to_string();
        assert!(message.contains("act 1"), "names the act: {message}");
        assert!(message.contains("ask"), "names the field: {message}");
    }

    /// `ask` without `expect`: an act that asks must say what completes it,
    /// or the reader has no way to finish it but the skip key.
    #[test]
    fn demo_an_ask_without_an_expect_fails() {
        let mut text = demo_tour("filters.exclude /healthz");
        text = text.replace(
            "caption = \"Run the step.\"",
            "caption = \"Run the step.\"\nask = \"Type f x, then /healthz, then Enter.\"",
        );
        let err = parse(&text).expect_err("must refuse");
        let message = err.to_string();
        assert!(message.contains("act 1"), "names the act: {message}");
        assert!(message.contains("expect"), "names the field: {message}");
    }

    /// An interactive act needs steps: the skip key runs the act's own
    /// steps for the reader, and there would be nothing to run.
    #[test]
    fn demo_an_ask_with_no_steps_fails() {
        let toml_text = r#"
[demo]
name = "no-steps"
title = "No steps"
summary = "An asking act with nothing to fall back to."

[demo.file]
path = "api.log"
text = "09:00:14 INFO  http GET /healthz 200 1ms"

[[demo.acts]]
caption = "Ask with nothing behind it."
ask = "Type f x, then /healthz, then Enter."
expect = ["filters.exclude /healthz"]
steps = []
"#;
        let err = parse(toml_text).expect_err("must refuse");
        let message = err.to_string();
        assert!(message.contains("act 1"), "names the act: {message}");
        assert!(message.contains("steps"), "names the field: {message}");
    }

    #[test]
    fn demo_an_expect_that_is_not_a_command_fails() {
        let mut text = demo_tour("filters.exclude /healthz");
        text = text.replace(
            "caption = \"Run the step.\"",
            "caption = \"Run the step.\"\nask = \"Type f x, then /healthz, then Enter.\"\nexpect = [\"filters.excludee /healthz\"]",
        );
        let err = parse(&text).expect_err("must refuse");
        let message = err.to_string();
        assert!(
            message.contains("filters.excludee /healthz"),
            "names the entry: {message}"
        );
    }

    /// `expect` verifies state, and only a filter command's state is
    /// verifiable at v1: an `expect` naming anything else is refused
    /// before the first act rather than waiting to be found unholdable.
    #[test]
    fn demo_an_expect_that_cannot_be_verified_fails() {
        let mut text = demo_tour("global.toggle.hide");
        text = text.replace(
            "caption = \"Run the step.\"",
            "caption = \"Run the step.\"\nask = \"Press u.\"\nexpect = [\"global.toggle.hide\"]",
        );
        let err = parse(&text).expect_err("must refuse");
        let message = err.to_string();
        assert!(
            message.contains("filter command"),
            "says what may be expected: {message}"
        );
    }

    #[test]
    fn demo_an_expect_without_a_pattern_fails() {
        let mut text = demo_tour("filters.exclude /healthz");
        text = text.replace(
            "caption = \"Run the step.\"",
            "caption = \"Run the step.\"\nask = \"Type f x, then /healthz, then Enter.\"\nexpect = [\"filters.exclude\"]",
        );
        let err = parse(&text).expect_err("must refuse");
        let message = err.to_string();
        assert!(
            message.contains("filter pattern"),
            "names what is missing: {message}"
        );
    }

    #[test]
    fn demo_argument_commands_load() {
        for step in [
            "goto 120",
            "include ERROR",
            "exclude /healthz",
            "global.filters.toggle 2",
        ] {
            parse(&demo_tour(step)).unwrap_or_else(|err| panic!("{step:?} must load: {err}"));
        }
    }

    #[test]
    fn demo_an_unknown_step_name_fails_naming_tour_act_and_step() {
        let err = parse(&demo_tour("filters.excludee ERROR")).expect_err("must refuse");
        let message = err.to_string();
        assert!(message.contains("one-step"), "names the tour: {message}");
        assert!(message.contains("act 1"), "names the act: {message}");
        assert!(
            message.contains("filters.excludee ERROR"),
            "names the step: {message}"
        );
    }

    #[test]
    fn demo_a_filter_step_without_a_pattern_fails() {
        let err = parse(&demo_tour("filters.include")).expect_err("must refuse");
        let message = err.to_string();
        assert!(
            message.contains("filter pattern"),
            "names what is missing: {message}"
        );
    }

    /// A tour whose acts list is empty, which `acts = []` makes valid TOML.
    #[test]
    fn demo_a_tour_with_no_acts_fails() {
        let toml_text = r#"
[demo]
name = "empty"
title = "Empty"
summary = "A tour with no acts."
acts = []

[demo.file]
path = "api.log"
text = "09:00:14 INFO  http GET /healthz 200 1ms"
"#;
        let err = parse(toml_text).expect_err("must refuse");
        assert!(err.to_string().contains("no acts"), "{err}");
    }

    #[test]
    fn demo_an_argument_on_an_action_that_takes_none_fails() {
        let err = parse(&demo_tour("global.toggle.hide ERROR")).expect_err("must refuse");
        assert!(
            err.to_string().contains("global.toggle.hide"),
            "names the action: {err}"
        );
    }

    #[test]
    fn demo_a_missing_demo_table_fails() {
        let err = parse("[other]\nname = \"x\"\n").expect_err("must refuse");
        assert!(
            matches!(err, TourError::Parse { .. }),
            "a structural fault is a parse error: {err:?}"
        );
    }

    #[test]
    fn demo_duplicate_act_captions_fail() {
        let toml_text = r#"
[demo]
name = "twice"
title = "Twice"
summary = "The same caption twice."

[demo.file]
path = "api.log"
text = "09:00:14 INFO  http GET /healthz 200 1ms"

[[demo.acts]]
caption = "Open the log."
steps = ["global.focus.view"]

[[demo.acts]]
caption = "Open the log."
steps = ["global.toggle.hide"]
"#;
        let err = parse(toml_text).expect_err("must refuse");
        let message = err.to_string();
        assert!(
            message.contains("Open the log."),
            "names the caption: {message}"
        );
    }

    // ---- what this build ships (#674) ---------------------------------------

    /// Every tour in [`BUILTIN`] loads. A built-in file that does not would
    /// make `builtin_tours` panic on the first `--list-demos`, so the fault
    /// belongs here, where it names the file.
    #[test]
    fn demo_every_builtin_tour_loads() {
        for tour in super::builtin_tours() {
            assert!(
                !tour.acts.is_empty(),
                "{name} has no acts",
                name = tour.name
            );
            assert!(
                !tour.file.text.is_empty(),
                "{} carries no sample data",
                tour.name
            );
        }
    }

    /// The three tours #675 authors ship by name, each loadable with acts
    /// and sample data of its own.
    #[test]
    fn demo_the_build_ships_the_first_three_tours() {
        for name in ["filter-stack", "hide-mode", "search-promote"] {
            let tour = super::builtin_named(name).unwrap_or_else(|| panic!("{name} must ship"));
            assert!(!tour.acts.is_empty(), "{name} has no acts");
            assert!(!tour.file.text.is_empty(), "{name} carries no sample data");
        }
    }

    /// A name this build ships no tour for finds none, and the message the
    /// start builds from it says so.
    #[test]
    fn demo_an_unknown_name_finds_no_tour() {
        assert!(super::builtin_named("no-such-tour").is_none());
        let err = crate::config::ConfigError::UnknownTour {
            name: "no-such-tour".to_string(),
            known: vec!["filter-stack".to_string()],
        };
        let message = err.to_string();
        assert!(message.contains("no-such-tour"), "{message}");
        assert!(
            message.contains("no tours") || message.contains("filter-stack"),
            "{message}"
        );
    }

    /// `--list-demos` names every tour the build ships.
    #[test]
    fn demo_the_list_names_every_tour_the_build_ships() {
        let listing = super::print_list();
        for name in ["filter-stack", "hide-mode", "search-promote"] {
            assert!(listing.contains(name), "the list lacks {name}: {listing}");
        }
    }

    // ---- a tour's own sample file (#674) ------------------------------------

    #[test]
    fn demo_the_sample_file_is_written_to_a_directory_of_its_own() {
        let tour = parse(demo_filter_stack()).expect("the design's tour must load");
        let demo = super::Demo::start(tour).expect("the temporary directory must be writable");
        assert_eq!(
            demo.file.file_name().and_then(std::ffi::OsStr::to_str),
            Some("api.log")
        );
        assert_eq!(
            demo.dir,
            demo.file.parent().expect("a file has a directory")
        );
        let written = std::fs::read_to_string(&demo.file).expect("the sample file must be there");
        assert!(written.contains("/healthz"), "{written}");
        super::remove_demo_dir(&demo.dir);
        assert!(!demo.dir.exists(), "the session's directory goes with it");
    }

    /// A tour file is authored, not typed by the reader, but its `path` is
    /// joined to the directory [`super::Demo::start`] makes: a name that
    /// could escape it becomes a plain file name inside it.
    #[test]
    fn demo_a_sample_file_name_cannot_leave_its_directory() {
        let text = demo_filter_stack().replace("path = \"api.log\"", "path = \"../../etc/passwd\"");
        let tour = parse(&text).expect("the tour must load");
        let demo = super::Demo::start(tour).expect("the temporary directory must be writable");
        assert_eq!(demo.file.parent(), Some(demo.dir.as_path()));
        super::remove_demo_dir(&demo.dir);
    }

    // ---- what a tour does not run (#674) ------------------------------------

    /// A step that would act on the reader's own machine is refused before
    /// the first act, in the loader's own shape: the tour, the act and the
    /// step named.
    #[test]
    fn demo_a_step_that_leaves_the_tour_fails() {
        for step in [
            "global.editor.project",
            "global.handoff",
            "global.yank",
            "global.follow",
        ] {
            let err = parse(&demo_tour(step)).expect_err("must refuse");
            let message = err.to_string();
            assert!(message.contains(step), "{step}: {message}");
            assert!(message.contains("act 1"), "{step}: {message}");
        }
    }
}
