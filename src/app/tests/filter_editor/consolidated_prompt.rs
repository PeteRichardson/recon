//! The consolidated prompt (#322).

use super::*;

use crate::app::filter_editor::{CONSOLIDATED, CONSOLIDATING};

/// A model session over `BODY`: the prompt `errors`, the request `the
/// timeouts` answered with `timeout`, and `ERROR timeout` must-match and
/// `INFO ok` must-not-match. Enter opens the consolidation step.
fn app_in_a_session(name: &str) -> (App<'static>, Harness) {
    let (mut app, harness) = app_with_model(name, true, Ok(candidate("timeout")));
    open_editor_from_the_filter_pane(&mut app);
    to_prompt(&mut app);
    typed(&mut app, "errors");
    key(&mut app, KeyCode::Tab);
    key(&mut app, KeyCode::Tab);
    ask(&mut app, "the timeouts");
    harness.answer();
    take_reply(&mut app);
    key(&mut app, KeyCode::Tab);
    key(&mut app, KeyCode::Char('+'));
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Char('-'));
    (app, harness)
}

#[test]
fn enter_after_a_request_shows_the_models_prompt_to_edit_before_the_save() {
    let (mut app, harness) = app_in_a_session("consolidate_edit");
    let before = app.filters.len();
    key(&mut app, KeyCode::Enter);
    assert!(app.filter_editor.is_some(), "Enter saved at once");
    assert_eq!(app.filters.len(), before);
    assert_eq!(editor(&app).focus, EditorFocus::Prompt);
    let status = status_line(&mut app);
    assert!(status.contains(CONSOLIDATING), "{status}");

    // What the model receives: the prompt before, the request, the pattern.
    harness.answer();
    take_prompt(&mut app);
    let sent = harness.sent();
    let text = sent.last().expect("a consolidation");
    assert!(
        text.contains("The filter's description before the steps: errors"),
        "{text}"
    );
    assert!(
        text.contains("The steps, oldest first:\n\"the timeouts\"\n"),
        "{text}"
    );
    assert!(
        text.contains("The regular expression the steps gave: timeout"),
        "{text}"
    );

    assert_eq!(editor(&app).prompt.pattern, MODEL_PROMPT);
    let status = status_line(&mut app);
    assert!(status.contains("the model's prompt"), "{status}");
    assert!(CONSOLIDATED.contains("Esc keeps the prompt as it was"));
    // `f`, `+` and the other keys of the lines are typed into the prompt.
    typed(&mut app, " of +f");
    key(&mut app, KeyCode::Enter);
    assert!(app.filter_editor.is_none(), "{:?}", editor(&app).error);
    let (_, filter) = app.filters.filters_in(0).next().expect("a scratch filter");
    let prompt = format!("{MODEL_PROMPT} of +f");
    assert_eq!(filter.prompt.as_deref(), Some(prompt.as_str()));
    assert_eq!(filter.predicate.display(), "timeout");
    // The model wrote the pattern for the requests the prompt now says.
    assert_eq!(
        filter.generated_from,
        Some(generated_hash(&prompt, "timeout"))
    );
}

/// Esc keeps the prompt from before the step and still saves the pattern:
/// after the model's answer, and while the model still writes.
#[test]
fn esc_in_the_step_keeps_the_earlier_prompt_and_saves() {
    let (mut app, harness) = app_in_a_session("consolidate_esc_after");
    key(&mut app, KeyCode::Enter);
    harness.answer();
    take_prompt(&mut app);
    key(&mut app, KeyCode::Esc);
    assert!(app.filter_editor.is_none(), "{:?}", editor(&app).error);
    let (_, filter) = app.filters.filters_in(0).next().expect("a scratch filter");
    assert_eq!(filter.prompt.as_deref(), Some("errors"));
    assert_eq!(filter.predicate.display(), "timeout");
    assert!(filter.is_generated());

    let (mut app, _harness) = app_in_a_session("consolidate_esc_during");
    key(&mut app, KeyCode::Enter);
    assert!(editor(&app).consolidation.is_some());
    key(&mut app, KeyCode::Esc);
    assert!(app.filter_editor.is_none(), "{:?}", editor(&app).error);
    let (_, filter) = app.filters.filters_in(0).next().expect("a scratch filter");
    assert_eq!(filter.prompt.as_deref(), Some("errors"));
    assert_eq!(filter.predicate.display(), "timeout");
}

