//! Integration tests for LSP `Diagnostic` and `CodeAction[]` JSON output.

mod common;

use common::{DuplicateField, SCHEMA};
use painty::{
  Applicability, Diagnostic, Edit, Input, Label, Location, Severity, Source, Span, Suggestion,
  lsp::{Lsp, PositionEncoding},
};
use serde_json::Value;

fn write_diag(lsp: &Lsp<'_>, diag: &Diagnostic<'_>, inputs: &[Input<'_>]) -> String {
  let mut out = String::new();
  lsp
    .write_diagnostic(diag, inputs, &mut out)
    .expect("String write never fails");
  out
}

fn write_actions(lsp: &Lsp<'_>, diag: &Diagnostic<'_>, inputs: &[Input<'_>]) -> String {
  let mut out = String::new();
  lsp
    .write_code_actions(diag, inputs, &mut out)
    .expect("String write never fails");
  out
}

#[test]
fn a_diagnostic_is_one_object() {
  let fixture = DuplicateField::fixture();
  let labels = fixture.labels();
  let diag = fixture
    .diagnostic(&labels)
    .with_url("https://example.com/duplicate-field");
  let inputs = [Input::new(Source::new(SCHEMA)).with_origin("file:///widget.graphql")];
  let lsp = Lsp::new().with_source("mylang");

  let json = write_diag(&lsp, &diag, &inputs);
  assert_eq!(
    json,
    r#"{"range":{"start":{"line":3,"character":2},"end":{"line":3,"character":7}},"severity":1,"code":"mylang::schema::duplicate-field","codeDescription":{"href":"https://example.com/duplicate-field"},"source":"mylang","message":"`width` is defined twice\nredefined here\nhelp: rename one of the two definitions","relatedInformation":[{"location":{"uri":"file:///widget.graphql","range":{"start":{"line":2,"character":2},"end":{"line":2,"character":7}}},"message":"first defined here"}]}"#
  );
  let parsed: Value = serde_json::from_str(&json).expect("valid JSON");
  assert!(parsed.is_object());

  #[cfg(feature = "std")]
  {
    let mut bytes = Vec::new();
    lsp
      .write_diagnostic_io(&diag, &inputs, &mut bytes)
      .expect("Vec write never fails");
    assert_eq!(String::from_utf8(bytes).unwrap(), json);
  }
}

#[test]
fn characters_are_counted_in_the_encoding() {
  let emoji = SCHEMA.find('🎨').expect("fixture has emoji");
  let span = Span::new(emoji, emoji + '🎨'.len_utf8() + 1); // `🎨"`
  let inputs = [Input::new(Source::new(SCHEMA)).with_origin("file:///widget.graphql")];
  let msg = "emoji and quote";
  let diag = Diagnostic::new("E1", Severity::Error, &msg, Location::new(0, span));

  for (encoding, expected_start, expected_end) in [
    (PositionEncoding::Utf16, 10, 13),
    (PositionEncoding::Utf8, 10, 15),
    (PositionEncoding::Utf32, 10, 12),
  ] {
    let json = write_diag(&Lsp::new().with_encoding(encoding), &diag, &inputs);
    let value: Value = serde_json::from_str(&json).expect("valid JSON");
    assert_eq!(value["range"]["start"]["line"], 0);
    assert_eq!(value["range"]["start"]["character"], expected_start);
    assert_eq!(value["range"]["end"]["line"], 0);
    assert_eq!(value["range"]["end"]["character"], expected_end);
  }
}

#[test]
fn a_span_that_takes_its_line_break_ends_at_the_next_line() {
  for (text, len) in [("abc\ndef", 4), ("abc\r\ndef", 5), ("abc\rdef", 4)] {
    let inputs = [Input::new(Source::new(text)).with_origin("file:///a.txt")];
    let msg = "takes break";
    let diag = Diagnostic::new(
      "E1",
      Severity::Error,
      &msg,
      Location::new(0, Span::new(0, len)),
    );
    let json = write_diag(&Lsp::new(), &diag, &inputs);
    let value: Value = serde_json::from_str(&json).expect("valid JSON");
    assert_eq!(value["range"]["start"]["line"], 0);
    assert_eq!(value["range"]["start"]["character"], 0);
    assert_eq!(value["range"]["end"]["line"], 1);
    assert_eq!(value["range"]["end"]["character"], 0);
  }
}

#[test]
fn the_whole_input_is_the_whole_range() {
  let inputs = [Input::new(Source::new(SCHEMA)).with_origin("file:///widget.graphql")];
  let msg = "whole file";
  let diag = Diagnostic::new("E1", Severity::Error, &msg, Location::entire(0));
  let json = write_diag(&Lsp::new(), &diag, &inputs);
  let value: Value = serde_json::from_str(&json).expect("valid JSON");
  assert_eq!(value["range"]["start"]["line"], 0);
  assert_eq!(value["range"]["start"]["character"], 0);
  assert_eq!(value["range"]["end"]["line"], 5);
  assert_eq!(value["range"]["end"]["character"], 0);

  // Missing input falls back to `0:0..0:0`.
  let missing_json = write_diag(&Lsp::new(), &diag, &[]);
  let missing: Value = serde_json::from_str(&missing_json).expect("valid JSON");
  assert_eq!(missing["range"]["start"]["line"], 0);
  assert_eq!(missing["range"]["start"]["character"], 0);
  assert_eq!(missing["range"]["end"]["line"], 0);
  assert_eq!(missing["range"]["end"]["character"], 0);
}

#[test]
fn labels_and_related_are_related_information() {
  let inputs = [Input::new(Source::new("aaa\nbbb\nccc\n")).with_origin("file:///a.rs")];
  let rel_labels = [Label::new(Location::new(0, Span::new(8, 11)), "rel label")];
  let rel_msg = "related msg";
  let related = [Diagnostic::new(
    "E2",
    Severity::Advice,
    &rel_msg,
    Location::new(0, Span::new(4, 7)),
  )
  .with_labels(&rel_labels)];
  let root_labels = [Label::new(Location::new(0, Span::new(0, 3)), "root label")];
  let root_msg = "root msg";
  let diag = Diagnostic::new(
    "E1",
    Severity::Error,
    &root_msg,
    Location::new(0, Span::new(0, 3)),
  )
  .with_labels(&root_labels)
  .with_related(&related);

  let json = write_diag(&Lsp::new(), &diag, &inputs);
  let value: Value = serde_json::from_str(&json).expect("valid JSON");
  let info = value["relatedInformation"].as_array().expect("array");
  assert_eq!(info.len(), 3);
  assert_eq!(info[0]["message"], "root label");
  assert_eq!(info[1]["message"], "related msg");
  assert_eq!(info[2]["message"], "rel label");
}

#[test]
fn what_has_no_uri_goes_into_the_message() {
  let inputs = [Input::new(Source::new("aaa\nbbb\n"))]; // no origin!
  let labels = [Label::new(
    Location::new(0, Span::new(4, 7)),
    "no uri label",
  )];
  let rel_msg = "no uri related";
  let related = [Diagnostic::new(
    "E2",
    Severity::Advice,
    &rel_msg,
    Location::new(99, Span::new(0, 1)),
  )];
  let root_msg = "root";
  let diag = Diagnostic::new(
    "E1",
    Severity::Error,
    &root_msg,
    Location::new(0, Span::new(0, 3)),
  )
  .with_labels(&labels)
  .with_related(&related);

  let json = write_diag(&Lsp::new(), &diag, &inputs);
  let value: Value = serde_json::from_str(&json).expect("valid JSON");
  assert!(value.get("relatedInformation").is_none());
  assert_eq!(value["message"], "root\nno uri label\nno uri related");
}

#[test]
fn advice_is_information() {
  let inputs = [Input::new(Source::new("x")).with_origin("file:///x.rs")];
  let msg = "consider simplifying";
  let diag = Diagnostic::new(
    "A1",
    Severity::Advice,
    &msg,
    Location::new(0, Span::new(0, 1)),
  );
  let json = write_diag(&Lsp::new(), &diag, &inputs);
  let value: Value = serde_json::from_str(&json).expect("valid JSON");
  assert_eq!(value["severity"], 3);
}

#[test]
fn the_two_flags_are_the_two_tags() {
  let inputs = [Input::new(Source::new("x")).with_origin("file:///x.rs")];
  let msg = "flagged";
  let base = Diagnostic::new(
    "W1",
    Severity::Warning,
    &msg,
    Location::new(0, Span::new(0, 1)),
  );

  let plain: Value = serde_json::from_str(&write_diag(&Lsp::new(), &base, &inputs)).unwrap();
  assert!(plain.get("tags").is_none());

  let unnec: Value =
    serde_json::from_str(&write_diag(&Lsp::new(), &base.with_unnecessary(), &inputs)).unwrap();
  assert_eq!(unnec["tags"], serde_json::json!([1]));

  let depr: Value =
    serde_json::from_str(&write_diag(&Lsp::new(), &base.with_deprecated(), &inputs)).unwrap();
  assert_eq!(depr["tags"], serde_json::json!([2]));

  let both: Value = serde_json::from_str(&write_diag(
    &Lsp::new(),
    &base.with_unnecessary().with_deprecated(),
    &inputs,
  ))
  .unwrap();
  assert_eq!(both["tags"], serde_json::json!([1, 2]));
}

#[test]
fn a_string_is_escaped() {
  let raw = "quote \" slash \\ esc \x1b ls \u{2028} ps \u{2029} bs \u{08} ff \u{0c} tab \t cr \r";
  let inputs = [Input::new(Source::new("x")).with_origin("file:///x.rs")];
  let diag = Diagnostic::new(
    "E1",
    Severity::Error,
    &raw,
    Location::new(0, Span::new(0, 1)),
  );

  let json = write_diag(&Lsp::new(), &diag, &inputs);
  assert!(
    json.contains(r#"quote \" slash \\ esc \u001b ls \u2028 ps \u2029 bs \b ff \f tab \t cr \r"#)
  );
  let value: Value = serde_json::from_str(&json).expect("valid JSON");
  assert_eq!(value["message"], raw);
}

#[test]
fn code_actions_carry_the_edits_by_document() {
  let fixture = DuplicateField::fixture();
  let labels = fixture.labels();
  let edits = [Edit::new(0, fixture.again, "height")];
  let suggestions = [Suggestion::new("rename the second", &edits)
    .with_applicability(Applicability::MachineApplicable)];
  let diag = fixture.diagnostic(&labels).with_suggestions(&suggestions);
  let inputs = [Input::new(Source::new(SCHEMA)).with_origin("file:///widget.graphql")];

  let json = write_actions(&Lsp::new(), &diag, &inputs);
  assert_eq!(
    json,
    r#"[{"title":"rename the second","kind":"quickfix","isPreferred":true,"edit":{"changes":{"file:///widget.graphql":[{"range":{"start":{"line":3,"character":2},"end":{"line":3,"character":7}},"newText":"height"}]}}}]"#
  );
  let parsed: Value = serde_json::from_str(&json).expect("valid JSON");
  assert_eq!(parsed.as_array().unwrap().len(), 1);

  #[cfg(feature = "std")]
  {
    let mut bytes = Vec::new();
    Lsp::new()
      .write_code_actions_io(&diag, &inputs, &mut bytes)
      .expect("Vec write never fails");
    assert_eq!(String::from_utf8(bytes).unwrap(), json);
  }

  // Two inputs: edits grouped per document in first-appearance order.
  let two_inputs = [
    Input::new(Source::new("foo\n")).with_origin("file:///a.rs"),
    Input::new(Source::new("bar\n")).with_origin("file:///b.rs"),
  ];
  let two_edits = [
    Edit::new(1, Span::new(0, 3), "baz"),
    Edit::new(0, Span::new(0, 3), "qux"),
    Edit::new(1, Span::empty(3), "!"),
  ];
  let two_suggestions = [Suggestion::new("update both", &two_edits)];
  let msg = "mismatch";
  let two_diag = Diagnostic::new(
    "E1",
    Severity::Error,
    &msg,
    Location::new(0, Span::new(0, 3)),
  )
  .with_suggestions(&two_suggestions);
  let two_json = write_actions(&Lsp::new(), &two_diag, &two_inputs);
  let two_val: Value = serde_json::from_str(&two_json).expect("valid JSON");
  assert_eq!(
    two_val[0]["edit"]["changes"]["file:///b.rs"]
      .as_array()
      .unwrap()
      .len(),
    2
  );
  assert_eq!(
    two_val[0]["edit"]["changes"]["file:///a.rs"]
      .as_array()
      .unwrap()
      .len(),
    1
  );
  // First-appearance order puts `file:///b.rs` before `file:///a.rs` in the JSON text.
  let pos_b = two_json.find("file:///b.rs").unwrap();
  let pos_a = two_json.find("file:///a.rs").unwrap();
  assert!(pos_b < pos_a);
}

#[test]
fn a_suggestion_that_does_not_fit_is_no_code_action() {
  let inputs = [Input::new(Source::new("abcdef")).with_origin("file:///a.rs")];
  let overlapping = [
    Edit::new(0, Span::new(0, 3), "x"),
    Edit::new(0, Span::new(2, 5), "y"),
  ];
  let no_origin_inputs = [Input::new(Source::new("abcdef"))];
  let valid_edit = [Edit::new(0, Span::new(0, 3), "x")];
  let suggestions = [
    Suggestion::new("bad overlap", &overlapping),
    Suggestion::new("empty edits", &[]),
  ];
  let msg = "err";
  let diag = Diagnostic::new(
    "E1",
    Severity::Error,
    &msg,
    Location::new(0, Span::new(0, 3)),
  )
  .with_suggestions(&suggestions);

  assert_eq!(write_actions(&Lsp::new(), &diag, &inputs), "[]");

  let good_sugg = [Suggestion::new("needs uri", &valid_edit)];
  let diag_no_uri = Diagnostic::new(
    "E1",
    Severity::Error,
    &msg,
    Location::new(0, Span::new(0, 3)),
  )
  .with_suggestions(&good_sugg);
  assert_eq!(
    write_actions(&Lsp::new(), &diag_no_uri, &no_origin_inputs),
    "[]"
  );
  // Still appears in `message` as `help: needs uri`.
  let diag_json = write_diag(&Lsp::new(), &diag_no_uri, &no_origin_inputs);
  assert!(diag_json.contains("help: needs uri"));

  // Two distinct inputs sharing one origin URI would collide as JSON object keys in
  // `edit.changes`, so the suggestion is omitted from code actions and stays in `message`.
  let dup_inputs = [
    Input::new(Source::new("abcdef")).with_origin("file:///same.rs"),
    Input::new(Source::new("ghijkl")).with_origin("file:///same.rs"),
  ];
  let cross_edits = [
    Edit::new(0, Span::new(0, 3), "x"),
    Edit::new(1, Span::new(0, 3), "y"),
  ];
  let dup_sugg = [Suggestion::new("duplicate origin", &cross_edits)];
  let dup_diag = Diagnostic::new(
    "E1",
    Severity::Error,
    &msg,
    Location::new(0, Span::new(0, 3)),
  )
  .with_suggestions(&dup_sugg);
  assert_eq!(write_actions(&Lsp::new(), &dup_diag, &dup_inputs), "[]");
  let dup_diag_json = write_diag(&Lsp::new(), &dup_diag, &dup_inputs);
  assert!(dup_diag_json.contains("help: duplicate origin"));
}

#[test]
fn only_what_a_machine_may_apply_is_preferred() {
  let inputs = [Input::new(Source::new("abc")).with_origin("file:///a.rs")];
  let edits = [Edit::new(0, Span::new(0, 3), "xyz")];
  let suggestions = [
    Suggestion::new("machine", &edits).with_applicability(Applicability::MachineApplicable),
    Suggestion::new("maybe", &edits).with_applicability(Applicability::MaybeIncorrect),
    Suggestion::new("placeholder", &edits).with_applicability(Applicability::HasPlaceholders),
    Suggestion::new("unspecified", &edits).with_applicability(Applicability::Unspecified),
  ];
  let msg = "err";
  let diag = Diagnostic::new(
    "E1",
    Severity::Error,
    &msg,
    Location::new(0, Span::new(0, 3)),
  )
  .with_suggestions(&suggestions);

  let json = write_actions(&Lsp::new(), &diag, &inputs);
  let actions: Value = serde_json::from_str(&json).expect("valid JSON");
  let arr = actions.as_array().unwrap();
  assert_eq!(arr.len(), 4);
  assert_eq!(arr[0].get("isPreferred"), Some(&Value::Bool(true)));
  assert_eq!(arr[1].get("isPreferred"), None);
  assert_eq!(arr[2].get("isPreferred"), None);
  assert_eq!(arr[3].get("isPreferred"), None);
}
