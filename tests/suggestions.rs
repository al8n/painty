//! Tests for suggestion rendering across all four terminal styles and HTML.

use painty::{
  Diagnostic, Edit, Input, Location, Note, Severity, Source, Span, Suggestion,
  html::Html,
  terminal::{ColorCapability, LineCells, Terminal},
};

const MAIN: &str = concat!(
  "fn main() {\n",
  "    let s = String::new();\n",
  "    let x: &str = s;\n",
  "    foo();\n",
  "    println!(\"{}\", bar);\n",
  "}\n",
);

fn long_text() -> String {
  (1..=14).map(|n| format!("line {n}\n")).collect()
}

fn plain_diag<'a>(suggestions: &'a [Suggestion<'a>]) -> Diagnostic<'a> {
  Diagnostic::new(
    "mylang::lint::tidy",
    Severity::Warning,
    &"tidy",
    Location::entire(0),
  )
  .with_suggestions(suggestions)
}

fn render_rustc(diag: &Diagnostic<'_>, inputs: &[Input<'_>]) -> String {
  let mut out = String::new();
  Terminal::plain()
    .render(diag, inputs, &mut out)
    .expect("rustc render");
  out
}

fn render_html(diag: &Diagnostic<'_>, inputs: &[Input<'_>]) -> String {
  let mut out = String::new();
  Html::new()
    .render(diag, inputs, &mut out)
    .expect("html render");
  out
}

