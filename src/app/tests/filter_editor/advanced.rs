//! Advanced filters (#474).

use super::*;

/// `Ctrl-e` marks the filter advanced: lookaround compiles, the matches
/// are counted, the sense row says so, and Enter adds an advanced filter.
#[test]
fn ctrl_e_makes_the_filter_advanced() {
    let mut app = app_over_file(
        "editor_advanced",
        "Summary of Updates\nUpdates in the Summary\nSummary only\n",
    );
    open_editor(&mut app);
    typed(&mut app, "^(?=.*Summary)(?=.*Updates)");
    assert!(editor(&app).error.is_some(), "sanity: no lookaround yet");

    ctrl(&mut app, KeyCode::Char('e'));

    assert_eq!(editor(&app).engine, Engine::Advanced);
    assert_eq!(editor(&app).error, None);
    assert_eq!(editor(&app).matches, 2);
    assert!(
        rendered(&mut app).contains("advanced"),
        "{}",
        rendered(&mut app)
    );

    key(&mut app, KeyCode::Enter);

    assert!(app.filter_editor.is_none(), "Enter added it");
    let (_, filter) = app.filters.filters_in(0).last().expect("added");
    assert_eq!(filter.predicate.engine(), Engine::Advanced);
    assert_eq!(app.document.verdicts()[0], filter::Verdict::Included(0));
    assert_eq!(app.document.verdicts()[2], filter::Verdict::Unmatched);
}

/// A second `Ctrl-e` goes back to the standard engine, and `f C` on an
/// advanced filter opens with the engine it has.
#[test]
fn ctrl_e_toggles_and_the_editor_opens_with_the_filter_s_engine() {
    let mut app = app_over_file("editor_advanced_back", "ab\n");
    open_editor(&mut app);
    typed(&mut app, "(?<=a)b");
    ctrl(&mut app, KeyCode::Char('e'));
    ctrl(&mut app, KeyCode::Char('e'));
    assert_eq!(editor(&app).engine, Engine::Standard);
    assert!(
        editor(&app).error.is_some(),
        "the standard engine refuses it"
    );
    ctrl(&mut app, KeyCode::Char('e'));
    key(&mut app, KeyCode::Enter);

    let (index, _) = app.filters.filters_in(0).last().expect("added");
    app.open_filter_editor_on(index);
    assert_eq!(editor(&app).engine, Engine::Advanced);
    assert_eq!(editor(&app).matches, 1);
}

/// The count comes from the open file: each line an advanced filter gave
/// up on at the step limit, shown on the filter's row.
#[test]
fn the_filter_row_counts_the_lines_over_the_step_limit() {
    let slow = format!("{}!", "a".repeat(40));
    let mut app = app_over_file("editor_over_limit", &format!("{slow}\nabc\n{slow}\n"));
    app.filters.set_step_limit(1_000);
    app.filters
        .add_as(r"^(\w|\w)*$", Sense::Include, Engine::Advanced)
        .expect("valid");
    app.refresh_view();

    let (index, _) = app.filters.filters_in(0).last().expect("added");
    assert_eq!(app.filters.over_limit(index), 2);
    assert_eq!(app.document.verdicts()[1], filter::Verdict::included(index));
    let screen = rendered(&mut app);
    assert!(screen.contains("[adv] ⚠ 2 lines"), "{screen}");
}

/// What the panel says of an advanced pattern that is slow on long lines
/// (#552).
const SLOW: &str = "slow on long lines: add ^ at the start";

#[test]
fn an_advanced_pattern_with_no_anchor_shows_the_slow_hint() {
    let mut app = app_over_file("editor_slow_hint", "a b\nb a\na\n");
    open_editor(&mut app);
    ctrl(&mut app, KeyCode::Char('e'));
    typed(&mut app, "(?=.*a)(?=.*b)");
    assert_eq!(editor(&app).matches, 2);
    let screen = rendered(&mut app);
    assert!(screen.contains(SLOW), "{screen}");

    key(&mut app, KeyCode::Home);
    typed(&mut app, "^");
    assert_eq!(editor(&app).matches, 2);
    let screen = rendered(&mut app);
    assert!(!screen.contains(SLOW), "{screen}");
}

#[test]
fn a_standard_pattern_shows_no_slow_hint() {
    let mut app = app_over_file("editor_slow_hint_standard", "a foo\n");
    open_editor(&mut app);
    typed(&mut app, ".*foo");
    assert_eq!(editor(&app).matches, 1);
    let screen = rendered(&mut app);
    assert!(!screen.contains(SLOW), "{screen}");
}
