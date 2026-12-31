//! Integration tests for SARIF 2.1.0 streaming JSON output.

mod common;

use common::{DuplicateField, SCHEMA};
use painty::{
  Diagnostic, Edit, Input, Label, Location, Severity, Source, Span, Suggestion,
  sarif::{Rule, Sarif},
};
use serde_json::Value;

fn write_result(sarif: &Sarif<'_>, diag: &Diagnostic<'_>, inputs: &[Input<'_>]) -> String {
  let mut out = String::new();
  sarif
    .write_result(diag, inputs, &mut out)
    .expect("String write never fails");
  out
}

#[test]
fn a_log_is_head_results_tail() {
  let fixture = DuplicateField::fixture();
  let labels = fixture.labels();
  let edits = [Edit::new(0, fixture.again, "height")];
  let suggestions = [Suggestion::new("rename the second", &edits)];
  let diag = fixture
    .diagnostic(&labels)
    .with_suggestions(&suggestions)
    .with_url("https://example.com/duplicate-field");
  let inputs = [Input::new(Source::new(SCHEMA)).with_origin("widget.graphql")];

  // Exact result JSON without rules (`ruleIndex` omitted when no rules are configured).
  let bare_sarif = Sarif::new("mylang");
  let result_json = write_result(&bare_sarif, &diag, &inputs);
  assert_eq!(
    result_json,
    r#"{"ruleId":"mylang::schema::duplicate-field","level":"error","message":{"text":"`width` is defined twice\nredefined here\nhelp: rename one of the two definitions\nhelp: rename the second"},"locations":[{"physicalLocation":{"artifactLocation":{"uri":"widget.graphql"},"region":{"startLine":4,"startColumn":3,"endLine":4,"endColumn":8}}}],"relatedLocations":[{"id":0,"physicalLocation":{"artifactLocation":{"uri":"widget.graphql"},"region":{"startLine":3,"startColumn":3,"endLine":3,"endColumn":8}},"message":{"text":"first defined here"}}],"fixes":[{"description":{"text":"rename the second"},"artifactChanges":[{"artifactLocation":{"uri":"widget.graphql"},"replacements":[{"deletedRegion":{"startLine":4,"startColumn":3,"endLine":4,"endColumn":8},"insertedContent":{"text":"height"}}]}]}]}"#
  );

  // Exact head + tail with version and rules.
  let rules = [Rule::new("mylang::schema::duplicate-field")
    .with_help_uri("https://example.com/duplicate-field")];
  let sarif = Sarif::new("mylang")
    .with_version("1.2.3")
    .with_rules(&rules);
  let empty_log = sarif.begin(String::new()).unwrap().finish().unwrap();
  assert_eq!(
    empty_log,
    concat!(
      r#"{"version":"2.1.0","$schema":"https://docs.oasis-open.org/sarif/sarif/v2.1.0/errata01/os/schemas/sarif-schema-2.1.0.json","runs":[{"tool":{"driver":{"name":"mylang","version":"1.2.3","rules":[{"id":"mylang::schema::duplicate-field","helpUri":"https://example.com/duplicate-field"}]}},"columnKind":"unicodeCodePoints","newlineSequences":["\r\n","\n","\r"],"results":["#,
      "]}]}"
    )
  );

  // Log with two results parses cleanly with `serde_json`.
  let mut log = sarif.begin(String::new()).unwrap();
  log.result(&diag, &inputs).unwrap();
  log.result(&diag, &inputs).unwrap();
  let full = log.finish().unwrap();
  let parsed: Value = serde_json::from_str(&full).expect("valid SARIF JSON");
  assert_eq!(parsed["runs"][0]["results"].as_array().unwrap().len(), 2);

  #[cfg(feature = "std")]
  {
    let mut io_log = sarif.begin_io(Vec::new()).unwrap();
    io_log.result_io(&diag, &inputs).unwrap();
    io_log.result_io(&diag, &inputs).unwrap();
    let bytes = io_log.finish_io().unwrap();
    assert_eq!(String::from_utf8(bytes).unwrap(), full);

    let mut single_bytes = Vec::new();
    bare_sarif
      .write_result_io(&diag, &inputs, &mut single_bytes)
      .unwrap();
    assert_eq!(String::from_utf8(single_bytes).unwrap(), result_json);
  }
}

#[test]
fn what_sarif_requires_is_there() {
  let inputs = [Input::new(Source::new("x")).with_origin("a.rs")];
  let msg = "something failed";
  let diag = Diagnostic::new(
    "E1",
    Severity::Error,
    &msg,
    Location::new(0, Span::new(0, 1)),
  )
  .with_unnecessary()
  .with_deprecated();
  let sarif = Sarif::new("tool");
  let mut log = sarif.begin(String::new()).unwrap();
  log.result(&diag, &inputs).unwrap();
  let json = log.finish().unwrap();

  let val: Value = serde_json::from_str(&json).expect("valid JSON");
  assert_eq!(val["version"], "2.1.0");
  assert_eq!(val["runs"][0]["tool"]["driver"]["name"], "tool");
  assert_eq!(val["runs"][0]["columnKind"], "unicodeCodePoints");
  assert_eq!(
    val["runs"][0]["results"][0]["message"]["text"],
    "something failed"
  );
  assert_eq!(
    val["runs"][0]["results"][0]["properties"]["tags"],
    serde_json::json!(["unnecessary", "deprecated"])
  );
}

#[test]
fn braces_in_a_message_are_doubled() {
  let inputs = [Input::new(Source::new("}")).with_origin("a.rs")];
  let msg = "expected `{`, found `}`";
  let diag = Diagnostic::new(
    "E1",
    Severity::Error,
    &msg,
    Location::new(0, Span::new(0, 1)),
  );
  let json = write_result(&Sarif::new("tool"), &diag, &inputs);
  let val: Value = serde_json::from_str(&json).expect("valid JSON");
  assert_eq!(val["message"]["text"], "expected `{{`, found `}}`");
}

#[test]
fn a_message_is_never_empty() {
  let inputs = [Input::new(Source::new("x")).with_origin("a.rs")];
  let empty = "";
  let with_code = Diagnostic::new(
    "E42",
    Severity::Warning,
    &empty,
    Location::new(0, Span::new(0, 1)),
  );
  let val1: Value =
    serde_json::from_str(&write_result(&Sarif::new("tool"), &with_code, &inputs)).unwrap();
  assert_eq!(val1["message"]["text"], "E42");

  let without_code = Diagnostic::new(
    "",
    Severity::Advice,
    &empty,
    Location::new(0, Span::new(0, 1)),
  );
  let val2: Value =
    serde_json::from_str(&write_result(&Sarif::new("tool"), &without_code, &inputs)).unwrap();
  assert_eq!(val2["level"], "note");
  assert_eq!(val2["message"]["text"], "-");
}

#[test]
fn columns_are_characters() {
  let emoji = SCHEMA.find('🎨').expect("fixture has emoji");
  let span = Span::new(emoji, emoji + '🎨'.len_utf8() + 1); // `🎨"`
  let inputs = [Input::new(Source::new(SCHEMA)).with_origin("widget.graphql")];
  let msg = "emoji";
  let diag = Diagnostic::new("E1", Severity::Error, &msg, Location::new(0, span));

  let json = write_result(&Sarif::new("tool"), &diag, &inputs);
  let val: Value = serde_json::from_str(&json).expect("valid JSON");
  let region = &val["locations"][0]["physicalLocation"]["region"];
  assert_eq!(region["startLine"], 1);
  assert_eq!(region["startColumn"], 11);
  assert_eq!(region["endLine"], 1);
  assert_eq!(region["endColumn"], 13);
}

#[test]
fn the_end_of_a_text_that_ends_in_a_break() {
  // SARIF 2.1.0 §3.30 Example 8: `"abcd\r\nefg\r\nhijk\r\nlmn\r\n"` ends at 4:6.
  for (text, expected_end_line, expected_end_col) in [
    ("abcd\r\nefg\r\nhijk\r\nlmn\r\n", 4, 6),
    ("a\nb", 2, 2),
    ("", 1, 1),
  ] {
    let inputs = [Input::new(Source::new(text)).with_origin("f.txt")];
    let msg = "whole span";
    let diag = Diagnostic::new(
      "E1",
      Severity::Error,
      &msg,
      Location::new(0, Span::new(0, text.len())),
    );
    let json = write_result(&Sarif::new("tool"), &diag, &inputs);
    let val: Value = serde_json::from_str(&json).expect("valid JSON");
    let region = &val["locations"][0]["physicalLocation"]["region"];
    assert_eq!(region["startLine"], 1);
    assert_eq!(region["startColumn"], 1);
    assert_eq!(region["endLine"], expected_end_line, "text={text:?}");
    assert_eq!(region["endColumn"], expected_end_col, "text={text:?}");
  }
}

#[test]
fn a_lone_carriage_return_is_named_as_a_break() {
  let sarif = Sarif::new("tool");
  let inputs = [Input::new(Source::new("a\rb")).with_origin("cr.txt")];
  let msg = "after cr";
  let diag = Diagnostic::new(
    "E1",
    Severity::Error,
    &msg,
    Location::new(0, Span::new(2, 3)),
  );
  let mut log = sarif.begin(String::new()).unwrap();
  log.result(&diag, &inputs).unwrap();
  let val: Value = serde_json::from_str(&log.finish().unwrap()).unwrap();
  assert_eq!(
    val["runs"][0]["newlineSequences"],
    serde_json::json!(["\r\n", "\n", "\r"])
  );
  let region = &val["runs"][0]["results"][0]["locations"][0]["physicalLocation"]["region"];
  assert_eq!(region["startLine"], 2);
  assert_eq!(region["startColumn"], 1);
}

#[test]
fn the_whole_input_has_no_region() {
  let inputs = [Input::new(Source::new("abc\n")).with_origin("whole.rs")];
  let msg = "whole input";
  let diag = Diagnostic::new("E1", Severity::Warning, &msg, Location::entire(0));
  let val: Value =
    serde_json::from_str(&write_result(&Sarif::new("tool"), &diag, &inputs)).unwrap();
  let phys = &val["locations"][0]["physicalLocation"];
  assert_eq!(phys["artifactLocation"]["uri"], "whole.rs");
  assert!(phys.get("region").is_none());
}

#[test]
fn a_fix_names_each_artifact_once() {
  let inputs = [
    Input::new(Source::new("hello world")).with_origin("a.rs"),
    Input::new(Source::new("foo bar")).with_origin("b.rs"),
  ];
  let edits = [
    Edit::new(0, Span::new(0, 5), "hi"),
    Edit::new(1, Span::new(0, 3), ""), // deletion: no insertedContent
    Edit::new(0, Span::new(6, 11), "earth"),
    Edit::new(1, Span::new(4, 7), "baz"),
  ];
  let suggestions = [Suggestion::new("update both", &edits)];
  let msg = "mismatch";
  let diag = Diagnostic::new(
    "E1",
    Severity::Error,
    &msg,
    Location::new(0, Span::new(0, 5)),
  )
  .with_suggestions(&suggestions);

  let val: Value =
    serde_json::from_str(&write_result(&Sarif::new("tool"), &diag, &inputs)).unwrap();
  let changes = val["fixes"][0]["artifactChanges"].as_array().unwrap();
  assert_eq!(changes.len(), 2);
  assert_eq!(changes[0]["artifactLocation"]["uri"], "a.rs");
  assert_eq!(changes[0]["replacements"].as_array().unwrap().len(), 2);
  assert_eq!(changes[1]["artifactLocation"]["uri"], "b.rs");
  let b_repls = changes[1]["replacements"].as_array().unwrap();
  assert_eq!(b_repls.len(), 2);
  assert!(b_repls[0].get("insertedContent").is_none());
  assert_eq!(b_repls[1]["insertedContent"]["text"], "baz");
}

#[test]
fn a_suggestion_that_does_not_fit_is_no_fix() {
  let inputs = [Input::new(Source::new("abcdef")).with_origin("a.rs")];
  let overlapping = [
    Edit::new(0, Span::new(0, 3), "x"),
    Edit::new(0, Span::new(2, 5), "y"),
  ];
  let suggestions = [Suggestion::new("bad fix", &overlapping)];
  let msg = "err";
  let diag = Diagnostic::new(
    "E1",
    Severity::Error,
    &msg,
    Location::new(0, Span::new(0, 3)),
  )
  .with_suggestions(&suggestions);

  let val: Value =
    serde_json::from_str(&write_result(&Sarif::new("tool"), &diag, &inputs)).unwrap();
  assert!(val.get("fixes").is_none());
  assert_eq!(val["message"]["text"], "err\nhelp: bad fix");

  // Two distinct inputs sharing one origin URI would name the same artifact twice in a fix, so
  // the suggestion is left out of `fixes` and remains in `message.text`.
  let dup_inputs = [
    Input::new(Source::new("abcdef")).with_origin("same.rs"),
    Input::new(Source::new("ghijkl")).with_origin("same.rs"),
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
  let dup_val: Value =
    serde_json::from_str(&write_result(&Sarif::new("tool"), &dup_diag, &dup_inputs)).unwrap();
  assert!(dup_val.get("fixes").is_none());
  assert_eq!(dup_val["message"]["text"], "err\nhelp: duplicate origin");
}

#[test]
fn related_locations_have_their_numbers() {
  let inputs = [Input::new(Source::new("aaa\nbbb\n")).with_origin("a.rs")];
  let labels = [
    Label::new(Location::new(0, Span::new(0, 3)), "same"),
    Label::new(Location::new(0, Span::new(0, 3)), "same"),
    Label::new(Location::new(99, Span::new(0, 1)), "no origin"),
  ];
  let rel_msg = "child";
  let related = [Diagnostic::new(
    "E2",
    Severity::Advice,
    &rel_msg,
    Location::new(0, Span::new(4, 7)),
  )];
  let msg = "root";
  let diag = Diagnostic::new(
    "E1",
    Severity::Error,
    &msg,
    Location::new(0, Span::new(0, 3)),
  )
  .with_labels(&labels)
  .with_related(&related);

  let val: Value =
    serde_json::from_str(&write_result(&Sarif::new("tool"), &diag, &inputs)).unwrap();
  let rels = val["relatedLocations"].as_array().unwrap();
  assert_eq!(rels.len(), 4);
  for (i, entry) in rels.iter().enumerate() {
    assert_eq!(entry["id"], i);
  }
  assert!(rels[2].get("physicalLocation").is_none());
  assert_eq!(rels[2]["message"]["text"], "no origin");
  assert_eq!(rels[3]["message"]["text"], "child");
}

#[test]
fn a_rule_is_found_by_its_id() {
  let rules = [
    Rule::new("E001"),
    Rule::new("E002").with_help_uri("https://example.com/e002"),
  ];
  assert_eq!(rules[1].id(), "E002");
  assert_eq!(rules[1].help_uri(), Some("https://example.com/e002"));

  let sarif = Sarif::new("tool").with_rules(&rules);
  let inputs = [Input::new(Source::new("x")).with_origin("a.rs")];
  let msg = "boom";
  let matched = Diagnostic::new(
    "E002",
    Severity::Error,
    &msg,
    Location::new(0, Span::new(0, 1)),
  )
  .with_url("https://example.com/ignored-on-result");
  let val: Value = serde_json::from_str(&write_result(&sarif, &matched, &inputs)).unwrap();
  assert_eq!(val["ruleId"], "E002");
  assert_eq!(val["ruleIndex"], 1);
  assert!(val.get("helpUri").is_none());

  let unmatched = Diagnostic::new(
    "E999",
    Severity::Error,
    &msg,
    Location::new(0, Span::new(0, 1)),
  );
  let val_unmatched: Value =
    serde_json::from_str(&write_result(&sarif, &unmatched, &inputs)).unwrap();
  assert_eq!(val_unmatched["ruleId"], "E999");
  assert!(val_unmatched.get("ruleIndex").is_none());
}

#[test]
fn empty_message_with_empty_primary_label_falls_back_to_dash() {
  let inputs = [Input::new(Source::new("abc")).with_origin("a.rs")];
  let empty = "";
  let diag = Diagnostic::new(
    "",
    Severity::Error,
    &empty,
    Location::new(0, Span::new(0, 1)),
  )
  .with_primary_label("");
  let val: Value =
    serde_json::from_str(&write_result(&Sarif::new("tool"), &diag, &inputs)).unwrap();
  assert_eq!(val["message"]["text"], "-");
  assert_eq!(val["ruleId"], "tool");
  assert!(val.get("ruleIndex").is_none());

  // When a rule carries the tool's name, an empty-code diagnostic resolves `ruleIndex` too.
  let tool_rules = [Rule::new("E001"), Rule::new("tool")];
  let val_idx: Value = serde_json::from_str(&write_result(
    &Sarif::new("tool").with_rules(&tool_rules),
    &diag,
    &inputs,
  ))
  .unwrap();
  assert_eq!(val_idx["ruleId"], "tool");
  assert_eq!(val_idx["ruleIndex"], 1);
}

#[test]
fn edit_touching_leading_bom_is_omitted_from_fixes() {
  let text = "\u{feff}abc\n";
  let inputs = [Input::new(Source::new(text)).with_origin("bom.rs")];
  let bom_edits = [Edit::new(0, Span::new(0, 3), "")];
  let after_bom_edits = [Edit::new(0, Span::new(3, 6), "xyz")];
  let suggestions = [
    Suggestion::new("strip bom", &bom_edits),
    Suggestion::new("replace abc", &after_bom_edits),
  ];
  let msg = "check";
  let diag = Diagnostic::new(
    "E1",
    Severity::Error,
    &msg,
    Location::new(0, Span::new(3, 6)),
  )
  .with_suggestions(&suggestions);

  let val: Value =
    serde_json::from_str(&write_result(&Sarif::new("tool"), &diag, &inputs)).unwrap();
  let fixes = val["fixes"].as_array().unwrap();
  assert_eq!(fixes.len(), 1);
  assert_eq!(fixes[0]["description"]["text"], "replace abc");
  assert!(
    val["message"]["text"]
      .as_str()
      .unwrap()
      .contains("help: strip bom")
  );
}

#[test]
fn leading_bom_does_not_shift_line_one_columns() {
  let text = "\u{feff}abc\ndef\n";
  let inputs = [Input::new(Source::new(text)).with_origin("bom.rs")];
  let msg = "here";

  // Span covering `b` (bytes 4..5 after 3-byte BOM + 'a'): line 1, columns 2..3.
  let diag1 = Diagnostic::new(
    "E1",
    Severity::Error,
    &msg,
    Location::new(0, Span::new(4, 5)),
  );
  let val1: Value =
    serde_json::from_str(&write_result(&Sarif::new("tool"), &diag1, &inputs)).unwrap();
  let r1 = &val1["locations"][0]["physicalLocation"]["region"];
  assert_eq!(r1["startLine"], 1);
  assert_eq!(r1["startColumn"], 2);
  assert_eq!(r1["endLine"], 1);
  assert_eq!(r1["endColumn"], 3);

  // Offset 0 (before BOM) stays at column 1, never 0.
  let diag0 = Diagnostic::new(
    "E1",
    Severity::Error,
    &msg,
    Location::new(0, Span::new(0, 3)),
  );
  let val0: Value =
    serde_json::from_str(&write_result(&Sarif::new("tool"), &diag0, &inputs)).unwrap();
  let r0 = &val0["locations"][0]["physicalLocation"]["region"];
  assert_eq!(r0["startLine"], 1);
  assert_eq!(r0["startColumn"], 1);
  assert_eq!(r0["endLine"], 1);
  assert_eq!(r0["endColumn"], 1);

  // Line 2 (`e`, byte 8..9) is unaffected by line 1's BOM.
  let diag2 = Diagnostic::new(
    "E1",
    Severity::Error,
    &msg,
    Location::new(0, Span::new(8, 9)),
  );
  let val2: Value =
    serde_json::from_str(&write_result(&Sarif::new("tool"), &diag2, &inputs)).unwrap();
  let r2 = &val2["locations"][0]["physicalLocation"]["region"];
  assert_eq!(r2["startLine"], 2);
  assert_eq!(r2["startColumn"], 2);
  assert_eq!(r2["endLine"], 2);
  assert_eq!(r2["endColumn"], 3);

  // Single-line BOM text ending in `\n`: EOF stays on line 1, column adjusted by -1.
  let one_line = "\u{feff}ab\n";
  let one_inputs = [Input::new(Source::new(one_line)).with_origin("one.rs")];
  let diag_eof = Diagnostic::new(
    "E1",
    Severity::Error,
    &msg,
    Location::new(0, Span::new(3, one_line.len())),
  );
  let val_eof: Value =
    serde_json::from_str(&write_result(&Sarif::new("tool"), &diag_eof, &one_inputs)).unwrap();
  let re = &val_eof["locations"][0]["physicalLocation"]["region"];
  assert_eq!(re["startLine"], 1);
  assert_eq!(re["startColumn"], 1);
  assert_eq!(re["endLine"], 1);
  assert_eq!(re["endColumn"], 4);
}

#[test]
fn log_refuses_further_writes_after_a_mid_result_failure() {
  use core::cell::Cell;

  struct FailOnceWriter<'a> {
    buf: String,
    fail_on_call: usize,
    calls: &'a Cell<usize>,
    bytes_written: &'a Cell<usize>,
  }

  impl core::fmt::Write for FailOnceWriter<'_> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
      let n = self.calls.get() + 1;
      self.calls.set(n);
      if n == self.fail_on_call {
        return Err(core::fmt::Error);
      }
      self.buf.push_str(s);
      self.bytes_written.set(self.buf.len());
      Ok(())
    }
  }

  let sarif = Sarif::new("tool");
  let inputs = [Input::new(Source::new("abc")).with_origin("a.rs")];
  let msg = "boom";
  let diag = Diagnostic::new(
    "E1",
    Severity::Error,
    &msg,
    Location::new(0, Span::new(0, 1)),
  );

  // First determine how many write calls `begin` makes, then fail mid-way through `result`.
  let probe_calls = Cell::new(0);
  let probe_bytes = Cell::new(0);
  let mut probe = FailOnceWriter {
    buf: String::new(),
    fail_on_call: usize::MAX,
    calls: &probe_calls,
    bytes_written: &probe_bytes,
  };
  let _ = sarif.begin(&mut probe).unwrap();
  let head_calls = probe_calls.get();

  let calls = Cell::new(0);
  let bytes_written = Cell::new(0);
  let mut writer = FailOnceWriter {
    buf: String::new(),
    fail_on_call: head_calls + 3,
    calls: &calls,
    bytes_written: &bytes_written,
  };
  let mut log = sarif.begin(&mut writer).unwrap();
  assert!(log.result(&diag, &inputs).is_err());
  let len_after_fail = bytes_written.get();
  let calls_after_fail = calls.get();

  // Writer now succeeds again, yet the log must keep refusing and write zero bytes.
  assert!(log.result(&diag, &inputs).is_err());
  assert!(log.finish().is_err());
  assert_eq!(bytes_written.get(), len_after_fail);
  assert_eq!(calls.get(), calls_after_fail);
}

