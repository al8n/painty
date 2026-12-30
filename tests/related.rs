//! Related diagnostics: indentation, ordering, depth/count ceilings, single-pass message
//! formatting, pre-emission allocation, and `Display` OOM fallback.

#[path = "common/allocator.rs"]
mod allocator;

use core::{cell::Cell, fmt};

use allocator::denying_nth;
use painty::{
  Diagnostic, Edit, Input, Label, Location, Note, Severity, Source, Span, Suggestion, Theme,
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

fn render_html(html: Html, diagnostic: &Diagnostic<'_>, inputs: &[Input<'_>]) -> String {
  let mut out = String::new();
  html
    .render(diagnostic, inputs, &mut out)
    .expect("a String accepts everything");
  out
}

#[cfg(feature = "svg")]
fn strip_svg_tags(svg: &str) -> String {
  let body = svg.split_once("</style>\n").map_or(svg, |(_, rest)| rest);
  let mut out = String::new();
  let mut in_tag = false;
  for ch in body.chars() {
    match ch {
      '<' => in_tag = true,
      '>' => in_tag = false,
      _ if !in_tag => out.push(ch),
      _ => {}
    }
  }
  out
}

fn indent_non_empty(text: &str, spaces: usize) -> String {
  let prefix = " ".repeat(spaces);
  let mut out = String::new();
  for line in text.split_inclusive('\n') {
    if line == "\n" {
      out.push('\n');
    } else {
      out.push_str(&prefix);
      out.push_str(line);
    }
  }
  out
}

