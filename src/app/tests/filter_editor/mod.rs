//! The filter editor's tests (#312 onward), one file for each section.
//!
//! This file holds the fixture and the helpers more than one section uses;
//! each section file starts with `use super::*;` and so gets them.

use super::*;
use crate::app::filter_editor::{EditorFocus, Mark, NEEDS_EXAMPLES};
use crate::filter::{Engine, Example, Sense, generated_hash};
use crate::generate::{Cancel, Candidate, Model};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex, Weak};

mod advanced;
mod basics;
mod consolidated_prompt;
mod display_columns;
mod examples;
mod fields;
mod file_sets;
mod generated;
mod jumps_and_matches;
mod line_marks;
mod neighbors;
mod pattern_references;
mod phrase_marks;
mod profile_handles;
mod request;
mod selected_filter;
mod sense;
mod undo;
mod verify;

// ---- the filter editor (#312) --------------------------------------------

const BODY: &str = "ERROR timeout\nINFO ok\nERROR disk\nINFO timeout\n";

/// The shared screen, five rows taller: the editor's panel is nine rows
/// (#317), and on the shared ten the file would get none. These shadow the
/// shared `AREA`, `draw`, `rendered` and `status_line` in every section.
const AREA: Rect = Rect {
    height: super::AREA.height + 5,
    ..super::AREA
};

fn draw(app: &mut App) {
    frame_in(app, AREA);
}

fn rendered(app: &mut App) -> String {
    rendered_in(app, AREA)
}

fn status_line(app: &mut App) -> String {
    status_line_in(app, AREA)
}

fn editor<'a>(app: &'a App) -> &'a FilterEditor {
    app.filter_editor
        .as_ref()
        .expect("the filter editor should be open")
}

/// `f I` from wherever focus is.
fn open_editor(app: &mut App) {
    key(app, KeyCode::Char('f'));
    key(app, KeyCode::Char('I'));
}

// ---- f C: the selected filter in the editor (#313) -----------------------

/// Select the pane row that `row` is, and focus the pane.
fn select_row(app: &mut App, row: widgets::filterlist::Row) {
    let rows = widgets::filterlist::rows(&app.filters);
    let at = rows
        .iter()
        .position(|seen| *seen == row)
        .expect("the row is drawn");
    focus_filter_pane(app);
    app.filters_pane.select(at);
}

/// Scratch filter 0 is `ERROR`, filter 1 is `INFO`, as an excluding one.
fn app_with_two_filters(name: &str) -> App<'static> {
    let mut app = app_over_file(name, BODY);
    app.add_filter("ERROR").expect("valid");
    app.add_excluding_filter("INFO").expect("valid");
    app
}

fn open_selected(app: &mut App) {
    key(app, KeyCode::Char('f'));
    key(app, KeyCode::Char('C'));
}

fn marks(app: &App) -> Vec<(usize, Mark)> {
    editor(app)
        .marks
        .iter()
        .map(|(&line, &mark)| (line, mark))
        .collect()
}

/// `f I` with the focus already in the filter pane, so the chain has no
/// origin: a first `f I` cancelled with Esc leaves the focus there.
fn open_editor_from_the_filter_pane(app: &mut App) {
    open_editor(app);
    key(app, KeyCode::Esc);
    assert_eq!(app.focus, Focus::Filters);
    open_editor(app);
}

// ---- jumps and matches only (#315) ---------------------------------------

/// `ERROR timeout` +, `INFO ok` -, `ERROR disk` +, `INFO timeout` - under
/// `timeout`: the first two checks pass and the last two fail. The cursor
/// ends on line 0 and the keys on the lines.
fn app_with_four_checks(name: &str) -> App<'static> {
    let mut app = app_over_file(name, BODY);
    open_editor_from_the_filter_pane(&mut app);
    key(&mut app, KeyCode::Tab);
    for mark in ['+', '-', '+', '-'] {
        key(&mut app, KeyCode::Char(mark));
        key(&mut app, KeyCode::Down);
    }
    for _ in 0..4 {
        key(&mut app, KeyCode::Up);
    }
    key(&mut app, KeyCode::BackTab);
    typed(&mut app, "timeout");
    key(&mut app, KeyCode::Tab);
    assert_eq!(editor(&app).failures, 2, "sanity: two checks fail");
    assert_eq!(editor(&app).cursor, 0);
    app
}

