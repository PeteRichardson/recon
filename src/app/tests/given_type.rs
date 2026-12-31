//! `--type` in the TUI (#518): one file, or stdin, with a type its name
//! does not give.

use super::open::record_launches;
use super::stdin::{app_over_stdin_of, until};
use super::*;
use crate::views::FileType;
use crate::views::command::{Command, Commands};
use std::io::Write as _;

const RUST: &str = "use std::fmt;\n\nfn helper() {\n    let one = 1;\n}\n";

/// An app on `notes`, a file with no extension, of type `kind`, with
/// `other` beside it. Both hold `RUST`.
fn app_on_notes(fixture: &str, kind: &str, rows: Vec<FileType>) -> App<'static> {
    let dir = fixture_dir(fixture);
    fs::write(dir.join("notes"), RUST).expect("write fixture");
    fs::write(dir.join("other"), RUST).expect("write fixture");
    let mut startup = Startup::from(Config {
        path: Some(dir.join("notes").display().to_string()),
        editor: Some(editor::DEFAULT_PROJECT_TEMPLATE.to_string()),
        filetypes: rows,
        given_type: Some(kind.parse().expect("a type")),
        ..Config::default()
    });
    startup.give_type(false);
    let mut app = App::new(&startup);
    draw(&mut app);
    app
}

/// Whether the text of the file view has a syntax colour.
fn coloured(app: &mut App) -> bool {
    let buf = frame_in(app, AREA);
    let area = app.view_area.inner(Margin::new(1, 1));
    let fg = |word: char| {
        area.positions()
            .map(|at| &buf[at])
            .find(|cell| cell.symbol() == word.to_string())
            .map(|cell| cell.fg)
            .expect("the letter is on screen")
    };
    // `fn` and `std`: a keyword and a name.
    fg('n') != fg('d')
}

#[test]
fn a_type_gives_the_file_its_colours_and_code_items() {
    let mut app = app_on_notes("given_type_grammar", "rs", Vec::new());

    assert!(coloured(&mut app));
    let items = app.document.scanned_code_items();
    assert!(!items.kinds[2].is_empty(), "`helper` is no code item");
    let screen = rendered_in(&mut app, Rect::new(0, 0, 300, 12));
    assert!(screen.contains("text/x-rust"), "{screen}");
}

/// The type is for `PATH` only, not for the files the explorer opens.
#[test]
fn another_file_keeps_its_own_type() {
    let mut app = app_on_notes("given_type_other", "rs", Vec::new());
    app.focus = Focus::Explorer;
    arrow_to(&mut app, "other");

    assert!(!coloured(&mut app));
    let items = app.document.scanned_code_items();
    assert!(items.kinds.iter().all(|kinds| kinds.is_empty()));
    let screen = rendered_in(&mut app, Rect::new(0, 0, 300, 12));
    assert!(screen.contains("text/plain"), "{screen}");
}

/// `o` gives another program the real file, so its real type chooses.
#[test]
fn a_hand_off_uses_the_real_type() {
    let rows = vec![FileType::with_hand_off("*.rs", &["wrong", "{file}"])];
    let mut app = app_on_notes("given_type_hand_off", "rs", rows);
    app.editor = editor::Templates::resolve(Some("vim {file}"), None, None, None);
    let launcher = record_launches(&mut app, RecordingLauncher::default());

    key(&mut app, KeyCode::Char('o'));

    assert_eq!(launcher.only_command()[0], "vim");
}

/// A view reads a whole file, so it runs again when stdin closes: the first
/// run was on what had come by then.
#[test]
fn stdin_of_a_type_shows_the_view_of_its_row_once_it_closes() {
    let (mut app, mut writer, _) = app_over_stdin_of("given_type_stdin", |config| {
        config.given_type = Some("json".parse().expect("a type"));
        config.filetypes = vec![FileType::with_view_names("*.json", &["caps", "raw"])];
        config.commands = Commands::of([("caps", Command::of(&["tr", "a-z", "A-Z"]))]);
    });

    writer.write_all(b"{\"one\":\n1}\n").expect("write");
    drop(writer);

    until(&mut app, |app| view_lines(app) == ["{\"ONE\":", "1}"]);
}