#[test]
fn a_related_diagnostic_is_its_own_render_indented() {
  // Twelve diverse child diagnostics covering severities, gutters of width 1 and 3, multi-line
  // spans, notes, suggestions, unpositioned locations, empty code, and flags.
  let long_source: String = (1..=120).map(|n| format!("let v{n:03} = {n};\n")).collect();
  let line105 = Source::new(&long_source).line(105).unwrap().span();
  let line10_15_start = Source::new(&long_source).line(10).unwrap().span().start();
  let line10_15_end = Source::new(&long_source).line(15).unwrap().span().end();

  let inputs = [
    Input::new(Source::new(MAIN)).with_origin("main.rs"),
    Input::new(Source::new(&long_source)).with_origin("long.rs"),
  ];

  let parent_msg = "expected `&str`, found `String`";
  let parent_notes = [Note::help("borrow it")];
  let parent_bare = Diagnostic::new(
    "mylang::types::mismatch",
    Severity::Error,
    &parent_msg,
    Location::new(0, Span::new(57, 58)),
  )
  .with_primary_label("this is a `String`")
  .with_notes(&parent_notes);

  let msg_declared = "`x` is declared as `&str` here";
  let msg_inferred = "`s` was given its type here";
  let msg_wide = "defined on line 105";
  let msg_multi = "multi-line span";
  let msg_entire = "whole file note";
  let msg_empty_code = "diagnostic with empty code";
  let msg_notes = "multiple notes";
  let msg_sugg = "with suggestion";
  let msg_flagged = "deprecated and unnecessary";
  let msg_missing = "absent input";
  let msg_warning = "child warning";
  let msg_error = "child error";

  let note_annot = [Note::note("the annotation decides")];
  let two_notes = [Note::note("first note"), Note::help("then help")];
  let edit = [Edit::new(0, Span::empty(57), "&")];
  let sugg = [Suggestion::new("borrow it", &edit)];
  let sec_label = [Label::new(
    Location::new(0, Span::new(16, 17)),
    "bound here",
  )];

  let children: [Diagnostic<'_>; 12] = [
    Diagnostic::new(
      "mylang::types::declared",
      Severity::Advice,
      &msg_declared,
      Location::new(0, Span::new(50, 54)),
    )
    .with_notes(&note_annot),
    Diagnostic::new(
      "mylang::types::inferred",
      Severity::Advice,
      &msg_inferred,
      Location::new(0, Span::new(24, 30)),
    ),
    Diagnostic::new(
      "mylang::gutter::three",
      Severity::Advice,
      &msg_wide,
      Location::new(1, Span::new(line105.start(), line105.start() + 3)),
    )
    .with_primary_label("three-digit line number"),
    Diagnostic::new(
      "mylang::multi",
      Severity::Warning,
      &msg_multi,
      Location::new(1, Span::new(line10_15_start, line10_15_end)),
    )
    .with_primary_label("spans six lines"),
    Diagnostic::new(
      "mylang::entire",
      Severity::Advice,
      &msg_entire,
      Location::entire(0),
    )
    .with_notes(&two_notes),
    Diagnostic::new(
      "",
      Severity::Advice,
      &msg_empty_code,
      Location::new(0, Span::new(0, 2)),
    ),
    Diagnostic::new(
      "mylang::notes",
      Severity::Advice,
      &msg_notes,
      Location::new(0, Span::new(64, 67)),
    )
    .with_notes(&two_notes),
    Diagnostic::new(
      "mylang::sugg",
      Severity::Warning,
      &msg_sugg,
      Location::new(0, Span::new(57, 58)),
    )
    .with_suggestions(&sugg),
    Diagnostic::new(
      "mylang::flags",
      Severity::Warning,
      &msg_flagged,
      Location::new(0, Span::new(64, 67)),
    )
    .with_unnecessary()
    .with_deprecated(),
    Diagnostic::new(
      "mylang::absent",
      Severity::Advice,
      &msg_missing,
      Location::new(9, Span::new(0, 1)),
    ),
    Diagnostic::new(
      "mylang::warn",
      Severity::Warning,
      &msg_warning,
      Location::new(0, Span::new(90, 93)),
    )
    .with_labels(&sec_label),
    Diagnostic::new(
      "mylang::err",
      Severity::Error,
      &msg_error,
      Location::new(0, Span::new(3, 7)),
    )
    .with_primary_label("main"),
  ];

  for (style_name, terminal) in styles(Terminal::plain()) {
    let parent_alone = render_terminal(terminal, &parent_bare, &inputs);
    for (idx, child) in children.iter().enumerate() {
      let child_alone = render_terminal(terminal, child, &inputs);
      let combined = render_terminal(
        terminal,
        &parent_bare.with_related(core::slice::from_ref(child)),
        &inputs,
      );
      let expected = format!("{parent_alone}{}", indent_non_empty(&child_alone, 2));
      assert_eq!(
        combined, expected,
        "{style_name} child #{idx} did not equal its own render indented by 2 blanks"
      );
    }
  }

  // HTML: child element inside parent equals child alone with ` painty-related` added to its root.
  let html = Html::new();
  let parent_html_alone = render_html(html, &parent_bare, &inputs);
  let parent_prefix = parent_html_alone
    .strip_suffix("</div>\n")
    .expect("root closes with </div>");
  for (idx, child) in children.iter().enumerate() {
    let child_alone = render_html(html, child, &inputs);
    let end_open = child_alone.find("\">\n").expect("root div opens");
    let expected_child = format!(
      "{} painty-related{}",
      &child_alone[..end_open],
      &child_alone[end_open..]
    );
    let expected = format!("{parent_prefix}{expected_child}</div>\n");
    let combined = render_html(
      html,
      &parent_bare.with_related(core::slice::from_ref(child)),
      &inputs,
    );
    assert_eq!(
      combined, expected,
      "HTML child #{idx} did not equal child alone with `painty-related`"
    );
  }
}

