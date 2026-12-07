//! The tour file format and its loader (#671).
//!
//! A tour is one TOML file: `[demo]` for the tour, `[demo.file]` for its
//! own sample data, and `[[demo.acts]]` for the acts. The loader parses it
//! into a [`Tour`] and validates every step at load time, in the error
//! shape the keymap loader uses: an unknown name stops the tour before the
//! first act, and names the tour, the act, and the step.
//!
//! Design: `docs/specs/2026-12-07-guided-tours-design.md`, "A step is a
//! command, not a key".

use std::collections::BTreeMap;
use std::fmt::{self, Write as _};

use crate::commands::Argument;
use crate::filter::Sense;
use crate::keymap::ActionId;

/// One tour file, parsed and validated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Tour {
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
pub(crate) struct TourFile {
    pub(crate) path: String,
    pub(crate) text: String,
}

/// One act: a caption, and the steps the player runs before it freezes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Act {
    pub(crate) caption: String,
    pub(crate) steps: Vec<String>,
}

/// Why a tour file was refused.
#[derive(Debug)]
pub(crate) enum TourError {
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
pub(crate) fn parse(text: &str) -> Result<Tour, TourError> {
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

/// Every name a step may carry: the palette's commands, by each of their
/// names — the short names (`goto`, `include`) and the keymap action names
/// (`global.toggle.hide`, `filters.include`), one namespace (ADR 0011).
fn known_step_names() -> Vec<String> {
    crate::commands::catalog()
        .iter()
        .flat_map(|command| command.names.iter().map(ToString::to_string))
        .collect()
}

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
}
