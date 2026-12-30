//! The index of a project on disk (#743): `:index` in a new session takes
//! up the index that an earlier session saved, and reads only the files
//! that are new or changed since.

use super::palette::run;
use super::project_index::{finish_index, project, put};
use super::*;
use crate::project_index::Entry;
use crate::syntax::Kind;
use std::path::{Path, PathBuf};

/// An app with `file` in the view, that keeps the index of each project in
/// the folder `cache`.
fn app_cached(file: &Path, cache: &Path) -> App<'static> {
    App::new(&Startup {
        index_cache: Some(cache.to_path_buf()),
        ..Startup::from(Config {
            path: Some(file.display().to_string()),
            ..Config::default()
        })
    })
}

/// `:index` in the project of `file`, in a new session that keeps its
/// index in `cache`: the report of the scan, and the app.
fn index_again(file: &Path, cache: &Path) -> (String, App<'static>) {
    let mut app = app_cached(file, cache);
    run(&mut app, "index");
    (finish_index(&mut app), app)
}

/// `:index` in a new session takes up the index that the last session
/// saved: the index serves, complete, before the scan reads a file, and
/// the scan reads no file that did not change. That is true for the files
/// that no grammar claims too: a text file with no extension, and a
/// binary file.
#[test]
fn a_new_session_takes_up_the_saved_index() {
    let root = project("index_cache_new_session");
    put(&root, "LICENSE", "MIT\n");
    put(&root, "src/binary.rs", "fn in_binary() {}\n\0\n");
    let cache = fixture_dir("index_cache_new_session_cache");
    let main = root.join("src/main.rs");
    let (report, _) = index_again(&main, &cache);
    assert!(
        report.starts_with("index: 2 files (4 read), 3 code items, "),
        "{report}"
    );

    let mut app = app_cached(&main, &cache);
    run(&mut app, "index");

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
    let report = finish_index(&mut app);
    assert!(
        report.starts_with("index: 2 files (0 read), 3 code items, "),
        "{report}"
    );
}

/// A file that changed after the last session saved the index is read
/// again. (The file gets longer, so that its stamp changes on a file
/// system that keeps only whole seconds too.)
#[test]
fn a_changed_file_is_read_again() {
    let root = project("index_cache_changed");
    let cache = fixture_dir("index_cache_changed_cache");
    let main = root.join("src/main.rs");
    index_again(&main, &cache);
    put(
        &root,
        "src/lib.rs",
        "pub struct Shape;\n\n\npub fn helper() {}\n",
    );

    let (report, mut app) = index_again(&main, &cache);

    assert!(
        report.starts_with("index: 2 files (1 read), 3 code items, "),
        "{report}"
    );
    let found = app.project_definitions("helper").expect("an index");
    assert_eq!(
        found.entries,
        [Entry {
            path: root.join("src/lib.rs"),
            row: 3,
            kind: Kind::Function,
            parent: String::new(),
        }]
    );
}

/// A file that is gone after the last session saved the index leaves the
/// index.
#[test]
fn a_deleted_file_leaves_the_index() {
    let root = project("index_cache_deleted");
    let cache = fixture_dir("index_cache_deleted_cache");
    let main = root.join("src/main.rs");
    index_again(&main, &cache);
    fs::remove_file(root.join("src/lib.rs")).expect("delete lib.rs");

    let (report, mut app) = index_again(&main, &cache);

    assert!(
        report.starts_with("index: 1 file (0 read), 1 code item, "),
        "{report}"
    );
    let found = app.project_definitions("helper").expect("an index");
    assert_eq!(found.entries, []);
}

/// A file that is new after the last session saved the index is read.
#[test]
fn a_new_file_is_read() {
    let root = project("index_cache_new_file");
    let cache = fixture_dir("index_cache_new_file_cache");
    let main = root.join("src/main.rs");
    index_again(&main, &cache);
    put(&root, "src/extra.rs", "fn added() {}\n");

    let (report, mut app) = index_again(&main, &cache);

    assert!(
        report.starts_with("index: 3 files (1 read), 4 code items, "),
        "{report}"
    );
    let found = app.project_definitions("added").expect("an index");
    assert_eq!(
        found.entries,
        [Entry {
            path: root.join("src/extra.rs"),
            row: 0,
            kind: Kind::Function,
            parent: String::new(),
        }]
    );
}

/// The index has the parent of each code item, and a saved index keeps it
/// (#796).
#[cfg(feature = "tree-sitter")]
#[test]
fn a_saved_index_keeps_the_parents() {
    let root = project("index_cache_parents");
    put(
        &root,
        "src/lib.rs",
        "impl App {\n    fn draw() {}\n}\nimpl Area for App {\n    fn draw() {}\n}\nfn draw() {}\n",
    );
    let cache = fixture_dir("index_cache_parents_cache");
    let main = root.join("src/main.rs");
    let parents = |app: &mut App| -> Vec<String> {
        app.project_definitions("draw")
            .expect("an index")
            .entries
            .into_iter()
            .map(|entry| entry.parent)
            .collect()
    };

    let (_, mut first) = index_again(&main, &cache);
    assert_eq!(parents(&mut first), ["App::", "<App as Area>::", ""]);

    let mut app = app_cached(&main, &cache);
    run(&mut app, "index");
    assert_eq!(parents(&mut app), ["App::", "<App as Area>::", ""]);
    let report = finish_index(&mut app);
    assert!(report.contains("(0 read)"), "{report}");
}