#[test]
fn related_are_drawn_parents_before_children() {
  let inputs = [Input::new(Source::new(MAIN)).with_origin("main.rs")];
  let m_root = "root";
  let m_c1 = "child one";
  let m_g1a = "grandchild 1a";
  let m_g1b = "grandchild 1b";
  let m_c2 = "child two";

  let grandchildren = [
    Diagnostic::new("r::g1a", Severity::Advice, &m_g1a, Location::entire(0)),
    Diagnostic::new("r::g1b", Severity::Advice, &m_g1b, Location::entire(0)),
  ];
  let children = [
    Diagnostic::new("r::c1", Severity::Advice, &m_c1, Location::entire(0))
      .with_related(&grandchildren),
    Diagnostic::new("r::c2", Severity::Advice, &m_c2, Location::entire(0)),
  ];
  let root = Diagnostic::new("r::root", Severity::Error, &m_root, Location::entire(0))
    .with_related(&children);

  let expected_order = ["r::root", "r::c1", "r::g1a", "r::g1b", "r::c2"];
  for (name, terminal) in styles(Terminal::plain()) {
    let out = render_terminal(terminal, &root, &inputs);
    let positions: Vec<usize> = expected_order
      .iter()
      .map(|code| {
        out
          .find(code)
          .unwrap_or_else(|| panic!("{name}: missing {code}\n{out}"))
      })
      .collect();
    assert!(
      positions.windows(2).all(|w| w[0] < w[1]),
      "{name}: wrong order {positions:?}\n{out}"
    );
  }

  let html = render_html(Html::new(), &root, &inputs);
  let positions: Vec<usize> = expected_order
    .iter()
    .map(|code| {
      html
        .find(code)
        .unwrap_or_else(|| panic!("html: missing {code}\n{html}"))
    })
    .collect();
  assert!(
    positions.windows(2).all(|w| w[0] < w[1]),
    "html: wrong order {positions:?}\n{html}"
  );
}

#[test]
fn the_depth_is_the_callers_up_to_the_ceiling() {
  // Chain of 12 diagnostics: root (depth 0) -> d1 -> d2 -> ... -> d11.
  let msg = "node";
  let d11 = [Diagnostic::new(
    "chain::11",
    Severity::Advice,
    &msg,
    Location::entire(0),
  )];
  let d10 =
    [Diagnostic::new("chain::10", Severity::Advice, &msg, Location::entire(0)).with_related(&d11)];
  let d9 =
    [Diagnostic::new("chain::09", Severity::Advice, &msg, Location::entire(0)).with_related(&d10)];
  let d8 =
    [Diagnostic::new("chain::08", Severity::Advice, &msg, Location::entire(0)).with_related(&d9)];
  let d7 =
    [Diagnostic::new("chain::07", Severity::Advice, &msg, Location::entire(0)).with_related(&d8)];
  let d6 =
    [Diagnostic::new("chain::06", Severity::Advice, &msg, Location::entire(0)).with_related(&d7)];
  let d5 =
    [Diagnostic::new("chain::05", Severity::Advice, &msg, Location::entire(0)).with_related(&d6)];
  let d4 =
    [Diagnostic::new("chain::04", Severity::Advice, &msg, Location::entire(0)).with_related(&d5)];
  let d3 =
    [Diagnostic::new("chain::03", Severity::Advice, &msg, Location::entire(0)).with_related(&d4)];
  let d2 =
    [Diagnostic::new("chain::02", Severity::Advice, &msg, Location::entire(0)).with_related(&d3)];
  let d1 =
    [Diagnostic::new("chain::01", Severity::Advice, &msg, Location::entire(0)).with_related(&d2)];
  let root =
    Diagnostic::new("chain::00", Severity::Error, &msg, Location::entire(0)).with_related(&d1);

  for (asked, expected_related) in [(0, 0), (1, 1), (8, 8), (9, 8)] {
    let out = render_terminal(Terminal::plain().with_related_depth(asked), &root, &[]);
    let drawn_related = out.matches("advice[chain::").count();
    assert_eq!(
      drawn_related, expected_related,
      "terminal depth {asked}: drew {drawn_related}, wanted {expected_related}\n{out}"
    );
    let expected_omitted = format!(
      "{}(more related diagnostics not shown)\n",
      " ".repeat((expected_related + 1) * 2)
    );
    assert!(
      out.ends_with(&expected_omitted),
      "terminal depth {asked}: missing omitted row at expected indent\n{out}"
    );

    let html = render_html(Html::new().with_related_depth(asked), &root, &[]);
    let html_related = html.matches("painty-related").count();
    assert_eq!(
      html_related, expected_related,
      "html depth {asked}: drew {html_related}, wanted {expected_related}\n{html}"
    );
    assert_eq!(
      html
        .matches("<p class=\"painty-omitted\">(more related diagnostics not shown)</p>")
        .count(),
      1,
      "html depth {asked}: expected exactly one omitted row\n{html}"
    );
  }
}

