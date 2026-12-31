//! Integration tests for GitHub Actions workflow command output.

mod common;

use common::{DuplicateField, SCHEMA};
use painty::{Diagnostic, Input, Location, Note, Severity, Source, Span, github::Github};

fn render_github(diag: &Diagnostic<'_>, inputs: &[Input<'_>]) -> String {
  let mut out = String::new();
  Github::new()
    .write(diag, inputs, &mut out)
    .expect("String write never fails");
  out
}

#[test]
fn one_line_for_each_diagnostic() {
  let fixture = DuplicateField::fixture();
  let labels = fixture.labels();
  let diag = fixture
    .diagnostic(&labels)
    .with_url("https://example.com/duplicate-field");
  let inputs = [Input::new(Source::new(SCHEMA)).with_origin("widget.graphql")];

  let out = render_github(&diag, &inputs);
  assert_eq!(
    out,
    "::error file=widget.graphql,line=4,col=3,endColumn=8,title=mylang%3A%3Aschema%3A%3Aduplicate-field::`width` is defined twice%0Aredefined here%0Awidget.graphql:3:3: first defined here%0Ahelp: rename one of the two definitions%0Ahttps://example.com/duplicate-field\n"
  );

  #[cfg(feature = "std")]
  {
    let mut bytes = Vec::new();
    Github::new()
      .write_io(&diag, &inputs, &mut bytes)
      .expect("Vec write never fails");
    assert_eq!(String::from_utf8(bytes).unwrap(), out);
  }

  // A diagnostic with a related diagnostic emits two workflow command lines.
  let rel_msg = "previous definition";
  let related = [Diagnostic::new(
    "mylang::schema::first-def",
    Severity::Advice,
    &rel_msg,
    Location::new(0, fixture.first),
  )];
  let with_related = diag.with_related(&related);
  let two_lines = render_github(&with_related, &inputs);
  let lines: Vec<&str> = two_lines.lines().collect();
  assert_eq!(lines.len(), 2);
  assert!(lines[0].starts_with("::error file=widget.graphql,line=4,col=3,endColumn=8,"));
  assert_eq!(
    lines[1],
    "::notice file=widget.graphql,line=3,col=3,endColumn=8,title=mylang%3A%3Aschema%3A%3Afirst-def::previous definition"
  );
}

#[test]
fn a_message_cannot_begin_a_command() {
  let msg = "50% done\n::add-mask::secret\r\u{1b}[31m";
  let inputs = [Input::new(Source::new("let x = 1;\n")).with_origin("a,b:c.rs")];
  let diag = Diagnostic::new(
    "x::y",
    Severity::Warning,
    &msg,
    Location::new(0, Span::empty(0)),
  );

  let out = render_github(&diag, &inputs);
  assert_eq!(out.lines().count(), 1, "hostile text must stay on one line");
  assert_eq!(
    out,
    "::warning file=a%2Cb%3Ac.rs,line=1,col=1,title=x%3A%3Ay::50%25 done%0A::add-mask::secret%0D␛[31m\n"
  );
  // Also check tabs and control chars inside properties are neutralized and `::` cannot end props.
  let hostile_inputs = [Input::new(Source::new("x")).with_origin("a\t\x1b::b")];
  let hostile_diag = Diagnostic::new("c::d", Severity::Error, &"ok", Location::entire(0));
  let hostile_out = render_github(&hostile_diag, &hostile_inputs);
  assert_eq!(hostile_out, "::error file=a␉␛%3A%3Ab,title=c%3A%3Ad::ok\n");
}

#[test]
fn a_span_over_two_lines_has_no_columns() {
  let text = "line 1\nline 2\nline 3\n";
  let inputs = [Input::new(Source::new(text)).with_origin("multi.rs")];
  let msg = "spans two lines";
  let diag = Diagnostic::new(
    "E001",
    Severity::Error,
    &msg,
    Location::new(0, Span::new(2, 12)),
  );

  let out = render_github(&diag, &inputs);
  assert_eq!(
    out,
    "::error file=multi.rs,line=1,endLine=2,title=E001::spans two lines\n"
  );
  assert!(!out.contains("col="));
  assert!(!out.contains("endColumn="));
}

#[test]
fn an_empty_span_has_no_end_column() {
  let text = "abcdef\n";
  let inputs = [Input::new(Source::new(text)).with_origin("empty.rs")];
  let msg = "expected semicolon";
  let diag = Diagnostic::new(
    "E002",
    Severity::Error,
    &msg,
    Location::new(0, Span::empty(3)),
  );

  let out = render_github(&diag, &inputs);
  assert_eq!(
    out,
    "::error file=empty.rs,line=1,col=4,title=E002::expected semicolon\n"
  );
  assert!(!out.contains("endColumn="));
}

#[test]
fn a_number_the_runner_cannot_read_is_left_out() {
  // Missing input leaves out file and all numeric properties rather than fabricating defaults;
  // values exceeding `i32::MAX` (`2_147_483_647`) are also unit-tested in `src/github.rs` without
  // allocating a 2 GiB source buffer.
  let msg = "outside supplied inputs";
  let notes = [Note::note("additional detail")];
  let diag = Diagnostic::new(
    "E003",
    Severity::Warning,
    &msg,
    Location::new(u32::MAX, Span::new(0, 1)),
  )
  .with_notes(&notes);

  let out = render_github(&diag, &[]);
  assert_eq!(
    out,
    "::warning title=E003::outside supplied inputs%0Anote: additional detail\n"
  );
  assert!(!out.contains("line="));
  assert!(!out.contains("col="));
}

#[test]
fn the_whole_input_names_the_file_alone() {
  let inputs = [Input::new(Source::new("hello\nworld\n")).with_origin("whole.rs")];
  let msg = "file-level notice";
  let diag = Diagnostic::new("", Severity::Advice, &msg, Location::entire(0));

  let out = render_github(&diag, &inputs);
  assert_eq!(out, "::notice file=whole.rs::file-level notice\n");

  // With no origin and no code either, no space appears between the command and `::`.
  let anon_inputs = [Input::new(Source::new("hello"))];
  let anon_out = render_github(&diag, &anon_inputs);
  assert_eq!(anon_out, "::notice::file-level notice\n");
}
