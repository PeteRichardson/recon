//! The top border names the code item that holds the cursor (#797).

use super::definition::app_over_source;
use super::*;
use std::time::Instant;

/// Wait for the background scan of the file in the view, as the run loop
/// does.
fn scanned(app: &mut App) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !app.document.has_code_items() {
        assert!(Instant::now() < deadline, "the scan gave no answer");
        app.poll_code_items();
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// The name on the top border of the file view: the part in its style.
fn named(app: &mut App) -> String {
    let buf = frame_in(app, AREA);
    (app.view_area.left()..app.view_area.right())
        .map(|x| &buf[(x, 0)])
        .filter(|cell| cell.fg == Color::Yellow)
        .map(ratatui::buffer::Cell::symbol)
        .collect()
}

const SOURCE: &str = "\
use std::fmt;

fn helper() {
    one();
}

fn main() {
    helper();
}
";

#[test]
fn the_top_border_names_the_code_item_that_holds_the_cursor() {
    let mut app = app_over_source("code_item_cursor", "one.rs", SOURCE);
    scanned(&mut app);

    let mut names = Vec::new();
    for _ in 0..9 {
        names.push(named(&mut app));
        key(&mut app, KeyCode::Char('j'));
    }

    assert_eq!(
        names,
        [
            "", "", "helper", "helper", "helper", "", "main", "main", "main"
        ]
    );
    let top = rendered_in(&mut app, AREA);
    let top = top.lines().next().unwrap_or_default();
    assert!(top.contains("one.rs › main"), "{top}");
}

/// The file shows before its scan runs: the load starts nothing, and the
/// first frame has no name.
#[test]
fn the_file_shows_before_the_scan_has_its_answer() {
    let mut app = app_over_source("code_item_late", "one.rs", SOURCE);
    key(&mut app, KeyCode::Char('G'));

    assert!(!app.document.has_code_items());
    assert_eq!(named(&mut app), "");
    assert_eq!(view_lines(&app)[2], "fn helper() {");

    scanned(&mut app);
    assert_eq!(named(&mut app), "main");
}

#[test]
fn a_jump_gives_the_code_item_it_lands_in() {
    let mut app = app_over_source("code_item_jump", "one.rs", SOURCE);
    scanned(&mut app);
    super::definition::cursor_to(&mut app, 7, 4);
    assert_eq!(named(&mut app), "main");

    key(&mut app, KeyCode::Char('D'));

    assert_eq!(cursor_source(&app), 2);
    assert_eq!(named(&mut app), "helper");
}

/// The cursor's row in the view is not its line in the file.
#[test]
fn a_filter_that_hides_lines_does_not_move_the_name() {
    let mut app = app_over_source("code_item_hidden", "one.rs", SOURCE);
    scanned(&mut app);
    app.add_filter("one|helper\\(\\);").expect("valid");
    app.set_mode(Mode::FilteredOnly);
    app.refresh_view();
    assert_eq!(view_lines(&app), ["    one();", "    helper();"]);

    key(&mut app, KeyCode::Char('g'));
    assert_eq!(named(&mut app), "helper");
    key(&mut app, KeyCode::Char('j'));
    assert_eq!(named(&mut app), "main");
}

/// A walk through the explorer scans nothing and names nothing. A file that
/// had the focus keeps its name until another file shows.
#[test]
fn only_a_file_that_had_the_focus_has_a_name() {
    let mut app = app_over_source("code_item_focus", "one.rs", SOURCE);
    app.focus = Focus::Explorer;
    for _ in 0..3 {
        app.poll_code_items();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!app.document.has_code_items());

    focus_file_view(&mut app);
    key(&mut app, KeyCode::Char('G'));
    scanned(&mut app);
    assert_eq!(named(&mut app), "main");
    app.focus = Focus::Explorer;
    assert_eq!(named(&mut app), "main");

    let path = app.view.filename().to_path_buf();
    let other = path.with_file_name("two.rs");
    fs::write(&other, SOURCE).expect("write fixture");
    for preview in [other, path] {
        app.perform_widget_action(Action::Preview(preview));
        app.document.scanned_code_items();
        assert_eq!(named(&mut app), "");
    }
}

#[test]
fn the_setting_turns_the_name_and_its_scan_off() {
    let path = fixture_dir("code_item_off").join("one.rs");
    fs::write(&path, SOURCE).expect("write fixture");
    let mut app = App::new(&Startup::from(Config {
        path: Some(path.display().to_string()),
        code_item: Some(false),
        ..Config::default()
    }));
    focus_file_view(&mut app);
    key(&mut app, KeyCode::Char('G'));
    app.poll_code_items();
    app.document.scanned_code_items();

    assert_eq!(named(&mut app), "");
}

/// An answer for the lines before must not name the lines after.
#[test]
fn a_scan_that_runs_when_the_lines_change_is_dropped() {
    let mut app = app_over_source("code_item_reload", "one.rs", SOURCE);
    app.poll_code_items();
    let path = app.view.filename().to_path_buf();
    fs::write(&path, format!("\n\n\n\n\n\n{SOURCE}")).expect("write fixture");
    app.perform_widget_action(Action::Load(path));
    focus_file_view(&mut app);

    scanned(&mut app);
    super::definition::cursor_to(&mut app, 7, 0);
    assert_eq!(named(&mut app), "");
    super::definition::cursor_to(&mut app, 8, 0);
    assert_eq!(named(&mut app), "helper");
}

/// Each append would need a scan of the whole file again.
#[test]
fn a_followed_file_is_not_scanned() {
    let mut app = app_over_source("code_item_follow", "one.rs", SOURCE);
    ctrl(&mut app, KeyCode::Char('t'));
    assert!(status_line(&mut app).contains(" FOLLOW "));
    for _ in 0..3 {
        app.poll_code_items();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!app.document.has_code_items());

    ctrl(&mut app, KeyCode::Char('t'));
    scanned(&mut app);
}
