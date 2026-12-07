//! The replay engine, driven headlessly (#672).
//!
//! The harness runs a tour act by act with no terminal, and each test
//! asserts the app state at an act boundary — filters enabled, hide mode,
//! cursor line — so the first tours are tested without a screen, as the
//! design's testing notes ask.

use super::*;
use crate::tours;
use std::time::Duration;

/// The design's example tour, verbatim: four acts, one step each, ending
/// in hide mode. The file's first `ERROR` line is source line 1; line 0
/// is the `/healthz` row act 2 excludes.
fn design_tour() -> &'static str {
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
09:01:05 ERROR http GET /orders/1674 504 502ms
09:01:12 DEBUG worker pool size=5 idle=4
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

/// A tour whose first step is a pattern the file view refuses, and whose
/// second step would have run: a refusal must stop the act where it stands.
fn refused_step_tour() -> &'static str {
    r#"
[demo]
name    = "refused"
title   = "A refused step"
summary = "A step whose pattern cannot compile."

[demo.file]
path = "api.log"
text = """
09:00:14 INFO  http GET /healthz 200 1ms
09:01:05 ERROR cache get order:7968 timed out after 500ms
"""

[[demo.acts]]
caption = "One step refused, one that would run."
steps = ["filters.include [", "filters.include ERROR"]
"#
}

/// A tour whose acts carry two steps each: enough for a run to be caught
/// mid-act and skipped.
fn two_step_tour() -> &'static str {
    r#"
[demo]
name    = "two-step"
title   = "Two steps an act"
summary = "An act with more than one step in it."

[demo.file]
path = "api.log"
text = """
09:00:14 INFO  http GET /healthz 200 1ms
09:01:05 ERROR cache get order:7968 timed out after 500ms
"""

[[demo.acts]]
caption = "Two filters in one act."
steps = ["filters.exclude /healthz", "filters.include ERROR"]
"#
}

/// A tour running headlessly: the app is built over the tour's own sample
/// file, and the acts are driven through the same tick the render loop
/// uses, with the pause taken out.
struct TourRun {
    app: App<'static>,
}

impl TourRun {
    /// Parse `text`, write the tour's sample file as a fixture, open the
    /// app on it, and start the tour.
    fn start(name: &str, text: &str) -> TourRun {
        let tour = tours::parse(text).expect("the test tour must load");
        let file = fixture_path(name, &tour.file.text);
        let mut app = App::new(&Startup::from(Config {
            path: Some(file.display().to_string()),
            ..Config::default()
        }));
        app.start_demo(tour);
        // The harness reads at the pace of its assertions, not the reader's.
        app.demo_mut().expect("a demo").pause = Duration::ZERO;
        TourRun { app }
    }

    fn demo(&self) -> &crate::app::demo::Player {
        self.app.demo().expect("a demo")
    }

    /// Run the act the tour stands in to its boundary: begin it, then tick
    /// until no step is due, which is when the act's last step has run.
    fn run_act(&mut self) {
        self.app.demo_mut().expect("a demo").begin();
        while self.app.demo_tick() {}
        assert!(self.demo().act_done(), "the act freezes at its boundary");
    }

    /// Step to the next act, frozen before its first step.
    fn next_act(&mut self) {
        assert!(self.app.demo_mut().expect("a demo").next_act());
    }
}

/// How many of the scratch set's filters are on.
fn filters_on(app: &App) -> usize {
    app.filters
        .filters_in(0)
        .filter(|(_, filter)| filter.enabled)
        .count()
}

