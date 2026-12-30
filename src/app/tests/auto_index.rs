//! The project index on its own (#741): recon that starts on the root
//! folder of a project scans the project, as `:index` does, with no
//! command.
//!
//! Each app starts as `main` starts it: `App::new`, then
//! `with_auto_index`. Under test the scan reads one file for each poll.

use super::palette::run;
use super::project_index::{project, put};
use super::*;
use crate::project_index::Entry;
use crate::syntax::Kind;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// A home folder that holds no project.
const HOME: &str = "/nowhere/home";

/// An app that starts as `main` starts it: `App::new`, then
/// `with_auto_index`. `before` changes the app between the two, as a test
/// needs. The home folder is [`HOME`] unless `before` changes it.
fn start(startup: &Startup, before: impl FnOnce(&mut App)) -> App<'static> {
    let mut app = App::new(startup);
    app.home = Some(HOME.to_string());
    before(&mut app);
    app.with_auto_index(&startup.config)
}

/// The startup of recon on `path`.
fn on(path: &Path) -> Startup {
    Startup::from(Config {
        path: Some(path.display().to_string()),
        ..Config::default()
    })
}

/// `startup`, that keeps the index of each project in the folder `cache`.
fn cached(startup: Startup, cache: &Path) -> Startup {
    Startup {
        index_cache: Some(cache.to_path_buf()),
        ..startup
    }
}

/// An app that starts on `path`.
fn started_on(path: &Path) -> App<'static> {
    start(&on(path), |_| {})
}

/// A project of 4 source files: more than a limit of 3.
pub(super) fn large_project(name: &str) -> PathBuf {
    let root = project(name);
    put(&root, "src/a.rs", "pub fn a() {}\n");
    put(&root, "src/b.rs", "pub fn b() {}\n");
    root
}

/// Poll the scan that runs until it is done. A scan on threads can have
/// nothing new at a poll: then wait a little.
pub(super) fn finish_scan(app: &mut App) {
    let start = Instant::now();
    while app.indexing_text().is_some() {
        if !app.poll_index() {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "the scan never finished"
        );
    }
}

/// recon that starts on the root of a project scans it: the status row
/// shows the progress, as for `:index`, but no result when the scan is
/// done. Then the index serves a jump to another file of the project.
#[test]
fn recon_started_on_a_project_root_indexes_the_project() {
    let root = project("auto_index_root");
    let mut app = started_on(&root);

    assert_eq!(status_line(&mut app), "index 0/2 files");
    finish_scan(&mut app);

    assert_eq!(status(&app), None, "no result on the status row");
    let found = app.project_definitions("helper").expect("an index");
    assert!(found.complete);
    assert_eq!(
        found.entries,
        [Entry {
            path: root.join("src/lib.rs"),
            row: 0,
            kind: Kind::Function,
            parent: String::new(),
        }]
    );
}

/// recon that starts on a file does not scan, even a file at the root of
/// a project: `:index` is there for it.
#[test]
fn recon_started_on_a_file_does_not_index() {
    let root = project("auto_index_file");
    let app = started_on(&root.join("src/lib.rs"));

    assert_eq!(app.indexing_text(), None);
}

/// recon that starts on a folder with source files but no project marker
/// does not scan: a folder of notes or downloads is not a project.
#[test]
fn recon_started_on_a_folder_with_no_marker_does_not_index() {
    let folder = fixture_dir("auto_index_no_marker");
    put(&folder, "src/lib.rs", "pub fn helper() {}\n");
    let app = started_on(&folder);

    assert_eq!(app.indexing_text(), None);
}

/// recon that starts on a folder inside a project does not scan: only the
/// folder itself counts, not the folders above it.
#[test]
fn recon_started_on_a_subfolder_of_a_project_does_not_index() {
    let root = project("auto_index_subfolder");
    let app = started_on(&root.join("src"));

    assert_eq!(app.indexing_text(), None);
}

/// recon that starts on the home folder does not scan, even when the home
/// folder holds `.git`, as it does for people who keep their dotfiles in
/// git: it holds much more than one project.
#[test]
fn recon_started_on_the_home_folder_does_not_index() {
    let home = project("auto_index_home");
    let app = start(&on(&home), |app| {
        app.home = Some(home.display().to_string());
    });

    assert_eq!(app.indexing_text(), None);
}