/// While the model writes, Enter and the characters do nothing: the answer
/// would replace what they did.
#[test]
fn while_the_model_writes_only_esc_acts() {
    let (mut app, harness) = app_in_a_session("consolidate_waiting");
    key(&mut app, KeyCode::Enter);
    typed(&mut app, "abc");
    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::Tab);
    assert!(app.filter_editor.is_some());
    assert_eq!(editor(&app).prompt.pattern, "errors");
    assert_eq!(editor(&app).focus, EditorFocus::Prompt);
    harness.answer();
    take_prompt(&mut app);
    assert_eq!(editor(&app).prompt.pattern, MODEL_PROMPT);
}

#[test]
fn a_session_with_no_request_saves_at_once() {
    let (mut app, harness) = app_with_model("consolidate_none", true, Ok(candidate("x")));
    open_editor(&mut app);
    typed(&mut app, "ERROR");
    key(&mut app, KeyCode::Enter);
    assert!(app.filter_editor.is_none(), "{:?}", editor(&app).error);
    let sent = harness.sent();
    assert!(sent.is_empty(), "{sent:?}");
}

/// `Ctrl-r` writes the pattern from the prompt alone and starts the
/// session's requests again, so there is nothing to consolidate after it.
#[test]
fn after_ctrl_r_enter_saves_at_once() {
    let (mut app, harness) = app_in_a_session("consolidate_after_regenerate");
    ctrl(&mut app, KeyCode::Char('r'));
    answer(&mut app, &harness);
    let asked = harness.sent().len();
    key(&mut app, KeyCode::Enter);
    assert!(app.filter_editor.is_none(), "{:?}", editor(&app).error);
    assert_eq!(harness.sent().len(), asked, "the model was asked again");
}

/// A model that gives no prompt leaves the prompt as it was, to edit or
/// save.
#[test]
fn a_failed_consolidation_keeps_the_prompt_as_it_was() {
    let (mut app, harness) = app_in_a_session("consolidate_failed");
    *harness.prompt.lock().expect("prompt") = Err("busy".to_string());
    key(&mut app, KeyCode::Enter);
    harness.answer();
    take_prompt(&mut app);
    let error = editor(&app).error.clone().unwrap_or_default();
    assert!(error.contains("the model gave no prompt: busy"), "{error}");
    assert_eq!(editor(&app).prompt.pattern, "errors");
    key(&mut app, KeyCode::Enter);
    assert!(app.filter_editor.is_none(), "{:?}", editor(&app).error);
    let (_, filter) = app.filters.filters_in(0).next().expect("a scratch filter");
    assert_eq!(filter.prompt.as_deref(), Some("errors"));
}

/// A model's prompt can make a filter generated that was not: one without
/// a mark of each kind is then refused, and the next Enter, with the
/// requests spent, does not ask the model again.
#[test]
fn a_prompt_that_makes_the_filter_generated_needs_its_examples() {
    let (mut app, harness) = app_with_model("consolidate_examples", true, Ok(candidate("ERROR")));
    open_editor(&mut app);
    ask(&mut app, "the errors");
    harness.answer();
    take_reply(&mut app);
    // Off the request line, where Enter sends a request.
    key(&mut app, KeyCode::Tab);
    key(&mut app, KeyCode::Enter);
    harness.answer();
    take_prompt(&mut app);
    key(&mut app, KeyCode::Enter);
    assert!(app.filter_editor.is_some(), "saved without examples");
    assert_eq!(editor(&app).error.as_deref(), Some(NEEDS_EXAMPLES));
    assert!(editor(&app).consolidation.is_none());
    assert_eq!(editor(&app).prompt.pattern, MODEL_PROMPT);

    focus_field(&mut app, EditorFocus::Lines);
    key(&mut app, KeyCode::Char('+'));
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Char('-'));
    let asked = harness.sent().len();
    key(&mut app, KeyCode::Enter);
    assert!(app.filter_editor.is_none(), "{:?}", editor(&app).error);
    assert_eq!(harness.sent().len(), asked);
    let (_, filter) = app.filters.filters_in(0).next().expect("a scratch filter");
    assert!(filter.is_generated());
}

/// A pattern changed by hand after the request is not generated from the
/// model's prompt.
#[test]
fn a_hand_edited_pattern_is_not_generated_from_the_models_prompt() {
    let (mut app, harness) = app_in_a_session("consolidate_hand_edit");
    focus_field(&mut app, EditorFocus::Pattern);
    typed(&mut app, "|x");
    key(&mut app, KeyCode::Enter);
    harness.answer();
    take_prompt(&mut app);
    key(&mut app, KeyCode::Enter);
    assert!(app.filter_editor.is_none(), "{:?}", editor(&app).error);
    let (_, filter) = app.filters.filters_in(0).next().expect("a scratch filter");
    assert_eq!(filter.prompt.as_deref(), Some(MODEL_PROMPT));
    assert_eq!(filter.generated_from, None);
}
