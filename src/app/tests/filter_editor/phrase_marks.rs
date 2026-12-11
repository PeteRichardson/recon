//! Phrase marks (#322).

use super::*;
use crate::app::filter_editor::Phrase;

/// The screen cell of byte `at` of line `line`'s text, as drawn.
fn cell_of(app: &mut App, line: u16, at: u16) -> (u16, u16) {
    draw(app);
    let area = editor(app).lines_area;
    (area.x + 3 + at, area.y + line)
}

/// A drag with the left button from byte `from` to byte `to` of line
/// `line`, as drawn with no scroll.
fn drag_phrase(app: &mut App, line: u16, from: u16, to: u16) {
    let (x, y) = cell_of(app, line, from);
    mouse_at(app, MouseEventKind::Down(MouseButton::Left), x, y);
    let (x, y) = cell_of(app, line, to);
    mouse_at(app, MouseEventKind::Drag(MouseButton::Left), x, y);
    mouse_at(app, MouseEventKind::Up(MouseButton::Left), x, y);
}

#[test]
fn a_drag_along_a_line_marks_a_phrase() {
    let mut app = app_over_file("phrase_drag", BODY);
    open_editor(&mut app);
    typed(&mut app, "ERROR");
    // `timeout` of `ERROR timeout`, dragged from its end to its start.
    drag_phrase(&mut app, 0, 12, 6);
    assert_eq!(
        editor(&app).phrases,
        [Phrase {
            line: 0,
            start: 6,
            end: 13
        }]
    );
    // A click is not a drag, and marks nothing.
    let (x, y) = cell_of(&mut app, 1, 2);
    mouse_at(&mut app, MouseEventKind::Down(MouseButton::Left), x, y);
    mouse_at(&mut app, MouseEventKind::Up(MouseButton::Left), x, y);
    assert_eq!(editor(&app).phrases.len(), 1);
    // A drag over it takes its place.
    drag_phrase(&mut app, 0, 0, 7);
    assert_eq!(
        editor(&app).phrases,
        [Phrase {
            line: 0,
            start: 0,
            end: 8
        }]
    );
}

/// A phrase mark is underlined in bold over the line's own style, with `~`
/// in the gutter, so it is not read as a line mark.
#[test]
fn a_phrase_mark_is_drawn_other_than_a_line_mark() {
    let mut app = app_over_file("phrase_style", BODY);
    open_editor(&mut app);
    typed(&mut app, "ERROR");
    drag_phrase(&mut app, 0, 6, 12);
    let mut buf = Buffer::empty(AREA);
    app.render(AREA, &mut buf);
    let area = editor(&app).lines_area;
    let cell = |x: u16| &buf[(area.x + x, area.y)];
    assert_eq!(cell(1).symbol(), "~");
    assert!(cell(3 + 6).modifier.contains(Modifier::UNDERLINED));
    assert!(!cell(3 + 5).modifier.contains(Modifier::UNDERLINED));
    // The match is still reversed, and the phrase does not change it.
    assert!(cell(3).modifier.contains(Modifier::REVERSED));
    assert!(!cell(3 + 6).modifier.contains(Modifier::REVERSED));
}

/// Phrase marks are hints: they go to the model and are never checks.
#[test]
fn a_phrase_mark_goes_to_the_model_and_is_not_a_check() {
    let (mut app, harness) = app_with_model("phrase_model", true, Ok(candidate("ERROR")));
    open_editor(&mut app);
    typed(&mut app, "INFO");
    drag_phrase(&mut app, 0, 6, 12);
    assert_eq!(editor(&app).failures, 0);
    assert!(editor(&app).marks.is_empty());
    assert!(!status_line(&mut app).contains("check"));
    ask(&mut app, "the timeouts");
    harness.answer();
    take_reply(&mut app);
    let sent = harness.sent();
    assert!(
        sent[0].contains("\"timeout\" in the line: \"ERROR timeout\""),
        "{}",
        sent[0]
    );
    // Enter keeps no phrase marks as examples.
    key(&mut app, KeyCode::Tab);
    key(&mut app, KeyCode::Enter);
    harness.answer();
    take_prompt(&mut app);
    assert!(
        harness.sent()[1].contains("\"timeout\" in the line: \"ERROR timeout\""),
        "the consolidation has the phrase marks too"
    );
    // Esc: the model's prompt would make it generated, which needs marks.
    key(&mut app, KeyCode::Esc);
    let (_, filter) = app.filters.filters_in(0).next().expect("a scratch filter");
    assert!(filter.examples.is_empty(), "{:?}", filter.examples);
}

/// `=` on the lines removes a line's phrase marks with its line mark.
#[test]
fn equals_clears_the_phrase_marks_of_the_line() {
    let mut app = app_over_file("phrase_clear", BODY);
    open_editor(&mut app);
    drag_phrase(&mut app, 0, 0, 4);
    drag_phrase(&mut app, 2, 0, 4);
    focus_field(&mut app, EditorFocus::Lines);
    key(&mut app, KeyCode::Char('='));
    assert_eq!(
        editor(&app).phrases,
        [Phrase {
            line: 2,
            start: 0,
            end: 5
        }]
    );
}
