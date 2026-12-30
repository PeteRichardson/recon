//! `D` with a project index (#740): go to a definition in another file of
//! the project, and pick one from a list when there are many.

use super::definition::cursor_to;
use super::palette::run;
use super::project_index::{app_over, finish_index, project, put};
use super::*;
use crate::path::lexical_absolute;
use ratatui::style::Modifier;
use std::path::{Path, PathBuf};

/// An app over `file` of the project at `root`: the project indexed, and
/// the view focused.
fn indexed(root: &Path, file: &str) -> App<'static> {
    let mut app = app_over(&root.join(file));
    run(&mut app, "index");
    finish_index(&mut app);
    key(&mut app, KeyCode::Char('t'));
    app
}

/// The cursor's source line and column.
pub(super) fn place(app: &App) -> (usize, usize) {
    (cursor_source(app), app.view.cursor_col())
}

/// The one definition is in another file: `D` opens that file with the
/// cursor on the name, and the explorer goes to the file. `Ctrl-o` comes
/// back to the use.
#[test]
fn d_opens_the_one_definition_in_another_file() {
    let root = project("definition_project_one");
    let mut app = indexed(&root, "src/main.rs");
    cursor_to(&mut app, 1, 4);
    assert_eq!(app.word_under_cursor().as_deref(), Some("helper"));

    key(&mut app, KeyCode::Char('D'));

    assert_eq!(shown(&app), "lib.rs");
    assert_eq!(place(&app), (0, 7), "the cursor is on the name");
    assert_eq!(app.explorer.dir(), lexical_absolute(&root.join("src")));
    assert_eq!(selected_name(&app), "lib.rs");
    assert_eq!(status(&app), Some("definition 1/1"));

    ctrl(&mut app, KeyCode::Char('o'));
    assert_eq!(shown(&app), "main.rs");
    assert_eq!(place(&app), (1, 4), "back to the use");
}

/// A project where `helper` has a definition in six files: the file that
/// uses it, `src/app/run.rs`, and five others.
fn many(name: &str) -> PathBuf {
    let root = project(name);
    put(
        &root,
        "src/app/run.rs",
        "fn go() {\n    helper();\n}\n\nfn helper() {}\n",
    );
    put(&root, "src/app/z.rs", "pub fn helper() {}\n");
    put(&root, "src/app/tests/a.rs", "fn helper() {}\n");
    put(&root, "src/widgets/w.rs", "\n\n    fn helper() {}\n");
    put(&root, "tests/t.rs", "fn helper() {}\n");
    root
}

/// The bottom `count` rows of the screen above the bottom row, where the
/// picker draws its list, and the one of them in reverse video.
fn list(app: &mut App, count: usize) -> (Vec<String>, Option<String>) {
    let buf = frame_in(app, HELP_AREA);
    let bottom = HELP_AREA.height - 1;
    let mut rows = Vec::new();
    let mut chosen = None;
    for y in bottom - count as u16..bottom {
        let row: String = (0..HELP_AREA.width)
            .map(|x| buf[(x, y)].symbol())
            .collect::<String>()
            .trim_end()
            .to_string();
        if buf[(1, y)].modifier.contains(Modifier::REVERSED) {
            chosen = Some(row.clone());
        }
        rows.push(row);
    }
    (rows, chosen)
}

/// With definitions in other files, `D` opens a picker: this file's
/// definitions first, then the other files from the nearest folder out,
/// each with its kind, its place and its line.
#[test]
fn d_with_many_definitions_opens_a_picker() {
    let root = many("definition_project_picker");
    let mut app = indexed(&root, "src/app/run.rs");
    cursor_to(&mut app, 1, 4);

    key(&mut app, KeyCode::Char('D'));

    assert_eq!(shown(&app), "run.rs", "the picker does not move yet");
    assert_eq!(place(&app), (1, 4));
    assert_eq!(prompt_line(&mut app), "definition helper:");
    let (rows, chosen) = list(&mut app, 6);
    assert_eq!(
        rows,
        [
            " function  src/app/run.rs:5      fn helper() {}",
            " function  src/app/z.rs:1        pub fn helper() {}",
            " function  src/app/tests/a.rs:1  fn helper() {}",
            " function  src/lib.rs:1          pub fn helper() {}",
            " function  src/widgets/w.rs:3    fn helper() {}",
            " function  tests/t.rs:1          fn helper() {}",
        ]
    );
    assert_eq!(
        chosen.as_deref(),
        Some(" function  src/app/run.rs:5      fn helper() {}"),
        "D in this file would go there"
    );
}

