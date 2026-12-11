//! A pattern from a request (#319).

use super::*;

use crate::app::filter_editor::NO_REQUEST;

/// #474: the model may write lookaround only for a filter that is already
/// advanced. Each engine's request goes under its own instructions, and an
/// advanced pattern with lookaround passes the check.
#[test]
fn an_advanced_filter_asks_the_model_under_the_advanced_instructions() {
    let (mut app, harness) = app_with_model(
        "fe_request_advanced",
        true,
        Ok(candidate("^(?=.*ERROR)(?=.*disk)")),
    );
    open_editor(&mut app);
    ctrl(&mut app, KeyCode::Char('e'));
    ask(&mut app, "errors about the disk");
    harness.answer();
    take_reply(&mut app);

    assert_eq!(
        harness
            .instructions
            .lock()
            .expect("instructions")
            .as_slice(),
        [crate::generate::instructions(Engine::Advanced)]
    );
    assert_eq!(editor(&app).field.pattern, "^(?=.*ERROR)(?=.*disk)");
    assert_eq!(editor(&app).error, None);
}

#[test]
fn a_standard_filter_asks_under_the_standard_instructions() {
    let (mut app, harness) = app_with_model("fe_request_standard", true, Ok(candidate("ERROR")));
    open_editor(&mut app);
    ask(&mut app, "errors");
    harness.answer();
    take_reply(&mut app);
    assert_eq!(
        harness
            .instructions
            .lock()
            .expect("instructions")
            .as_slice(),
        [crate::generate::instructions(Engine::Standard)]
    );
}

#[test]
fn without_a_model_there_is_no_request_line() {
    let mut app = app_over_file("fe_no_model", BODY);
    open_editor(&mut app);
    ctrl(&mut app, KeyCode::Char('g'));
    assert_eq!(editor(&app).focus, EditorFocus::Pattern);
    key(&mut app, KeyCode::Tab);
    assert_eq!(editor(&app).focus, EditorFocus::Lines);
    let screen = rendered(&mut app);
    assert!(!screen.contains("request:"), "{screen}");
}

/// A build with the model whose model cannot take a request now is the
/// same as a build without one, and says nothing about it.
#[test]
fn a_model_that_is_not_available_shows_no_request_line_and_no_error() {
    let (mut app, _harness) = app_with_model("fe_unavailable", false, Ok(candidate("x")));
    open_editor(&mut app);
    ctrl(&mut app, KeyCode::Char('g'));
    assert_eq!(editor(&app).focus, EditorFocus::Pattern);
    let screen = rendered(&mut app);
    assert!(!screen.contains("request:"), "{screen}");
    assert!(editor(&app).error.is_none());
    assert!(app.status_message.is_none());
}

#[test]
fn a_request_gives_the_models_pattern_and_explanation() {
    let (mut app, harness) = app_with_model("fe_request", true, Ok(candidate("ERROR")));
    open_editor(&mut app);
    let screen = rendered(&mut app);
    assert!(screen.contains("request:"), "{screen}");

    ask(&mut app, "the errors");
    assert!(editor(&app).running.is_some());
    assert!(
        status_line(&mut app).contains("asking the model"),
        "{}",
        status_line(&mut app)
    );
    // The UI works while the model thinks.
    assert!(!app.drain_request() || editor(&app).running.is_some());
    key(&mut app, KeyCode::Tab);
    assert_eq!(editor(&app).focus, EditorFocus::Lines);
    key(&mut app, KeyCode::Down);
    assert_eq!(editor(&app).cursor, 1);

    harness.answer();
    take_reply(&mut app);
    let editor = editor(&app);
    assert_eq!(editor.field.pattern, "ERROR");
    assert_eq!(editor.matches, 2);
    assert_eq!(editor.explanation.as_deref(), Some("lines with ERROR"));
    assert_eq!(
        editor.request.pattern, "",
        "the request line was not cleared"
    );
    let screen = rendered(&mut app);
    assert!(screen.contains("lines with ERROR"), "{screen}");
    assert!(!status_line(&mut app).contains("asking the model"));
}