// ---- undo and redo (#316) ------------------------------------------------

/// As if the typing stopped for `VERSION_PAUSE` after the last edit.
fn pause(app: &mut App) {
    let editor = app
        .filter_editor
        .as_mut()
        .expect("the filter editor should be open");
    if let Some(at) = editor.edited_at.as_mut() {
        *at -= crate::app::filter_editor::VERSION_PAUSE;
    }
}

fn versions<'a>(app: &'a App) -> Vec<&'a str> {
    editor(app).versions.iter().map(String::as_str).collect()
}

fn pattern<'a>(app: &'a App) -> &'a str {
    &editor(app).field.pattern
}

/// `ERROR`, `ERROR d` and `INFO`, each typed after a pause, so three
/// versions; the pattern is left at `INFO`, not yet kept.
fn app_with_three_versions(name: &str) -> App<'static> {
    let mut app = app_over_file(name, BODY);
    open_editor_from_the_filter_pane(&mut app);
    typed(&mut app, "ERROR");
    pause(&mut app);
    typed(&mut app, " d");
    pause(&mut app);
    ctrl(&mut app, KeyCode::Char('u'));
    typed(&mut app, "INFO");
    assert_eq!(versions(&app), ["ERROR", "ERROR d"]);
    app
}

// ---- the name, description and prompt (#317) -------------------------------

/// Shift-Tab from wherever the keys are until they are on `field`.
fn focus_field(app: &mut App, field: EditorFocus) {
    while editor(app).focus != field {
        key(app, KeyCode::BackTab);
    }
}

/// Type `text` into `field`, and come back to the pattern.
fn type_in_field(app: &mut App, field: EditorFocus, text: &str) {
    focus_field(app, field);
    typed(app, text);
    focus_field(app, EditorFocus::Pattern);
}

fn example(line: &str, must_match: bool) -> Example {
    Example {
        line: line.into(),
        must_match,
    }
}

// ---- the model double (#319 to #322) ---------------------------------------

/// A model double. It keeps each text it is sent, waits for the test to
/// release it, answers the next of `replies` — the last one again once it
/// is the only one left — and, once the reply is sent, says whether it
/// reached the editor. It answers a consolidation (#322) with `prompt` in
/// the same way.
struct FakeModel {
    available: bool,
    replies: Mutex<Vec<Result<Candidate, String>>>,
    prompt: Arc<Mutex<Result<String, String>>>,
    sent: Arc<Mutex<Vec<String>>>,
    /// The instructions each pattern request went under (#474).
    instructions: Arc<Mutex<Vec<String>>>,
    release: Mutex<Receiver<()>>,
    /// Whether each reply reached the editor, sent after the send.
    done: Mutex<Sender<bool>>,
}

impl Model for FakeModel {
    fn available(&self) -> bool {
        self.available
    }

    fn generate(
        &self,
        instructions: &str,
        text: &str,
        _cancel: &Cancel,
    ) -> Result<Candidate, String> {
        self.instructions
            .lock()
            .expect("instructions")
            .push(instructions.to_string());
        self.sent.lock().expect("sent").push(text.to_string());
        let _ = self.release.lock().expect("release").recv();
        let mut replies = self.replies.lock().expect("replies");
        if replies.len() > 1 {
            replies.remove(0)
        } else {
            replies[0].clone()
        }
    }

    fn consolidate(&self, text: &str, _cancel: &Cancel) -> Result<String, String> {
        self.sent.lock().expect("sent").push(text.to_string());
        let _ = self.release.lock().expect("release").recv();
        self.prompt.lock().expect("prompt").clone()
    }

    fn replied(&self, delivered: bool) {
        let _ = self.done.lock().expect("done").send(delivered);
    }
}

/// The test's side of a `FakeModel`.
struct Harness {
    sent: Arc<Mutex<Vec<String>>>,
    instructions: Arc<Mutex<Vec<String>>>,
    /// What the model answers a consolidation with.
    prompt: Arc<Mutex<Result<String, String>>>,
    release: Sender<()>,
    done: Receiver<bool>,
    model: Weak<FakeModel>,
}

