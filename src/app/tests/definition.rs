//! `D` (#737): jump to the code item that the word under the cursor
//! names, in the same file.

use super::*;

/// `body` as `file` in the focused view, with no filter on, and with
/// `[index] auto` off: the fixture folder is in the recon repo, so a `D`
/// that finds nothing in the file would scan the whole repo (#742).
pub(super) fn app_over_source(name: &str, file: &str, body: &str) -> App<'static> {
    let path = fixture_dir(name).join(file);
    fs::write(&path, body).expect("write fixture");
    let mut app = App::new(&Startup::from(Config {
        path: Some(path.display().to_string()),
        index_auto: Some(false),
        ..Config::default()
    }));
    key(&mut app, KeyCode::Char('t'));
    app
}

/// Put the cursor on visible row `row`, column `column`.
pub(super) fn cursor_to(app: &mut App, row: usize, column: usize) {
    key(app, KeyCode::Char('g'));
    for _ in 0..row {
        key(app, KeyCode::Char('j'));
    }
    key(app, KeyCode::Char('^'));
    app.view.set_cursor_col(column);
}

const ONE: &str = "\
fn helper() {}

fn main() {
    helper();
}
";

/// The scan runs on the first `D`, with no code filter on, and the
/// cursor lands on the name so that a second `D` finds it again.
#[test]
fn d_jumps_to_the_one_definition_of_the_name() {
    let mut app = app_over_source("definition_one", "one.rs", ONE);
    cursor_to(&mut app, 3, 4);
    assert_eq!(app.word_under_cursor().as_deref(), Some("helper"));

    key(&mut app, KeyCode::Char('D'));

    assert_eq!(cursor_source(&app), 0);
    assert_eq!(app.view.cursor_col(), 3, "the cursor is on the name");
    assert_eq!(status(&app), Some("definition 1/1"));
}

pub(super) const MANY: &str = "\
// draw each shape
struct Circle;
struct Square;

impl Circle {
    fn draw(&self) {}
}

impl Square {
    fn draw(&self) {}
}

fn main() {
    Circle.draw();
}
";

/// From a use, `D` goes to the nearest definition above it. On a
/// definition, `D` goes to the next one, round the file.
#[test]
fn d_goes_to_the_nearest_definition_above_and_then_cycles() {
    let mut app = app_over_source("definition_many", "many.rs", MANY);
    cursor_to(&mut app, 13, 11);
    assert_eq!(app.word_under_cursor().as_deref(), Some("draw"));

    key(&mut app, KeyCode::Char('D'));
    assert_eq!((cursor_source(&app), app.view.cursor_col()), (9, 7));
    assert_eq!(status(&app), Some("definition 2/2"));

    key(&mut app, KeyCode::Char('D'));
    assert_eq!(
        cursor_source(&app),
        5,
        "the second D goes round to the first"
    );
    assert_eq!(status(&app), Some("definition 1/2"));

    key(&mut app, KeyCode::Char('D'));
    assert_eq!(cursor_source(&app), 9);
    assert_eq!(status(&app), Some("definition 2/2"));
}

/// With no definition above the cursor, `D` goes to the first one below.
#[test]
fn d_above_every_definition_goes_to_the_first() {
    let mut app = app_over_source("definition_above", "above.rs", MANY);
    cursor_to(&mut app, 0, 3);
    assert_eq!(app.word_under_cursor().as_deref(), Some("draw"));

    key(&mut app, KeyCode::Char('D'));

    assert_eq!(cursor_source(&app), 5);
    assert_eq!(status(&app), Some("definition 1/2"));
}

/// A name that the file uses but does not define: the cursor stays, and
/// with no project index and no scan the message says how to look in the
/// project.
#[test]
fn d_on_a_name_with_no_definition_says_so() {
    let body = "fn main() {\n    imported();\n}\n";
    let mut app = app_over_source("definition_none", "none.rs", body);
    cursor_to(&mut app, 1, 6);
    assert_eq!(app.word_under_cursor().as_deref(), Some("imported"));

    key(&mut app, KeyCode::Char('D'));

    assert_eq!((cursor_source(&app), app.view.cursor_col()), (1, 6));
    assert_eq!(
        status(&app),
        Some("no definition of imported in this file (use :index to look in the project)")
    );
}

/// A log has no grammar, so no name in it has a definition in the file.
#[test]
fn d_in_a_file_with_no_code_items_says_so() {
    let mut app = app_over_source("definition_log", "app.log", "start worker\nworker done\n");
    cursor_to(&mut app, 1, 0);
    assert_eq!(app.word_under_cursor().as_deref(), Some("worker"));

    key(&mut app, KeyCode::Char('D'));

    assert_eq!(cursor_source(&app), 1);
    assert_eq!(
        status(&app),
        Some("no definition of worker in this file (use :index to look in the project)")
    );
}

/// In hide mode, `D` reveals the line of a definition that the filters
/// hide, and only that line: `>` there shows the rest of the code item.
#[test]
fn d_reveals_a_hidden_definition_line_in_hide_mode() {
    let mut app = app_over_source("definition_hidden", "hidden.rs", ONE);
    app.filters.add("^ +helper").expect("valid");
    app.refresh_view();
    key(&mut app, KeyCode::Char('u'));
    assert_eq!(view_lines(&app), ["    helper();"]);
    app.view.set_cursor_col(4);

    key(&mut app, KeyCode::Char('D'));

    assert_eq!(view_lines(&app), ["fn helper() {}", "    helper();"]);
    assert_eq!((cursor_source(&app), app.view.cursor_col()), (0, 3));
    assert_eq!(status(&app), Some("definition 1/1"));
}

/// `D` takes its word by the rule `*` uses, and says the same on a space.
#[test]
fn d_on_whitespace_says_so() {
    let mut app = app_over_source("definition_space", "space.rs", ONE);
    cursor_to(&mut app, 3, 0);

    key(&mut app, KeyCode::Char('D'));

    assert_eq!(cursor_source(&app), 3);
    assert_eq!(status(&app), Some("no word under the cursor"));
}

/// An exclude filter removes a line from every view, and no reveal shows
/// it, so `D` cannot go to a definition there.
#[test]
fn d_skips_a_definition_that_an_exclude_filter_removes() {
    let mut app = app_over_source("definition_excluded", "excluded.rs", ONE);
    app.filters.add_excluding("^fn helper").expect("valid");
    app.refresh_view();
    cursor_to(&mut app, 2, 4);
    assert_eq!(app.word_under_cursor().as_deref(), Some("helper"));

    key(&mut app, KeyCode::Char('D'));

    assert_eq!((cursor_source(&app), app.view.cursor_col()), (3, 4));
    assert_eq!(
        status(&app),
        Some("an exclude filter removes every definition of helper")
    );
}

/// `D` keeps its grammar pass on the document, as a code filter does, so
/// `>` on the definition then reveals its extent and not the gap below it.
#[test]
fn after_d_a_reveal_uses_the_extent_of_the_code_item() {
    let body = "fn helper() {\n    work();\n}\n\nfn main() {\n    helper();\n}\n";
    let mut app = app_over_source("definition_extent", "extent.rs", body);
    app.filters.add("^ +helper").expect("valid");
    app.refresh_view();
    key(&mut app, KeyCode::Char('u'));
    app.view.set_cursor_col(4);
    key(&mut app, KeyCode::Char('D'));
    assert_eq!(view_lines(&app), ["fn helper() {", "    helper();"]);

    key(&mut app, KeyCode::Char('>'));

    assert_eq!(
        view_lines(&app),
        ["fn helper() {", "    work();", "}", "    helper();"]
    );
}