#[test]
fn a_shared_slice_does_not_multiply_past_the_ceiling() {
  // 3 wide and 8 deep: 3 + 9 + 27 + 81 + 243 + 729 + 2187 + 6561 = 9,840 related diagnostics.
  const MSG: &str = "node";
  const L8: [Diagnostic<'static>; 3] = [
    Diagnostic::new("dag::8", Severity::Advice, &MSG, Location::entire(0)),
    Diagnostic::new("dag::8", Severity::Advice, &MSG, Location::entire(0)),
    Diagnostic::new("dag::8", Severity::Advice, &MSG, Location::entire(0)),
  ];
  const L7: [Diagnostic<'static>; 3] = [
    Diagnostic::new("dag::7", Severity::Advice, &MSG, Location::entire(0)).with_related(&L8),
    Diagnostic::new("dag::7", Severity::Advice, &MSG, Location::entire(0)).with_related(&L8),
    Diagnostic::new("dag::7", Severity::Advice, &MSG, Location::entire(0)).with_related(&L8),
  ];
  const L6: [Diagnostic<'static>; 3] = [
    Diagnostic::new("dag::6", Severity::Advice, &MSG, Location::entire(0)).with_related(&L7),
    Diagnostic::new("dag::6", Severity::Advice, &MSG, Location::entire(0)).with_related(&L7),
    Diagnostic::new("dag::6", Severity::Advice, &MSG, Location::entire(0)).with_related(&L7),
  ];
  const L5: [Diagnostic<'static>; 3] = [
    Diagnostic::new("dag::5", Severity::Advice, &MSG, Location::entire(0)).with_related(&L6),
    Diagnostic::new("dag::5", Severity::Advice, &MSG, Location::entire(0)).with_related(&L6),
    Diagnostic::new("dag::5", Severity::Advice, &MSG, Location::entire(0)).with_related(&L6),
  ];
  const L4: [Diagnostic<'static>; 3] = [
    Diagnostic::new("dag::4", Severity::Advice, &MSG, Location::entire(0)).with_related(&L5),
    Diagnostic::new("dag::4", Severity::Advice, &MSG, Location::entire(0)).with_related(&L5),
    Diagnostic::new("dag::4", Severity::Advice, &MSG, Location::entire(0)).with_related(&L5),
  ];
  const L3: [Diagnostic<'static>; 3] = [
    Diagnostic::new("dag::3", Severity::Advice, &MSG, Location::entire(0)).with_related(&L4),
    Diagnostic::new("dag::3", Severity::Advice, &MSG, Location::entire(0)).with_related(&L4),
    Diagnostic::new("dag::3", Severity::Advice, &MSG, Location::entire(0)).with_related(&L4),
  ];
  const L2: [Diagnostic<'static>; 3] = [
    Diagnostic::new("dag::2", Severity::Advice, &MSG, Location::entire(0)).with_related(&L3),
    Diagnostic::new("dag::2", Severity::Advice, &MSG, Location::entire(0)).with_related(&L3),
    Diagnostic::new("dag::2", Severity::Advice, &MSG, Location::entire(0)).with_related(&L3),
  ];
  const L1: [Diagnostic<'static>; 3] = [
    Diagnostic::new("dag::1", Severity::Advice, &MSG, Location::entire(0)).with_related(&L2),
    Diagnostic::new("dag::1", Severity::Advice, &MSG, Location::entire(0)).with_related(&L2),
    Diagnostic::new("dag::1", Severity::Advice, &MSG, Location::entire(0)).with_related(&L2),
  ];

  let root =
    Diagnostic::new("dag::root", Severity::Error, &"root", Location::entire(0)).with_related(&L1);

  let out = render_terminal(Terminal::plain(), &root, &[]);
  assert_eq!(
    out.matches("advice[dag::").count(),
    Diagnostic::max_related(),
    "terminal did not stop at max_related"
  );
  assert_eq!(
    out.matches("(more related diagnostics not shown)").count(),
    1,
    "terminal did not emit exactly one omitted row"
  );

  let html = render_html(Html::new(), &root, &[]);
  assert_eq!(
    html.matches("painty-related").count(),
    Diagnostic::max_related(),
    "html did not stop at max_related"
  );
  assert_eq!(
    html
      .matches("<p class=\"painty-omitted\">(more related diagnostics not shown)</p>")
      .count(),
    1,
    "html did not emit exactly one omitted row"
  );
}