impl Harness {
    /// Let the model answer, and wait until its reply is sent. Whether the
    /// reply reached the editor: `false` when the request was cancelled
    /// first, so the reply had nowhere to go.
    fn answer(&self) -> bool {
        self.release.send(()).expect("the model thread");
        self.done
            .recv_timeout(Duration::from_secs(5))
            .expect("the model did not answer")
    }

    fn sent(&self) -> Vec<String> {
        self.sent.lock().expect("sent").clone()
    }

    /// How many requests are running or waiting to reply. A request holds
    /// the model from the moment it starts, so unlike `sent` this does not
    /// wait on the worker thread; the app's own hold is not counted.
    fn requests(&self) -> usize {
        self.model.strong_count() - 1
    }
}

/// What a `FakeModel` answers a consolidation with, unless the test says.
const MODEL_PROMPT: &str = "the timeout errors, not the DEMO runs";

fn candidate(pattern: &str) -> Candidate {
    Candidate {
        pattern: pattern.to_string(),
        explanation: format!("lines with {pattern}"),
    }
}

/// An app over `BODY` with a model that answers `reply`.
fn app_with_model(
    name: &str,
    available: bool,
    reply: Result<Candidate, String>,
) -> (App<'static>, Harness) {
    app_with_replies(name, available, vec![reply])
}

/// An app over `BODY` with a model that answers `replies` in turn.
fn app_with_replies(
    name: &str,
    available: bool,
    replies: Vec<Result<Candidate, String>>,
) -> (App<'static>, Harness) {
    let (release_tx, release_rx) = channel();
    let (done_tx, done_rx) = channel();
    let sent = Arc::new(Mutex::new(Vec::new()));
    let instructions = Arc::new(Mutex::new(Vec::new()));
    let prompt = Arc::new(Mutex::new(Ok(MODEL_PROMPT.to_string())));
    let model = FakeModel {
        available,
        replies: Mutex::new(replies),
        prompt: Arc::clone(&prompt),
        sent: Arc::clone(&sent),
        instructions: Arc::clone(&instructions),
        release: Mutex::new(release_rx),
        done: Mutex::new(done_tx),
    };
    let model = Arc::new(model);
    let harness = Harness {
        sent,
        instructions,
        prompt,
        release: release_tx,
        done: done_rx,
        model: Arc::downgrade(&model),
    };
    let app = app_over_file(name, BODY).with_model(Some(model));
    (app, harness)
}

/// Take the reply the model gave. The worker thread sends it just after
/// the model returns, so it is waited for, not assumed.
fn take_reply(app: &mut App) {
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while editor(app).running.is_some() {
        assert!(std::time::Instant::now() < deadline, "no reply to take");
        app.drain_request();
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// `Ctrl-g`, the request, and Enter.
fn ask(app: &mut App, request: &str) {
    ctrl(app, KeyCode::Char('g'));
    typed(app, request);
    key(app, KeyCode::Enter);
}

/// Let the model answer the attempt that runs, and take the reply. When
/// the loop goes on, wait until the next attempt's text is with the model.
fn answer(app: &mut App, harness: &Harness) {
    harness.answer();
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while !app.drain_request() {
        assert!(std::time::Instant::now() < deadline, "no reply to take");
        std::thread::sleep(Duration::from_millis(1));
    }
    if let Some(attempt) = editor(app).running.as_ref().map(|asking| asking.attempt) {
        while harness.sent().len() < attempt {
            assert!(std::time::Instant::now() < deadline, "no next attempt");
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

/// Shift-Tab from the pattern to the prompt.
fn to_prompt(app: &mut App) {
    focus_field(app, EditorFocus::Prompt);
}

/// Take the consolidation's reply, waited for as `take_reply` waits.
fn take_prompt(app: &mut App) {
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while editor(app)
        .consolidation
        .as_ref()
        .is_some_and(|step| step.running.is_some())
    {
        assert!(std::time::Instant::now() < deadline, "no prompt to take");
        app.drain_request();
        std::thread::sleep(Duration::from_millis(1));
    }
}
