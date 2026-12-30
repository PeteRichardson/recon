//! `:index` (#739): scan the code items of the whole project into an
//! index, so that a jump can find a definition in another file (#740).
//!
//! Under test the scan runs in the caller's thread, one file for each
//! poll, so the progress the status row shows is the same on each run.

use super::palette::run;
use super::*;
use crate::project_index::Entry;
use crate::syntax::Kind;
use std::path::{Path, PathBuf};

/// A project in a fresh fixture folder: a `.git` folder marks its root,
/// and `src/` holds two Rust files with three code items between them.
/// The root is absolute, as the paths in the index are.
pub(super) fn project(name: &str) -> PathBuf {
    let root = std::path::absolute(fixture_dir(name)).expect("absolute root");
    fs::create_dir(root.join(".git")).expect("create .git");
    fs::create_dir(root.join("src")).expect("create src");
    fs::write(
        root.join("src/lib.rs"),
        "pub fn helper() {}\n\npub struct Shape;\n",
    )
    .expect("write lib.rs");
    fs::write(root.join("src/main.rs"), "fn main() {\n    helper();\n}\n").expect("write main.rs");
    root
}

/// An app with `file` in the view.
pub(super) fn app_over(file: &Path) -> App<'static> {
    App::new(&Startup::from(Config {
        path: Some(file.display().to_string()),
        ..Config::default()
    }))
}