#[test]
fn esc_cancels_a_request_and_its_late_reply_changes_nothing() {
    let (mut app, harness) = app_with_model("fe_cancel", true, Ok(candidate("ERROR")));
    open_editor(&mut app);
    typed(&mut app, "INFO");
    ask(&mut app, "the errors");
    assert_eq!(harness.requests(), 1);

    key(&mut app, KeyCode::Esc);
    assert!(app.filter_editor.is_some(), "Esc closed the editor");
    assert!(editor(&app).running.is_none());

    assert!(!harness.answer(), "the late reply reached the editor");
    assert!(!app.drain_request());
    assert_eq!(editor(&app).field.pattern, "INFO");
    assert!(editor(&app).explanation.is_none());

    key(&mut app, KeyCode::Esc);
    assert!(
        app.filter_editor.is_none(),
        "a second Esc closes the editor"
    );
}

/// The description is for people only (#317): the text the model gets has
/// the prompt, the marks, other lines and the request, and never it.
#[test]
fn the_description_is_never_sent_to_the_model() {
    let (mut app, harness) = app_with_model("fe_description", true, Ok(candidate("ERROR")));
    open_editor(&mut app);
    focus_field(&mut app, EditorFocus::Description);
    typed(&mut app, "SECRET REASON");
    key(&mut app, KeyCode::Tab);
    typed(&mut app, "timeouts");
    // Mark `INFO timeout` must-not-match.
    focus_field(&mut app, EditorFocus::Lines);
    for _ in 0..3 {
        key(&mut app, KeyCode::Down);
    }
    key(&mut app, KeyCode::Char('-'));

    ask(&mut app, "only the errors");
    harness.answer();
    take_reply(&mut app);

    let sent = harness.sent();
    assert_eq!(sent.len(), 1);
    let text = &sent[0];
    assert!(!text.contains("SECRET"), "the description was sent: {text}");
    assert!(!crate::generate::INSTRUCTIONS.contains("SECRET"));
    assert!(text.contains("timeouts"), "no prompt: {text}");
    assert!(
        text.contains("must not match:\n\"INFO timeout\""),
        "no mark: {text}"
    );
    assert!(text.contains("Request: only the errors"), "{text}");
}

#[test]
fn undo_goes_back_to_the_pattern_before_the_models() {
    let (mut app, harness) = app_with_model("fe_undo_model", true, Ok(candidate("ERROR")));
    open_editor(&mut app);
    typed(&mut app, "INFO");
    ask(&mut app, "the errors");
    harness.answer();
    take_reply(&mut app);
    assert_eq!(editor(&app).field.pattern, "ERROR");

    ctrl(&mut app, KeyCode::Char('z'));
    assert_eq!(editor(&app).field.pattern, "INFO");
    assert_eq!(editor(&app).matches, 2);
    ctrl(&mut app, KeyCode::Char('y'));
    assert_eq!(editor(&app).field.pattern, "ERROR");
}

/// #390: a pattern typed while the request runs must survive the reply.
/// The typing record refuses a pattern that does not compile, so the
/// reply path keeps the field's content as a version itself, and
/// Ctrl-z goes back to it.
#[test]
fn a_pattern_typed_while_the_model_works_survives_the_reply() {
    let (mut app, harness) = app_with_model("fe_typing_while_asking", true, Ok(candidate("ERROR")));
    open_editor(&mut app);
    ask(&mut app, "the errors");
    focus_field(&mut app, EditorFocus::Pattern);
    typed(&mut app, "foo(");
    harness.answer();
    take_reply(&mut app);
    assert_eq!(
        editor(&app).field.pattern,
        "ERROR",
        "the reply was not taken"
    );
    ctrl(&mut app, KeyCode::Char('z'));
    assert_eq!(editor(&app).field.pattern, "foo(");
}

#[test]
fn undo_after_a_first_pattern_from_the_model_empties_the_field() {
    let (mut app, harness) = app_with_model("fe_undo_empty", true, Ok(candidate("ERROR")));
    open_editor(&mut app);
    ask(&mut app, "the errors");
    harness.answer();
    take_reply(&mut app);

    ctrl(&mut app, KeyCode::Char('z'));
    assert_eq!(editor(&app).field.pattern, "");
    assert!(editor(&app).regex.is_none());
}