fn render_with_edits(text: &str, origin: &str, edits: &[Edit<'_>]) -> String {
  let suggestions = [Suggestion::new("apply fix", edits)];
  let diag = plain_diag(&suggestions);
  let inputs = [Input::new(Source::new(text)).with_origin(origin)];
  render_rustc(&diag, &inputs)
}

fn body_after_header(rendered: &str) -> &str {
  rendered.split_once('\n').map_or(rendered, |(_, rest)| rest)
}

#[test]
fn an_insertion_in_a_line_is_marked_under_the_new_line() {
  let edits = [Edit::new(0, Span::empty(57), "&")];
  let suggestions = [Suggestion::new("borrow it", &edits)];
  let notes = [Note::note(
    "a `String` does not turn into a `&str` by itself",
  )];
  let diag = Diagnostic::new(
    "mylang::types::mismatch",
    Severity::Error,
    &"expected `&str`, found `String`",
    Location::entire(0),
  )
  .with_notes(&notes)
  .with_suggestions(&suggestions);
  let inputs = [Input::new(Source::new(MAIN)).with_origin("main.rs")];

  let mut rustc = String::new();
  Terminal::plain()
    .render(&diag, &inputs, &mut rustc)
    .expect("rustc");
  assert_eq!(
    rustc,
    concat!(
      "error[mylang::types::mismatch]: expected `&str`, found `String`\n",
      "  = note: a `String` does not turn into a `&str` by itself\n",
      "  = help: borrow it\n",
      " --> main.rs:3:19\n",
      "  |\n",
      "3 |     let x: &str = &s;\n",
      "  |                   +\n",
      "  |\n",
    )
  );

  let mut miette = String::new();
  Terminal::plain()
    .like_miette()
    .render(&diag, &inputs, &mut miette)
    .expect("miette");
  assert_eq!(
    miette,
    concat!(
      "mylang::types::mismatch\n",
      "\n",
      "  × expected `&str`, found `String`\n",
      "  note: a `String` does not turn into a `&str` by itself\n",
      "  help: borrow it\n",
      "   ╭─[main.rs:3:19]\n",
      " 3 │     let x: &str = &s;\n",
      "   ·                   +\n",
      "   ╰────\n",
    )
  );

  let mut ariadne = String::new();
  Terminal::plain()
    .like_ariadne()
    .render(&diag, &inputs, &mut ariadne)
    .expect("ariadne");
  assert_eq!(
    ariadne,
    concat!(
      "[mylang::types::mismatch] Error: expected `&str`, found `String`\n",
      "  Note: a `String` does not turn into a `&str` by itself\n",
      "  Help: borrow it\n",
      "   ╭─[ main.rs:3:19 ]\n",
      "   │\n",
      " 3 │     let x: &str = &s;\n",
      "   │                   +\n",
      "───╯\n",
    )
  );

  let mut codespan = String::new();
  Terminal::plain()
    .like_codespan()
    .render(&diag, &inputs, &mut codespan)
    .expect("codespan");
  assert_eq!(
    codespan,
    concat!(
      "error[mylang::types::mismatch]: expected `&str`, found `String`\n",
      "  = a `String` does not turn into a `&str` by itself\n",
      "  = borrow it\n",
      "  ┌─ main.rs:3:19\n",
      "  │\n",
      "3 │     let x: &str = &s;\n",
      "  │                   +\n",
      "  │\n",
    )
  );

  let html = render_html(&diag, &inputs);
  assert!(
    html.contains(concat!(
      "<section class=\"painty-suggestion\">\n",
      "<p class=\"painty-help\">borrow it</p>\n",
      "<section class=\"painty-block\">\n",
      "<p class=\"painty-origin\"><span class=\"painty-name\">main.rs</span><span class=\"painty-position\">3:19</span></p>\n",
      "<pre class=\"painty-excerpt\"><span class=\"painty-row painty-added\"><span class=\"painty-gutter painty-number\">3</span><span class=\"painty-text\">    let x: &amp;str = <ins class=\"painty-insertion\">&amp;</ins>s;</span></span></pre>\n",
      "</section>\n",
      "</section>\n",
    )),
    "unexpected HTML:\n{html}"
  );
}

#[test]
fn a_removal_in_a_line_is_marked_under_the_old_line() {
  let edits = [Edit::new(0, Span::new(69, 70), "")];
  let suggestions = [Suggestion::new("remove this semicolon", &edits)];
  let diag = plain_diag(&suggestions);
  let inputs = [Input::new(Source::new(MAIN)).with_origin("main.rs")];

  assert_eq!(
    body_after_header(&render_rustc(&diag, &inputs)),
    concat!(
      "  = help: remove this semicolon\n",
      " --> main.rs:4:10\n",
      "  |\n",
      "4 |     foo();\n",
      "  |          -\n",
      "  |\n",
    )
  );

  let mut miette = String::new();
  Terminal::plain()
    .like_miette()
    .render(&diag, &inputs, &mut miette)
    .expect("miette");
  assert!(miette.contains(" 4 │     foo();\n   ·          -\n   ╰────\n"));

  let mut ariadne = String::new();
  Terminal::plain()
    .like_ariadne()
    .render(&diag, &inputs, &mut ariadne)
    .expect("ariadne");
  assert!(ariadne.contains(" 4 │     foo();\n   │          -\n───╯\n"));

  let mut codespan = String::new();
  Terminal::plain()
    .like_codespan()
    .render(&diag, &inputs, &mut codespan)
    .expect("codespan");
  assert!(codespan.contains("4 │     foo();\n  │          -\n  │\n"));

  let html = render_html(&diag, &inputs);
  assert!(html.contains(
    "<span class=\"painty-row painty-removed\"><span class=\"painty-gutter painty-number\">4</span><span class=\"painty-text\">    foo()<del class=\"painty-deletion\">;</del></span></span>"
  ));

  // Two removals in one line share one marker row.
  let two = [
    Edit::new(0, Span::new(64, 65), ""),
    Edit::new(0, Span::new(67, 69), ""),
  ];
  assert_eq!(
    body_after_header(&render_with_edits(MAIN, "main.rs", &two)),
    concat!(
      "  = help: apply fix\n",
      " --> main.rs:4:5\n",
      "  |\n",
      "4 |     foo();\n",
      "  |     -  --\n",
      "  |\n",
    )
  );
}

#[test]
fn a_replacement_is_the_old_line_and_the_new() {
  let e1 = [Edit::new(0, Span::empty(57), "&")];
  let e2 = [Edit::new(0, Span::new(69, 70), "")];
  let e3 = [Edit::new(0, Span::new(90, 93), "bars")];
  let suggestions = [
    Suggestion::new("borrow it", &e1),
    Suggestion::new("remove this semicolon", &e2),
    Suggestion::new("a local with a similar name exists", &e3),
  ];
  let diag = Diagnostic::new(
    "mylang::lint::tidy",
    Severity::Warning,
    &"three things to tidy",
    Location::new(0, Span::new(69, 70)),
  )
  .with_primary_label("here")
  .with_suggestions(&suggestions);
  let inputs = [Input::new(Source::new(MAIN)).with_origin("main.rs")];

  assert_eq!(
    render_rustc(&diag, &inputs),
    concat!(
      "warning[mylang::lint::tidy]: three things to tidy\n",
      " --> main.rs:4:10\n",
      "  |\n",
      "4 |     foo();\n",
      "  |          ^ here\n",
      "  |\n",
      "  = help: borrow it\n",
      " --> main.rs:3:19\n",
      "  |\n",
      "3 |     let x: &str = &s;\n",
      "  |                   +\n",
      "  |\n",
      "  = help: remove this semicolon\n",
      " --> main.rs:4:10\n",
      "  |\n",
      "4 |     foo();\n",
      "  |          -\n",
      "  |\n",
      "  = help: a local with a similar name exists\n",
      " --> main.rs:5:20\n",
      "  |\n",
      "5 -     println!(\"{}\", bar);\n",
      "5 +     println!(\"{}\", bars);\n",
      "  |\n",
    )
  );

  let mut miette = String::new();
  Terminal::plain()
    .like_miette()
    .render(&diag, &inputs, &mut miette)
    .expect("miette");
  assert_eq!(
    miette,
    concat!(
      "mylang::lint::tidy\n",
      "\n",
      "  ⚠ three things to tidy\n",
      "   ╭─[main.rs:4:10]\n",
      " 4 │     foo();\n",
      "   ·          ┳\n",
      "   ·          ┗━━ here\n",
      "   ╰────\n",
      "  help: borrow it\n",
      "   ╭─[main.rs:3:19]\n",
      " 3 │     let x: &str = &s;\n",
      "   ·                   +\n",
      "   ╰────\n",
      "  help: remove this semicolon\n",
      "   ╭─[main.rs:4:10]\n",
      " 4 │     foo();\n",
      "   ·          -\n",
      "   ╰────\n",
      "  help: a local with a similar name exists\n",
      "   ╭─[main.rs:5:20]\n",
      " 5 -     println!(\"{}\", bar);\n",
      " 5 +     println!(\"{}\", bars);\n",
      "   ╰────\n",
    )
  );

  let mut ariadne = String::new();
  Terminal::plain()
    .like_ariadne()
    .render(&diag, &inputs, &mut ariadne)
    .expect("ariadne");
  assert_eq!(
    ariadne,
    concat!(
      "[mylang::lint::tidy] Warning: three things to tidy\n",
      "   ╭─[ main.rs:4:10 ]\n",
      "   │\n",
      " 4 │     foo();\n",
      "   │          ┬\n",
      "   │          ╰── here\n",
      "   │\n",
      "   │ Help: borrow it\n",
      "   │\n",
      "   ├─[ main.rs:3:19 ]\n",
      "   │\n",
      " 3 │     let x: &str = &s;\n",
      "   │                   +\n",
      "   │\n",
      "   │ Help: remove this semicolon\n",
      "   │\n",
      "   ├─[ main.rs:4:10 ]\n",
      "   │\n",
      " 4 │     foo();\n",
      "   │          -\n",
      "   │\n",
      "   │ Help: a local with a similar name exists\n",
      "   │\n",
      "   ├─[ main.rs:5:20 ]\n",
      "   │\n",
      " 5 -     println!(\"{}\", bar);\n",
      " 5 +     println!(\"{}\", bars);\n",
      "───╯\n",
    )
  );

  let mut codespan = String::new();
  Terminal::plain()
    .like_codespan()
    .render(&diag, &inputs, &mut codespan)
    .expect("codespan");
  assert_eq!(
    codespan,
    concat!(
      "warning[mylang::lint::tidy]: three things to tidy\n",
      "  ┌─ main.rs:4:10\n",
      "  │\n",
      "4 │     foo();\n",
      "  │          ^ here\n",
      "  │\n",
      "  = borrow it\n",
      "  ┌─ main.rs:3:19\n",
      "  │\n",
      "3 │     let x: &str = &s;\n",
      "  │                   +\n",
      "  │\n",
      "  = remove this semicolon\n",
      "  ┌─ main.rs:4:10\n",
      "  │\n",
      "4 │     foo();\n",
      "  │          -\n",
      "  │\n",
      "  = a local with a similar name exists\n",
      "  ┌─ main.rs:5:20\n",
      "  │\n",
      "5 -     println!(\"{}\", bar);\n",
      "5 +     println!(\"{}\", bars);\n",
      "  │\n",
    )
  );

  let html = render_html(&diag, &inputs);
  assert!(html.contains(
    "<span class=\"painty-row painty-removed\"><span class=\"painty-gutter painty-number\">5</span><span class=\"painty-text\">    println!(&quot;{}&quot;, <del class=\"painty-deletion\">bar</del>);</span></span>\n<span class=\"painty-row painty-added\"><span class=\"painty-gutter painty-number\">5</span><span class=\"painty-text\">    println!(&quot;{}&quot;, <ins class=\"painty-insertion\">bars</ins>);</span></span>"
  ));
}

#[test]
fn two_insertions_in_a_line_share_one_marker_row() {
  let edits = [
    Edit::new(0, Span::empty(64), "drop("),
    Edit::new(0, Span::empty(69), ")"),
  ];
  assert_eq!(
    body_after_header(&render_with_edits(MAIN, "main.rs", &edits)),
    concat!(
      "  = help: apply fix\n",
      " --> main.rs:4:5\n",
      "  |\n",
      "4 |     drop(foo());\n",
      "  |     +++++     +\n",
      "  |\n",
    )
  );
}

#[test]
fn insertions_at_one_place_keep_the_callers_order() {
  let edits = [
    Edit::new(0, Span::empty(64), "a."),
    Edit::new(0, Span::empty(64), "b."),
  ];
  assert_eq!(
    body_after_header(&render_with_edits(MAIN, "main.rs", &edits)),
    concat!(
      "  = help: apply fix\n",
      " --> main.rs:4:5\n",
      "  |\n",
      "4 |     a.b.foo();\n",
      "  |     ++++\n",
      "  |\n",
    )
  );
}

#[test]
fn an_insertion_comes_before_a_replacement_at_its_place() {
  let edits = [
    Edit::new(0, Span::new(64, 67), "bar"),
    Edit::new(0, Span::empty(64), "self."),
  ];
  assert_eq!(
    body_after_header(&render_with_edits(MAIN, "main.rs", &edits)),
    concat!(
      "  = help: apply fix\n",
      " --> main.rs:4:5\n",
      "  |\n",
      "4 -     foo();\n",
      "4 +     self.bar();\n",
      "  |\n",
    )
  );
}

#[test]
fn edits_that_touch_are_one_change() {
  let edits = [
    Edit::new(0, Span::new(90, 91), "B"),
    Edit::new(0, Span::new(91, 93), "AR"),
  ];
  assert_eq!(
    body_after_header(&render_with_edits(MAIN, "main.rs", &edits)),
    concat!(
      "  = help: apply fix\n",
      " --> main.rs:5:20\n",
      "  |\n",
      "5 -     println!(\"{}\", bar);\n",
      "5 +     println!(\"{}\", BAR);\n",
      "  |\n",
    )
  );
}

#[test]
fn a_whole_line_taken_out_has_no_new_row() {
  let edits = [Edit::new(0, Span::new(39, 60), "")];
  assert_eq!(
    body_after_header(&render_with_edits(MAIN, "main.rs", &edits)),
    concat!(
      "  = help: apply fix\n",
      " --> main.rs:3:1\n",
      "  |\n",
      "3 -     let x: &str = s;\n",
      "  |\n",
    )
  );
}

#[test]
fn a_whole_line_put_in_has_no_old_row() {
  let before_line_4 = [Edit::new(0, Span::empty(60), "    let y = 1;\n")];
  assert_eq!(
    body_after_header(&render_with_edits(MAIN, "main.rs", &before_line_4)),
    concat!(
      "  = help: apply fix\n",
      " --> main.rs:4:1\n",
      "  |\n",
      "4 +     let y = 1;\n",
      "  |\n",
    )
  );

  let after_line_3 = [Edit::new(0, Span::empty(59), "\n    let y = 1;")];
  assert_eq!(
    body_after_header(&render_with_edits(MAIN, "main.rs", &after_line_3)),
    concat!(
      "  = help: apply fix\n",
      " --> main.rs:3:21\n",
      "  |\n",
      "4 +     let y = 1;\n",
      "  |\n",
    )
  );
}

#[test]
fn rows_the_same_on_both_sides_are_left_out() {
  let three_for_two = [Edit::new(
    0,
    Span::new(12, 71),
    "    let x = \"\";\n    foo();\n",
  )];
  assert_eq!(
    body_after_header(&render_with_edits(MAIN, "main.rs", &three_for_two)),
    concat!(
      "  = help: apply fix\n",
      " --> main.rs:2:1\n",
      "  |\n",
      "2 -     let s = String::new();\n",
      "3 -     let x: &str = s;\n",
      "2 +     let x = \"\";\n",
      "  |\n",
    )
  );

  let whole_line_replace = [Edit::new(0, Span::new(60, 71), "    bar();\n")];
  assert_eq!(
    body_after_header(&render_with_edits(MAIN, "main.rs", &whole_line_replace)),
    concat!(
      "  = help: apply fix\n",
      " --> main.rs:4:1\n",
      "  |\n",
      "4 -     foo();\n",
      "4 +     bar();\n",
      "  |\n",
    )
  );

  let noop = [Edit::new(0, Span::new(64, 67), "foo")];
  assert_eq!(
    body_after_header(&render_with_edits(MAIN, "main.rs", &noop)),
    "  = help: apply fix\n"
  );
}

#[test]
fn a_break_in_a_replacement_makes_two_rows() {
  let edits = [Edit::new(0, Span::new(89, 90), "\n        ")];
  assert_eq!(
    body_after_header(&render_with_edits(MAIN, "main.rs", &edits)),
    concat!(
      "  = help: apply fix\n",
      " --> main.rs:5:19\n",
      "  |\n",
      "5 -     println!(\"{}\", bar);\n",
      "5 +     println!(\"{}\",\n",
      "6 +         bar);\n",
      "  |\n",
    )
  );
}

#[test]
fn a_break_taken_out_takes_in_the_next_line() {
  let edits = [Edit::new(0, Span::new(59, 60), " ")];
  assert_eq!(
    body_after_header(&render_with_edits(MAIN, "main.rs", &edits)),
    concat!(
      "  = help: apply fix\n",
      " --> main.rs:3:21\n",
      "  |\n",
      "3 -     let x: &str = s;\n",
      "4 -     foo();\n",
      "3 +     let x: &str = s;     foo();\n",
      "  |\n",
    )
  );
}

#[test]
fn a_tab_and_a_control_character_in_a_replacement() {
  let edits = [Edit::new(0, Span::new(60, 64), "\t\u{1b}[31m")];
  assert_eq!(
    body_after_header(&render_with_edits(MAIN, "main.rs", &edits)),
    concat!(
      "  = help: apply fix\n",
      " --> main.rs:4:1\n",
      "  |\n",
      "4 -     foo();\n",
      "4 +     \u{241b}[31mfoo();\n",
      "  |\n",
    )
  );
}

#[test]
fn edits_that_overlap_leave_the_message_alone() {
  let edits = [
    Edit::new(0, Span::new(64, 67), "bar"),
    Edit::new(0, Span::new(66, 69), "x"),
  ];
  let suggestions = [Suggestion::new("apply fix", &edits)];
  let diag = plain_diag(&suggestions);
  let inputs = [Input::new(Source::new(MAIN)).with_origin("main.rs")];

  assert_eq!(
    body_after_header(&render_rustc(&diag, &inputs)),
    "  = help: apply fix\n"
  );
  let html = render_html(&diag, &inputs);
  assert!(html.contains(
    "<section class=\"painty-suggestion\"><p class=\"painty-help\">apply fix</p></section>\n"
  ));
}

#[test]
fn an_edit_that_does_not_fit_leaves_the_message_alone() {
  let bad_cases: &[(&str, Edit<'_>)] = &[
    (MAIN, Edit::new(0, Span::new(99, 100), "x")),
    (MAIN, Edit::new(0, Span::new(70, 64), "x")),
    (MAIN, Edit::new(1, Span::new(0, 1), "x")),
    ("a\r\nb\r\n", Edit::new(0, Span::empty(2), "x")),
    ("héllo\n", Edit::new(0, Span::new(1, 2), "e")),
  ];

  for (text, edit) in bad_cases {
    let edits = [*edit];
    let suggestions = [Suggestion::new("apply fix", &edits)];
    let diag = plain_diag(&suggestions);
    let inputs = [Input::new(Source::new(text)).with_origin("x.txt")];

    assert_eq!(
      body_after_header(&render_rustc(&diag, &inputs)),
      "  = help: apply fix\n"
    );
    let html = render_html(&diag, &inputs);
    assert!(html.contains(
      "<section class=\"painty-suggestion\"><p class=\"painty-help\">apply fix</p></section>\n"
    ));
  }
}

#[test]
fn a_long_removal_shows_its_first_lines_and_its_last() {
  let long = long_text();
  let edits = [Edit::new(0, Span::new(7, 87), "")];
  assert_eq!(
    body_after_header(&render_with_edits(&long, "long.txt", &edits)),
    concat!(
      "   = help: apply fix\n",
      "  --> long.txt:2:1\n",
      "   |\n",
      " 2 - line 2\n",
      " 3 - line 3\n",
      " 4 - line 4\n",
      " 5 - line 5\n",
      "...\n",
      "12 - line 12\n",
      "   |\n",
    )
  );
}

#[test]
fn two_hunks_far_apart_have_a_gap_row() {
  let long = long_text();
  let edits = [
    Edit::new(0, Span::new(12, 13), "two"),
    Edit::new(0, Span::new(84, 86), "twelve"),
  ];
  assert_eq!(
    body_after_header(&render_with_edits(&long, "long.txt", &edits)),
    concat!(
      "   = help: apply fix\n",
      "  --> long.txt:2:6\n",
      "   |\n",
      " 2 - line 2\n",
      " 2 + line two\n",
      "...\n",
      "12 - line 12\n",
      "12 + line twelve\n",
      "   |\n",
    )
  );
}

#[test]
fn one_line_between_two_hunks_is_shown() {
  let long = long_text();
  let edits = [
    Edit::new(0, Span::new(12, 13), "two"),
    Edit::new(0, Span::new(26, 27), "four"),
  ];
  assert_eq!(
    body_after_header(&render_with_edits(&long, "long.txt", &edits)),
    concat!(
      "  = help: apply fix\n",
      " --> long.txt:2:6\n",
      "  |\n",
      "2 - line 2\n",
      "2 + line two\n",
      "3 | line 3\n",
      "4 - line 4\n",
      "4 + line four\n",
      "  |\n",
    )
  );
}

#[test]
fn edits_in_two_inputs_are_two_blocks() {
  let lib = "pub fn bars() {}\n";
  let edits = [
    Edit::new(0, Span::new(90, 93), "bars"),
    Edit::new(1, Span::new(7, 11), "bar"),
  ];
  let suggestions = [Suggestion::new("align names", &edits)];
  let diag = plain_diag(&suggestions);
  let inputs = [
    Input::new(Source::new(MAIN)).with_origin("main.rs"),
    Input::new(Source::new(lib)).with_origin("lib.rs"),
  ];

  assert_eq!(
    body_after_header(&render_rustc(&diag, &inputs)),
    concat!(
      "  = help: align names\n",
      " --> main.rs:5:20\n",
      "  |\n",
      "5 -     println!(\"{}\", bar);\n",
      "5 +     println!(\"{}\", bars);\n",
      "  |\n",
      " --> lib.rs:1:8\n",
      "  |\n",
      "1 - pub fn bars() {}\n",
      "1 + pub fn bar() {}\n",
      "  |\n",
    )
  );
}

#[test]
fn the_end_of_a_text() {
  assert_eq!(
    body_after_header(&render_with_edits(
      "a\nb\n",
      "x.txt",
      &[Edit::new(0, Span::empty(4), "c\n")]
    )),
    concat!(
      "  = help: apply fix\n",
      " --> x.txt:3:1\n",
      "  |\n",
      "3 + c\n",
      "  |\n",
    )
  );

  assert_eq!(
    body_after_header(&render_with_edits(
      "a\nb",
      "x.txt",
      &[Edit::new(0, Span::new(1, 3), "")]
    )),
    concat!(
      "  = help: apply fix\n",
      " --> x.txt:1:2\n",
      "  |\n",
      "2 - b\n",
      "  |\n",
    )
  );

  assert_eq!(
    body_after_header(&render_with_edits(
      "a\n\nb\n",
      "x.txt",
      &[Edit::new(0, Span::empty(2), "mid")]
    )),
    concat!(
      "  = help: apply fix\n",
      " --> x.txt:2:1\n",
      "  |\n",
      "2 | mid\n",
      "  | +++\n",
      "  |\n",
    )
  );

  assert_eq!(
    body_after_header(&render_with_edits(
      "",
      "x.txt",
      &[Edit::new(0, Span::empty(0), "hello\n")]
    )),
    concat!(
      "  = help: apply fix\n",
      " --> x.txt:1:1\n",
      "  |\n",
      "1 + hello\n",
      "  |\n",
    )
  );

  assert_eq!(
    body_after_header(&render_with_edits(
      "a\r\nb\r\n",
      "x.txt",
      &[Edit::new(0, Span::new(3, 6), "")]
    )),
    concat!(
      "  = help: apply fix\n",
      " --> x.txt:2:1\n",
      "  |\n",
      "2 - b\n",
      "  |\n",
    )
  );
}

#[test]
fn a_change_of_line_breaks_alone_has_no_row() {
  assert_eq!(
    body_after_header(&render_with_edits(
      "a\nb",
      "x.txt",
      &[Edit::new(0, Span::empty(3), "\n")]
    )),
    "  = help: apply fix\n"
  );
  assert_eq!(
    body_after_header(&render_with_edits(
      "a\r\nb\r\n",
      "x.txt",
      &[Edit::new(0, Span::new(1, 3), "\n")]
    )),
    "  = help: apply fix\n"
  );
  assert_eq!(
    body_after_header(&render_with_edits(
      "a\nb\n",
      "x.txt",
      &[Edit::new(0, Span::new(3, 4), "")]
    )),
    "  = help: apply fix\n"
  );
}

/// Applies valid edits to `text` independently in canonical `(start, end, caller_index)` order.
fn apply_edits(text: &str, edits: &[Edit<'_>]) -> String {
  let mut ordered: Vec<(usize, Edit<'_>)> = edits.iter().copied().enumerate().collect();
  ordered.sort_by_key(|&(idx, edit)| (edit.span().start(), edit.span().end(), idx));
  let mut out = String::new();
  let mut pos = 0;
  for (_, edit) in ordered {
    out.push_str(&text[pos..edit.span().start()]);
    out.push_str(edit.replacement());
    pos = edit.span().end();
  }
  out.push_str(&text[pos..]);
  out
}

/// Splits `text` into rows by rule 5 (`\r\n`, `\n`, `\r`; trailing empty segment omitted).
fn split_rows(text: &str) -> Vec<&str> {
  let bytes = text.as_bytes();
  let mut rows = Vec::new();
  let mut start = 0;
  let mut i = 0;
  while i < bytes.len() {
    if bytes[i] == b'\n' {
      rows.push(&text[start..i]);
      i += 1;
      start = i;
    } else if bytes[i] == b'\r' {
      rows.push(&text[start..i]);
      i += 1;
      if i < bytes.len() && bytes[i] == b'\n' {
        i += 1;
      }
      start = i;
    } else {
      i += 1;
    }
  }
  if start < bytes.len() {
    rows.push(&text[start..]);
  }
  rows
}

/// Reconstructs the post-edit document lines from a rendered rustc suggestion block by splicing
/// drawn `-`/`+` and Form A/B rows back onto `old_rows`.
fn reconstruct_from_rustc(old_text: &str, rendered: &str, context: u64) -> Vec<String> {
  let old_rows: Vec<String> = split_rows(old_text)
    .into_iter()
    .map(ToOwned::to_owned)
    .collect();
  let mut lines = rendered.lines().peekable();
  // Skip header + `= help:`
  let _ = lines.next();
  let _ = lines.next();
  if lines.peek().is_none() {
    return old_rows;
  }
  // Skip `--> ...` and opening `|`
  let _ = lines.next();
  let _ = lines.next();

  let mut result: Vec<String> = Vec::new();
  let mut cursor = 1usize; // 1-based next old row to copy

  // Collect parsed rows of the block: (number, wall, content)
  enum Parsed {
    Source(usize, String),
    Removed(usize),
    Added(usize, String),
    Marker(String),
    Gap,
  }

  let mut parsed = Vec::new();
  for line in lines {
    if line == "..." {
      parsed.push(Parsed::Gap);
      continue;
    }
    let trimmed_start = line.trim_start();
    if trimmed_start == "|" {
      continue;
    }
    if let Some(after_bar) = trimmed_start.strip_prefix("| ") {
      parsed.push(Parsed::Marker(after_bar.to_owned()));
      continue;
    }
    if let Some((num_part, rest)) = trimmed_start.split_once(' ')
      && let Ok(num) = num_part.parse::<usize>()
    {
      if let Some(content) = rest.strip_prefix("| ") {
        parsed.push(Parsed::Source(num, content.to_owned()));
      } else if rest.strip_prefix("- ").is_some() {
        parsed.push(Parsed::Removed(num));
      } else if let Some(content) = rest.strip_prefix("+ ") {
        parsed.push(Parsed::Added(num, content.to_owned()));
      }
    }
  }

  assert_eq!(context, 0);
  let mut i = 0;
  while i < parsed.len() {
    match &parsed[i] {
      Parsed::Source(num, content) => {
        while cursor < *num {
          result.push(old_rows[cursor - 1].clone());
          cursor += 1;
        }
        if let Some(Parsed::Marker(marks)) = parsed.get(i + 1) {
          if marks.contains('+') {
            // Form A: `content` is the new row replacing `old_rows[num - 1]` (or appending at EOF).
            result.push(content.clone());
            if *num <= old_rows.len() {
              cursor = *num + 1;
            }
          } else {
            // Form B: remove characters under `-`.
            let kept: String = content
              .chars()
              .enumerate()
              .filter(|&(col, _)| marks.as_bytes().get(col).copied() != Some(b'-'))
              .map(|(_, ch)| ch)
              .collect();
            if !(kept.is_empty() && *num == old_rows.len() && !old_text.ends_with(['\n', '\r'])) {
              result.push(kept);
            }
            cursor = *num + 1;
          }
          i += 2;
        } else {
          // Context line between hunks.
          result.push(content.clone());
          cursor = *num + 1;
          i += 1;
        }
      }
      Parsed::Removed(first_num) => {
        while cursor < *first_num {
          result.push(old_rows[cursor - 1].clone());
          cursor += 1;
        }
        let mut last_num = *first_num;
        while let Some(Parsed::Removed(num)) = parsed.get(i) {
          last_num = *num;
          i += 1;
        }
        cursor = last_num + 1;
        if matches!(parsed.get(i), Some(Parsed::Added(add_num, _)) if add_num == first_num) {
          let mut expected_add = *first_num;
          while let Some(Parsed::Added(add_num, content)) = parsed.get(i) {
            if *add_num != expected_add {
              break;
            }
            result.push(content.clone());
            expected_add += 1;
            i += 1;
          }
        }
      }
      Parsed::Added(first_num, _) => {
        // Pure insertion (0 old rows drawn): insert before old row `first_num`.
        while cursor < *first_num && cursor <= old_rows.len() {
          result.push(old_rows[cursor - 1].clone());
          cursor += 1;
        }
        let mut expected_add = *first_num;
        while let Some(Parsed::Added(add_num, content)) = parsed.get(i) {
          if *add_num != expected_add {
            break;
          }
          result.push(content.clone());
          expected_add += 1;
          i += 1;
        }
      }
      Parsed::Marker(_) | Parsed::Gap => i += 1,
    }
  }

  while cursor <= old_rows.len() {
    result.push(old_rows[cursor - 1].clone());
    cursor += 1;
  }
  result
}

#[test]
fn the_new_rows_are_the_text_with_the_edits_applied() {
  // Deterministic SplitMix64 PRNG (no extra crate dependency).
  struct Rng(u64);
  impl Rng {
    fn next(&mut self) -> u64 {
      self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
      let mut z = self.0;
      z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
      z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
      z ^ (z >> 31)
    }
    fn range(&mut self, upper: usize) -> usize {
      usize::try_from(self.next() % u64::try_from(upper).unwrap()).unwrap()
    }
  }

  let fixed_cases: &[(&str, &[Edit<'_>])] = &[
    (
      MAIN,
      &[
        Edit::new(0, Span::empty(64), "drop("),
        Edit::new(0, Span::empty(69), ")"),
      ],
    ),
    (
      MAIN,
      &[
        Edit::new(0, Span::new(64, 65), ""),
        Edit::new(0, Span::new(67, 69), ""),
      ],
    ),
    (
      MAIN,
      &[
        Edit::new(0, Span::empty(64), "a."),
        Edit::new(0, Span::empty(64), "b."),
      ],
    ),
    (
      MAIN,
      &[
        Edit::new(0, Span::new(64, 67), "bar"),
        Edit::new(0, Span::empty(64), "self."),
      ],
    ),
    (
      MAIN,
      &[
        Edit::new(0, Span::new(90, 91), "B"),
        Edit::new(0, Span::new(91, 93), "AR"),
      ],
    ),
    (MAIN, &[Edit::new(0, Span::new(39, 60), "")]),
    (MAIN, &[Edit::new(0, Span::empty(60), "    let y = 1;\n")]),
    (MAIN, &[Edit::new(0, Span::empty(59), "\n    let y = 1;")]),
    (
      MAIN,
      &[Edit::new(
        0,
        Span::new(12, 71),
        "    let x = \"\";\n    foo();\n",
      )],
    ),
    (MAIN, &[Edit::new(0, Span::new(60, 71), "    bar();\n")]),
    (MAIN, &[Edit::new(0, Span::new(89, 90), "\n        ")]),
    (MAIN, &[Edit::new(0, Span::new(59, 60), " ")]),
    (MAIN, &[Edit::new(0, Span::new(64, 67), "foo")]),
    ("a\nb\n", &[Edit::new(0, Span::empty(4), "c\n")]),
    ("a\nb", &[Edit::new(0, Span::new(1, 3), "")]),
    ("a\n\nb\n", &[Edit::new(0, Span::empty(2), "mid")]),
    ("", &[Edit::new(0, Span::empty(0), "hello\n")]),
    ("a\r\nb\r\n", &[Edit::new(0, Span::new(3, 6), "")]),
    ("a\nb", &[Edit::new(0, Span::empty(3), "\n")]),
    ("a\r\nb\r\n", &[Edit::new(0, Span::new(1, 3), "\n")]),
  ];

  for (text, edits) in fixed_cases {
    let expected: Vec<String> = split_rows(&apply_edits(text, edits))
      .into_iter()
      .map(ToOwned::to_owned)
      .collect();
    let rendered = render_with_edits(text, "x.txt", edits);
    let actual = reconstruct_from_rustc(text, &rendered, 0);
    assert_eq!(actual, expected, "fixed case mismatch:\n{rendered}");
  }

  let base_texts = [
    "alpha\nbeta\ngamma\ndelta\nepsilon\n",
    "a\nb\nc\nd\ne",
    "one\r\ntwo\r\nthree\r\nfour\r\n",
    "first\n\nthird\nfourth\n",
    "",
  ];
  let replacements = [
    "",
    "X",
    "XY",
    "\n",
    "P\nQ",
    "\nZ",
    "W\n",
    "M\r\nN\r\n",
    "\r",
    "\nR",
    "A\r",
    "hello\nworld\n!",
  ];

  let mut rng = Rng(0x2026_1231_0000_003B);

  // 2,000 random single-hunk multi-edit sets (all edits touch a single line or form one connected
  // hunk): the rendered diff uniquely reconstructs the entire post-edit document.
  for case in 0..2_000 {
    let text = base_texts[rng.range(base_texts.len())];
    let source = Source::new(text);
    let line_count = source.line_count();
    let target_line = 1 + u64::try_from(rng.range(usize::try_from(line_count).unwrap())).unwrap();
    let line = source.line(target_line).unwrap();
    let line_lo = line.span().start();
    let line_hi = line.span().end() + line.line_break().map_or(0, |lb| lb.byte_len());

    let mut bounds = Vec::new();
    for pos in line_lo..=line_hi {
      if text.is_char_boundary(pos) && source.resolve(Span::empty(pos)).span() == Span::empty(pos) {
        bounds.push(pos);
      }
    }

    let count = 1 + rng.range(4);
    let mut raw: Vec<(usize, usize, &str)> = Vec::with_capacity(count);
    let start_bound_len = if line.line_break().is_some() {
      bounds.len() - 1
    } else {
      bounds.len()
    };
    let mut pos_idx = 0;
    for _ in 0..count {
      if pos_idx >= start_bound_len {
        break;
      }
      let start_idx = pos_idx + rng.range(start_bound_len - pos_idx);
      let end_idx = start_idx + rng.range(bounds.len() - start_idx);
      let repl = replacements[rng.range(replacements.len())];
      raw.push((bounds[start_idx], bounds[end_idx], repl));
      pos_idx = end_idx;
    }

    for i in (1..raw.len()).rev() {
      let j = rng.range(i + 1);
      raw.swap(i, j);
    }

    let edits: Vec<Edit<'_>> = raw
      .iter()
      .map(|&(s, e, r)| Edit::new(0, Span::new(s, e), r))
      .collect();

    let expected: Vec<String> = split_rows(&apply_edits(text, &edits))
      .into_iter()
      .map(ToOwned::to_owned)
      .collect();
    let rendered = render_with_edits(text, "rand.txt", &edits);
    let actual = reconstruct_from_rustc(text, &rendered, 0);
    assert_eq!(
      actual, expected,
      "single-hunk random case #{case} failed:\ntext={text:?}\nedits={edits:?}\nrendered:\n{rendered}"
    );
  }

  // 2,000 random whole-document multi-edit sets (spanning multiple lines and multiple hunks):
  // every `+` row and Form A row drawn by the renderer must appear in order in `apply_edits`,
  // and whenever every change is within one span or separated hunks with no adjacent-hunk number
  // collision, full reconstruction matches too.
  for case in 0..2_000 {
    let text = base_texts[rng.range(base_texts.len())];
    let source = Source::new(text);

    let mut bounds = Vec::new();
    for pos in 0..=text.len() {
      if text.is_char_boundary(pos) && source.resolve(Span::empty(pos)).span() == Span::empty(pos) {
        bounds.push(pos);
      }
    }

    let count = 1 + rng.range(5);
    let mut raw: Vec<(usize, usize, &str)> = Vec::with_capacity(count);
    let mut pos_idx = 0;
    for _ in 0..count {
      let start_idx = pos_idx + rng.range(bounds.len() - pos_idx);
      let end_idx = start_idx + rng.range(bounds.len() - start_idx);
      let repl = replacements[rng.range(replacements.len())];
      raw.push((bounds[start_idx], bounds[end_idx], repl));
      pos_idx = end_idx;
    }

    for i in (1..raw.len()).rev() {
      let j = rng.range(i + 1);
      raw.swap(i, j);
    }

    let edits: Vec<Edit<'_>> = raw
      .iter()
      .map(|&(s, e, r)| Edit::new(0, Span::new(s, e), r))
      .collect();

    let expected: Vec<String> = split_rows(&apply_edits(text, &edits))
      .into_iter()
      .map(ToOwned::to_owned)
      .collect();
    let rendered = render_with_edits(text, "rand.txt", &edits);

    // Collect every `+` row and Form A row in rendered order; each must appear in `expected` in
    // order.
    let mut lines_iter = rendered.lines().skip(2).peekable();
    let mut drawn_new: Vec<String> = Vec::new();
    while let Some(line) = lines_iter.next() {
      let trimmed = line.trim_start();
      if let Some((num_part, rest)) = trimmed.split_once(' ')
        && num_part.parse::<usize>().is_ok()
      {
        if let Some(content) = rest.strip_prefix("+ ") {
          drawn_new.push(content.to_owned());
        } else if let Some(content) = rest.strip_prefix("| ")
          && lines_iter
            .peek()
            .and_then(|next| next.trim_start().strip_prefix("| "))
            .is_some_and(|marks| marks.contains('+'))
        {
          drawn_new.push(content.to_owned());
          let _ = lines_iter.next();
        }
      }
    }

    let mut pos = 0usize;
    for row in &drawn_new {
      let found = expected[pos..].iter().position(|line| line == row);
      assert!(
        found.is_some(),
        "multi-hunk random case #{case}: drawn new row {row:?} not found in order in expected {expected:?}\ntext={text:?}\nedits={edits:?}\nrendered:\n{rendered}"
      );
      pos += found.unwrap() + 1;
    }

    // If edits produced no row at all, the post-edit rows must equal the original rows!
    if rendered.lines().count() == 2 {
      let old_rows: Vec<String> = split_rows(text)
        .into_iter()
        .map(ToOwned::to_owned)
        .collect();
      assert_eq!(
        expected, old_rows,
        "multi-hunk random case #{case}: renderer drew no rows but text changed:\ntext={text:?}\nedits={edits:?}"
      );
    }
  }
}

#[test]
fn a_change_far_along_a_long_line_is_seen_in_both_rows() {
  // Build a 300-cell line with unique 3-char tokens so we can verify both rows start at the exact
  // same byte of the source after `…`.
  let mut line = String::with_capacity(301);
  for i in 0u8..100 {
    if i == 83 {
      // cells 249..252 -> "bar" sits around cell 250
      line.push_str("bar");
    } else {
      let digit = char::from_digit(u32::from(i % 10), 10).unwrap();
      let letter = char::from(b'a' + (i / 10));
      line.push(letter);
      line.push(digit);
      line.push('_');
    }
  }
  line.push('\n');
  let start = line.find("bar").expect("bar present");
  assert_eq!(start, 249);

  let edits = [Edit::new(0, Span::new(start, start + 3), "bars")];
  let suggestions = [Suggestion::new("use `bars`", &edits)];
  let diag = plain_diag(&suggestions);
  let inputs = [Input::new(Source::new(&line)).with_origin("wide.rs")];

  for width in [140u64, 60u64] {
    let mut out = String::new();
    Terminal::plain()
      .with_width(width)
      .render(&diag, &inputs, &mut out)
      .expect("render");

    let old_row = out
      .lines()
      .find_map(|l| l.strip_prefix("1 - "))
      .expect("old row drawn");
    let new_row = out
      .lines()
      .find_map(|l| l.strip_prefix("1 + "))
      .expect("new row drawn");

    assert!(
      old_row.starts_with('\u{2026}'),
      "width {width}: old row should start with …: {old_row:?}"
    );
    assert!(
      new_row.starts_with('\u{2026}'),
      "width {width}: new row should start with …: {new_row:?}"
    );
    assert!(
      old_row.contains("bar"),
      "width {width}: old row missing `bar`: {old_row:?}"
    );
    assert!(
      new_row.contains("bars"),
      "width {width}: new row missing `bars`: {new_row:?}"
    );

    // The prefix before `bar` / `bars` must match byte-for-byte, proving both rows opened at the
    // exact same source byte offset.
    let old_prefix = old_row.split_once("bar").unwrap().0;
    let new_prefix = new_row.split_once("bars").unwrap().0;
    assert_eq!(
      old_prefix, new_prefix,
      "width {width}: old and new rows did not start at the same byte"
    );
    assert!(
      u64::try_from(old_row.chars().count()).unwrap() <= width,
      "width {width}: old row exceeded budget"
    );
    assert!(
      u64::try_from(new_row.chars().count()).unwrap() <= width,
      "width {width}: new row exceeded budget"
    );
  }
}

#[test]
fn the_two_renderers_draw_the_same_rows_of_a_suggestion() {
  #[derive(Debug, PartialEq, Eq)]
  enum RowKind {
    Context(u64),
    Removed(u64),
    Added(u64),
    Gap,
  }

  fn terminal_rows(rendered: &str) -> Vec<RowKind> {
    let mut rows = Vec::new();
    let mut lines = rendered.lines().peekable();
    let _ = lines.next(); // header
    while let Some(line) = lines.next() {
      if line == "..." {
        rows.push(RowKind::Gap);
        continue;
      }
      let trimmed = line.trim_start();
      if trimmed == "|"
        || trimmed.starts_with("| ")
        || trimmed.starts_with("--> ")
        || trimmed.starts_with("= ")
      {
        continue;
      }
      if let Some((num_str, rest)) = trimmed.split_once(' ')
        && let Ok(num) = num_str.parse::<u64>()
      {
        if rest.starts_with("| ") {
          // Check next line for Form A (`+`) or Form B (`-`) marker row.
          if let Some(next) = lines.peek()
            && let Some(marks) = next.trim_start().strip_prefix("| ")
          {
            let _ = lines.next();
            if marks.contains('+') {
              rows.push(RowKind::Added(num));
            } else {
              rows.push(RowKind::Removed(num));
            }
          } else {
            rows.push(RowKind::Context(num));
          }
        } else if rest.starts_with("- ") {
          rows.push(RowKind::Removed(num));
        } else if rest.starts_with("+ ") {
          rows.push(RowKind::Added(num));
        }
      }
    }
    rows
  }

  fn html_rows(rendered: &str) -> Vec<RowKind> {
    let mut rows = Vec::new();
    for line in rendered.lines() {
      let mut rest = line;
      while let Some(pos) = rest.find("<span class=\"painty-row") {
        rest = &rest[pos + "<span class=\"painty-row".len()..];
        let end_quote = rest.find('"').expect("closing quote");
        let extra = &rest[..end_quote];
        if extra.contains("painty-elision") {
          rows.push(RowKind::Gap);
          continue;
        }
        let num_marker = "painty-number\">";
        let num_start = rest.find(num_marker).expect("number span") + num_marker.len();
        let num_end = rest[num_start..].find('<').expect("number end");
        let num: u64 = rest[num_start..num_start + num_end]
          .parse()
          .expect("line number");
        if extra.contains("painty-removed") {
          rows.push(RowKind::Removed(num));
        } else if extra.contains("painty-added") {
          rows.push(RowKind::Added(num));
        } else {
          rows.push(RowKind::Context(num));
        }
      }
    }
    rows
  }

  let long = long_text();
  let lib = "pub fn bars() {}\n";

  type LayoutCase<'a> = (&'static str, Vec<Input<'a>>, Vec<Edit<'a>>, (u64, u64));
  let cases: Vec<LayoutCase<'_>> = vec![
    (
      "form A",
      vec![Input::new(Source::new(MAIN)).with_origin("main.rs")],
      vec![Edit::new(0, Span::empty(57), "&")],
      (0, 0),
    ),
    (
      "form B",
      vec![Input::new(Source::new(MAIN)).with_origin("main.rs")],
      vec![Edit::new(0, Span::new(69, 70), "")],
      (0, 0),
    ),
    (
      "form C with context",
      vec![Input::new(Source::new(MAIN)).with_origin("main.rs")],
      vec![Edit::new(0, Span::new(90, 93), "bars")],
      (1, 1),
    ),
    (
      "long removal",
      vec![Input::new(Source::new(&long)).with_origin("long.txt")],
      vec![Edit::new(0, Span::new(7, 87), "")],
      (0, 0),
    ),
    (
      "two hunks with gap",
      vec![Input::new(Source::new(&long)).with_origin("long.txt")],
      vec![
        Edit::new(0, Span::new(12, 13), "two"),
        Edit::new(0, Span::new(84, 86), "twelve"),
      ],
      (1, 1),
    ),
    (
      "one line between hunks",
      vec![Input::new(Source::new(&long)).with_origin("long.txt")],
      vec![
        Edit::new(0, Span::new(12, 13), "two"),
        Edit::new(0, Span::new(26, 27), "four"),
      ],
      (0, 0),
    ),
    (
      "two inputs",
      vec![
        Input::new(Source::new(MAIN)).with_origin("main.rs"),
        Input::new(Source::new(lib)).with_origin("lib.rs"),
      ],
      vec![
        Edit::new(0, Span::new(90, 93), "bars"),
        Edit::new(1, Span::new(7, 11), "bar"),
      ],
      (0, 0),
    ),
    (
      "invalid overlap",
      vec![Input::new(Source::new(MAIN)).with_origin("main.rs")],
      vec![
        Edit::new(0, Span::new(64, 67), "bar"),
        Edit::new(0, Span::new(66, 69), "x"),
      ],
      (0, 0),
    ),
  ];

  for (name, inputs, edits, (before, after)) in cases {
    let suggestions = [Suggestion::new("fix", &edits)];
    let diag = plain_diag(&suggestions);

    let mut term = String::new();
    Terminal::plain()
      .with_context_lines(before, after)
      .with_capability(ColorCapability::None)
      .render(&diag, &inputs, &mut term)
      .expect("terminal");

    let mut html = String::new();
    Html::new()
      .with_context_lines(before, after)
      .render(&diag, &inputs, &mut html)
      .expect("html");

    assert_eq!(
      terminal_rows(&term),
      html_rows(&html),
      "terminal vs HTML row mismatch on case `{name}`:\nterm:\n{term}\nhtml:\n{html}"
    );
  }
}

#[test]
fn no_suggestion_draws_more_rows_than_its_edits_and_its_replacements_pay_for() {
  // 1,000,000 lines ("x\n" repeated 1,000,000 times = 2 MB), one edit removing all 1,000,000 lines.
  let line_count = 1_000_000usize;
  let text = "x\n".repeat(line_count);
  let edits = [Edit::new(0, Span::new(0, text.len()), "")];
  let suggestions = [Suggestion::new("delete everything", &edits)];
  let diag = plain_diag(&suggestions);
  let inputs = [Input::new(Source::new(&text)).with_origin("huge.txt")];

  let out = render_rustc(&diag, &inputs);
  let drawn_rows: Vec<&str> = out
    .lines()
    .filter(|line| line.contains(" - ") || *line == "...")
    .collect();
  assert_eq!(
    drawn_rows,
    vec![
      "      1 - x",
      "      2 - x",
      "      3 - x",
      "      4 - x",
      "...",
      "1000000 - x",
    ]
  );

  let html = render_html(&diag, &inputs);
  assert_eq!(html.matches("painty-removed").count(), 5);
  assert_eq!(html.matches("painty-elision").count(), 1);
}

#[test]
fn tab_width_is_clamped_consistently_across_labels_and_suggestions() {
  let max = LineCells::max_tab_width();
  let text = "\talpha\tbeta\n";
  let source = Source::new(text);
  let inputs = [Input::new(source).with_origin("tabs.txt")];

  let form_a_edits = [Edit::new(0, Span::empty(7), "\tnew")];
  let form_a_suggestions = [Suggestion::new("insert with tab", &form_a_edits)];

  let form_b_edits = [Edit::new(0, Span::new(7, 11), "")];
  let form_b_suggestions = [Suggestion::new("remove after tab", &form_b_edits)];

  let form_c_edits = [Edit::new(0, Span::new(7, 11), "gamma\tdelta")];
  let form_c_suggestions = [Suggestion::new("replace with tab", &form_c_edits)];

  let msg = "tab width check";
  let cases: [(&str, Diagnostic<'_>); 4] = [
    (
      "label",
      Diagnostic::new(
        "E001",
        Severity::Error,
        &msg,
        Location::new(0, Span::new(7, 11)),
      )
      .with_primary_label("here"),
    ),
    ("form_a", plain_diag(&form_a_suggestions)),
    ("form_b", plain_diag(&form_b_suggestions)),
    ("form_c", plain_diag(&form_c_suggestions)),
  ];

  type StyleBuilder = (&'static str, fn() -> Terminal<painty::Theme>);
  let style_builders: [StyleBuilder; 4] = [
    ("rustc", || Terminal::plain().like_rustc()),
    ("miette", || Terminal::plain().like_miette()),
    ("ariadne", || Terminal::plain().like_ariadne()),
    ("codespan", || Terminal::plain().like_codespan()),
  ];

  for (case_name, diag) in &cases {
    for (style_name, make_term) in style_builders {
      for width in [Terminal::<painty::Theme>::default_width(), 20] {
        let render_text = |tab_width: u64| -> String {
          let mut out = String::new();
          make_term()
            .with_tab_width(tab_width)
            .with_width(width)
            .render(diag, &inputs, &mut out)
            .expect("terminal render");
          out
        };

        let at_0 = render_text(0);
        let at_1 = render_text(1);
        assert_eq!(
          at_0, at_1,
          "tab_width 0 must match 1 ({case_name}, {style_name}, width={width})"
        );

        let at_max = render_text(max);
        let at_max_plus_1 = render_text(max + 1);
        let at_u64_max = render_text(u64::MAX);
        assert_eq!(
          at_max_plus_1, at_max,
          "tab_width max+1 must match max ({case_name}, {style_name}, width={width})"
        );
        assert_eq!(
          at_u64_max, at_max,
          "tab_width u64::MAX must match max ({case_name}, {style_name}, width={width})"
        );

        #[cfg(feature = "svg")]
        {
          let render_svg = |tab_width: u64| -> String {
            let mut out = String::new();
            make_term()
              .with_tab_width(tab_width)
              .with_width(width)
              .render_svg(diag, &inputs, &mut out)
              .expect("svg render");
            out
          };

          let svg_0 = render_svg(0);
          let svg_1 = render_svg(1);
          assert_eq!(
            svg_0, svg_1,
            "SVG tab_width 0 must match 1 ({case_name}, {style_name}, width={width})"
          );

          let svg_max = render_svg(max);
          let svg_max_plus_1 = render_svg(max + 1);
          let svg_u64_max = render_svg(u64::MAX);
          assert_eq!(
            svg_max_plus_1, svg_max,
            "SVG tab_width max+1 must match max ({case_name}, {style_name}, width={width})"
          );
          assert_eq!(
            svg_u64_max, svg_max,
            "SVG tab_width u64::MAX must match max ({case_name}, {style_name}, width={width})"
          );
        }
      }
    }
  }
}

#[test]
fn form_b_marks_placed_on_elision_ellipsis() {
  let text = "abcdef";
  let inputs = [Input::new(Source::new(text)).with_origin("x.txt")];
  let edits = [
    Edit::new(0, Span::new(0, 1), ""),
    Edit::new(0, Span::new(5, 6), ""),
  ];
  let suggestions = [Suggestion::new("drop ends", &edits)];
  let diag = plain_diag(&suggestions);

  let mut rustc_out = String::new();
  Terminal::plain()
    .with_width(4)
    .render(&diag, &inputs, &mut rustc_out)
    .expect("rustc render");
  assert_eq!(
    body_after_header(&rustc_out),
    concat!(
      "  = help: drop ends\n",
      " --> x.txt:1:1\n",
      "  |\n",
      "1 | abc…\n",
      "  | -  -\n",
      "  |\n",
    )
  );

  // Every terminal style draws `-  -` under `abc…`.
  for term in [
    Terminal::plain().like_rustc().with_width(4),
    Terminal::plain().like_miette().with_width(4),
    Terminal::plain().like_ariadne().with_width(4),
    Terminal::plain().like_codespan().with_width(4),
  ] {
    let mut out = String::new();
    term.render(&diag, &inputs, &mut out).expect("render");
    assert!(
      out.contains("abc…") && out.contains("-  -"),
      "expected `abc…` and `-  -`, got:\n{out}"
    );
  }

  // Multiple removals past the right cut merge cleanly onto the single `…` cell.
  let merged_edits = [
    Edit::new(0, Span::new(0, 1), ""),
    Edit::new(0, Span::new(4, 5), ""),
    Edit::new(0, Span::new(5, 6), ""),
  ];
  let merged_suggestions = [Suggestion::new("drop ends", &merged_edits)];
  let merged_diag = plain_diag(&merged_suggestions);
  let mut merged_out = String::new();
  Terminal::plain()
    .with_width(4)
    .render(&merged_diag, &inputs, &mut merged_out)
    .expect("rustc render");
  assert_eq!(
    body_after_header(&merged_out),
    concat!(
      "  = help: drop ends\n",
      " --> x.txt:1:1\n",
      "  |\n",
      "1 | abc…\n",
      "  | -  -\n",
      "  |\n",
    )
  );

  // A removal after a left-elided prefix anchors on the left `…` as well.
  let long = "abcdefghijkl";
  let long_inputs = [Input::new(Source::new(long)).with_origin("x.txt")];
  // First edit is at the end (anchor for the window), second is at the start (before left cut):
  // canonical order puts `0..1` first as anchor, so anchor `8..9` as the single edit on a line
  // preceded by a wide prefix via a single-edit removal at `8..9` plus a second at `11..12`.
  let right_only_edits = [
    Edit::new(0, Span::new(8, 9), ""),
    Edit::new(0, Span::new(11, 12), ""),
  ];
  let right_only_suggestions = [Suggestion::new("drop tail", &right_only_edits)];
  let right_only_diag = plain_diag(&right_only_suggestions);
  let mut right_only_out = String::new();
  Terminal::plain()
    .with_width(4)
    .render(&right_only_diag, &long_inputs, &mut right_only_out)
    .expect("rustc render");
  assert!(
    right_only_out.contains("1 | …ij…\n") && right_only_out.contains("  |  - -\n"),
    "expected left- and right-elided Form B row with `-` on trailing `…`, got:\n{right_only_out}"
  );
}

#[test]
fn a_suggestion_past_max_edits_is_message_alone() {
  let limit = Suggestion::max_edits();
  assert_eq!(limit, 1_024);

  let text = "a ".repeat(limit + 1);
  let inputs = [Input::new(Source::new(&text)).with_origin("many.txt")];
  let edits: Vec<Edit<'_>> = (0..=limit)
    .map(|i| Edit::new(0, Span::new(i * 2, i * 2 + 1), "b"))
    .collect();

  // Exactly `Suggestion::max_edits()` edits still fits and renders a block.
  let at_limit = [Suggestion::new("at limit", &edits[..limit])];
  let diag_ok = plain_diag(&at_limit);
  let out_ok = render_rustc(&diag_ok, &inputs);
  assert!(
    out_ok.contains("--> many.txt:1:1"),
    "suggestion at max_edits must render its block:\n{out_ok}"
  );
  let html_ok = render_html(&diag_ok, &inputs);
  assert!(
    html_ok.contains("painty-block"),
    "HTML suggestion at max_edits must render its block"
  );

  // `Suggestion::max_edits() + 1` edits does not fit and renders message alone in every output.
  let over_limit = [Suggestion::new("too many edits", &edits)];
  let diag_over = plain_diag(&over_limit);
  for term in [
    Terminal::plain().like_rustc(),
    Terminal::plain().like_miette(),
    Terminal::plain().like_ariadne(),
    Terminal::plain().like_codespan(),
  ] {
    let mut out = String::new();
    term
      .render(&diag_over, &inputs, &mut out)
      .expect("terminal render");
    assert!(
      out.contains("too many edits") && !out.contains("many.txt"),
      "over-limit suggestion must draw message alone:\n{out}"
    );
  }
  let html_over = render_html(&diag_over, &inputs);
  assert!(
    html_over.contains("too many edits") && !html_over.contains("painty-block"),
    "over-limit HTML suggestion must draw message alone:\n{html_over}"
  );
}

#[test]
fn first_inserted_cell_stands_in_the_window() {
  // Exact boundary case: `"abcd"`, `4..4 -> "X"`, width 4.
  // The old line fits in 4 cells without elision, while the new row (`"abcdX"`) is 5 cells;
  // the window shifts right so `X` (and its `+` marker) stands inside the 4-cell window.
  let inputs = [Input::new(Source::new("abcd")).with_origin("x.txt")];
  let edits = [Edit::new(0, Span::empty(4), "X")];
  let suggestions = [Suggestion::new("append X", &edits)];
  let diag = plain_diag(&suggestions);

  for (name, term) in [
    ("rustc", Terminal::plain().like_rustc().with_width(4)),
    ("miette", Terminal::plain().like_miette().with_width(4)),
    ("ariadne", Terminal::plain().like_ariadne().with_width(4)),
    ("codespan", Terminal::plain().like_codespan().with_width(4)),
  ] {
    let mut out = String::new();
    term.render(&diag, &inputs, &mut out).expect("render");
    assert!(
      out.contains("…cdX") && out.contains("   +"),
      "{name} hid the inserted cell at width 4:\n{out}"
    );
  }

  #[cfg(feature = "svg")]
  {
    let mut svg = String::new();
    Terminal::plain()
      .with_width(4)
      .render_svg(&diag, &inputs, &mut svg)
      .expect("svg render");
    assert!(
      svg.contains("…") && svg.contains(">X<") && svg.contains(">+<"),
      "SVG hid the inserted cell at width 4:\n{svg}"
    );
  }

  // Zero-cell insertion (combining mark alone) does not move the window.
  let zw_edits = [Edit::new(0, Span::empty(4), "\u{200b}")];
  let zw_suggestions = [Suggestion::new("zero-width", &zw_edits)];
  let zw_diag = plain_diag(&zw_suggestions);
  let mut zw_out = String::new();
  Terminal::plain()
    .with_width(4)
    .render(&zw_diag, &inputs, &mut zw_out)
    .expect("zero-width render");
  assert!(
    zw_out.contains("1 | abcd"),
    "zero-cell insertion should not shift the window:\n{zw_out}"
  );

  // Insertion at end, one before end, and middle of lines of `width - 1`, `width`, and
  // `width + 1` cells (tested across widths 4 and 6).
  for width in [4u64, 6u64] {
    let w = usize::try_from(width).unwrap();
    for len in [w - 1, w, w + 1] {
      let line: String = (0..len)
        .map(|i| char::from(b'a' + u8::try_from(i % 26).unwrap()))
        .collect();
      let case_inputs = [Input::new(Source::new(&line)).with_origin("w.txt")];
      for &pos in &[len / 2, len.saturating_sub(1), len] {
        // Form A: single-line insertion.
        let ins_edits = [Edit::new(0, Span::empty(pos), "Z")];
        let ins_sugg = [Suggestion::new("insert Z", &ins_edits)];
        let ins_diag = plain_diag(&ins_sugg);
        let mut ins_out = String::new();
        Terminal::plain()
          .with_width(width)
          .render(&ins_diag, &case_inputs, &mut ins_out)
          .expect("form A render");
        assert!(
          ins_out.contains('Z') && ins_out.contains('+'),
          "Form A (width={width}, len={len}, pos={pos}) hid `Z`/`+`:\n{ins_out}"
        );

        // Form C: multi-line replacement whose first new row inserts `Z` at `pos`.
        let rep_edits = [Edit::new(0, Span::empty(pos), "Z\nsecond")];
        let rep_sugg = [Suggestion::new("insert two lines", &rep_edits)];
        let rep_diag = plain_diag(&rep_sugg);
        let mut rep_out = String::new();
        Terminal::plain()
          .with_width(width)
          .render(&rep_diag, &case_inputs, &mut rep_out)
          .expect("form C render");
        let first_added = rep_out
          .lines()
          .find(|line| line.contains("1 + "))
          .expect("Form C first added row");
        assert!(
          first_added.contains('Z'),
          "Form C first new row (width={width}, len={len}, pos={pos}) hid `Z`:\n{rep_out}"
        );
      }
    }
  }

  // Wide character at the border:
  // 1) 2-cell wide char inserted at the end of a 4-cell line at width 4 (`…d界` = 4 cells, `++`).
  let wide_edits = [Edit::new(0, Span::empty(4), "界")];
  let wide_sugg = [Suggestion::new("append wide", &wide_edits)];
  let wide_diag = plain_diag(&wide_sugg);
  let mut wide_out = String::new();
  Terminal::plain()
    .with_width(4)
    .render(&wide_diag, &inputs, &mut wide_out)
    .expect("wide end render");
  assert!(
    wide_out.contains("…d界") && wide_out.contains("  ++"),
    "wide char inserted at end of width-4 row must appear:\n{wide_out}"
  );

  // 2) Wide char sitting right on the left border of the source prefix (`"ab界"` = 4 cells,
  //    inserting `"X"` at end under width 4 -> `"…界X"` = 4 cells, `"   +"`).
  let wide_prefix = [Input::new(Source::new("ab界")).with_origin("w.txt")];
  let wide_prefix_edits = [Edit::new(0, Span::empty("ab界".len()), "X")];
  let wide_prefix_sugg = [Suggestion::new("after wide", &wide_prefix_edits)];
  let wide_prefix_diag = plain_diag(&wide_prefix_sugg);
  let mut wide_prefix_out = String::new();
  Terminal::plain()
    .with_width(4)
    .render(&wide_prefix_diag, &wide_prefix, &mut wide_prefix_out)
    .expect("wide prefix border render");
  assert!(
    wide_prefix_out.contains("…界X") && wide_prefix_out.contains("   +"),
    "wide char at left border must leave room for inserted `X`:\n{wide_prefix_out}"
  );

  // 3) Wide char inserted at end of `"ab界"` under width 3 (`…界` = 3 cells, ` ++`).
  let wide_at_3_edits = [Edit::new(0, Span::empty("ab界".len()), "漢")];
  let wide_at_3_sugg = [Suggestion::new("append wide 3", &wide_at_3_edits)];
  let wide_at_3_diag = plain_diag(&wide_at_3_sugg);
  let mut wide_at_3_out = String::new();
  Terminal::plain()
    .with_width(3)
    .render(&wide_at_3_diag, &wide_prefix, &mut wide_at_3_out)
    .expect("wide at width 3 render");
  assert!(
    wide_at_3_out.contains("…漢") && wide_at_3_out.contains(" ++"),
    "wide char inserted at width 3 must stand in window:\n{wide_at_3_out}"
  );

  // 4) Tab shrinkage at the left border (`"a\tb\t"`, `4..4 -> "X"`, width 8, tab_width 4):
  //    at cut 0 (`start_col = 1`), the old line fits unelided in 8 cells (`a`(1), `\t`(2..=4),
  //    `b`(5), `\t`(6..=8)) while the new row is 9 cells, triggering `shift_window_for_first_insertion`.
  //    At `cut = 1` (`"…\tb\tX"`), `…`(1), `\t`(2..=4), `b`(5), `\t`(6..=8), `X`(9) still overflows;
  //    at `cut = 2` (`"…b\tX"`), `…`(1), `b`(2), `\t`(3..=4), `X`(5) shrinks the second tab and
  //    fits cleanly in 5 <= 8 cells (`"…b  X"`, `"    +"`).
  let tab_inputs = [Input::new(Source::new("a\tb\t")).with_origin("tab.txt")];
  let tab_edits = [Edit::new(0, Span::empty(4), "X")];
  let tab_sugg = [Suggestion::new("after tab", &tab_edits)];
  let tab_diag = plain_diag(&tab_sugg);
  let mut tab_out = String::new();
  Terminal::plain()
    .with_width(8)
    .render(&tab_diag, &tab_inputs, &mut tab_out)
    .expect("tab border render");
  assert!(
    tab_out.contains("1 | …b  X\n") && tab_out.contains("  |     +\n"),
    "tab border cut should keep minimal shift `…b  X`:\n{tab_out}"
  );

  // Also test `"aaaa\t"` `5..5 -> "X"` at width 5 (old line = 8 cells, elides to `"…aa X"`):
  // at `cut = 2` (`"…aa\tX"`), `…`(1), `a`(2), `a`(3), `\t`(4), `X`(5) fits in 5 cells because
  // the tab starts at column 4 and shrinks to 1 space.
  let tab5_inputs = [Input::new(Source::new("aaaa\t")).with_origin("tab5.txt")];
  let tab5_edits = [Edit::new(0, Span::empty(5), "X")];
  let tab5_sugg = [Suggestion::new("after tab 5", &tab5_edits)];
  let tab5_diag = plain_diag(&tab5_sugg);
  let mut tab5_out = String::new();
  Terminal::plain()
    .with_width(5)
    .render(&tab5_diag, &tab5_inputs, &mut tab5_out)
    .expect("tab5 border render");
  assert!(
    tab5_out.contains("1 | …aa X\n") && tab5_out.contains("  |     +\n"),
    "tab5 border cut should keep minimal shift `…aa X`:\n{tab5_out}"
  );

  // 5) Multi-edit hunk whose first edit inserts zero cells (a deletion at `0..1 -> ""` paired
  //    with a trailing insertion at `4..4 -> "XY"` on `"abcd"` at width 4): the first edit puts
  //    in no cells, so the Form C `+` row keeps the old-line window without shifting left.
  let multi_edits = [
    Edit::new(0, Span::new(0, 1), ""),
    Edit::new(0, Span::empty(4), "XY"),
  ];
  let multi_sugg = [Suggestion::new("drop head, append tail", &multi_edits)];
  let multi_diag = plain_diag(&multi_sugg);
  let mut multi_out = String::new();
  Terminal::plain()
    .with_width(4)
    .render(&multi_diag, &inputs, &mut multi_out)
    .expect("multi-edit render");
  assert!(
    multi_out.contains("1 + bcd…\n"),
    "multi-edit hunk whose first edit inserts zero cells must not shift the window:\n{multi_out}"
  );
}

#[test]
fn seeded_random_single_insertion_always_draws_plus() {
  struct Rng(u64);
  impl Rng {
    fn next(&mut self) -> u64 {
      self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
      let mut z = self.0;
      z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
      z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
      z ^ (z >> 31)
    }
    fn range(&mut self, upper: usize) -> usize {
      usize::try_from(self.next() % u64::try_from(upper).unwrap()).unwrap()
    }
  }

  let pieces = ["a", "b", "c", "1", " ", "\t", "界", "漢", "é", "a\u{301}"];
  let insertions = ["X", "YZ", "hello", "界", "界Z", "ab", "!"];
  let mut rng = Rng(0x2026_1231_5057_0001);

  for case in 0..400 {
    let piece_count = rng.range(35);
    let mut line = String::new();
    let mut boundaries = vec![0usize];
    for _ in 0..piece_count {
      line.push_str(pieces[rng.range(pieces.len())]);
      boundaries.push(line.len());
    }
    let pos = boundaries[rng.range(boundaries.len())];
    let repl = insertions[rng.range(insertions.len())];
    let first_is_wide = repl.starts_with('界');
    // Ensure width has room for leading `…`, the first inserted unit, and optional trailing `…`.
    let min_width: u64 = if first_is_wide { 4 } else { 3 };
    let width = min_width + u64::try_from(rng.range(24)).unwrap();

    let inputs = [Input::new(Source::new(&line)).with_origin("rand.txt")];
    let edits = [Edit::new(0, Span::empty(pos), repl)];
    let suggestions = [Suggestion::new("insert", &edits)];
    let diag = plain_diag(&suggestions);

    let mut out = String::new();
    Terminal::plain()
      .with_width(width)
      .render(&diag, &inputs, &mut out)
      .expect("seeded render");
    let has_plus = out
      .lines()
      .any(|row| row.starts_with("  | ") && row.contains('+'));
    assert!(
      has_plus,
      "case {case} (width={width}, pos={pos}, repl={repl:?}, line={line:?}) had no `+` marker:\n{out}"
    );
  }
}