#[test]
fn each_message_is_formatted_once() {
  struct Counting {
    label: &'static str,
    calls: Cell<usize>,
  }

  impl Counting {
    fn new(label: &'static str) -> Self {
      Self {
        label,
        calls: Cell::new(0),
      }
    }
    fn reset(&self) {
      self.calls.set(0);
    }
    fn count(&self) -> usize {
      self.calls.get()
    }
  }

  impl fmt::Display for Counting {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
      self.calls.set(self.calls.get() + 1);
      write!(f, "{} (#{})", self.label, self.calls.get())
    }
  }

  let m_root = Counting::new("root");
  let m_c1 = Counting::new("child-1");
  let m_g1 = Counting::new("grandchild-1");
  let m_c2 = Counting::new("child-2");

  let grand = [Diagnostic::new(
    "cnt::g1",
    Severity::Advice,
    &m_g1,
    Location::new(0, Span::new(24, 30)),
  )];
  let kids = [
    Diagnostic::new(
      "cnt::c1",
      Severity::Advice,
      &m_c1,
      Location::new(0, Span::new(50, 54)),
    )
    .with_related(&grand),
    Diagnostic::new(
      "cnt::c2",
      Severity::Advice,
      &m_c2,
      Location::new(0, Span::new(64, 67)),
    ),
  ];
  let root = Diagnostic::new(
    "cnt::root",
    Severity::Error,
    &m_root,
    Location::new(0, Span::new(57, 58)),
  )
  .with_related(&kids);
  let inputs = [Input::new(Source::new(MAIN)).with_origin("main.rs")];

  // Terminal::render (full depth: all 4 formatted once; depth 1: grandchild formatted 0 times).
  let mut out = String::new();
  Terminal::plain()
    .render(&root, &inputs, &mut out)
    .expect("render");
  assert_eq!(
    (m_root.count(), m_c1.count(), m_g1.count(), m_c2.count()),
    (1, 1, 1, 1)
  );

  for counter in [&m_root, &m_c1, &m_g1, &m_c2] {
    counter.reset();
  }
  out.clear();
  Terminal::plain()
    .with_related_depth(1)
    .render(&root, &inputs, &mut out)
    .expect("render depth 1");
  assert_eq!(
    (m_root.count(), m_c1.count(), m_g1.count(), m_c2.count()),
    (1, 1, 0, 1)
  );

  // Html::render
  for counter in [&m_root, &m_c1, &m_g1, &m_c2] {
    counter.reset();
  }
  out.clear();
  Html::new().render(&root, &inputs, &mut out).expect("html");
  assert_eq!(
    (m_root.count(), m_c1.count(), m_g1.count(), m_c2.count()),
    (1, 1, 1, 1)
  );

  for counter in [&m_root, &m_c1, &m_g1, &m_c2] {
    counter.reset();
  }
  out.clear();
  Html::new()
    .with_related_depth(1)
    .render(&root, &inputs, &mut out)
    .expect("html depth 1");
  assert_eq!(
    (m_root.count(), m_c1.count(), m_g1.count(), m_c2.count()),
    (1, 1, 0, 1)
  );

  // Terminal::render_svg
  #[cfg(feature = "svg")]
  {
    for counter in [&m_root, &m_c1, &m_g1, &m_c2] {
      counter.reset();
    }
    out.clear();
    Terminal::plain()
      .render_svg(&root, &inputs, &mut out)
      .expect("svg");
    assert_eq!(
      (m_root.count(), m_c1.count(), m_g1.count(), m_c2.count()),
      (1, 1, 1, 1)
    );
    let plain_svg = strip_svg_tags(&out);
    assert!(
      plain_svg.contains("root (#1)"),
      "SVG text missing root (#1): {plain_svg}"
    );
    assert!(
      plain_svg.contains("grandchild-1 (#1)"),
      "SVG text missing grandchild-1 (#1): {plain_svg}"
    );
    assert!(
      !plain_svg.contains("(#2)"),
      "SVG formatted a message twice: {plain_svg}"
    );

    for counter in [&m_root, &m_c1, &m_g1, &m_c2] {
      counter.reset();
    }
    out.clear();
    Terminal::plain()
      .with_related_depth(1)
      .render_svg(&root, &inputs, &mut out)
      .expect("svg depth 1");
    assert_eq!(
      (m_root.count(), m_c1.count(), m_g1.count(), m_c2.count()),
      (1, 1, 0, 1)
    );
  }
}