#[test]
fn enter_with_no_request_sends_nothing() {
    let (mut app, harness) = app_with_model("fe_empty_request", true, Ok(candidate("ERROR")));
    open_editor(&mut app);
    ask(&mut app, "  ");
    assert!(editor(&app).running.is_none());
    assert_eq!(editor(&app).error.as_deref(), Some(NO_REQUEST));
    let sent = harness.sent();
    assert!(sent.is_empty(), "{sent:?}");
}

#[test]
fn a_models_error_leaves_the_pattern_and_says_why() {
    let (mut app, harness) =
        app_with_model("fe_model_error", true, Err("the model is busy".to_string()));
    open_editor(&mut app);
    typed(&mut app, "INFO");
    ask(&mut app, "the errors");
    harness.answer();
    take_reply(&mut app);
    assert_eq!(editor(&app).field.pattern, "INFO");
    let error = editor(&app).error.clone().unwrap_or_default();
    assert!(error.contains("the model is busy"), "{error}");
}

#[test]
fn closing_the_editor_cancels_the_request() {
    let (mut app, harness) = app_with_model("fe_close_cancel", true, Ok(candidate("ERROR")));
    open_editor(&mut app);
    typed(&mut app, "INFO");
    ask(&mut app, "the errors");
    key(&mut app, KeyCode::BackTab);
    key(&mut app, KeyCode::Enter);
    assert!(app.filter_editor.is_none());
    assert!(!harness.answer(), "the late reply reached the editor");
    assert!(!app.drain_request());
    assert_eq!(app.filters.len(), 1);
}

/// A second request goes with the first and the pattern the first gave, so
/// the pattern improves step by step.
#[test]
fn a_later_request_has_the_earlier_requests_and_the_pattern() {
    let (mut app, harness) = app_with_model("fe_rounds", true, Ok(candidate("timeout")));
    open_editor(&mut app);
    ask(&mut app, "the timeouts");
    harness.answer();
    take_reply(&mut app);
    let first = harness.sent();
    assert!(!first[0].contains("Earlier requests"), "{}", first[0]);
    assert!(!first[0].contains("Current pattern"), "{}", first[0]);

    ask(&mut app, "also exclude DEMO");
    harness.answer();
    take_reply(&mut app);

    let sent = harness.sent();
    assert!(
        sent[1].contains("Current pattern: timeout\n"),
        "{}",
        sent[1]
    );
    assert!(
        sent[1].contains("Earlier requests, oldest first:\n\"the timeouts\"\n"),
        "{}",
        sent[1]
    );
    assert!(
        sent[1].ends_with("Request: also exclude DEMO\n"),
        "{}",
        sent[1]
    );
    assert_eq!(editor(&app).requests, ["the timeouts", "also exclude DEMO"]);
}

/// A request the model did not act on — cancelled, or failed — is not one
/// of the session's requests.
#[test]
fn a_cancelled_or_failed_request_is_not_kept() {
    let (mut app, harness) = app_with_model("fe_not_kept", true, Err("busy".to_string()));
    open_editor(&mut app);
    ask(&mut app, "the timeouts");
    key(&mut app, KeyCode::Esc);
    harness.answer();

    typed(&mut app, "the errors");
    key(&mut app, KeyCode::Enter);
    harness.answer();
    take_reply(&mut app);
    let requests = &editor(&app).requests;
    assert!(requests.is_empty(), "{requests:?}");
}

/// A pattern that does not compile is not sent as the current pattern.
#[test]
fn a_broken_pattern_is_not_sent() {
    let (mut app, harness) = app_with_model("fe_broken_sent", true, Ok(candidate("timeout")));
    open_editor(&mut app);
    typed(&mut app, "timeout(");
    ask(&mut app, "the timeouts");
    harness.answer();
    take_reply(&mut app);
    assert!(!harness.sent()[0].contains("Current pattern"));
}
