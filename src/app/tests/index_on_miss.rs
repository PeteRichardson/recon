//! The project index on a miss (#742): a `D` that finds no definition in
//! the file, in a project with no index, starts the scan of the project,
//! as `:index` does. The end of the scan says whether the index has the
//! name; recon does not move the cursor by itself.
//!
//! Under test the scan reads one file for each poll.

use super::auto_index::{finish_scan, large_project};
use super::definition::cursor_to;
use super::definition_project::place;
use super::palette::run;
use super::project_index::{app_over, project, put};
use super::*;

/// `app` over a `main.rs` that uses `helper`, which it does not define:
/// the view focused, and the cursor on the use.
fn on_the_use(mut app: App<'static>) -> App<'static> {
    key(&mut app, KeyCode::Char('t'));
    cursor_to(&mut app, 1, 4);
    assert_eq!(app.word_under_cursor().as_deref(), Some("helper"));
    app
}

/// A `D` that finds nothing in the file, with no index, starts the scan
/// of the project. The end of the scan says that the index has the name,
/// and the cursor stays where it is: the next `D` goes there.
#[test]
fn a_miss_with_no_index_starts_the_scan() {
    let root = project("index_on_miss_starts");
    let mut app = on_the_use(app_over(&root.join("src/main.rs")));

    key(&mut app, KeyCode::Char('D'));

    assert_eq!(
        status(&app),
        Some("no definition in this file; indexing project…")
    );
    assert_eq!(app.indexing_text().as_deref(), Some("index 0/2 files"));
    finish_scan(&mut app);
    assert_eq!(
        status(&app),
        Some("helper found in the project index: press D again")
    );
    assert_eq!(shown(&app), "main.rs", "the cursor does not move");
    assert_eq!(place(&app), (1, 4));

    key(&mut app, KeyCode::Char('D'));
    assert_eq!(shown(&app), "lib.rs");
    assert_eq!(status(&app), Some("definition 1/1"));
}

/// A second miss while the scan runs starts no other scan: the scan goes
/// on, and the second miss says that the index is not complete. The end
/// of the scan answers for the last name that `D` did not find.
#[test]
fn a_second_miss_during_the_scan_starts_no_other_scan() {
    let root = project("index_on_miss_second");
    put(
        &root,
        "src/main.rs",
        "fn main() {\n    helper();\n    missing();\n}\n",
    );
    let mut app = on_the_use(app_over(&root.join("src/main.rs")));
    key(&mut app, KeyCode::Char('D'));
    app.poll_index();

    cursor_to(&mut app, 2, 4);
    key(&mut app, KeyCode::Char('D'));

    assert_eq!(
        status(&app),
        Some("no definition of missing in the project (index not complete)")
    );
    assert_eq!(app.indexing_text().as_deref(), Some("index 1/2 files"));
    finish_scan(&mut app);
    assert_eq!(
        status(&app),
        Some("no definition of missing in the project")
    );
}

/// The hint that a `D` with no index gives when no scan starts.
const HINT: &str = "no definition of helper in this file (use :index to look in the project)";

/// A miss in a project whose root is the home folder starts no scan, as
/// at startup: the home folder holds much more than one project. The
/// status row gives the hint in its place.
#[test]
fn a_miss_in_the_home_folder_starts_no_scan() {
    let root = project("index_on_miss_home");
    let mut app = on_the_use(app_over(&root.join("src/main.rs")));
    app.home = Some(root.display().to_string());

    key(&mut app, KeyCode::Char('D'));

    assert_eq!(status(&app), Some(HINT));
    assert_eq!(app.indexing_text(), None);
}

/// A miss in a file with no project marker in its folder or above starts
/// no scan: a folder of notes or downloads is not a project.
#[test]
fn a_miss_with_no_project_marker_starts_no_scan() {
    let folder = crate::fixtures::fixture_dir_under(&std::env::temp_dir(), "index_on_miss_none");
    let folder = std::path::absolute(folder).expect("absolute folder");
    put(&folder, "main.rs", "fn main() {\n    helper();\n}\n");
    put(&folder, "lib.rs", "pub fn helper() {}\n");
    let mut app = on_the_use(app_over(&folder.join("main.rs")));

    key(&mut app, KeyCode::Char('D'));

    assert_eq!(status(&app), Some(HINT));
    assert_eq!(app.indexing_text(), None);
}

/// `[index] auto = false` keeps a miss from starting the scan, as it keeps
/// recon from starting it at startup.
#[test]
fn index_auto_off_starts_no_scan_on_a_miss() {
    let root = project("index_on_miss_auto_off");
    let mut app = on_the_use(App::new(&Startup::from(Config {
        path: Some(root.join("src/main.rs").display().to_string()),
        index_auto: Some(false),
        ..Config::default()
    })));

    key(&mut app, KeyCode::Char('D'));

    assert_eq!(status(&app), Some(HINT));
    assert_eq!(app.indexing_text(), None);
}

/// A project with more source files than the limit is too large to scan
/// with no command: the scan that a miss starts stops, as at startup.
#[test]
fn a_miss_in_a_project_over_the_limit_says_it_is_large() {
    let root = large_project("index_on_miss_large");
    let mut app = on_the_use(app_over(&root.join("src/main.rs")));
    app.indexing.limit = 3;

    key(&mut app, KeyCode::Char('D'));
    finish_scan(&mut app);

    assert_eq!(
        status(&app),
        Some("project is large: use :index to scan it")
    );
    assert!(app.project_definitions("helper").is_none());
}

/// A project with an index on disk: a miss loads it, and the index serves,
/// complete, at once. So the same `D` goes to the definition, and the scan
/// that reads the changed files goes on.
#[test]
fn a_miss_with_a_saved_index_goes_to_the_definition_at_once() {
    let root = project("index_on_miss_saved");
    let cache = fixture_dir("index_on_miss_saved_cache");
    let startup = Startup {
        index_cache: Some(cache),
        ..Startup::from(Config {
            path: Some(root.join("src/main.rs").display().to_string()),
            ..Config::default()
        })
    };
    let mut first = App::new(&startup);
    run(&mut first, "index");
    finish_scan(&mut first);

    let mut app = on_the_use(App::new(&startup));
    key(&mut app, KeyCode::Char('D'));

    assert_eq!(shown(&app), "lib.rs");
    assert_eq!(status(&app), Some("definition 1/1"));
    assert!(app.indexing_text().is_some(), "the scan goes on");
}