#[test]
fn all_memory_is_asked_before_a_byte_is_written() {
  struct Recording {
    bytes: usize,
  }
  impl fmt::Write for Recording {
    fn write_str(&mut self, text: &str) -> fmt::Result {
      self.bytes += text.len();
      Ok(())
    }
  }

  let first: String = (1..=25).map(|n| format!("line_{n:02} value;\n")).collect();
  let second = "other_01\nother_02\nother_03\n";
  let src_first = Source::new(&first);
  let labels = [
    Label::new(
      Location::new(
        0,
        Span::new(
          src_first.line(2).unwrap().span().start(),
          src_first.line(12).unwrap().span().end(),
        ),
      ),
      "spanning",
    ),
    Label::new(Location::new(1, Span::new(0, 8)), "second file"),
  ];
  let notes = [Note::note("parent note"), Note::help("parent help")];
  let edits = [Edit::new(0, Span::new(0, 4), "item")];
  let suggestions = [Suggestion::new("rename it", &edits)];
  let child_notes = [Note::note("child note")];
  let child_msg = "related diagnostic";
  let grand_msg = "grandchild diagnostic";
  let grand = [Diagnostic::new(
    "oom::grand",
    Severity::Advice,
    &grand_msg,
    Location::new(1, Span::new(9, 17)),
  )];
  let related = [Diagnostic::new(
    "oom::child",
    Severity::Warning,
    &child_msg,
    Location::new(
      0,
      Span::new(
        src_first.line(15).unwrap().span().start(),
        src_first.line(20).unwrap().span().end(),
      ),
    ),
  )
  .with_primary_label("child span")
  .with_notes(&child_notes)
  .with_suggestions(&suggestions)
  .with_related(&grand)];

  let parent_msg = "root diagnostic under memory pressure";
  let root = Diagnostic::new(
    "oom::root",
    Severity::Error,
    &parent_msg,
    Location::new(0, Span::new(0, src_first.line(10).unwrap().span().end())),
  )
  .with_primary_label("root primary")
  .with_labels(&labels)
  .with_notes(&notes)
  .with_suggestions(&suggestions)
  .with_related(&related);

  let inputs = [
    Input::new(src_first).with_origin("first.rs"),
    Input::new(Source::new(second)).with_origin("second.rs"),
  ];

  let base = Terminal::with_palette(Theme::new()).with_capability(ColorCapability::TrueColor);
  for (name, terminal) in styles(base) {
    let mut refused_any = false;
    for nth in 1..=256 {
      let mut sink = Recording { bytes: 0 };
      let outcome = denying_nth(nth, || terminal.render(&root, &inputs, &mut sink));
      if outcome.is_err() {
        refused_any = true;
        assert_eq!(
          sink.bytes, 0,
          "{name}: refusing allocation #{nth} wrote {} bytes before failing",
          sink.bytes
        );
      } else {
        assert!(sink.bytes > 0);
        break;
      }
    }
    assert!(refused_any, "{name}: never observed a refused allocation");

    #[cfg(feature = "svg")]
    {
      let mut refused_svg = false;
      for nth in 1..=256 {
        let mut sink = Recording { bytes: 0 };
        let outcome = denying_nth(nth, || terminal.render_svg(&root, &inputs, &mut sink));
        if outcome.is_err() {
          refused_svg = true;
          assert_eq!(
            sink.bytes, 0,
            "{name} svg: refusing allocation #{nth} wrote {} bytes before failing",
            sink.bytes
          );
        } else {
          assert!(sink.bytes > 0);
          break;
        }
      }
      assert!(
        refused_svg,
        "{name} svg: never observed a refused allocation"
      );
    }
  }
}

