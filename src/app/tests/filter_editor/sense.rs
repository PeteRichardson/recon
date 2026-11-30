//! The sense (#317).

use super::*;

#[test]
fn the_sense_keys_choose_and_cycle_the_sense() {
    let mut app = app_over_file("sense_keys", BODY);
    open_editor_from_the_filter_pane(&mut app);
    let sense = |app: &App| editor(app).sense;
    assert_eq!(sense(&app), Sense::Include, "a new filter includes");
    focus_field(&mut app, EditorFocus::Sense);

    key(&mut app, KeyCode::Char(' '));
    assert_eq!(sense(&app), Sense::Context);
    key(&mut app, KeyCode::Right);
    assert_eq!(
        sense(&app),
        Sense::Require,
        "require follows context (#547)"
    );
    key(&mut app, KeyCode::Right);
    assert_eq!(sense(&app), Sense::Exclude);
    key(&mut app, KeyCode::Right);
    assert_eq!(sense(&app), Sense::Include, "Right wraps");
    key(&mut app, KeyCode::Left);
    assert_eq!(sense(&app), Sense::Exclude, "Left wraps");
    key(&mut app, KeyCode::Char('c'));
    assert_eq!(sense(&app), Sense::Context);
    key(&mut app, KeyCode::Char('i'));
    assert_eq!(sense(&app), Sense::Include);
    key(&mut app, KeyCode::Char('r'));
    assert_eq!(sense(&app), Sense::Require);
    key(&mut app, KeyCode::Char('x'));
    assert_eq!(sense(&app), Sense::Exclude);

    typed(&mut app, "qz+");
    assert_eq!(sense(&app), Sense::Exclude, "another key changed it");
    assert_eq!(editor(&app).field.pattern, "", "a key was typed");
    assert!(editor(&app).marks.is_empty());
}

/// A new excluding filter is what `f x` gives: no colour, and its lines
/// leave the view.
#[test]
fn enter_adds_an_excluding_filter_as_f_x_does() {
    let mut app = app_over_file("sense_exclude", BODY);
    open_editor_from_the_filter_pane(&mut app);
    typed(&mut app, "INFO");
    focus_field(&mut app, EditorFocus::Sense);
    key(&mut app, KeyCode::Char('x'));
    key(&mut app, KeyCode::Enter);

    assert!(app.filter_editor.is_none());
    let (_, filter) = app.filters.filters_in(0).next().expect("a scratch filter");
    assert_eq!(filter.sense, Sense::Exclude);
    assert_eq!(
        filter.style,
        Style::default(),
        "an excluding filter has a colour"
    );
    assert_eq!(
        app.document.visible().len(),
        2,
        "the INFO lines are still shown"
    );
}

#[test]
fn enter_adds_a_context_filter() {
    let mut app = app_over_file("sense_context", BODY);
    open_editor_from_the_filter_pane(&mut app);
    typed(&mut app, "INFO");
    focus_field(&mut app, EditorFocus::Sense);
    key(&mut app, KeyCode::Char('c'));
    key(&mut app, KeyCode::Enter);

    let (_, filter) = app.filters.filters_in(0).next().expect("a scratch filter");
    assert_eq!(filter.sense, Sense::Context);
    assert_ne!(
        filter.style,
        Style::default(),
        "a context filter has no colour"
    );
}

/// `f C` shows the filter's sense, and Enter changes it.
#[test]
fn f_big_c_shows_and_changes_the_sense() {
    let mut app = app_with_two_filters("sense_change");
    select_row(&mut app, widgets::filterlist::Row::Filter(1));
    open_selected(&mut app);
    assert_eq!(editor(&app).sense, Sense::Exclude, "INFO is excluding");
    focus_field(&mut app, EditorFocus::Sense);
    key(&mut app, KeyCode::Char('i'));
    key(&mut app, KeyCode::Enter);

    let filter = &app.filters.filters()[1];
    assert_eq!(filter.sense, Sense::Include);
    assert_ne!(filter.style, Style::default(), "it has no colour");
    assert_eq!(filter.predicate.display(), "INFO");
    assert_eq!(
        app.document.visible().len(),
        4,
        "the INFO lines stay hidden"
    );
}

#[test]
fn esc_discards_the_sense() {
    let mut app = app_with_two_filters("sense_esc");
    select_row(&mut app, widgets::filterlist::Row::Filter(0));
    open_selected(&mut app);
    focus_field(&mut app, EditorFocus::Sense);
    key(&mut app, KeyCode::Char('x'));
    key(&mut app, KeyCode::Esc);
    assert_eq!(app.filters.filters()[0].sense, Sense::Include);
}

/// `S` writes the sense the editor gave, and it loads again.
#[test]
fn big_s_writes_the_sense_from_the_editor() {
    let path = save_fixture("sense_save");
    let mut app = app_over_file("sense_save_file", BODY);
    app.save_path = Some(path.clone());
    open_editor_from_the_filter_pane(&mut app);
    typed(&mut app, "INFO");
    focus_field(&mut app, EditorFocus::Sense);
    key(&mut app, KeyCode::Char('c'));
    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::Char('S'));
    typed(&mut app, "ctx");
    key(&mut app, KeyCode::Enter);

    let text = std::fs::read_to_string(&path).expect("written");
    let sets = crate::filtersets::parse(&text, &path).expect("loads again");
    let ctx = sets.iter().find(|set| set.name == "ctx").expect("ctx");
    assert_eq!(ctx.filters[0].sense, Sense::Context);
}