/// The acceptance (#672): the design's four-act tour reaches the state
/// the tape of the same script shows — two filters on, hide mode on,
/// cursor on the first match — asserted at every act boundary, not only
/// at the end.
#[test]
fn the_tour_reaches_the_state_the_tape_shows() {
    let mut run = TourRun::start("demo_replay_acceptance", design_tour());
    assert_eq!(run.demo().act_count(), 4);

    // Act 1: the file view takes the focus.
    run.run_act();
    assert_eq!(run.app.focus, Focus::View);
    run.next_act();

    // Act 2: the health checks leave the view; the cursor lands on the
    // first line that stays.
    run.run_act();
    assert_eq!(filters_on(&run.app), 1);
    run.next_act();

    // Act 3: the errors are included; the DEBUG line dims.
    run.run_act();
    assert_eq!(filters_on(&run.app), 2);
    run.next_act();

    // Act 4: hide mode — only the matches stay, and the cursor is on the
    // first of them.
    run.run_act();
    assert_eq!(run.app.document.mode(), Mode::FilteredOnly);
    assert_eq!(view_lines(&run.app).len(), 2);
    assert_eq!(cursor_source(&run.app), 1);
}

/// A started tour stands frozen before its first act: no step has run,
/// and nothing is due until the act is begun.
#[test]
fn a_started_tour_freezes_before_its_first_act() {
    let mut run = TourRun::start("demo_freeze", two_step_tour());
    assert_eq!(run.demo().act_index(), 0);
    assert!(!run.demo().is_running());
    assert!(!run.app.demo_tick(), "a frozen tour runs nothing");
    assert_eq!(filters_on(&run.app), 0);
}

/// A key during a run skips to the end of the act (#672): the dispatch
/// takes the key, the act's rest runs at once, and the tour freezes at
/// the boundary.
#[test]
fn a_key_during_a_run_skips_to_the_end_of_the_act() {
    let mut run = TourRun::start("demo_skip", two_step_tour());
    {
        let player = run.app.demo_mut().expect("a demo");
        player.pause = Duration::from_secs(60);
        player.begin();
    }
    assert!(!run.app.demo_tick(), "the pause has not elapsed");
    assert_eq!(filters_on(&run.app), 0);

    // A key arrives mid-run: it does its skip, and does nothing else.
    key(&mut run.app, KeyCode::Char('x'));
    assert_eq!(filters_on(&run.app), 2, "the act's rest ran at once");
    assert!(!run.demo().is_running(), "the tour freezes at the boundary");
    assert!(run.demo().act_done());
}

/// A refused step stops the act (review of #678): its error reaches the
/// status row as the palette shows one, and the steps after it do not run
/// on top of the state the refusal left broken.
#[test]
fn a_refused_step_stops_the_act() {
    let mut run = TourRun::start("demo_refused_step", refused_step_tour());
    run.run_act();
    assert_eq!(filters_on(&run.app), 0, "the step after ran anyway");
    assert!(run.demo().act_done(), "the act halts at its boundary");
    let status = status_line(&mut run.app);
    assert!(
        status.contains(INVALID_PATTERN),
        "the refusal is reported: {status}"
    );
}

/// The tour's clock runs only in a plain running session (review of
/// #678): not while `q` finishes the work `--emit` needs, and not behind
/// the warnings panel.
#[test]
fn the_clock_stops_while_a_modal_owns_the_screen() {
    let mut run = TourRun::start("demo_clock", two_step_tour());
    run.app.demo_mut().expect("a demo").begin();

    run.app.state = AppState::Finishing;
    assert!(!run.app.demo_tick(), "a step ran while q was finishing");

    run.app.state = AppState::Running;
    run.app.warnings_open = true;
    assert!(!run.app.demo_tick(), "a step ran behind the warnings panel");

    run.app.warnings_open = false;
    assert!(run.app.demo_tick(), "the clock runs again");
}

/// Steps run one at a time as their pause elapses: a tick after the
/// pause runs exactly one step, and the act is still mid-run.
#[test]
fn steps_run_one_at_a_time_as_their_pause_elapses() {
    let mut run = TourRun::start("demo_paced", two_step_tour());
    {
        let player = run.app.demo_mut().expect("a demo");
        player.pause = Duration::from_millis(1);
        player.begin();
    }
    for _ in 0..1_000 {
        if run.app.demo_tick() {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(filters_on(&run.app), 1, "the first step ran");
    assert!(!run.demo().act_done(), "the act is still mid-run");
}
