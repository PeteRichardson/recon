//! The jump list (#738): `Ctrl-o` goes back to the place a jump left, and
//! `Ctrl-p` goes forward again.

use super::definition::{MANY, app_over_source, cursor_to};
use super::palette::run;
use super::*;
use crate::path::lexical_absolute;

/// The cursor's source line and column.
fn place(app: &App) -> (usize, usize) {
    (cursor_source(app), app.view.cursor_col())
}

/// `:e path`, which opens the file and records the place that it leaves.
fn e(app: &mut App, path: &std::path::Path) {
    run(app, &format!("e {}", lexical_absolute(path).display()));
}

/// `Ctrl-o` puts the cursor back where `D` started, on the same column,
/// and `Ctrl-p` takes it to the definition again.
#[test]
fn back_and_forward_in_one_file() {
    let mut app = app_over_source("jump_list_one_file", "many.rs", MANY);
    cursor_to(&mut app, 13, 11);
    key(&mut app, KeyCode::Char('D'));
    assert_eq!(place(&app), (9, 7));

    ctrl(&mut app, KeyCode::Char('o'));
    assert_eq!(place(&app), (13, 11), "back to the use of draw");

    ctrl(&mut app, KeyCode::Char('p'));
    assert_eq!(place(&app), (9, 7), "forward to the definition again");
}

/// `:e` records the place that it leaves. `Ctrl-o` opens that file again
/// on that place, and the explorer goes to its folder and selects it, so
/// the two panes agree. `Ctrl-p` goes to the other file again.
#[test]
fn back_to_a_different_file_moves_the_explorer_too() {
    let mut app = app_over_source("jump_list_other_file", "many.rs", MANY);
    let dir = fixture_dir_path("jump_list_other_file");
    fs::create_dir_all(dir.join("sub")).expect("create sub");
    let other = dir.join("sub/other.log");
    fs::write(&other, "one\ntwo\n").expect("write other.log");
    cursor_to(&mut app, 13, 11);
    e(&mut app, &other);
    assert_eq!(shown(&app), "other.log");
    key(&mut app, KeyCode::Char('t'));

    ctrl(&mut app, KeyCode::Char('o'));
    assert_eq!(shown(&app), "many.rs");
    assert_eq!(place(&app), (13, 11));
    assert_eq!(app.explorer.dir(), lexical_absolute(&dir));
    assert_eq!(selected_name(&app), "many.rs");

    ctrl(&mut app, KeyCode::Char('p'));
    assert_eq!(shown(&app), "other.log");
    assert_eq!(app.explorer.dir(), lexical_absolute(&dir.join("sub")));
    assert_eq!(selected_name(&app), "other.log");
}

/// A new jump after a back step drops the places after the step, as in
/// vim with `jumpoptions=stack`: the place that the step went to stays,
/// and the definition that the step left is gone.
#[test]
fn a_new_jump_after_a_back_step_drops_the_forward_places() {
    let mut app = app_over_source("jump_list_drop", "many.rs", MANY);
    cursor_to(&mut app, 13, 11);
    key(&mut app, KeyCode::Char('D'));
    ctrl(&mut app, KeyCode::Char('o'));
    assert_eq!(place(&app), (13, 11));

    cursor_to(&mut app, 0, 3);
    key(&mut app, KeyCode::Char('D'));
    assert_eq!(place(&app), (5, 7));

    ctrl(&mut app, KeyCode::Char('o'));
    assert_eq!(place(&app), (0, 3), "back to the place the new jump left");
    ctrl(&mut app, KeyCode::Char('o'));
    assert_eq!(place(&app), (13, 11), "(9, 7) after the back step is gone");
    ctrl(&mut app, KeyCode::Char('p'));
    ctrl(&mut app, KeyCode::Char('p'));
    assert_eq!(place(&app), (5, 7));
}

/// A place in a file that is gone is skipped: `Ctrl-o` goes on to the
/// place before it and says why, and `Ctrl-p` does not stop there either.
#[test]
fn a_place_in_a_deleted_file_is_skipped() {
    let mut app = app_over_source("jump_list_deleted", "many.rs", MANY);
    let dir = fixture_dir_path("jump_list_deleted");
    let gone = dir.join("gone.log");
    let last = dir.join("last.log");
    fs::write(&gone, "one\n").expect("write gone.log");
    fs::write(&last, "two\n").expect("write last.log");
    cursor_to(&mut app, 13, 11);
    e(&mut app, &gone);
    e(&mut app, &last);
    assert_eq!(shown(&app), "last.log");
    fs::remove_file(&gone).expect("delete gone.log");
    key(&mut app, KeyCode::Char('t'));

    ctrl(&mut app, KeyCode::Char('o'));
    assert_eq!(shown(&app), "many.rs");
    assert_eq!(place(&app), (13, 11));
    assert_eq!(
        message(&app),
        Some("gone.log is gone: the jump list skips it")
    );

    ctrl(&mut app, KeyCode::Char('p'));
    assert_eq!(shown(&app), "last.log");
}

/// A file that is now shorter than the row of its place opens on its last
/// line.
#[test]
fn a_file_now_shorter_than_the_row_opens_on_its_last_line() {
    let mut app = app_over_source("jump_list_shorter", "many.rs", MANY);
    let dir = fixture_dir_path("jump_list_shorter");
    let other = dir.join("other.log");
    fs::write(&other, "one\n").expect("write other.log");
    cursor_to(&mut app, 13, 11);
    e(&mut app, &other);
    fs::write(dir.join("many.rs"), "fn a() {}\nfn b() {}\nfn c() {}\n").expect("shorten many.rs");
    key(&mut app, KeyCode::Char('t'));

    ctrl(&mut app, KeyCode::Char('o'));
    assert_eq!(shown(&app), "many.rs");
    assert_eq!(cursor_source(&app), 2, "the last line");
}

/// The list keeps the newest 100 places: 120 jumps give 100 back steps,
/// and the oldest place, where the first jump started, is gone.
#[test]
fn the_list_keeps_the_newest_hundred_places() {
    let mut app = app_over_source("jump_list_limit", "many.rs", MANY);
    cursor_to(&mut app, 13, 11);
    for _ in 0..120 {
        key(&mut app, KeyCode::Char('D'));
    }

    let mut steps = 0;
    for _ in 0..500 {
        let before = place(&app);
        ctrl(&mut app, KeyCode::Char('o'));
        if place(&app) == before {
            break;
        }
        steps += 1;
    }
    assert_eq!(steps, 100);
    assert_ne!(place(&app), (13, 11), "the oldest place is gone");
}

/// `:e` from a pane that shows no file records no place: `Ctrl-o` then has
/// nowhere to go, and says nothing.
#[test]
fn e_from_a_pane_with_no_file_records_no_place() {
    let (mut app, dir) = app_over_nested("jump_list_no_file");
    e(&mut app, &dir.join("z.log"));
    assert_eq!(shown(&app), "z.log");
    key(&mut app, KeyCode::Char('t'));

    ctrl(&mut app, KeyCode::Char('o'));
    assert_eq!(shown(&app), "z.log");
    assert_eq!(message(&app), None);
}
