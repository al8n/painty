//! Ordered notes and help lines across all four terminal styles and HTML.

mod common;

#[path = "common/specimens.rs"]
mod specimens;

use common::{DuplicateField, SCHEMA};
use painty::{
  Diagnostic, Input, Location, Note, Severity, Source, Span, Theme, html::Html, terminal::Terminal,
};

const MAIN: &str = "fn main() {\n    let s = String::new();\n    let x: &str = s;\n    foo();\n    println!(\"{}\", bar);\n}\n";

fn render_terminal(
  terminal: Terminal<Theme>,
  diagnostic: &Diagnostic<'_>,
  inputs: &[Input<'_>],
) -> String {
  let mut out = String::new();
  terminal
    .render(diagnostic, inputs, &mut out)
    .expect("a String accepts everything");
  out
}

fn render_html(diagnostic: &Diagnostic<'_>, inputs: &[Input<'_>]) -> String {
  let mut out = String::new();
  Html::new()
    .render(diagnostic, inputs, &mut out)
    .expect("a String accepts everything");
  out
}

#[test]
fn one_help_note_draws_what_the_help_drew() {
  let fixture = DuplicateField::fixture();
  let labels = fixture.labels();
  let diagnostic = fixture.diagnostic(&labels);
  let inputs = [Input::new(Source::new(SCHEMA)).with_origin("widget.graphql")];

  assert_eq!(
    render_terminal(Terminal::plain().like_rustc(), &diagnostic, &inputs),
    "\
error[mylang::schema::duplicate-field]: `width` is defined twice
 --> widget.graphql:4:3
  |
3 |   width: Int
  |   ----- first defined here
4 |   width: Int
  |   ^^^^^ redefined here
  |
  = help: rename one of the two definitions
"
  );
  assert_eq!(
    render_terminal(Terminal::plain().like_miette(), &diagnostic, &inputs),
    "\
mylang::schema::duplicate-field

  × `width` is defined twice
   ╭─[widget.graphql:4:3]
 3 │   width: Int
   ·   ──┬──
   ·     ╰── first defined here
 4 │   width: Int
   ·   ━━┳━━
   ·     ┗━━ redefined here
   ╰────
  help: rename one of the two definitions
"
  );
  assert_eq!(
    render_terminal(Terminal::plain().like_ariadne(), &diagnostic, &inputs),
    "\
[mylang::schema::duplicate-field] Error: `width` is defined twice
   ╭─[ widget.graphql:4:3 ]
   │
 3 │   width: Int
   │   ──┬──
   │     ╰── first defined here
 4 │   width: Int
   │   ──┬──
   │     ╰── redefined here
   │
   │ Help: rename one of the two definitions
───╯
"
  );
  assert_eq!(
    render_terminal(Terminal::plain().like_codespan(), &diagnostic, &inputs),
    "\
error[mylang::schema::duplicate-field]: `width` is defined twice
  ┌─ widget.graphql:4:3
  │
3 │   width: Int
  │   ----- first defined here
4 │   width: Int
  │   ^^^^^ redefined here
  │
  = rename one of the two definitions
"
  );
  assert_eq!(
    render_html(&diagnostic, &inputs),
    "\
<div class=\"painty painty-error\">
<p class=\"painty-header\"><span class=\"painty-severity\">error</span><span class=\"painty-code\">mylang::schema::duplicate-field</span><span class=\"painty-message\">`width` is defined twice</span></p>
<section class=\"painty-block\">
<p class=\"painty-origin\"><span class=\"painty-name\">widget.graphql</span><span class=\"painty-position\">4:3</span></p>
<pre class=\"painty-excerpt\"><span class=\"painty-row\"><span class=\"painty-gutter painty-number\">3</span><span class=\"painty-text\">  <span class=\"painty-covered painty-secondary\">width</span>: Int</span></span>
<span class=\"painty-row painty-annotation\"><span class=\"painty-gutter painty-number\"></span><span class=\"painty-label painty-secondary\">first defined here</span></span>
<span class=\"painty-row\"><span class=\"painty-gutter painty-number\">4</span><span class=\"painty-text\">  <span class=\"painty-covered painty-primary\">width</span>: Int</span></span>
<span class=\"painty-row painty-annotation\"><span class=\"painty-gutter painty-number\"></span><span class=\"painty-label painty-primary\">redefined here</span></span></pre>
</section>
<p class=\"painty-help\">rename one of the two definitions</p>
</div>
"
  );

  // Every specimen in the gallery still matches its committed HTML file byte-for-byte, and its
  // four terminal styles keep the exact single-help rendering.
  for specimen in specimens::SPECIMENS {
    let diag = (specimen.build)(specimen.text);
    let spec_inputs = specimen.inputs();
    let html_path = format!("assets/html/{}.html", specimen.name);
    let committed = std::fs::read_to_string(&html_path).expect("committed html golden exists");
    assert_eq!(
      render_html(&diag, &spec_inputs).trim_end(),
      committed.trim_end(),
      "{}: HTML diverged from committed golden",
      specimen.name
    );
  }

  let dup = &specimens::SPECIMENS[0];
  let dup_diag = (dup.build)(dup.text);
  let dup_inputs = dup.inputs();
  assert_eq!(
    render_terminal(Terminal::plain().like_rustc(), &dup_diag, &dup_inputs),
    "\
error[mylang::schema::duplicate-field]: `width` is defined twice
 --> 2:2
  |
2 |   width: Int
  |  ^^^^^ redefined here
  |
  = help: rename one of them, or remove the second
"
  );
  assert_eq!(
    render_terminal(Terminal::plain().like_miette(), &dup_diag, &dup_inputs),
    "\
mylang::schema::duplicate-field

  × `width` is defined twice
   ╭─[2:2]
 2 │   width: Int
   ·  ━━┳━━
   ·    ┗━━ redefined here
   ╰────
  help: rename one of them, or remove the second
"
  );
  assert_eq!(
    render_terminal(Terminal::plain().like_ariadne(), &dup_diag, &dup_inputs),
    "\
[mylang::schema::duplicate-field] Error: `width` is defined twice
   ╭─[ 2:2 ]
   │
 2 │   width: Int
   │  ──┬──
   │    ╰── redefined here
   │
   │ Help: rename one of them, or remove the second
───╯
"
  );
  assert_eq!(
    render_terminal(Terminal::plain().like_codespan(), &dup_diag, &dup_inputs),
    "\
error[mylang::schema::duplicate-field]: `width` is defined twice
  ┌─ 2:2
  │
2 │   width: Int
  │  ^^^^^ redefined here
  │
  = rename one of them, or remove the second
"
  );
}

