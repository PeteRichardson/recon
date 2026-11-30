//! File sets changed in memory (#348).

use super::*;

/// Enter on a filter of a named set says the change is in memory only.
#[test]
fn f_big_c_on_a_file_filter_says_the_change_is_in_memory_only() {
    let mut app = app_with_three_sets("unsaved_f_big_c");
    let (alpha, _) = app.filters.filters_in(1).next().expect("alpha");
    select_row(&mut app, widgets::filterlist::Row::Filter(alpha));
    open_selected(&mut app);
    typed(&mut app, "!");
    key(&mut app, KeyCode::Enter);

    assert_eq!(
        message(&app),
        Some("in memory only: set \"a\" is not saved")
    );
}

/// `f c` says it too.
#[test]
fn f_c_on_a_file_filter_says_the_change_is_in_memory_only() {
    let mut app = app_with_three_sets("unsaved_f_c");
    let (alpha, _) = app.filters.filters_in(1).next().expect("alpha");
    select_row(&mut app, widgets::filterlist::Row::Filter(alpha));
    key(&mut app, KeyCode::Char('c'));
    typed(&mut app, "!");
    key(&mut app, KeyCode::Enter);

    assert_eq!(
        message(&app),
        Some("in memory only: set \"a\" is not saved")
    );
}

/// An Enter that changes nothing, and a scratch filter, say nothing: `S`
/// saves the scratch set.
#[test]
fn an_unchanged_file_filter_and_a_scratch_filter_say_nothing() {
    let mut app = app_with_three_sets("unsaved_nothing");
    let (alpha, _) = app.filters.filters_in(1).next().expect("alpha");
    select_row(&mut app, widgets::filterlist::Row::Filter(alpha));
    open_selected(&mut app);
    key(&mut app, KeyCode::Enter);
    assert_ne!(
        message(&app),
        Some("in memory only: set \"a\" is not saved")
    );

    let (scratch, _) = app.filters.filters_in(0).next().expect("scratch");
    select_row(&mut app, widgets::filterlist::Row::Filter(scratch));
    open_selected(&mut app);
    typed(&mut app, "!");
    key(&mut app, KeyCode::Enter);
    assert!(
        message(&app).is_none_or(|text| !text.starts_with("in memory only")),
        "{:?}",
        message(&app)
    );
}

/// A changed file set stops the first `q` with a warning; the second
/// quits.
#[test]
fn q_warns_once_about_a_changed_file_set() {
    let mut app = app_with_three_sets("unsaved_q");
    let (alpha, _) = app.filters.filters_in(1).next().expect("alpha");
    app.filters.set_pattern(alpha, "alpha!").expect("valid");
    app.focus = Focus::View;

    key(&mut app, KeyCode::Char('q'));
    assert_eq!(app.state, AppState::Running);
    assert_eq!(
        message(&app),
        Some("set \"a\" has changes that are not saved: q again to quit")
    );

    key(&mut app, KeyCode::Char('q'));
    assert_eq!(app.state, AppState::Quit { emit: true });
}

/// Any other key between the two ends the warning, and `q` asks again.
#[test]
fn another_key_ends_the_quit_warning() {
    let mut app = app_with_three_sets("unsaved_q_other_key");
    let (alpha, _) = app.filters.filters_in(1).next().expect("alpha");
    let (beta, _) = app.filters.filters_in(2).next().expect("beta");
    app.filters.set_pattern(alpha, "alpha!").expect("valid");
    app.filters.set_pattern(beta, "beta!").expect("valid");
    app.focus = Focus::View;

    key(&mut app, KeyCode::Char('q'));
    key(&mut app, KeyCode::Char('j'));
    assert!(message(&app).is_none());
    key(&mut app, KeyCode::Char('q'));
    assert_eq!(app.state, AppState::Running);
    assert_eq!(
        message(&app),
        Some("sets \"a\", \"b\" have changes that are not saved: q again to quit")
    );
}

/// `Q` quits at once, and no change means no warning.
#[test]
fn big_q_and_an_unchanged_session_do_not_warn() {
    let mut app = app_with_three_sets("unsaved_big_q");
    let (alpha, _) = app.filters.filters_in(1).next().expect("alpha");
    app.filters.set_pattern(alpha, "alpha!").expect("valid");
    app.focus = Focus::View;
    key(&mut app, KeyCode::Char('Q'));
    assert_eq!(app.state, AppState::Quit { emit: false });

    let mut app = app_with_three_sets("unsaved_none");
    app.focus = Focus::View;
    key(&mut app, KeyCode::Char('q'));
    assert_eq!(app.state, AppState::Quit { emit: true });
}