#[test]
fn display_falls_back_to_the_render_against_no_inputs() {
  let inputs = [Input::new(Source::new(MAIN)).with_origin("main.rs")];
  let notes = [Note::note("a note"), Note::help("a help")];
  let edits = [Edit::new(0, Span::empty(57), "&")];
  let suggestions = [Suggestion::new("borrow it", &edits)];
  let child_notes = [Note::note("the annotation decides")];
  let child_msg = "`x` is declared as `&str` here";
  let grand_msg = "`s` was given its type here";
  let grand = [Diagnostic::new(
    "mylang::types::inferred",
    Severity::Advice,
    &grand_msg,
    Location::new(0, Span::new(24, 30)),
  )];
  let related = [Diagnostic::new(
    "mylang::types::declared",
    Severity::Advice,
    &child_msg,
    Location::new(0, Span::new(50, 54)),
  )
  .with_notes(&child_notes)
  .with_related(&grand)];
  let root_msg = "expected `&str`, found `String`";
  let root = Diagnostic::new(
    "mylang::types::mismatch",
    Severity::Error,
    &root_msg,
    Location::new(0, Span::new(57, 58)),
  )
  .with_primary_label("this is a `String`")
  .with_notes(&notes)
  .with_suggestions(&suggestions)
  .with_related(&related);

  let base = Terminal::with_palette(Theme::new()).with_capability(ColorCapability::TrueColor);
  for (name, terminal) in styles(base) {
    let mut expected_fallback = String::new();
    terminal
      .render(&root, &[], &mut expected_fallback)
      .expect("no-inputs render succeeds");
    expected_fallback.push_str("(source not shown: out of memory)\n");

    let mut expected_full = String::new();
    terminal
      .render(&root, &inputs, &mut expected_full)
      .expect("full render succeeds");

    // Pre-allocate the target String so denying_nth only hits the renderer's own allocations.
    let mut saw_fallback = false;
    for nth in 1..=64 {
      let mut out = String::with_capacity(expected_full.len() + expected_fallback.len() + 256);
      let res = denying_nth(nth, || {
        fmt::Write::write_fmt(
          &mut out,
          format_args!("{}", terminal.display(&root, &inputs)),
        )
      });
      assert!(res.is_ok(), "{name} nth={nth}: Display returned Err");
      if out == expected_fallback {
        saw_fallback = true;
      } else {
        assert_eq!(
          out, expected_full,
          "{name} nth={nth}: Display produced neither full render nor empty-inputs fallback"
        );
        break;
      }
    }
    assert!(saw_fallback, "{name}: never triggered OOM fallback");
  }
}