/// Enter goes to the chosen definition, in this file or in another one,
/// and the jump list keeps the place the picker opened at.
#[test]
fn enter_goes_to_the_chosen_definition() {
    let root = many("definition_project_enter");
    let mut app = indexed(&root, "src/app/run.rs");
    cursor_to(&mut app, 1, 4);

    key(&mut app, KeyCode::Char('D'));
    key(&mut app, KeyCode::Enter);
    assert_eq!(shown(&app), "run.rs");
    assert_eq!(place(&app), (4, 3));
    assert_eq!(status(&app), Some("definition 1/6"));

    cursor_to(&mut app, 1, 4);
    key(&mut app, KeyCode::Char('D'));
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Enter);
    assert!(app.prompt.is_none());
    assert_eq!(app.view.filename(), root.join("src/app/tests/a.rs"));
    assert_eq!(place(&app), (0, 3));
    assert_eq!(selected_name(&app), "a.rs");
    assert_eq!(status(&app), Some("definition 3/6"));

    ctrl(&mut app, KeyCode::Char('o'));
    assert_eq!(shown(&app), "run.rs");
    assert_eq!(place(&app), (1, 4));
}

/// Down, Tab and Ctrl-n choose the next row; Up, Shift-Tab and Ctrl-p the
/// one before. Both go round the list.
#[test]
fn the_list_keys_choose_a_row_round_the_list() {
    let root = many("definition_project_keys");
    let mut app = indexed(&root, "src/app/run.rs");
    cursor_to(&mut app, 1, 4);
    key(&mut app, KeyCode::Char('D'));
    let chosen = |app: &mut App| list(app, 6).1.expect("a chosen row");

    key(&mut app, KeyCode::Up);
    assert!(chosen(&mut app).contains("tests/t.rs:1"));
    key(&mut app, KeyCode::Tab);
    assert!(chosen(&mut app).contains("src/app/run.rs:5"));
    ctrl(&mut app, KeyCode::Char('n'));
    assert!(chosen(&mut app).contains("src/app/z.rs:1"));
    key(&mut app, KeyCode::Down);
    assert!(chosen(&mut app).contains("src/app/tests/a.rs:1"));
    key(&mut app, KeyCode::BackTab);
    assert!(chosen(&mut app).contains("src/app/z.rs:1"));
    ctrl(&mut app, KeyCode::Char('p'));
    assert!(chosen(&mut app).contains("src/app/run.rs:5"));
}

/// Each word typed must be in the place or the line, in any case: the
/// list keeps the rows that have all of them.
#[test]
fn typed_words_filter_the_list() {
    let root = many("definition_project_filter");
    let mut app = indexed(&root, "src/app/run.rs");
    cursor_to(&mut app, 1, 4);
    key(&mut app, KeyCode::Char('D'));

    typed(&mut app, "PUB src");
    assert_eq!(prompt_line(&mut app), "definition helper: PUB src");
    let (rows, chosen) = list(&mut app, 2);
    assert_eq!(
        rows,
        [
            " function  src/app/z.rs:1        pub fn helper() {}",
            " function  src/lib.rs:1          pub fn helper() {}",
        ]
    );
    assert_eq!(chosen, Some(rows[0].clone()), "the first row it shows");

    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.view.filename(), root.join("src/lib.rs"));
    assert_eq!(place(&app), (0, 7));
    assert_eq!(status(&app), Some("definition 4/6"));
}

/// A line that matches no definition says so, and Enter keeps the picker
/// open to change it.
#[test]
fn a_line_that_matches_nothing_says_so() {
    let root = many("definition_project_nothing");
    let mut app = indexed(&root, "src/app/run.rs");
    cursor_to(&mut app, 1, 4);
    key(&mut app, KeyCode::Char('D'));

    typed(&mut app, "nowhere");
    assert_eq!(list(&mut app, 1).0, [" no definition matches"]);
    key(&mut app, KeyCode::Enter);
    assert!(app.prompt.is_some());
    assert_eq!(shown(&app), "run.rs");
}

/// Esc closes the picker, and the cursor stays where `D` was.
#[test]
fn esc_closes_the_picker_and_stays() {
    let root = many("definition_project_esc");
    let mut app = indexed(&root, "src/app/run.rs");
    cursor_to(&mut app, 1, 4);
    key(&mut app, KeyCode::Char('D'));
    key(&mut app, KeyCode::Down);

    key(&mut app, KeyCode::Esc);

    assert!(app.prompt.is_none());
    assert_eq!(shown(&app), "run.rs");
    assert_eq!(place(&app), (1, 4));
}

