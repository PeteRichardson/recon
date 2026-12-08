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

/// A tour whose act searches for a pattern with its text, and promotes it:
/// the search step commits the search the way a filter step commits a
/// filter, and `p` turns it into a numbered include filter (#675).
fn search_step_tour() -> &'static str {
    r#"
[demo]
name    = "search-step"
title   = "A search step"
summary = "A tour that searches with a step's text."

[demo.file]
path = "api.log"
text = """
09:01:05 ERROR cache get order:7968 timed out after 500ms
09:01:12 DEBUG worker pool size=5 idle=4
09:07:32 ERROR cache get order:7002 timed out after 500ms
"""

[[demo.acts]]
caption = "Search, and promote."
steps = ["global.search timed out", "global.search.promote"]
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
        TourRun::start_tour(name, tour)
    }

    /// A tour already parsed — the built-in ones (#675) — run the same way.
    fn start_tour(name: &str, tour: tours::Tour) -> TourRun {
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

/// `global.search <pattern>` commits the search directly (#675): the cursor
/// lands on the first hit with nothing else changed, and the step after it
/// promotes the search into filter 01.
#[test]
fn a_search_step_commits_the_search_and_promotes_it() {
    let mut run = TourRun::start("demo_search_step", search_step_tour());
    {
        let player = run.app.demo_mut().expect("a demo");
        player.pause = Duration::from_millis(1);
        player.begin();
    }
    // One step at a time: after the search, the cursor is on the first hit
    // and no filter exists yet.
    for _ in 0..1_000 {
        if run.app.demo_tick() {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(
        run.app.document.mode(),
        Mode::Dimmed,
        "a search changes no line"
    );
    assert_eq!(cursor_source(&run.app), 0, "the cursor is on the first hit");
    assert_eq!(filters_on(&run.app), 0, "a search is not a filter");

    // Back to the harness's pace for the act runner.
    run.app.demo_mut().expect("a demo").pause = Duration::ZERO;
    run.run_act();
    assert_eq!(
        filters_on(&run.app),
        1,
        "p promoted the search into filter 01"
    );
}

// ---- the three tours the build ships (#675) ---------------------------------

// Every act of every tour the build ships has a state assertion here, as
// the acceptance asks: each act runs to its boundary and the app state is
// checked there, on `Config::default()` — no recon config on the machine.

/// The filter-stack tour: the explorer hidden, the focus taken, two
/// excludes, two includes, a row toggled and untoggled, and `!` off and
/// back on, each act asserted at its boundary.
#[test]
fn the_filter_stack_tour_reaches_the_state_each_act_shows() {
    let tour = tours::builtin_named("filter-stack").expect("the build ships it");
    let mut run = TourRun::start_tour("demo_filter_stack_tour", tour);
    assert_eq!(run.demo().act_count(), 9);

    // Act 1: the temp directory's folder list is off the screen.
    run.run_act();
    assert!(
        !run.app.panes.is_shown(Focus::Explorer),
        "the explorer is still showing"
    );
    run.next_act();

    // Act 2: the file view takes the focus.
    run.run_act();
    assert_eq!(run.app.focus, Focus::View);
    run.next_act();

    // Act 3: the act the reader types (#685) — the health checks leave
    // the view when the exclude it expects holds, through the reader's
    // own keys: `f` takes the pane's focus, `x` opens the exclude prompt,
    // and Enter commits the pattern.
    key(&mut run.app, KeyCode::Char('f'));
    key(&mut run.app, KeyCode::Char('x'));
    typed(&mut run.app, "/healthz");
    key(&mut run.app, KeyCode::Enter);
    assert!(run.demo().act_done(), "the act completes when expect holds");
    assert_eq!(filters_on(&run.app), 1);
    run.next_act();

    // Act 4: the DEBUG lines leave too.
    run.run_act();
    assert_eq!(filters_on(&run.app), 2);
    run.next_act();

    // Act 5: ERROR is included, and the rest dims.
    run.run_act();
    assert_eq!(filters_on(&run.app), 3);
    assert_eq!(run.app.document.mode(), Mode::Dimmed);
    run.next_act();

    // Act 6: WARN joins in its own color — and the cursor is not on the
    // WARN line, whose selection would hide the color the act teaches
    // (#682).
    run.run_act();
    assert_eq!(filters_on(&run.app), 4);
    assert_ne!(
        cursor_source(&run.app),
        5,
        "the cursor sits on the WARN line, hiding its color"
    );
    run.next_act();

    // Act 7: the filter pane shows the stack.
    run.run_act();
    assert_eq!(run.app.focus, Focus::Filters);
    run.next_act();

    // Act 8: the first row toggled off and on — the stack stands as it was.
    run.run_act();
    assert_eq!(filters_on(&run.app), 4);
    run.next_act();

    // Act 9: ! off, all at once, and ! again puts them back.
    run.run_act();
    assert_eq!(filters_on(&run.app), 4, "! put the stack back");
}

/// The hide-mode tour: hide mode on, the bottom reached, two steps up over
/// a gap of hidden lines, the file back on the same line, and the walk on.
/// The sample file's own line numbers are the ones the gutter must keep:
/// the ERROR lines are source lines 2, 3, 6 and 7.
#[test]
fn the_hide_mode_tour_reaches_the_state_each_act_shows() {
    let tour = tours::builtin_named("hide-mode").expect("the build ships it");
    let mut run = TourRun::start_tour("demo_hide_mode_tour", tour);
    assert_eq!(run.demo().act_count(), 8);

    // Act 1: the temp directory's folder list is off the screen.
    run.run_act();
    assert!(
        !run.app.panes.is_shown(Focus::Explorer),
        "the explorer is still showing"
    );
    run.next_act();

    // Act 2: the file view takes the focus.
    run.run_act();
    assert_eq!(run.app.focus, Focus::View);
    run.next_act();

    // Act 3: the triage filters — ERROR in, the noise out.
    run.run_act();
    assert_eq!(filters_on(&run.app), 2);
    assert_eq!(run.app.document.mode(), Mode::Dimmed);
    run.next_act();

    // Act 4: hide mode — only the four ERROR lines stay.
    run.run_act();
    assert_eq!(run.app.document.mode(), Mode::FilteredOnly);
    assert_eq!(view_lines(&run.app).len(), 4);
    run.next_act();

    // Act 5: the bottom, on the last visible line — source line 7.
    run.run_act();
    assert_eq!(cursor_source(&run.app), 7);
    run.next_act();

    // Act 6: two steps up over the gaps: visible lines 7, 6, 3 — the jump
    // from 6 to 3 is the gap the gutter's numbers show.
    run.run_act();
    assert_eq!(cursor_source(&run.app), 3);
    run.next_act();

    // Act 7: the file comes back, on the same source line.
    run.run_act();
    assert_eq!(run.app.document.mode(), Mode::Dimmed);
    assert_eq!(cursor_source(&run.app), 3);
    run.next_act();

    // Act 8: four steps down on the whole file — source line 7.
    run.run_act();
    assert_eq!(cursor_source(&run.app), 7);
}

/// The search-promote tour: the search commits, `n` and `N` step between
/// the three hits, `p` promotes the search into filter 01, and hide mode
/// leaves the three timeouts.
#[test]
fn the_search_promote_tour_reaches_the_state_each_act_shows() {
    let tour = tours::builtin_named("search-promote").expect("the build ships it");
    let mut run = TourRun::start_tour("demo_search_promote_tour", tour);
    assert_eq!(run.demo().act_count(), 7);

    // Act 1: the temp directory's folder list is off the screen.
    run.run_act();
    assert!(
        !run.app.panes.is_shown(Focus::Explorer),
        "the explorer is still showing"
    );
    run.next_act();

    // Act 2: the file view takes the focus.
    run.run_act();
    assert_eq!(run.app.focus, Focus::View);
    run.next_act();

    // Act 3: the search commits on the first hit; nothing else changed.
    run.run_act();
    assert_eq!(cursor_source(&run.app), 0, "the cursor is on the first hit");
    assert_eq!(
        run.app.document.mode(),
        Mode::Dimmed,
        "a search changes no line"
    );
    assert_eq!(filters_on(&run.app), 0, "a search is not a filter");
    run.next_act();

    // Act 4: n to the second hit, n to the third, N back to the second —
    // source lines 0, 3 and 5 are the hits.
    run.run_act();
    assert_eq!(cursor_source(&run.app), 3);
    run.next_act();

    // Act 5: p promotes the search into filter 01.
    run.run_act();
    assert_eq!(filters_on(&run.app), 1);
    run.next_act();

    // Act 6: the filter pane shows it.
    run.run_act();
    assert_eq!(run.app.focus, Focus::Filters);
    run.next_act();

    // Act 7: hide mode — only the three timeouts remain.
    run.run_act();
    assert_eq!(run.app.document.mode(), Mode::FilteredOnly);
    assert_eq!(view_lines(&run.app).len(), 3);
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
    let lines = status_lines(&mut run.app);
    assert!(
        lines.iter().any(|line| line.contains(INVALID_PATTERN)),
        "the refusal is reported: {lines:?}"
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

/// The acceptance (#673): from any act, `h` lands on the previous act
/// with the state the replay produces, and repeated `h` works to the
/// first act — no snapshot anywhere, the state is rebuilt each time.
#[test]
fn the_back_key_lands_on_the_previous_act_with_the_state_the_replay_produces() {
    let mut run = TourRun::start("demo_back_acceptance", design_tour());
    // Forward to the last act's boundary, an act at a time: the first
    // key begins the act, the second skips its rest.
    for _ in 0..4 {
        key(&mut run.app, KeyCode::Enter);
        key(&mut run.app, KeyCode::Enter);
    }
    assert_eq!(run.demo().act_index(), 3);
    assert_eq!(run.app.document.mode(), Mode::FilteredOnly);

    // Back to act 3 (index 2): the state is the replay of acts 1 and 2,
    // not the state act 3 froze over.
    key(&mut run.app, KeyCode::Char('h'));
    assert_eq!(run.demo().act_index(), 2);
    assert_eq!(filters_on(&run.app), 1);
    assert_eq!(run.app.document.mode(), Mode::Dimmed);
    assert_eq!(run.app.focus, Focus::View);

    key(&mut run.app, KeyCode::Char('h'));
    assert_eq!(run.demo().act_index(), 1);
    assert_eq!(filters_on(&run.app), 0);

    // The first act: the tour's fresh state, focus back where it started.
    key(&mut run.app, KeyCode::Char('h'));
    assert_eq!(run.demo().act_index(), 0);
    assert_eq!(filters_on(&run.app), 0);
    assert_eq!(run.app.focus, Focus::Explorer);

    // Repeated `h` at the first act stays there, idempotent.
    key(&mut run.app, KeyCode::Char('h'));
    assert_eq!(run.demo().act_index(), 0);
    assert_eq!(filters_on(&run.app), 0);

    // Forward again reproduces the end state exactly — the round trip
    // through the replay lands where the first run did.
    for _ in 0..4 {
        key(&mut run.app, KeyCode::Enter);
        key(&mut run.app, KeyCode::Enter);
    }
    assert_eq!(run.app.document.mode(), Mode::FilteredOnly);
    assert_eq!(view_lines(&run.app).len(), 2);
    assert_eq!(cursor_source(&run.app), 1);
}

/// Each of `global.demo.next`'s four keys runs one more act, and each of
/// `global.demo.prev`'s two steps back (#673).
#[test]
fn each_control_key_moves_the_tour() {
    let mut run = TourRun::start("demo_control_keys", design_tour());
    for (expected, code) in [
        KeyCode::Enter,
        KeyCode::Char(' '),
        KeyCode::Char('l'),
        KeyCode::Right,
    ]
    .into_iter()
    .enumerate()
    {
        key(&mut run.app, code);
        assert_eq!(
            run.demo().act_index(),
            expected,
            "{code:?} stands in act {}",
            expected + 1
        );
        assert!(run.demo().is_running(), "{code:?} began the act");
        // Any key during a run skips to the end of the act (#672).
        key(&mut run.app, KeyCode::Enter);
        assert!(run.demo().act_done());
    }

    // `Left` steps back as `h` does.
    key(&mut run.app, KeyCode::Left);
    assert_eq!(run.demo().act_index(), 2);
}

/// Every other key does nothing while a tour runs, and so does a mouse
/// event: the normal dispatch would otherwise let a stray key open a
/// prompt or move a cursor mid-tour (#673).
#[test]
fn every_other_key_does_nothing_while_a_tour_is_on() {
    let mut run = TourRun::start("demo_other_keys", design_tour());
    key(&mut run.app, KeyCode::Enter);
    key(&mut run.app, KeyCode::Enter);
    assert_eq!(run.app.focus, Focus::View, "act 1 ran");

    // `u` toggles hide mode and `/` opens the search outside a tour;
    // here neither does anything.
    key(&mut run.app, KeyCode::Char('u'));
    key(&mut run.app, KeyCode::Char('/'));
    assert!(run.app.prompt.is_none(), "the search prompt opened");
    assert_eq!(run.app.document.mode(), Mode::Dimmed, "u toggled hide");
    assert_eq!(run.demo().act_index(), 0);

    // A click is input too, and a click on the status row opens the
    // include prompt outside a tour (#58).
    mouse(&mut run.app, MouseEventKind::Down(MouseButton::Left), 5);
    assert!(
        run.app.prompt.is_none(),
        "a click opened a prompt in the tour"
    );
}

/// `q` leaves demo mode as a normal quit that emits nothing, whatever
/// `--emit` would have done (#673).
#[test]
fn q_leaves_the_session_emitting_nothing() {
    let mut run = TourRun::start("demo_quit", two_step_tour());
    key(&mut run.app, KeyCode::Char('q'));
    assert_eq!(run.app.state, AppState::Quit { emit: false });
}

/// The status row while a tour runs is the tour's own: the controls with
/// the act count; while the tour is frozen, the act's caption (#673) — and
/// the tour takes two rows (#683): the caption above, and the count, the
/// next act's preview and the controls below.
#[test]
fn the_status_row_shows_the_controls_while_running_and_the_caption_while_frozen() {
    let mut run = TourRun::start("demo_status_row", two_step_tour());

    // Frozen before the first act: the caption is the first row, and the
    // second row carries the count, the way on, and the controls (#683).
    let lines = status_lines(&mut run.app);
    assert_eq!(lines.len(), 2, "a tour takes two status rows: {lines:?}");
    assert!(
        lines[0].contains("Two filters in one act."),
        "the caption is not on the row: {}",
        lines[0]
    );
    assert!(lines[1].contains("act 1/1"), "{}", lines[1]);
    assert!(lines[1].contains("the tour is done"), "{}", lines[1]);
    assert!(lines[1].contains("back"), "{}", lines[1]);
    assert!(lines[1].contains("quit"), "{}", lines[1]);

    // Mid-run: the controls, generated from the keymap in force, on the
    // second row under the caption.
    {
        let player = run.app.demo_mut().expect("a demo");
        player.begin();
    }
    let lines = status_lines(&mut run.app);
    assert!(lines[1].contains("DEMO two-step"), "{}", lines[1]);
    assert!(lines[1].contains("act 1/1"), "{}", lines[1]);
    assert!(lines[1].contains("Enter next"), "{}", lines[1]);
    assert!(lines[1].contains("h back"), "{}", lines[1]);
    assert!(lines[1].contains("q quit"), "{}", lines[1]);
}

/// The frozen row's preview is the next act's keys when it carries them,
/// and its caption when it does not (#683).
#[test]
fn the_frozen_row_previews_the_next_acts_keys_or_caption() {
    // The design's tour has no keys: the preview is the next caption.
    let mut run = TourRun::start("demo_preview_caption", design_tour());
    let lines = status_lines(&mut run.app);
    assert!(
        lines[1].contains("next: Exclude the health checks."),
        "the caption previews the next act: {}",
        lines[1]
    );

    // An act with keys: its keys are the preview, not its caption.
    let text = r#"
[demo]
name    = "preview-keys"
title   = "A keys preview"
summary = "An act whose next act carries keys."

[demo.file]
path = "api.log"
text = "09:00:14 INFO  http GET /healthz 200 1ms"

[[demo.acts]]
caption = "The first act."
steps = ["global.focus.view"]

[[demo.acts]]
caption = "Hide mode is on."
keys = "u"
steps = ["global.toggle.hide"]
"#;
    let mut run = TourRun::start("demo_preview_keys", text);
    let lines = status_lines(&mut run.app);
    assert!(
        lines[1].contains("next: u"),
        "the keys preview the next act: {}",
        lines[1]
    );
    assert!(
        !lines[1].contains("Hide mode is on."),
        "the caption yields to the keys: {}",
        lines[1]
    );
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

// ---- acts the reader types (#685) ----------------------------------------

/// A tour whose only act the reader types: the player stands at it and
/// waits, and the act is done when the exclude filter holds.
fn interactive_tour() -> &'static str {
    r#"
[demo]
name    = "interactive"
title   = "An act the reader types"
summary = "One act that asks instead of running."

[demo.file]
path = "api.log"
text = """
09:00:14 INFO  http GET /healthz 200 1ms
09:01:05 ERROR cache get order:7968 timed out after 500ms
"""

[[demo.acts]]
caption = "The health checks are gone."
ask = "Your turn: type f x, then /healthz, then Enter."
expect = ["filters.exclude /healthz"]
steps = ["filters.exclude /healthz"]
"#
}

/// The acceptance (#685): the reader's keys go to the normal dispatch —
/// keys mean what they mean in that reader's keymap — and the act is done
/// when the effect it expects holds, asserted through `key(...)` alone.
#[test]
fn an_interactive_act_completes_when_the_typed_filter_holds() {
    let mut run = TourRun::start("demo_interactive_complete", interactive_tour());
    assert!(!run.demo().act_done(), "the act waits for the reader");
    assert_eq!(filters_on(&run.app), 0);

    // `f` takes the filter pane's focus, `x` opens the exclude prompt,
    // and Enter commits the pattern.
    key(&mut run.app, KeyCode::Char('f'));
    key(&mut run.app, KeyCode::Char('x'));
    assert!(run.app.prompt.is_some(), "x opened the exclude prompt");
    typed(&mut run.app, "/healthz");
    key(&mut run.app, KeyCode::Enter);

    assert!(run.app.prompt.is_none(), "the prompt did not commit");
    assert_eq!(filters_on(&run.app), 1, "the filter did not land");
    assert!(run.demo().act_done(), "the act completes when expect holds");
}

/// A wrong guess does not break the tour (#685): the act waits, and the
/// right keys still finish it afterwards.
#[test]
fn a_wrong_guess_leaves_the_act_waiting() {
    let mut run = TourRun::start("demo_interactive_wrong", interactive_tour());

    // An include of ERROR does not satisfy the exclude the act expects.
    key(&mut run.app, KeyCode::Char('f'));
    key(&mut run.app, KeyCode::Char('i'));
    typed(&mut run.app, "ERROR");
    key(&mut run.app, KeyCode::Enter);
    assert_eq!(filters_on(&run.app), 1, "the wrong filter did land");
    assert!(!run.demo().act_done(), "the act completed on a wrong guess");

    // The reader is still driving: the right route finishes the act. The
    // commit put the focus back where the prompt found it, so the pane's
    // key comes first, as a reader's would.
    key(&mut run.app, KeyCode::Char('f'));
    key(&mut run.app, KeyCode::Char('x'));
    typed(&mut run.app, "/healthz");
    key(&mut run.app, KeyCode::Enter);
    assert!(run.demo().act_done(), "the act waits no longer");
}

/// One key skips the act and runs it for the reader (#685): the next
/// control runs the act's own steps at once, and the tour freezes at the
/// boundary.
#[test]
fn the_next_key_skips_an_act_the_reader_types() {
    let mut run = TourRun::start("demo_interactive_skip", interactive_tour());
    key(&mut run.app, KeyCode::Enter);
    assert_eq!(filters_on(&run.app), 1, "the skip ran the act's steps");
    assert!(run.demo().act_done(), "the tour freezes at the boundary");
}

/// While the act waits, the status row says what to type and what is
/// still missing (#685): the ask stands in for the frozen caption, and
/// the row names the expect that does not hold yet.
#[test]
fn the_status_row_shows_the_ask_and_what_is_missing() {
    let mut run = TourRun::start("demo_interactive_status", interactive_tour());
    let lines = status_lines(&mut run.app);
    assert_eq!(lines.len(), 2, "a tour takes two status rows: {lines:?}");
    assert!(
        lines[0].contains("Your turn: type f x"),
        "the ask stands in for the caption: {:?}",
        lines[0]
    );
    assert!(
        lines[0].contains("filters.exclude /healthz"),
        "the row says what is missing: {:?}",
        lines[0]
    );
    assert!(
        lines[1].contains("skip"),
        "the next control says what it does while the act waits: {:?}",
        lines[1]
    );
}

// ---- the `--demo` start (#674) ------------------------------------------

/// `startup::start` hands the app a tour with its sample file already
/// written, and the app opens that file and starts the tour on it: the
/// reader's own argument named nothing, since `--demo` refuses one.
#[test]
fn the_demo_start_opens_the_tours_own_file() {
    let tour = tours::parse(design_tour()).expect("the tour must load");
    let demo = crate::tours::Demo::start(tour).expect("the sample file must be written");
    let mut startup = Startup::from(Config::default());
    startup.demo = Some(demo);

    let app = App::new(&startup);
    let player = app.demo().expect("a demo");
    assert_eq!(player.name(), "filter-stack");
    assert_eq!(player.act_count(), 4);
    assert_eq!(player.act_index(), 0, "frozen before its first act");
    assert!(
        app.view.filename().ends_with("api.log"),
        "the tour's own file is on screen: {:?}",
        app.view.filename()
    );
    crate::tours::remove_demo_dir(&app.demo_dir.clone().expect("a demo directory"));
}

/// `--follow` is off in demo mode whatever the command line said: a tour
/// must not start a tail on the reader's own files (#674).
#[test]
fn the_demo_start_does_not_follow() {
    let tour = tours::parse(design_tour()).expect("the tour must load");
    let demo = crate::tours::Demo::start(tour).expect("the sample file must be written");
    let followed = fixture_path("demo_follow_target", "09:00:14 INFO  http GET /x 200");
    let mut startup = Startup::from(Config {
        follow: true,
        path: Some(followed.display().to_string()),
        ..Config::default()
    });
    startup.demo = Some(demo);

    let app = App::new(&startup);
    assert!(
        !app.following.files().contains(&followed),
        "a tour follows nothing of the reader's"
    );
    crate::tours::remove_demo_dir(&app.demo_dir.clone().expect("a demo directory"));
}