/// `[index] auto = false` keeps recon from scanning a project root on its
/// own. `:index` still scans it.
#[test]
fn index_auto_off_does_not_index() {
    let root = project("auto_index_off");
    let startup = Startup::from(Config {
        path: Some(root.display().to_string()),
        index_auto: Some(false),
        ..Config::default()
    });
    let mut app = start(&startup, |_| {});

    assert_eq!(app.indexing_text(), None);
    run(&mut app, "index");
    assert_eq!(status_line(&mut app), "index 0/2 files");
}

/// A project with more source files than the limit is too large to scan
/// on its own: the scan stops, the status row says so, and recon saves no
/// index of the project. `:index` scans all of it.
#[test]
fn a_project_over_the_limit_is_not_indexed() {
    let root = large_project("auto_index_large");
    let cache = fixture_dir("auto_index_large_cache");
    let mut app = start(&cached(on(&root), &cache), |app| app.indexing.limit = 3);

    finish_scan(&mut app);

    assert_eq!(
        status(&app),
        Some("project is large: use :index to scan it")
    );
    assert!(app.project_definitions("helper").is_none());
    let saved = app.indexing.cache.as_ref().expect("a cache").load(&root);
    assert!(saved.is_none(), "no index on disk");

    run(&mut app, "index");
    assert_eq!(status_line(&mut app), "index 0/4 files");
}

/// On threads too, the walk stops the scan of a project over the limit.
#[test]
fn a_project_over_the_limit_stops_the_scan_on_threads() {
    let root = large_project("auto_index_large_threads");
    let mut app = start(&on(&root), |app| {
        app.indexing.on_threads = true;
        app.indexing.limit = 3;
    });

    finish_scan(&mut app);

    assert_eq!(
        status(&app),
        Some("project is large: use :index to scan it")
    );
    assert!(app.project_definitions("helper").is_none());
}

/// A project with an index on disk scans on its own at any size: the scan
/// reads only the files that changed. It shows its progress, and no
/// result.
#[test]
fn a_saved_index_lifts_the_limit() {
    let root = large_project("auto_index_saved");
    let cache = fixture_dir("auto_index_saved_cache");
    let mut first = App::new(&cached(on(&root), &cache));
    run(&mut first, "index");
    finish_scan(&mut first);

    let mut app = start(&cached(on(&root), &cache), |app| app.indexing.limit = 3);

    assert_eq!(status_line(&mut app), "index 0/4 files");
    finish_scan(&mut app);
    assert_eq!(status(&app), None, "no result on the status row");
    assert!(
        app.project_definitions("helper")
            .expect("an index")
            .complete
    );
}

/// `:index` while the scan that started on its own runs does not start
/// the scan again, but the user asked for it: its result shows at the end.
#[test]
fn index_during_the_automatic_scan_shows_its_result() {
    let root = project("auto_index_then_index");
    let mut app = started_on(&root);
    app.poll_index();

    run(&mut app, "index");
    assert_eq!(status_line(&mut app), "index 1/2 files");
    finish_scan(&mut app);

    let report = status(&app).expect("a result");
    assert!(
        report.starts_with("index: 2 files (2 read), 3 code items, "),
        "{report}"
    );
}

/// recon on a `--files-from` list does not scan, even when the list names
/// a project marker: the folder of links is not a project.
#[test]
fn recon_on_a_files_from_list_does_not_index() {
    let root = project("auto_index_files_from");
    let list = format!("{}\n", root.join(".git").display());
    let links = crate::files_from::LinkDir::start(
        &fixture_dir("auto_index_files_from_tmp"),
        std::io::Cursor::new(list),
        false,
    )
    .expect("started");
    let start = Instant::now();
    while !links.path().join(".git").exists() {
        assert!(start.elapsed() < Duration::from_secs(5), "no link");
        std::thread::sleep(Duration::from_millis(5));
    }
    let mut config = Config::default();
    config.list_files_into(links.path());
    let startup = Startup::from(config);
    let app = App::new(&startup)
        .with_links(Some(links))
        .with_auto_index(&startup.config);

    assert_eq!(app.indexing_text(), None);
}