/// Poll the scan `:index` started until it reports its result. A scan on
/// threads can have nothing new at a poll: then wait a little.
pub(super) fn finish_index(app: &mut App) -> String {
    let start = std::time::Instant::now();
    loop {
        let moved = app.poll_index();
        if let Some(text) = status(app).filter(|text| text.starts_with("index: ")) {
            return text.to_string();
        }
        assert!(
            start.elapsed() < std::time::Duration::from_secs(20),
            "the scan never finished"
        );
        if !moved {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
}

/// `:index` scans every source file of the project that holds the file in
/// the view, and says how many files it found, how many of them it read,
/// how many code items they hold and how long that took.
#[test]
fn index_reports_the_files_and_code_items_of_the_project() {
    let root = project("project_index_report");
    let mut app = app_over(&root.join("src/main.rs"));

    run(&mut app, "index");

    assert!(app.prompt.is_none(), "the palette is still open");
    let report = finish_index(&mut app);
    assert!(
        report.starts_with("index: 2 files (2 read), 3 code items, ") && report.ends_with(" s"),
        "{report}"
    );
}

/// After the scan, the index finds a code item in a file that is not
/// open: `helper` is in `src/lib.rs`, and the view shows `src/main.rs`.
#[test]
fn the_index_finds_a_definition_in_another_file() {
    let root = project("project_index_lookup");
    let mut app = app_over(&root.join("src/main.rs"));
    run(&mut app, "index");
    finish_index(&mut app);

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

/// The scan reads a `.h` file with the language its text shows (#768): a
/// C++ class in a header is in the index, which the Objective-C grammar
/// did not find.
#[test]
fn the_index_finds_a_class_in_a_cpp_header() {
    let root = project("project_index_cpp_header");
    put(
        &root,
        "include/store.h",
        "#pragma once\n\nclass Db {\n public:\n  int open(const char *path);\n};\n",
    );
    let mut app = app_over(&root.join("src/main.rs"));
    run(&mut app, "index");
    finish_index(&mut app);

    let found = app.project_definitions("Db").expect("an index");

    assert_eq!(
        found.entries,
        [Entry {
            path: root.join("include/store.h"),
            row: 2,
            kind: Kind::Class,
            parent: String::new(),
        }]
    );
}

/// Write `body` to `root/relative`, and make the folders it needs.
pub(super) fn put(root: &Path, relative: &str, body: &str) {
    let path = root.join(relative);
    fs::create_dir_all(path.parent().expect("a parent")).expect("create folders");
    fs::write(path, body).expect("write file");
}

/// The scan passes over what the project's `.gitignore` and `.ignore`
/// files name, and over hidden files and folders, as a search of the
/// project does.
#[test]
fn the_scan_skips_ignored_and_hidden_files() {
    let root = project("project_index_ignored");
    put(&root, ".gitignore", "/target/\ngenerated.rs\n");
    put(&root, ".ignore", "vendored.rs\n");
    put(&root, "target/debug/build.rs", "fn in_target() {}\n");
    put(&root, "src/generated.rs", "fn in_generated() {}\n");
    put(&root, "src/vendored.rs", "fn in_vendored() {}\n");
    put(&root, ".hidden/secret.rs", "fn in_hidden_folder() {}\n");
    put(&root, "src/.dot.rs", "fn in_hidden_file() {}\n");
    let mut app = app_over(&root.join("src/main.rs"));

    run(&mut app, "index");

    let report = finish_index(&mut app);
    assert!(
        report.starts_with("index: 2 files (2 read), 3 code items, "),
        "{report}"
    );
    for name in [
        "in_target",
        "in_generated",
        "in_vendored",
        "in_hidden_folder",
        "in_hidden_file",
    ] {
        let found = app.project_definitions(name).expect("an index");
        assert_eq!(found.entries, [], "{name}");
    }
}

/// The scan reads only the files a grammar claims. A file whose name
/// tells that no grammar claims it is not even listed; a binary file and
/// a file larger than the view reads are not counted; a script with no
/// extension is read, and its first line names its grammar.
#[test]
fn the_scan_reads_only_source_files() {
    let root = project("project_index_source_only");
    put(&root, "notes.txt", "fn in_notes() {}\n");
    put(&root, "logo.png", "fn in_png() {}\n");
    put(&root, "run.log", "fn in_log() {}\n");
    put(&root, "src/binary.rs", "fn in_binary() {}\n\0\n");
    let padding = "// padding\n"
        .repeat(usize::try_from(crate::views::read::MAX_PREVIEW_BYTES).expect("fits") / 11 + 1);
    put(&root, "src/big.rs", &format!("fn in_big() {{}}\n{padding}"));
    put(
        &root,
        "bin/tool",
        "#!/usr/bin/env python3\ndef in_script():\n    pass\n",
    );
    let mut app = app_over(&root.join("src/main.rs"));

    run(&mut app, "index");
    app.poll_index();

    // lib.rs, main.rs, binary.rs, big.rs and the script: not the text
    // file, the image or the log.
    assert_eq!(status_line(&mut app), "index 1/5 files");
    let report = finish_index(&mut app);
    assert!(
        report.starts_with("index: 3 files (5 read), 4 code items, "),
        "{report}"
    );
    for name in ["in_notes", "in_png", "in_log", "in_binary", "in_big"] {
        let found = app.project_definitions(name).expect("an index");
        assert_eq!(found.entries, [], "{name}");
    }
    let found = app.project_definitions("in_script").expect("an index");
    assert_eq!(
        found.entries,
        [Entry {
            path: root.join("bin/tool"),
            row: 1,
            kind: Kind::Function,
            parent: String::new(),
        }]
    );
}

/// While the scan runs, the status row shows how many files it read of
/// the files it found; at the end, the result.
#[test]
fn the_status_row_shows_the_progress_of_the_scan() {
    let root = project("project_index_progress");
    let mut app = app_over(&root.join("src/main.rs"));

    run(&mut app, "index");
    assert_eq!(status_line(&mut app), "index 0/2 files");
    app.poll_index();
    assert_eq!(status_line(&mut app), "index 1/2 files");
    app.poll_index();

    assert!(
        status_line(&mut app).starts_with("index: 2 files (2 read), 3 code items, "),
        "{}",
        status_line(&mut app)
    );
}

/// `:index` while the scan of the same project runs does not start it
/// again: the status row goes on with its progress.
#[test]
fn index_during_its_scan_goes_on_with_the_scan() {
    let root = project("project_index_again_during");
    let mut app = app_over(&root.join("src/main.rs"));
    run(&mut app, "index");
    app.poll_index();

    run(&mut app, "index");

    assert!(app.prompt.is_none(), "the palette is still open");
    assert_eq!(status_line(&mut app), "index 1/2 files");
    app.poll_index();
    assert!(
        status_line(&mut app).starts_with("index: 2 files (2 read), "),
        "{}",
        status_line(&mut app)
    );
}

/// One scan runs at a time: `:index` of another project while a scan runs
/// says which project the scan reads, and starts nothing.
#[test]
fn index_of_another_project_waits_for_the_scan() {
    let first = project("project_index_busy_first");
    let second = project("project_index_busy_second");
    let mut app = app_over(&first.join("src/main.rs"));
    run(&mut app, "index");
    run(
        &mut app,
        &format!("e {}", second.join("src/main.rs").display()),
    );

    run(&mut app, "index");

    let error = app.prompt.as_ref().and_then(|prompt| prompt.error.clone());
    assert_eq!(
        error.as_deref(),
        Some("index: a scan of project_index_busy_first is running")
    );
}

/// `:index` after a scan scans the project again, and reads only the
/// files that are new or changed since. The index serves, complete, during
/// the scan, and takes in each file the scan reads. The test scan reads
/// the files in the order of their paths: `src/extra.rs` first.
#[test]
fn index_again_reads_only_new_and_changed_files() {
    let root = project("project_index_again_after");
    let mut app = app_over(&root.join("src/main.rs"));
    run(&mut app, "index");
    finish_index(&mut app);
    put(&root, "src/extra.rs", "fn added() {}\n");

    run(&mut app, "index");
    let old = app.project_definitions("helper").expect("an index");
    assert!(old.complete);
    assert_eq!(old.entries.len(), 1);
    let added = app.project_definitions("added").expect("an index");
    assert_eq!(added.entries, [], "the scan did not read extra.rs yet");
    app.poll_index();

    assert_eq!(status_line(&mut app), "index 1/3 files");
    let added = app.project_definitions("added").expect("an index");
    assert!(added.complete);
    assert_eq!(added.entries.len(), 1);
    let report = finish_index(&mut app);
    assert!(
        report.starts_with("index: 3 files (1 read), 4 code items, "),
        "{report}"
    );
}

/// Each project has its own index for the session: a lookup uses the
/// index of the project that holds the file in the view.
#[test]
fn each_project_has_its_own_index() {
    let first = project("project_index_own_first");
    let second = project("project_index_own_second");
    let mut app = app_over(&first.join("src/main.rs"));
    run(&mut app, "index");
    finish_index(&mut app);
    run(
        &mut app,
        &format!("e {}", second.join("src/main.rs").display()),
    );
    run(&mut app, "index");
    finish_index(&mut app);

    let found = app.project_definitions("helper").expect("an index");
    assert_eq!(found.entries[0].path, second.join("src/lib.rs"));
    run(
        &mut app,
        &format!("e {}", first.join("src/main.rs").display()),
    );
    let found = app.project_definitions("helper").expect("an index");
    assert_eq!(found.entries[0].path, first.join("src/lib.rs"));
}

/// With no file in the view, `:index` scans the project of the explorer's
/// folder: here the view shows the listing of `inner/`, a project of its
/// own, and the scan reads all of `outer/`.
#[test]
fn with_no_file_open_index_scans_the_project_of_the_folder() {
    let outer = project("project_index_folder");
    put(&outer, "inner/.git/HEAD", "");
    put(&outer, "inner/lib.rs", "fn inner() {}\n");
    let mut app = app_over(&outer);
    // From `.git` down to `inner/`.
    key(&mut app, KeyCode::Char('j'));
    assert!(app.view.showing_directory(), "the view shows a folder");
    assert_eq!(app.view.filename(), outer.join("inner"));

    run(&mut app, "index");

    let report = finish_index(&mut app);
    assert!(
        report.starts_with("index: 3 files (3 read), 4 code items, "),
        "{report}"
    );
}

/// One file and one code item: no plural.
#[test]
fn index_of_one_file_says_one_file() {
    let root = std::path::absolute(fixture_dir("project_index_one")).expect("absolute root");
    fs::create_dir(root.join(".git")).expect("create .git");
    put(&root, "lib.rs", "fn only() {}\n");
    let mut app = app_over(&root.join("lib.rs"));

    run(&mut app, "index");

    assert_eq!(status_line(&mut app), "index 0/1 file");
    let report = finish_index(&mut app);
    assert!(
        report.starts_with("index: 1 file (1 read), 1 code item, "),
        "{report}"
    );
}

/// A lookup reads a file again when it changed after the scan, and drops
/// a file that is gone.
#[test]
fn a_lookup_reads_a_changed_file_again() {
    let root = project("project_index_fresh");
    let mut app = app_over(&root.join("src/main.rs"));
    run(&mut app, "index");
    finish_index(&mut app);

    put(&root, "src/lib.rs", "\n\npub fn helper() {}\n");

    let found = app.project_definitions("helper").expect("an index");
    assert_eq!(
        found.entries,
        [Entry {
            path: root.join("src/lib.rs"),
            row: 2,
            kind: Kind::Function,
            parent: String::new(),
        }]
    );
    let shape = app.project_definitions("Shape").expect("an index");
    assert_eq!(shape.entries, [], "Shape left lib.rs");

    fs::remove_file(root.join("src/lib.rs")).expect("remove lib.rs");

    let found = app.project_definitions("helper").expect("an index");
    assert_eq!(found.entries, []);
}

/// A name that left every file of the index comes back when a changed
/// file defines it again. A lookup reads again only the files that hold
/// the name it looks up: here the lookup of `main` reads `src/main.rs`.
#[test]
fn a_name_that_left_every_file_comes_back() {
    let root = project("project_index_back");
    let mut app = app_over(&root.join("src/main.rs"));
    run(&mut app, "index");
    finish_index(&mut app);

    put(&root, "src/lib.rs", "pub fn helper() {}\n");
    let shape = app.project_definitions("Shape").expect("an index");
    assert_eq!(shape.entries, [], "Shape left lib.rs");

    put(
        &root,
        "src/main.rs",
        "fn main() {\n    helper();\n}\n\nstruct Shape;\n",
    );
    app.project_definitions("main").expect("an index");

    let shape = app.project_definitions("Shape").expect("an index");
    assert_eq!(
        shape.entries,
        [Entry {
            path: root.join("src/main.rs"),
            row: 4,
            kind: Kind::Struct,
            parent: String::new(),
        }]
    );
}

/// With no index and no scan, a lookup has nothing. During the first
/// scan it has what the scan found so far, and says the index is not
/// complete. The test scan reads the files in the order of their paths.
#[test]
fn a_lookup_during_the_first_scan_is_not_complete() {
    let root = project("project_index_partial");
    let mut app = app_over(&root.join("src/main.rs"));
    assert!(app.project_definitions("helper").is_none(), "no index yet");

    run(&mut app, "index");
    let before = app.project_definitions("helper").expect("a scan");
    assert!(!before.complete);
    assert_eq!(before.entries, []);
    app.poll_index();
    let found = app.project_definitions("helper").expect("a scan");

    assert!(!found.complete);
    assert_eq!(found.entries.len(), 1, "src/lib.rs comes first");
}

/// The scan on worker threads, as it runs outside the tests, finds the
/// same files and code items.
#[test]
fn the_scan_on_threads_finds_the_same() {
    let root = project("project_index_threads");
    put(&root, ".gitignore", "generated.rs\n");
    put(&root, "src/generated.rs", "fn in_generated() {}\n");
    let mut app = app_over(&root.join("src/main.rs"));
    app.indexing.on_threads = true;

    run(&mut app, "index");

    let report = finish_index(&mut app);
    assert!(
        report.starts_with("index: 2 files (2 read), 3 code items, "),
        "{report}"
    );
    let found = app.project_definitions("helper").expect("an index");
    assert_eq!(found.entries[0].path, root.join("src/lib.rs"));
}