#[test]
fn notes_are_drawn_in_the_order_given() {
  let message = "expected `&str`, found `String`";
  let notes = [
    Note::note("a `String` does not turn into a `&str` by itself"),
    Note::help("borrow it, or change the type of `x`"),
    Note::note("`s` is owned here"),
  ];
  let diagnostic = Diagnostic::new(
    "mylang::types::mismatch",
    Severity::Error,
    &message,
    Location::new(0, Span::new(57, 58)),
  )
  .with_primary_label("this is a `String`")
  .with_notes(&notes);
  let inputs = [Input::new(Source::new(MAIN)).with_origin("main.rs")];

  assert_eq!(
    render_terminal(Terminal::plain().like_rustc(), &diagnostic, &inputs),
    "\
error[mylang::types::mismatch]: expected `&str`, found `String`
 --> main.rs:3:19
  |
3 |     let x: &str = s;
  |                   ^ this is a `String`
  |
  = note: a `String` does not turn into a `&str` by itself
  = help: borrow it, or change the type of `x`
  = note: `s` is owned here
"
  );
  assert_eq!(
    render_terminal(Terminal::plain().like_miette(), &diagnostic, &inputs),
    "\
mylang::types::mismatch

  × expected `&str`, found `String`
   ╭─[main.rs:3:19]
 3 │     let x: &str = s;
   ·                   ┳
   ·                   ┗━━ this is a `String`
   ╰────
  note: a `String` does not turn into a `&str` by itself
  help: borrow it, or change the type of `x`
  note: `s` is owned here
"
  );
  assert_eq!(
    render_terminal(Terminal::plain().like_ariadne(), &diagnostic, &inputs),
    "\
[mylang::types::mismatch] Error: expected `&str`, found `String`
   ╭─[ main.rs:3:19 ]
   │
 3 │     let x: &str = s;
   │                   ┬
   │                   ╰── this is a `String`
   │
   │ Note: a `String` does not turn into a `&str` by itself
   │ Help: borrow it, or change the type of `x`
   │ Note: `s` is owned here
───╯
"
  );
  assert_eq!(
    render_terminal(Terminal::plain().like_codespan(), &diagnostic, &inputs),
    "\
error[mylang::types::mismatch]: expected `&str`, found `String`
  ┌─ main.rs:3:19
  │
3 │     let x: &str = s;
  │                   ^ this is a `String`
  │
  = a `String` does not turn into a `&str` by itself
  = borrow it, or change the type of `x`
  = `s` is owned here
"
  );

  let html = render_html(&diagnostic, &inputs);
  let first = html
    .find("<p class=\"painty-note\">a `String` does not turn into a `&amp;str` by itself</p>")
    .expect("first note");
  let second = html
    .find("<p class=\"painty-help\">borrow it, or change the type of `x`</p>")
    .expect("help note");
  let third = html
    .find("<p class=\"painty-note\">`s` is owned here</p>")
    .expect("third note");
  assert!(
    first < second && second < third,
    "notes out of order:\n{html}"
  );
}

#[test]
fn a_note_without_a_block_stands_outside_the_frame() {
  let message = "empty document";
  let notes = [
    Note::note("nothing to parse"),
    Note::help("add a top-level item"),
  ];
  let diagnostic = Diagnostic::new(
    "mylang::parse::empty",
    Severity::Error,
    &message,
    Location::entire(0),
  )
  .with_notes(&notes);
  let inputs = [Input::new(Source::new("")).with_origin("empty.rs")];

  assert_eq!(
    render_terminal(Terminal::plain().like_rustc(), &diagnostic, &inputs),
    "\
error[mylang::parse::empty]: empty document
  = note: nothing to parse
  = help: add a top-level item
"
  );
  assert_eq!(
    render_terminal(Terminal::plain().like_miette(), &diagnostic, &inputs),
    "\
mylang::parse::empty

  × empty document
  note: nothing to parse
  help: add a top-level item
"
  );
  assert_eq!(
    render_terminal(Terminal::plain().like_ariadne(), &diagnostic, &inputs),
    "\
[mylang::parse::empty] Error: empty document
  Note: nothing to parse
  Help: add a top-level item
"
  );
  assert_eq!(
    render_terminal(Terminal::plain().like_codespan(), &diagnostic, &inputs),
    "\
error[mylang::parse::empty]: empty document
  = nothing to parse
  = add a top-level item
"
  );
  assert_eq!(
    render_html(&diagnostic, &inputs),
    "\
<div class=\"painty painty-error\">
<p class=\"painty-header\"><span class=\"painty-severity\">error</span><span class=\"painty-code\">mylang::parse::empty</span><span class=\"painty-message\">empty document</span></p>
<p class=\"painty-note\">nothing to parse</p>
<p class=\"painty-help\">add a top-level item</p>
</div>
"
  );
}
