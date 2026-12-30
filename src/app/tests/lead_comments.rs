//! The commands that set how many lead comment lines a code filter keeps
//! (#783).

use super::definition::app_over_source;
use super::palette::run;
use super::*;
use crate::filter::CommentLines;
use crate::syntax::Kind;

/// A Rust file with a lead comment of 3 lines above one function, the
/// `functions` code filter on, in hide mode.
fn app_with_a_lead(name: &str) -> App<'static> {
    let mut app = app_over_source(name, "lead.rs", "/// a\n/// b\n/// c\nfn f() {\n}\n");
    app.filters.add_code_item(Kind::Function);
    app.refresh_view();
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Char('u'));
    app
}

/// The rows hide mode shows.
#[cfg(feature = "tree-sitter")]
fn shown(app: &App) -> Vec<usize> {
    app.document.visible().iter().collect()
}

#[cfg(feature = "tree-sitter")]
#[test]
fn the_commands_set_step_and_toggle_the_count() {
    let mut app = app_with_a_lead("lead_commands");
    assert_eq!(shown(&app), [3, 4], "none by default");

    run(&mut app, "global.comments.toggle");
    assert_eq!(shown(&app), [0, 3, 4], "from 0 with no count before, 1");
    run(&mut app, "global.comments.more");
    assert_eq!(shown(&app), [0, 1, 3, 4]);
    run(&mut app, "global.comments.toggle");
    assert_eq!(shown(&app), [3, 4]);
    run(&mut app, "global.comments.toggle");
    assert_eq!(shown(&app), [0, 1, 3, 4], "back to the last count");

    run(&mut app, "comments all");
    assert_eq!(shown(&app), [0, 1, 2, 3, 4]);
    run(&mut app, "global.comments.more");
    assert_eq!(
        app.filters.comment_lines(),
        CommentLines::All,
        "more does nothing at all"
    );
    run(&mut app, "global.comments.less");
    assert_eq!(
        app.filters.comment_lines(),
        CommentLines::Count(2),
        "the last count"
    );
    run(&mut app, "comments -1");
    assert_eq!(app.filters.comment_lines(), CommentLines::All);
    run(&mut app, "global.comments.toggle");
    run(&mut app, "global.comments.toggle");
    assert_eq!(
        app.filters.comment_lines(),
        CommentLines::All,
        "back to all"
    );

    run(&mut app, "comments 0");
    run(&mut app, "global.comments.less");
    assert_eq!(
        app.filters.comment_lines(),
        CommentLines::Count(0),
        "less stops at 0"
    );
}

/// A value that is not a count and not `all` changes nothing and says so.
#[test]
fn a_bad_count_is_refused() {
    let mut app = app_with_a_lead("lead_bad_count");
    run(&mut app, "comments two");
    assert_eq!(app.filters.comment_lines(), CommentLines::Count(0));
    assert!(
        status_line(&mut app).contains("comment lines"),
        "{}",
        status_line(&mut app)
    );
}

/// The commands are in the palette's list, so that a `[keymap]` line and
/// an alias can name them.
#[test]
fn the_commands_are_in_the_catalog() {
    for name in [
        "comments",
        "global.comments.more",
        "global.comments.less",
        "global.comments.toggle",
    ] {
        assert!(
            crate::commands::find(crate::commands::catalog(), name).is_some(),
            "{name}"
        );
    }
}

/// A Python docstring (#788) shows under its def by the same count, and
/// the comment above gets its own full count. The line with only the
/// opening quotes does not count; the closing one shows only at `all`.
#[cfg(feature = "tree-sitter")]
#[test]
fn a_python_docstring_shows_by_the_count() {
    let mut app = app_over_source(
        "lead_docstring",
        "lead.py",
        "# a\n# b\ndef f():\n    \"\"\"\n    One.\n    Two.\n    \"\"\"\n    return 1\n",
    );
    app.filters.add_code_item(Kind::Function);
    app.refresh_view();
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Char('u'));
    assert_eq!(shown(&app), [2], "none by default");

    run(&mut app, "comments 1");
    assert_eq!(shown(&app), [0, 2, 3, 4]);
    run(&mut app, "comments 2");
    assert_eq!(shown(&app), [0, 1, 2, 3, 4, 5]);
    run(&mut app, "comments all");
    assert_eq!(shown(&app), [0, 1, 2, 3, 4, 5, 6]);
}
