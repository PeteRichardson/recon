//! A filter's handle in its set's profiles (#356).

use super::*;

/// The index of the set named `name`.
fn set_named(app: &App, name: &str) -> usize {
    app.filters
        .sets()
        .iter()
        .position(|set| set.name == name)
        .expect("the set exists")
}

/// `f i foo`, `S web`, then a new pattern from `f C`: `foo` has no name, so
/// it answers to its pattern, and `web`'s profile follows it. Before, the
/// profile still named `foo`, and a restore turned the filter off.
#[test]
fn f_big_c_renames_an_unnamed_filter_in_its_profiles() {
    let path = save_fixture("handle_f_big_c");
    let mut app = app_over_file("handle_f_big_c_file", "foo\nfoo2\n");
    app.save_path = Some(path);
    app.add_filter("foo").expect("valid");
    focus_filter_pane(&mut app);
    key(&mut app, KeyCode::Char('S'));
    typed(&mut app, "web");
    key(&mut app, KeyCode::Enter);
    let web = set_named(&app, "web");
    let (foo, _) = app.filters.filters_in(web).next().expect("foo");

    select_row(&mut app, widgets::filterlist::Row::Filter(foo));
    open_selected(&mut app);
    typed(&mut app, "2");
    key(&mut app, KeyCode::Enter);

    assert!(app.filter_editor.is_none());
    assert_eq!(app.filters.filters()[foo].predicate.display(), "foo2");
    assert_eq!(app.filters.sets()[web].profiles["default"], ["foo2"]);
}

/// The same through `f c`, which changes only the pattern.
#[test]
fn f_c_renames_an_unnamed_filter_in_its_profiles() {
    let path = save_fixture("handle_f_c");
    let mut app = app_over_file("handle_f_c_file", "foo\nfoo2\n");
    app.save_path = Some(path);
    app.add_filter("foo").expect("valid");
    focus_filter_pane(&mut app);
    key(&mut app, KeyCode::Char('S'));
    typed(&mut app, "web");
    key(&mut app, KeyCode::Enter);
    let web = set_named(&app, "web");
    let (foo, _) = app.filters.filters_in(web).next().expect("foo");

    select_row(&mut app, widgets::filterlist::Row::Filter(foo));
    key(&mut app, KeyCode::Char('c'));
    typed(&mut app, "2");
    key(&mut app, KeyCode::Enter);

    assert!(app.prompt.is_none());
    assert_eq!(app.filters.sets()[web].profiles["default"], ["foo2"]);
}

/// A filter with no name answers to its pattern, so a new pattern that is
/// another filter's name is refused, as a name would be.
#[test]
fn f_big_c_refuses_a_pattern_another_filter_answers_to() {
    let mut app = app_with_two_filters("handle_taken");
    select_row(&mut app, widgets::filterlist::Row::Filter(1));
    open_selected(&mut app);
    ctrl(&mut app, KeyCode::Char('u'));
    typed(&mut app, "ERROR");
    key(&mut app, KeyCode::Enter);

    assert_eq!(
        editor(&app).error.as_deref(),
        Some("another filter in this set is named \"ERROR\"; give this one a name")
    );
    assert_eq!(app.filters.filters()[1].predicate.display(), "INFO");

    type_in_field(&mut app, EditorFocus::Name, "errors too");
    key(&mut app, KeyCode::Enter);
    assert!(app.filter_editor.is_none());
    assert_eq!(app.filters.filters()[1].predicate.display(), "ERROR");
}
