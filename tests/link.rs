//! Hyperlinks (OSC 8), fallback `see` link lines, and HTML code anchors.

use core::fmt;

use painty::{
  Diagnostic, Input, Location, Note, Severity, Source, Span, Theme,
  html::Html,
  terminal::{ColorCapability, Terminal},
};

const MAIN: &str = "fn main() {\n    let s = String::new();\n    let x: &str = s;\n    foo();\n    println!(\"{}\", bar);\n}\n";

fn styles(base: Terminal<Theme>) -> [(&'static str, Terminal<Theme>); 4] {
  [
    ("rustc", base.like_rustc()),
    ("miette", base.like_miette()),
    ("ariadne", base.like_ariadne()),
    ("codespan", base.like_codespan()),
  ]
}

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
fn only_http_and_https_are_let_through() {
  let max_allowed = format!("https://{}", "a".repeat(2_083 - "https://".len()));
  let too_long = format!("https://{}", "a".repeat(2_084 - "https://".len()));
  assert_eq!(max_allowed.len(), 2_083);
  assert_eq!(too_long.len(), 2_084);

  let allowed = [
    "https://example.com/E0308",
    "HTTP://EXAMPLE.COM/a?b=c#d",
    "https://[::1]:8080/x",
    "https://a/%20",
    max_allowed.as_str(),
  ];

  let rejected = [
    "javascript:alert(1)",
    "data:text/html,x",
    "file:///etc/passwd",
    "https://",
    "https:///x",
    "https://a b",
    " https://a",
    "https://a\u{7}",
    "https://a\u{1b}\\",
    "https://a\u{9c}",
    "https://é.example",
    "https://a\"b",
    "https://a<b",
    "https:\\a",
    "https:\\\\a",
    too_long.as_str(),
  ];

  let terminal = Terminal::plain()
    .with_capability(ColorCapability::Ansi16)
    .with_hyperlinks(true);
  let msg = "msg";

  for url in allowed {
    let diag = Diagnostic::new("E0308", Severity::Error, &msg, Location::entire(0)).with_url(url);
    let term_out = render_terminal(terminal, &diag, &[]);
    let opener = format!("\x1b]8;;{url}\x1b\\");
    assert!(
      term_out.contains(&opener) && term_out.contains("\x1b]8;;\x1b\\"),
      "terminal rejected allowed URL {url:?}: {term_out:?}"
    );

    let html_out = render_html(&diag, &[]);
    assert!(
      html_out.contains("<a class=\"painty-code\" href=\""),
      "html rejected allowed URL {url:?}: {html_out}"
    );
  }

  for url in rejected {
    let diag = Diagnostic::new("E0308", Severity::Error, &msg, Location::entire(0)).with_url(url);
    let term_out = render_terminal(terminal, &diag, &[]);
    assert!(
      !term_out.contains("\x1b]8;;"),
      "terminal allowed rejected URL {url:?}: {term_out:?}"
    );

    let html_out = render_html(&diag, &[]);
    assert!(
      !html_out.contains("<a "),
      "html allowed rejected URL {url:?}: {html_out}"
    );
    assert!(
      html_out.contains("<span class=\"painty-code\">E0308</span>"),
      "html did not fall back to span for {url:?}: {html_out}"
    );
  }
}

#[test]
fn the_code_is_the_link_when_the_terminal_is_told_it_can() {
  let url = "https://example.com/mylang/types/mismatch";
  let msg = "expected `&str`, found `String`";
  let diag = Diagnostic::new(
    "mylang::types::mismatch",
    Severity::Error,
    &msg,
    Location::entire(0),
  )
  .with_url(url);

  let base = Terminal::plain()
    .with_capability(ColorCapability::Ansi16)
    .with_hyperlinks(true);

  let expected_linked_code =
    format!("\x1b]8;;{url}\x1b\\\x1b[90mmylang::types::mismatch\x1b[0m\x1b]8;;\x1b\\");

  for (name, terminal) in styles(base) {
    let out = render_terminal(terminal, &diag, &[]);
    assert!(
      out.contains(&expected_linked_code),
      "{name}: code was not wrapped with exact OSC 8 + SGR bytes: {out:?}"
    );
    // Brackets are outside the hyperlink in styles that draw brackets.
    if name != "miette" {
      assert!(
        out.contains(&format!(
          "\x1b[90m[\x1b[0m{expected_linked_code}\x1b[90m]\x1b[0m"
        )),
        "{name}: brackets were not kept outside the OSC 8 link: {out:?}"
      );
    }
  }
}

#[test]
fn taking_the_two_sequences_out_gives_the_render_without_the_link() {
  let url = "https://example.com/mylang/types/mismatch";
  let msg = "expected `&str`, found `String`";
  let notes = [Note::help("borrow it")];
  let diag = Diagnostic::new(
    "mylang::types::mismatch",
    Severity::Error,
    &msg,
    Location::new(0, Span::new(57, 58)),
  )
  .with_primary_label("this is a `String`")
  .with_notes(&notes)
  .with_url(url);
  let inputs = [Input::new(Source::new(MAIN)).with_origin("main.rs")];

  let open = format!("\x1b]8;;{url}\x1b\\");
  let close = "\x1b]8;;\x1b\\";

  for capability in [
    ColorCapability::Ansi16,
    ColorCapability::Ansi256,
    ColorCapability::TrueColor,
  ] {
    let base = Terminal::plain().with_capability(capability);
    for (name, terminal) in styles(base) {
      let linked = render_terminal(terminal.with_hyperlinks(true), &diag, &inputs);
      let unlinked = render_terminal(terminal.with_hyperlinks(false), &diag, &inputs);
      assert_eq!(
        linked.matches(&open).count(),
        1,
        "{name}/{capability:?}: expected one OSC 8 open"
      );
      assert_eq!(
        linked.matches(close).count(),
        1,
        "{name}/{capability:?}: expected one OSC 8 close"
      );
      let stripped = linked.replace(&open, "").replace(close, "");
      assert_eq!(
        stripped, unlinked,
        "{name}/{capability:?}: stripping OSC 8 did not match unlinked render"
      );
    }
  }
}

#[test]
fn no_link_without_escapes() {
  let url = "https://example.com/mylang/types/mismatch";
  let msg = "expected `&str`, found `String`";
  let diag = Diagnostic::new(
    "mylang::types::mismatch",
    Severity::Error,
    &msg,
    Location::new(0, Span::new(57, 58)),
  )
  .with_url(url);
  let inputs = [Input::new(Source::new(MAIN)).with_origin("main.rs")];

  let base = Terminal::plain()
    .with_capability(ColorCapability::None)
    .with_hyperlinks(true);

  for (name, terminal) in styles(base) {
    let out = render_terminal(terminal, &diag, &inputs);
    assert!(
      !out.contains('\x1b'),
      "{name}: ESC emitted at ColorCapability::None: {out:?}"
    );
  }
}

#[test]
fn an_address_that_is_not_let_through_leaves_the_code_plain() {
  let msg = "bad url";
  let with_bad_url = Diagnostic::new(
    "mylang::bad",
    Severity::Error,
    &msg,
    Location::new(0, Span::new(57, 58)),
  )
  .with_url("javascript:alert(1)");
  let without_url = Diagnostic::new(
    "mylang::bad",
    Severity::Error,
    &msg,
    Location::new(0, Span::new(57, 58)),
  );
  let inputs = [Input::new(Source::new(MAIN)).with_origin("main.rs")];

  let base = Terminal::plain()
    .with_capability(ColorCapability::Ansi16)
    .with_hyperlinks(true);

  for (name, terminal) in styles(base) {
    assert_eq!(
      render_terminal(terminal, &with_bad_url, &inputs),
      render_terminal(terminal, &without_url, &inputs),
      "{name}: disallowed URL changed output"
    );
  }
}

#[test]
fn the_address_is_a_line_when_asked() {
  let url = "https://example.com/mylang/types/mismatch";
  let msg = "expected `&str`, found `String`";
  let notes = [Note::help("borrow it")];
  let diag = Diagnostic::new(
    "mylang::types::mismatch",
    Severity::Error,
    &msg,
    Location::new(0, Span::new(57, 58)),
  )
  .with_primary_label("this is a `String`")
  .with_notes(&notes)
  .with_url(url);
  let inputs = [Input::new(Source::new(MAIN)).with_origin("main.rs")];

  let base = Terminal::plain().with_link_line(true);
  assert_eq!(
    render_terminal(base.like_rustc(), &diag, &inputs),
    "\
error[mylang::types::mismatch]: expected `&str`, found `String`
 --> main.rs:3:19
  |
3 |     let x: &str = s;
  |                   ^ this is a `String`
  |
  = help: borrow it
  = see: https://example.com/mylang/types/mismatch
"
  );
  assert_eq!(
    render_terminal(base.like_miette(), &diag, &inputs),
    "\
mylang::types::mismatch

  × expected `&str`, found `String`
   ╭─[main.rs:3:19]
 3 │     let x: &str = s;
   ·                   ┳
   ·                   ┗━━ this is a `String`
   ╰────
  help: borrow it
  see: https://example.com/mylang/types/mismatch
"
  );
  assert_eq!(
    render_terminal(base.like_ariadne(), &diag, &inputs),
    "\
[mylang::types::mismatch] Error: expected `&str`, found `String`
   ╭─[ main.rs:3:19 ]
   │
 3 │     let x: &str = s;
   │                   ┬
   │                   ╰── this is a `String`
   │
   │ Help: borrow it
   │ See: https://example.com/mylang/types/mismatch
───╯
"
  );
  assert_eq!(
    render_terminal(base.like_codespan(), &diag, &inputs),
    "\
error[mylang::types::mismatch]: expected `&str`, found `String`
  ┌─ main.rs:3:19
  │
3 │     let x: &str = s;
  │                   ^ this is a `String`
  │
  = borrow it
  = https://example.com/mylang/types/mismatch
"
  );

  // When the code WAS linked, the link line is suppressed.
  let linked = render_terminal(
    Terminal::plain()
      .with_capability(ColorCapability::Ansi16)
      .with_hyperlinks(true)
      .with_link_line(true),
    &diag,
    &inputs,
  );
  assert!(
    !linked.contains("see:"),
    "link line should be suppressed when code is linked: {linked:?}"
  );

  // An address with ESC is NOT linked, and with link_line it is shown sanitized with `␛`.
  let hostile_url = "https://example.com/\x1b[31m";
  let hostile = Diagnostic::new("mylang::esc", Severity::Error, &msg, Location::entire(0))
    .with_url(hostile_url);
  let out = render_terminal(
    Terminal::plain()
      .with_capability(ColorCapability::None)
      .with_hyperlinks(true)
      .with_link_line(true),
    &hostile,
    &[],
  );
  assert!(
    !out.contains('\x1b'),
    "raw ESC leaked in link line: {out:?}"
  );
  assert!(
    out.contains("= see: https://example.com/\u{241b}[31m\n"),
    "ESC in URL was not shown as control picture: {out:?}"
  );
}

#[test]
fn a_writer_that_refuses_inside_the_link_is_offered_the_close() {
  struct RefusingAfter {
    limit: usize,
    written: usize,
    refused: bool,
    offered_close_after_refusal: bool,
  }

  impl fmt::Write for RefusingAfter {
    fn write_str(&mut self, text: &str) -> fmt::Result {
      if self.refused {
        if text == "\x1b]8;;\x1b\\" {
          self.offered_close_after_refusal = true;
        }
        return Err(fmt::Error);
      }
      if self.written + text.len() > self.limit {
        self.refused = true;
        return Err(fmt::Error);
      }
      self.written += text.len();
      Ok(())
    }
  }

  let url = "https://example.com/mylang/types/mismatch";
  let msg = "message";
  let diag = Diagnostic::new(
    "mylang::types::mismatch",
    Severity::Error,
    &msg,
    Location::entire(0),
  )
  .with_url(url);

  let base = Terminal::plain()
    .with_capability(ColorCapability::Ansi16)
    .with_hyperlinks(true);

  let open_seq = format!("\x1b]8;;{url}\x1b\\");
  let close_seq = "\x1b]8;;\x1b\\";

  for (name, terminal) in styles(base) {
    let full = render_terminal(terminal, &diag, &[]);
    let open_start = full.find(&open_seq).expect("contains OSC 8 open");
    let open_end = open_start + open_seq.len();
    let close_start = full.find(close_seq).expect("contains OSC 8 close");

    // Refuse at every byte offset strictly inside the hyperlink body (after open_seq was accepted,
    // before close_seq begins) and verify close_seq is offered every single time.
    let mut tested = 0;
    for limit in open_end..close_start {
      let mut writer = RefusingAfter {
        limit,
        written: 0,
        refused: false,
        offered_close_after_refusal: false,
      };
      let res = terminal.render(&diag, &[], &mut writer);
      assert!(res.is_err(), "{name} limit={limit}: expected refusal");
      assert!(
        writer.offered_close_after_refusal,
        "{name} limit={limit}: writer was never offered OSC 8 close after refusing inside link"
      );
      tested += 1;
    }
    assert!(tested > 0);
  }
}

#[test]
fn the_code_is_an_anchor_for_http_and_https_alone() {
  let url = "https://example.com/mylang/types/mismatch";
  let msg = "expected `&str`, found `String`";
  let diag = Diagnostic::new(
    "mylang::types::mismatch",
    Severity::Error,
    &msg,
    Location::entire(0),
  )
  .with_url(url)
  .with_unnecessary()
  .with_deprecated();

  let html = render_html(&diag, &[]);
  assert!(
    html.contains("<div class=\"painty painty-error painty-unnecessary painty-deprecated\">"),
    "root classes missing flags: {html}"
  );
  assert!(
    html.contains(
      "<a class=\"painty-code\" href=\"https://example.com/mylang/types/mismatch\" \
       rel=\"noopener noreferrer\">mylang::types::mismatch</a>"
    ),
    "code was not rendered as expected anchor: {html}"
  );

  // Query `&` is HTML-escaped inside the href attribute.
  let query_diag = Diagnostic::new("E0001", Severity::Error, &msg, Location::entire(0))
    .with_url("https://example.com/doc?a=1&b=2");
  let query_html = render_html(&query_diag, &[]);
  assert!(
    query_html.contains(
      "<a class=\"painty-code\" href=\"https://example.com/doc?a=1&amp;b=2\" \
       rel=\"noopener noreferrer\">E0001</a>"
    ),
    "ampersand in href was not escaped: {query_html}"
  );

  // Disallowed scheme falls back to plain `<span class="painty-code">`.
  let js_diag = Diagnostic::new("E0001", Severity::Error, &msg, Location::entire(0))
    .with_url("javascript:alert(1)");
  let js_html = render_html(&js_diag, &[]);
  assert!(
    js_html.contains("<span class=\"painty-code\">E0001</span>"),
    "disallowed scheme was not left as span: {js_html}"
  );
  assert!(!js_html.contains("<a "), "unexpected anchor: {js_html}");
}