/// The index that another build of recon saved is not used, because a new
/// build can find other code items in the same file: the scan reads every
/// file again.
#[test]
fn the_index_of_another_build_is_not_used() {
    let root = project("index_cache_other_build");
    let cache = fixture_dir("index_cache_other_build_cache");
    let main = root.join("src/main.rs");
    let mut older = app_cached(&main, &cache);
    older.indexing.cache.as_mut().expect("a cache").build = "an older build";
    run(&mut older, "index");
    finish_index(&mut older);

    let (report, _) = index_again(&main, &cache);

    assert!(
        report.starts_with("index: 2 files (2 read), 3 code items, "),
        "{report}"
    );
}

/// The one file in the folder `cache`.
fn saved_index(cache: &Path) -> PathBuf {
    let files: Vec<_> = fs::read_dir(cache)
        .expect("read the cache folder")
        .map(|entry| entry.expect("an entry").path())
        .collect();
    let [file] = files.as_slice() else {
        panic!("not one file in the cache: {files:?}");
    };
    file.clone()
}

/// A saved index with bad bytes is not used, and the session shows no
/// error: the scan reads every file, and saves a good index in its place.
#[test]
fn a_saved_index_with_bad_bytes_is_not_used() {
    let root = project("index_cache_bad_bytes");
    let cache = fixture_dir("index_cache_bad_bytes_cache");
    let main = root.join("src/main.rs");
    index_again(&main, &cache);
    let saved = saved_index(&cache);
    let good = fs::read(&saved).expect("read the saved index");
    let cut = good[..good.len() - 1].to_vec();
    let longer = [good.as_slice(), &[0]].concat();
    let other = b"not an index".to_vec();
    // The format number is after the magic. Format 1 had no parents (#796).
    let mut old_format = good.clone();
    old_format[8..12].copy_from_slice(&1_u32.to_le_bytes());

    for bad in [cut, longer, other, old_format] {
        fs::write(&saved, &bad).expect("write bad bytes");

        let (report, _) = index_again(&main, &cache);

        assert!(
            report.starts_with("index: 2 files (2 read), 3 code items, "),
            "{report}"
        );
        assert_eq!(fs::read(&saved).expect("read the saved index"), good);
    }
}

/// A save deletes the saved index of each other project that no session
/// saved for 30 days, so that the folder does not keep the index of each
/// project recon ever saw. A saved index of 29 days stays, and so does a
/// file that is not a saved index.
#[test]
fn a_save_deletes_an_index_that_no_session_saved_for_30_days() {
    let root = project("index_cache_age");
    let cache = fixture_dir("index_cache_age_cache");
    let day = std::time::Duration::from_secs(24 * 60 * 60);
    let now = std::time::SystemTime::now();
    let aged = |name: &str, days: u32| {
        let path = cache.join(name);
        let file = fs::File::create(&path).expect("create a file");
        file.set_modified(now - day * days).expect("set the time");
        path
    };
    let old = aged("0000000000000001.idx", 31);
    let old_part = aged("0000000000000001.4242.tmp", 31);
    let recent = aged("0000000000000002.idx", 29);
    let notes = aged("notes.txt", 31);

    index_again(&root.join("src/main.rs"), &cache);

    assert!(!old.exists(), "the index of 31 days stays");
    assert!(!old_part.exists(), "the part file of 31 days stays");
    assert!(recent.exists(), "the index of 29 days is gone");
    assert!(notes.exists(), "a file that is not an index is gone");
}

/// `index.clear` deletes the index of the project of the open file, in
/// the session and on disk: the next `:index`, in a new session too, reads
/// every file again.
#[test]
fn index_clear_deletes_the_index_of_the_project() {
    let root = project("index_cache_clear");
    let cache = fixture_dir("index_cache_clear_cache");
    let main = root.join("src/main.rs");
    let (_, mut app) = index_again(&main, &cache);

    run(&mut app, "index.clear");

    assert_eq!(
        status(&app),
        Some("index: cleared the index of index_cache_clear")
    );
    assert!(app.project_definitions("helper").is_none());
    let (report, _) = index_again(&main, &cache);
    assert!(
        report.starts_with("index: 2 files (2 read), 3 code items, "),
        "{report}"
    );
}

/// `index.clear` during the scan of the project stops the scan.
#[test]
fn index_clear_stops_the_scan() {
    let root = project("index_cache_clear_scan");
    let cache = fixture_dir("index_cache_clear_scan_cache");
    let mut app = app_cached(&root.join("src/main.rs"), &cache);
    run(&mut app, "index");

    run(&mut app, "index.clear");

    assert_eq!(app.indexing_text(), None);
    assert!(!app.poll_index());
    assert!(app.project_definitions("helper").is_none());
}

/// The scan on worker threads, as it runs outside the tests, also reads
/// only the file that changed.
#[test]
fn the_scan_on_threads_reads_only_what_changed() {
    let root = project("index_cache_threads");
    let cache = fixture_dir("index_cache_threads_cache");
    let main = root.join("src/main.rs");
    index_again(&main, &cache);
    put(
        &root,
        "src/lib.rs",
        "pub struct Shape;\n\n\npub fn helper() {}\n",
    );
    let mut app = app_cached(&main, &cache);
    app.indexing.on_threads = true;

    run(&mut app, "index");

    let report = finish_index(&mut app);
    assert!(
        report.starts_with("index: 2 files (1 read), 3 code items, "),
        "{report}"
    );
    let found = app.project_definitions("helper").expect("an index");
    assert_eq!(
        found.entries,
        [Entry {
            path: root.join("src/lib.rs"),
            row: 3,
            kind: Kind::Function,
            parent: String::new(),
        }]
    );
}