#[cfg(feature = "std")]
#[test]
fn log_io_refuses_further_writes_after_a_mid_result_failure() {
  use core::cell::Cell;

  struct FailOnceIo<'a> {
    buf: Vec<u8>,
    fail_on_call: usize,
    calls: &'a Cell<usize>,
    bytes_written: &'a Cell<usize>,
  }

  impl std::io::Write for FailOnceIo<'_> {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
      let n = self.calls.get() + 1;
      self.calls.set(n);
      if n == self.fail_on_call {
        return Err(std::io::Error::new(
          std::io::ErrorKind::BrokenPipe,
          "injected write failure",
        ));
      }
      self.buf.extend_from_slice(data);
      self.bytes_written.set(self.buf.len());
      Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
      Ok(())
    }
  }

  let sarif = Sarif::new("tool");
  let inputs = [Input::new(Source::new("abc")).with_origin("a.rs")];
  let msg = "boom";
  let diag = Diagnostic::new(
    "E1",
    Severity::Error,
    &msg,
    Location::new(0, Span::new(0, 1)),
  );

  let probe_calls = Cell::new(0);
  let probe_bytes = Cell::new(0);
  let mut probe = FailOnceIo {
    buf: Vec::new(),
    fail_on_call: usize::MAX,
    calls: &probe_calls,
    bytes_written: &probe_bytes,
  };
  let _ = sarif.begin_io(&mut probe).unwrap();
  let head_calls = probe_calls.get();

  let calls = Cell::new(0);
  let bytes_written = Cell::new(0);
  let mut writer = FailOnceIo {
    buf: Vec::new(),
    fail_on_call: head_calls + 3,
    calls: &calls,
    bytes_written: &bytes_written,
  };
  let mut log = sarif.begin_io(&mut writer).unwrap();
  assert!(log.result_io(&diag, &inputs).is_err());
  let len_after_fail = bytes_written.get();
  let calls_after_fail = calls.get();

  assert!(log.result_io(&diag, &inputs).is_err());
  assert!(log.finish_io().is_err());
  assert_eq!(bytes_written.get(), len_after_fail);
  assert_eq!(calls.get(), calls_after_fail);
}
