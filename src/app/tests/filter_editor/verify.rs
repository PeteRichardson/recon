//! The verify loop (#320).

use super::*;

use crate::generate::ATTEMPTS;

/// The editor with `ERROR timeout` marked must-match and `INFO timeout`
/// must-not-match.
fn open_with_marks(app: &mut App) {
    open_editor(app);
    key(app, KeyCode::Tab);
    key(app, KeyCode::Tab);
    assert_eq!(editor(app).focus, EditorFocus::Lines);
    key(app, KeyCode::Char('+'));
    for _ in 0..3 {
        key(app, KeyCode::Down);
    }
    key(app, KeyCode::Char('-'));
    assert_eq!(marks(app), [(0, Mark::MustMatch), (3, Mark::MustNotMatch)]);
}

#[test]
fn a_pattern_that_fails_a_mark_is_sent_back_and_never_shown() {
    let (mut app, harness) = app_with_replies(
        "fe_verify_mark",
        true,
        vec![Ok(candidate("timeout")), Ok(candidate("ERROR timeout"))],
    );
    open_with_marks(&mut app);
    ask(&mut app, "the error timeouts");

    answer(&mut app, &harness);
    assert!(editor(&app).running.is_some(), "the loop stopped");
    assert_eq!(editor(&app).field.pattern, "", "a failed pattern was shown");
    assert!(editor(&app).explanation.is_none());

    let sent = harness.sent();
    assert_eq!(sent.len(), 2);
    assert!(sent[1].starts_with(&sent[0]), "{}", sent[1]);
    assert!(
        sent[1].contains(
            "Pattern: timeout\nIt matches these lines, which it must not match:\n\"INFO timeout\"\n"
        ),
        "{}",
        sent[1]
    );

    answer(&mut app, &harness);
    let editor = editor(&app);
    assert!(editor.running.is_none());
    assert_eq!(editor.field.pattern, "ERROR timeout");
    assert_eq!(editor.failures, 0);
    assert_eq!(editor.requests, ["the error timeouts"]);
}

/// #362: with no must-match mark, the checks alone pass a pattern that
/// matches nothing in the file. The file is here, so the editor counts.
#[test]
fn a_pattern_that_matches_no_line_is_sent_back_with_why() {
    let (mut app, harness) = app_with_replies(
        "fe_verify_nomatch",
        true,
        vec![Ok(candidate("ZZZ-no-such-line")), Ok(candidate("timeout"))],
    );
    open_editor(&mut app);
    ask(&mut app, "the timeouts");
    answer(&mut app, &harness);
    assert!(editor(&app).running.is_some(), "the loop stopped");
    assert_eq!(
        editor(&app).field.pattern,
        "",
        "a zero-match pattern was shown"
    );
    let sent = harness.sent();
    assert_eq!(sent.len(), 2);
    assert!(
        sent[1].contains("matches no line of the file"),
        "{}",
        sent[1]
    );
    answer(&mut app, &harness);
    let editor = editor(&app);
    assert!(editor.running.is_none());
    assert_eq!(editor.field.pattern, "timeout");
}

#[test]
fn a_pattern_that_does_not_compile_is_sent_back_with_the_error() {
    let (mut app, harness) = app_with_replies(
        "fe_verify_compile",
        true,
        vec![Ok(candidate("ERROR(")), Ok(candidate("ERROR"))],
    );
    open_with_marks(&mut app);
    ask(&mut app, "the errors");
    answer(&mut app, &harness);
    assert_eq!(editor(&app).field.pattern, "");
    let sent = harness.sent();
    assert!(
        sent[1].contains("Pattern: ERROR(\nIt does not compile: unclosed group"),
        "{}",
        sent[1]
    );
    answer(&mut app, &harness);
    assert_eq!(editor(&app).field.pattern, "ERROR");
}