/// With an index, a name that no file of the project defines: the message
/// says the whole project has none.
#[test]
fn with_an_index_and_no_definition_d_says_the_project_has_none() {
    let root = project("definition_project_none");
    put(&root, "src/main.rs", "fn main() {\n    missing();\n}\n");
    let mut app = indexed(&root, "src/main.rs");
    cursor_to(&mut app, 1, 4);

    key(&mut app, KeyCode::Char('D'));

    assert_eq!(place(&app), (1, 4));
    assert_eq!(
        status(&app),
        Some("no definition of missing in the project")
    );
}

/// While the first scan of the project runs, `D` uses what it found so
/// far, and says that the index is not complete.
#[test]
fn during_the_first_scan_d_says_the_index_is_not_complete() {
    let root = project("definition_project_partial");
    let mut app = app_over(&root.join("src/main.rs"));
    key(&mut app, KeyCode::Char('t'));
    run(&mut app, "index");
    app.poll_index();
    cursor_to(&mut app, 1, 4);

    key(&mut app, KeyCode::Char('D'));

    assert_eq!(shown(&app), "lib.rs", "src/lib.rs is scanned first");
    assert_eq!(status(&app), Some("definition 1/1 (index not complete)"));

    let root = many("definition_project_partial_picker");
    let mut app = app_over(&root.join("src/app/run.rs"));
    key(&mut app, KeyCode::Char('t'));
    run(&mut app, "index");
    app.poll_index();
    app.poll_index();
    cursor_to(&mut app, 1, 4);
    key(&mut app, KeyCode::Char('D'));
    assert_eq!(
        prompt_line(&mut app),
        "definition helper (index not complete):",
        "src/app/run.rs and src/app/tests/a.rs are scanned"
    );
    key(&mut app, KeyCode::Enter);
    assert_eq!(status(&app), Some("definition 1/2 (index not complete)"));
}

/// In hide mode, `D` shows the line of a definition in another file that
/// the filters hide, as it does in the same file.
#[test]
fn d_reveals_a_hidden_definition_line_in_another_file() {
    let root = project("definition_project_hidden");
    let mut app = indexed(&root, "src/main.rs");
    app.filters.add("^ +helper").expect("valid");
    app.refresh_view();
    key(&mut app, KeyCode::Char('u'));
    assert_eq!(view_lines(&app), ["    helper();"]);
    app.view.set_cursor_col(4);

    key(&mut app, KeyCode::Char('D'));

    assert_eq!(shown(&app), "lib.rs");
    assert_eq!(view_lines(&app), ["pub fn helper() {}"]);
    assert_eq!(place(&app), (0, 7));
    assert_eq!(status(&app), Some("definition 1/1"));
}

/// A function in an impl is a method, and the picker says so (#769). The
/// kind column is as wide as the longest kind word in the list.
#[test]
fn the_picker_shows_a_method_as_a_method() {
    let root = project("definition_project_method");
    put(
        &root,
        "src/main.rs",
        "fn main() {\n    area();\n}\n\nfn area() {}\n",
    );
    put(
        &root,
        "src/shape.rs",
        "impl Shape {\n    fn area(&self) {}\n}\n",
    );
    let mut app = indexed(&root, "src/main.rs");
    cursor_to(&mut app, 1, 4);

    key(&mut app, KeyCode::Char('D'));

    let (rows, _) = list(&mut app, 2);
    assert!(
        rows[0].starts_with(" function  src/main.rs:5   "),
        "{rows:?}"
    );
    assert!(
        rows[1].starts_with(" method    src/shape.rs:2  "),
        "{rows:?}"
    );
}

/// When a definition has a parent, the picker shows the qualified name of
/// each one, from the file in the view and from the project index (#796).
/// The words typed match it too.
#[cfg(feature = "tree-sitter")]
#[test]
fn the_picker_shows_and_matches_the_qualified_name() {
    let root = project("definition_project_parents");
    put(
        &root,
        "src/main.rs",
        "fn main() {\n    area();\n}\nimpl Square {\n    fn area(&self) {}\n}\n",
    );
    put(
        &root,
        "src/shape.rs",
        "impl Shape for Circle {\n    fn area(&self) {}\n}\n",
    );
    let mut app = indexed(&root, "src/main.rs");
    cursor_to(&mut app, 1, 4);

    key(&mut app, KeyCode::Char('D'));

    let circle = " method  src/shape.rs:2  <Circle as Shape>::area  fn area(&self) {}";
    let (rows, _) = list(&mut app, 2);
    assert_eq!(
        rows,
        [
            " method  src/main.rs:5   Square::area             fn area(&self) {}",
            circle,
        ]
    );

    typed(&mut app, "circle");
    assert_eq!(list(&mut app, 1).0, [circle]);
}