#[test]
fn the_loop_stops_at_the_last_attempt_and_says_why() {
    let (mut app, harness) = app_with_model("fe_verify_max", true, Ok(candidate("INFO")));
    open_with_marks(&mut app);
    key(&mut app, KeyCode::BackTab);
    key(&mut app, KeyCode::BackTab);
    typed(&mut app, "ERROR");
    ask(&mut app, "the errors");
    for attempt in 1..=ATTEMPTS {
        assert_eq!(
            editor(&app).running.as_ref().map(|a| a.attempt),
            Some(attempt)
        );
        answer(&mut app, &harness);
    }
    assert!(editor(&app).running.is_none());
    assert_eq!(harness.sent().len(), ATTEMPTS);
    let editor = editor(&app);
    assert_eq!(editor.field.pattern, "ERROR", "the pattern changed");
    assert!(editor.requests.is_empty(), "{:?}", editor.requests);
    let error = editor.error.clone().unwrap_or_default();
    assert!(
        error.contains(&format!("in {ATTEMPTS} tries"))
            && error.contains("INFO")
            && error.contains("\"ERROR timeout\""),
        "{error}"
    );
    assert!(rendered(&mut app).contains(&format!("in {ATTEMPTS} tries")));
}

#[test]
fn the_status_line_shows_the_attempt() {
    let (mut app, harness) = app_with_replies(
        "fe_verify_status",
        true,
        vec![Ok(candidate("INFO")), Ok(candidate("ERROR"))],
    );
    open_with_marks(&mut app);
    ask(&mut app, "the errors");
    let status = status_line(&mut app);
    assert!(status.contains(&format!("try 1 of {ATTEMPTS}")), "{status}");
    answer(&mut app, &harness);
    let status = status_line(&mut app);
    assert!(status.contains(&format!("try 2 of {ATTEMPTS}")), "{status}");
    answer(&mut app, &harness);
    assert!(!status_line(&mut app).contains("try "));
}

#[test]
fn esc_cancels_the_loop_at_a_later_attempt_and_keeps_the_pattern() {
    let (mut app, harness) = app_with_replies(
        "fe_verify_cancel",
        true,
        vec![Ok(candidate("INFO")), Ok(candidate("ERROR"))],
    );
    open_with_marks(&mut app);
    key(&mut app, KeyCode::BackTab);
    key(&mut app, KeyCode::BackTab);
    typed(&mut app, "timeout");
    ask(&mut app, "the errors");
    answer(&mut app, &harness);
    assert_eq!(editor(&app).running.as_ref().map(|a| a.attempt), Some(2));

    key(&mut app, KeyCode::Esc);
    assert!(app.filter_editor.is_some(), "Esc closed the editor");
    assert!(editor(&app).running.is_none());
    assert!(!harness.answer(), "the late reply reached the editor");
    assert!(!app.drain_request());
    assert_eq!(editor(&app).field.pattern, "timeout");
    assert_eq!(harness.sent().len(), 2);
    let requests = &editor(&app).requests;
    assert!(requests.is_empty(), "{requests:?}");
}

/// The `?` help says how many tries a request has.
#[test]
fn the_help_says_the_number_of_tries() {
    let action = crate::help::KEYMAP
        .iter()
        .flat_map(|section| section.bindings)
        .find(|binding| binding.names.contains(&"filtereditor.request"))
        .map(|binding| binding.action)
        .expect("a help row for the request line");
    assert!(action.contains(&format!("{ATTEMPTS} tries")), "{action}");
}

/// #696, case D: the model gives the marked line back copied as it is.
/// It passes every check and is shown, not refused — but the status row
/// warns that it matches only the marked line, so a pattern that found
/// nothing new is not shown as a silent success.
#[test]
fn a_generated_pattern_that_matches_only_its_mark_warns() {
    let (mut app, harness) =
        app_with_model("fe_warn_generated", true, Ok(candidate("ERROR timeout")));
    open_with_marks(&mut app);
    ask(&mut app, "the error timeouts");
    answer(&mut app, &harness);
    let editor = editor(&app);
    assert!(editor.running.is_none());
    assert_eq!(editor.field.pattern, "ERROR timeout");
    assert_eq!(
        status_line(&mut app),
        "1 of 4 lines match · 0 checks fail · matches only your 1 marked line (1 of 4)"
    );
}
