//! Integration tests for pull-based source syntax highlighting across terminal, HTML, and SVG.

use core::{
  panic::{RefUnwindSafe, UnwindSafe},
  sync::atomic::{AtomicUsize, Ordering},
};
use std::{collections::BTreeSet, sync::Mutex};

use painty::{
  Ansi16, Color, Diagnostic, Edit, Highlight, Input, Label, Line, Location, Note, Role, Severity,
  Source, Span, Style, Suggestion, Syntax, SyntaxRun, Theme,
  html::Html,
  terminal::{ColorCapability, Terminal},
};

/// A simple table-backed highlighter over absolute byte spans, sorted by start offset.
struct TableHighlighter {
  runs: Vec<SyntaxRun>,
}

impl TableHighlighter {
  fn new(mut runs: Vec<SyntaxRun>) -> Self {
    runs.sort_by_key(|run| (run.span().start(), run.span().end()));
    Self { runs }
  }
}

impl Highlight for TableHighlighter {
  fn run(&self, line: Line<'_>, from: usize) -> Option<SyntaxRun> {
    let line_end = line.span().end();
    self
      .runs
      .iter()
      .copied()
      .find(|run| run.span().end() > from && run.span().start() < line_end)
  }
}

/// Highlights alternating tokens on every line so every corpus specimen produces many runs.
struct WordHighlighter;

impl Highlight for WordHighlighter {
  fn run(&self, line: Line<'_>, from: usize) -> Option<SyntaxRun> {
    let base = line.span().start();
    let text = line.text();
    let rel = from.saturating_sub(base);
    if rel >= text.len() {
      return None;
    }
    let bytes = text.as_bytes();
    let mut start = rel;
    while start < bytes.len() && bytes[start] == b' ' {
      start += 1;
    }
    if start >= bytes.len() {
      return None;
    }
    let mut end = start + 1;
    while end < bytes.len() && !text.is_char_boundary(end) {
      end += 1;
    }
    while end < bytes.len() && bytes[end] != b' ' {
      end += 1;
      while end < bytes.len() && !text.is_char_boundary(end) {
        end += 1;
      }
    }
    let syntax = match (start + usize::try_from(line.number() % 6).unwrap_or(0)) % 6 {
      0 => Syntax::Keyword,
      1 => Syntax::Type,
      2 => Syntax::Function,
      3 => Syntax::String,
      4 => Syntax::Number,
      _ => Syntax::Comment,
    };
    Some(SyntaxRun::new(Span::new(base + start, base + end), syntax))
  }
}

/// Strips ANSI CSI SGR sequences (`\x1b[...m`) from a rendered terminal string.
fn strip_sgr(text: &str) -> String {
  let mut out = String::with_capacity(text.len());
  let bytes = text.as_bytes();
  let mut i = 0;
  while i < bytes.len() {
    if bytes[i] == 0x1b && bytes.get(i + 1) == Some(&b'[') {
      i += 2;
      while i < bytes.len() && bytes[i] != b'm' {
        i += 1;
      }
      if i < bytes.len() {
        i += 1;
      }
    } else {
      let ch = text[i..].chars().next().expect("valid UTF-8 char");
      out.push(ch);
      i += ch.len_utf8();
    }
  }
  out
}

/// Removes syntax-highlight `<span class="painty-...">...</span>` wrappers from HTML output while
/// preserving all other markup and escaped text verbatim.
fn strip_html_syntax_spans(html: &str) -> String {
  const SYNTAX_PREFIXES: [&str; 12] = [
    r#"<span class="painty-syntax-keyword">"#,
    r#"<span class="painty-syntax-type">"#,
    r#"<span class="painty-syntax-function">"#,
    r#"<span class="painty-syntax-variable">"#,
    r#"<span class="painty-syntax-property">"#,
    r#"<span class="painty-syntax-constant">"#,
    r#"<span class="painty-syntax-attribute">"#,
    r#"<span class="painty-syntax-string">"#,
    r#"<span class="painty-syntax-number">"#,
    r#"<span class="painty-syntax-comment">"#,
    r#"<span class="painty-syntax-operator">"#,
    r#"<span class="painty-syntax-punctuation">"#,
  ];

  let mut out = String::with_capacity(html.len());
  let mut rest = html;
  let mut depth: usize = 0;
  while !rest.is_empty() {
    if let Some(prefix) = SYNTAX_PREFIXES.iter().find(|p| rest.starts_with(**p)) {
      depth += 1;
      rest = &rest[prefix.len()..];
    } else if depth > 0 && rest.starts_with("</span>") {
      depth -= 1;
      rest = &rest["</span>".len()..];
    } else {
      let step = rest.chars().next().expect("non-empty").len_utf8();
      if let Some(next_lt) = rest[step..].find('<') {
        out.push_str(&rest[..step + next_lt]);
        rest = &rest[step + next_lt..];
      } else {
        out.push_str(rest);
        break;
      }
    }
  }
  assert_eq!(depth, 0, "unbalanced syntax span tags in HTML:\n{html}");
  out
}

fn styles() -> [(&'static str, Terminal<Theme>); 4] {
  [
    ("rustc", Terminal::plain().like_rustc()),
    ("miette", Terminal::plain().like_miette()),
    ("ariadne", Terminal::plain().like_ariadne()),
    ("codespan", Terminal::plain().like_codespan()),
  ]
}

fn render_term(
  terminal: &Terminal<Theme>,
  diagnostic: &Diagnostic<'_>,
  inputs: &[Input<'_>],
) -> String {
  let mut out = String::new();
  terminal
    .render(diagnostic, inputs, &mut out)
    .expect("String writer never fails");
  out
}

fn render_html(html: &Html, diagnostic: &Diagnostic<'_>, inputs: &[Input<'_>]) -> String {
  let mut out = String::new();
  html
    .render(diagnostic, inputs, &mut out)
    .expect("String writer never fails");
  out
}

fn corpus_specimens() -> Vec<(&'static str, String, Span, Option<Span>)> {
  vec![
    (
      "single_line",
      "type Widget {\n  width: Int\n}\n".to_owned(),
      Span::new(16, 21),
      None,
    ),
    (
      "multi_line_and_secondary",
      "fn main() {\n  let a = 1;\n  let b = 2;\n  let c = 3;\n  let d = 4;\n  let e = a + b;\n}\n"
        .to_owned(),
      Span::new(14, 70),
      Some(Span::new(3, 7)),
    ),
    (
      "tabs_and_controls",
      "\tlet\tvalue = \"\x1b[31mhi\";\n".to_owned(),
      Span::new(5, 10),
      Some(Span::new(13, 21)),
    ),
    (
      "unicode_and_zero_width",
      "let 名前 = \"e\u{0301} 👩\u{200d}💻\";\n".to_owned(),
      Span::new(4, 10),
      Some(Span::empty(13)),
    ),
    (
      "long_windowed_line",
      format!("let prefix = \"{}\"; let target = 42;\n", "a".repeat(200)),
      Span::new(225, 231),
      None,
    ),
  ]
}

#[test]
fn without_colour_a_highlighter_changes_no_byte() {
  for (name, text, primary, secondary) in corpus_specimens() {
    let source = Source::new(&text);
    let plain_input = Input::new(source).with_origin("example.rs");
    let hl_input = plain_input.with_highlight(&WordHighlighter);

    let label_storage = secondary.map(|span| Label::new(Location::new(0, span), "secondary"));
    let labels: &[Label<'_>] = match &label_storage {
      Some(label) => core::slice::from_ref(label),
      None => &[],
    };
    let notes = [Note::help("check the definition")];
    let msg = "specimen message";
    let diag = Diagnostic::new("E001", Severity::Error, &msg, Location::new(0, primary))
      .with_primary_label("here")
      .with_labels(labels)
      .with_notes(&notes);

    for (style_name, base_term) in styles() {
      let term = base_term.with_width(60).with_context_lines(1, 1);
      let without = render_term(&term, &diag, &[plain_input]);
      let with = render_term(&term, &diag, &[hl_input]);
      assert_eq!(
        without, with,
        "ColorCapability::None differed on specimen `{name}` in style `{style_name}`"
      );
    }
  }
}

#[test]
fn taking_the_escapes_out_gives_the_plain_render() {
  let capabilities = [
    ColorCapability::None,
    ColorCapability::Ansi16,
    ColorCapability::Ansi256,
    ColorCapability::TrueColor,
  ];
  let html = Html::new().with_context_lines(1, 1);

  for (name, text, primary, secondary) in corpus_specimens() {
    let source = Source::new(&text);
    let plain_input = Input::new(source).with_origin("example.rs");
    let hl_input = plain_input.with_highlight(&WordHighlighter);

    let label_storage = secondary.map(|span| Label::new(Location::new(0, span), "secondary"));
    let labels: &[Label<'_>] = match &label_storage {
      Some(label) => core::slice::from_ref(label),
      None => &[],
    };
    let msg = "specimen message";
    let diag = Diagnostic::new("E001", Severity::Error, &msg, Location::new(0, primary))
      .with_primary_label("here")
      .with_labels(labels);

    for (style_name, base_term) in styles() {
      let plain_term = base_term.with_width(60).with_context_lines(1, 1);
      let expected = render_term(&plain_term, &diag, &[plain_input]);
      for cap in capabilities {
        let coloured = render_term(&plain_term.with_capability(cap), &diag, &[hl_input]);
        assert_eq!(
          strip_sgr(&coloured),
          expected,
          "stripped SGR differed on `{name}` ({style_name}, {cap:?})"
        );
      }
    }

    let plain_html = render_html(&html, &diag, &[plain_input]);
    let hl_html = render_html(&html, &diag, &[hl_input]);
    assert_eq!(
      strip_html_syntax_spans(&hl_html),
      plain_html,
      "stripped HTML syntax spans differed on `{name}`"
    );
  }
}

#[test]
fn a_run_colours_the_cells_it_covers() {
  let text = "type Widget {\n";
  let source = Source::new(text);
  let hl = TableHighlighter::new(vec![
    SyntaxRun::new(Span::new(0, 4), Syntax::Keyword),
    SyntaxRun::new(Span::new(5, 11), Syntax::Type),
    SyntaxRun::new(Span::new(12, 13), Syntax::Punctuation),
  ]);
  let input = Input::new(source).with_highlight(&hl);
  let msg = "unexpected type";
  let diag = Diagnostic::new(
    "E001",
    Severity::Error,
    &msg,
    Location::new(0, Span::new(5, 11)),
  )
  .with_primary_label("here");

  let term = Terminal::plain().with_capability(ColorCapability::Ansi16);
  let rendered = render_term(&term, &diag, &[input]);
  // `type` -> Ansi16::Magenta (`\x1b[35m`), ` ` -> plain SourceText, `Widget` -> Ansi16::Yellow
  // (`\x1b[33m`), ` {` -> plain (space is SourceText; Punctuation is plain in `Theme::new()`).
  let expected_source_row =
    "\x1b[90m1\x1b[0m \x1b[90m|\x1b[0m \x1b[35mtype\x1b[0m \x1b[33mWidget\x1b[0m {";
  assert!(
    rendered.lines().any(|line| line == expected_source_row),
    "expected source row `{expected_source_row:?}`, got:\n{rendered:?}"
  );

  // When Punctuation has a colour in the theme, `{` carries its own SGR too.
  let custom_theme = Theme::new().with(
    Role::Syntax(Syntax::Punctuation),
    Style::plain().with_foreground(Color::Ansi16(Ansi16::Cyan)),
  );
  let custom_term = Terminal::with_palette(custom_theme).with_capability(ColorCapability::Ansi16);
  let custom_rendered = render_term(&custom_term, &diag, &[input]);
  let expected_custom =
    "\x1b[90m1\x1b[0m \x1b[90m|\x1b[0m \x1b[35mtype\x1b[0m \x1b[33mWidget\x1b[0m \x1b[36m{\x1b[0m";
  assert!(
    custom_rendered.lines().any(|line| line == expected_custom),
    "expected custom source row `{expected_custom:?}`, got:\n{custom_rendered:?}"
  );

  // A tab's expanded spaces and a control character's picture keep their run's colour.
  let special = "\t\x1b";
  let special_source = Source::new(special);
  let special_hl = TableHighlighter::new(vec![SyntaxRun::new(Span::new(0, 2), Syntax::String)]);
  let special_input = Input::new(special_source).with_highlight(&special_hl);
  let special_diag = Diagnostic::new(
    "E002",
    Severity::Error,
    &msg,
    Location::new(0, Span::new(0, 2)),
  );
  let special_rendered = render_term(&term, &special_diag, &[special_input]);
  assert!(
    special_rendered
      .lines()
      .any(|line| line == "\x1b[90m1\x1b[0m \x1b[90m|\x1b[0m \x1b[32m    ␛\x1b[0m"),
    "tab blanks and control picture must inherit run colour:\n{special_rendered:?}"
  );
}

#[test]
fn marks_lie_over_the_colours() {
  let text = "type Widget {\n";
  let source = Source::new(text);
  let hl = TableHighlighter::new(vec![
    SyntaxRun::new(Span::new(0, 4), Syntax::Keyword),
    SyntaxRun::new(Span::new(5, 11), Syntax::Type),
    SyntaxRun::new(Span::new(12, 13), Syntax::Punctuation),
  ]);
  let input = Input::new(source).with_highlight(&hl);
  let msg = "bad keyword";
  let diag = Diagnostic::new(
    "E001",
    Severity::Error,
    &msg,
    Location::new(0, Span::new(0, 4)),
  );

  let out = render_html(&Html::new(), &diag, &[input]);
  assert!(
    out.contains(r#"<span class="painty-covered painty-primary"><span class="painty-syntax-keyword">type</span></span> <span class="painty-syntax-type">Widget</span> <span class="painty-syntax-punctuation">{</span>"#),
    "unexpected HTML output:\n{out}"
  );

  // A mark cutting inside a syntax run closes outside while the remainder stays highlighted.
  let partial_diag = Diagnostic::new(
    "E001",
    Severity::Error,
    &msg,
    Location::new(0, Span::new(0, 2)),
  );
  let partial = render_html(&Html::new(), &partial_diag, &[input]);
  assert!(
    partial.contains(r#"<span class="painty-covered painty-primary"><span class="painty-syntax-keyword">ty</span></span><span class="painty-syntax-keyword">pe</span>"#),
    "partial mark over syntax run was wrong:\n{partial}"
  );

  // Stripping syntax spans recovers the unhighlighted HTML byte for byte.
  let plain_input = Input::new(source);
  assert_eq!(
    strip_html_syntax_spans(&out),
    render_html(&Html::new(), &diag, &[plain_input])
  );
  assert_eq!(
    strip_html_syntax_spans(&partial),
    render_html(&Html::new(), &partial_diag, &[plain_input])
  );
}

#[test]
fn a_run_cut_by_the_window_keeps_its_colour() {
  // 300 ASCII cells: 99 'x's (cells 1..=99), 180 's's (cells 100..=279), 21 'y's (cells 280..=300).
  let mut text = String::with_capacity(301);
  text.push_str(&"x".repeat(99));
  text.push_str(&"s".repeat(180));
  text.push_str(&"y".repeat(21));
  assert_eq!(text.len(), 300);

  let source = Source::new(&text);
  let hl = TableHighlighter::new(vec![SyntaxRun::new(Span::new(99, 279), Syntax::String)]);
  let input = Input::new(source).with_highlight(&hl);
  let msg = "bad string byte";
  let diag = Diagnostic::new(
    "E001",
    Severity::Error,
    &msg,
    Location::new(0, Span::new(249, 250)),
  );

  let term = Terminal::plain()
    .with_capability(ColorCapability::Ansi16)
    .with_width(60);

  // Mark at cell 250 (byte 249): left cut inside the string (`…ssss...yyyy`), leading `…` is not
  // coloured while the drawn string bytes keep green (`\x1b[32m`).
  let rendered = render_term(&term, &diag, &[input]);
  let source_row = rendered
    .lines()
    .find(|line| strip_sgr(line).starts_with("1 | "))
    .expect("rendered diagnostic has line 1");
  let plain_row = strip_sgr(source_row);
  assert!(
    plain_row.starts_with("1 | …"),
    "expected left-elided width 60 window at mark 250, got:\n{plain_row:?}"
  );
  assert!(
    source_row.contains("…\x1b[32ms"),
    "leading `…` must be SourceText and drawn string bytes must be green:\n{source_row:?}"
  );
  assert!(
    !source_row.contains("\x1b[32m…") && !source_row.contains("…\x1b[0m"),
    "no `…` may carry the run colour:\n{source_row:?}"
  );

  // Mark at cell 200 (byte 199): both ends cut inside the string, and neither `…` is coloured.
  let mid_diag = Diagnostic::new(
    "E001",
    Severity::Error,
    &msg,
    Location::new(0, Span::new(199, 200)),
  );
  let mid_rendered = render_term(&term, &mid_diag, &[input]);
  let mid_row = mid_rendered
    .lines()
    .find(|line| strip_sgr(line).starts_with("1 | "))
    .expect("rendered diagnostic has line 1");
  let mid_plain = strip_sgr(mid_row);
  assert!(
    mid_plain.starts_with("1 | …") && mid_plain.ends_with('…'),
    "expected both ends elided in width 60 window at mark 200, got:\n{mid_plain:?}"
  );
  assert!(
    mid_row.contains("…\x1b[32ms") && mid_row.ends_with("\x1b[0m…"),
    "drawn string bytes must be green while both `…` stay SourceText:\n{mid_row:?}"
  );
  assert!(
    !mid_row.contains("\x1b[32m…") && !mid_row.contains("…\x1b[0m"),
    "neither `…` may carry the run colour:\n{mid_row:?}"
  );
}

#[test]
fn a_run_that_ends_inside_a_cluster_colours_the_cluster() {
  // Combining grapheme cluster `e\u{0301}` (3 bytes: 'e' at 0..1, '\u{0301}' at 1..3), then 'x'.
  let text = "e\u{0301}x";
  let source = Source::new(text);
  // Run ends at byte 1, right inside the grapheme cluster.
  let hl = TableHighlighter::new(vec![SyntaxRun::new(Span::new(0, 1), Syntax::String)]);
  let input = Input::new(source).with_highlight(&hl);
  let msg = "cluster check";
  let diag = Diagnostic::new(
    "E001",
    Severity::Error,
    &msg,
    Location::new(0, Span::new(0, 3)),
  );

  let term = Terminal::plain().with_capability(ColorCapability::Ansi16);
  let rendered = render_term(&term, &diag, &[input]);
  assert!(
    rendered
      .lines()
      .any(|line| line == "\x1b[90m1\x1b[0m \x1b[90m|\x1b[0m \x1b[32me\u{0301}\x1b[0mx"),
    "whole grapheme cluster must keep the colour of its first byte:\n{rendered:?}"
  );

  // Mid-scalar boundary inside 4-byte UTF-8 character `🦀` (bytes 0..4), run ends at byte 2.
  let emoji = "🦀x";
  let emoji_source = Source::new(emoji);
  let emoji_hl = TableHighlighter::new(vec![SyntaxRun::new(Span::new(0, 2), Syntax::String)]);
  let emoji_input = Input::new(emoji_source).with_highlight(&emoji_hl);
  let emoji_diag = Diagnostic::new(
    "E001",
    Severity::Error,
    &msg,
    Location::new(0, Span::new(0, 4)),
  );

  let emoji_term = render_term(&term, &emoji_diag, &[emoji_input]);
  assert!(
    emoji_term
      .lines()
      .any(|line| line == "\x1b[90m1\x1b[0m \x1b[90m|\x1b[0m \x1b[32m🦀\x1b[0mx"),
    "terminal must colour whole multi-byte character:\n{emoji_term:?}"
  );

  let emoji_html = render_html(&Html::new(), &emoji_diag, &[emoji_input]);
  assert!(
    emoji_html.contains(
      r#"<span class="painty-covered painty-primary"><span class="painty-syntax-string">🦀</span></span>x"#
    ),
    "HTML must round mid-character run end forward without panicking:\n{emoji_html}"
  );
}

#[test]
fn a_highlighter_that_breaks_the_law_colours_no_further() {
  struct EndsAtFrom {
    calls: AtomicUsize,
  }
  impl Highlight for EndsAtFrom {
    fn run(&self, line: Line<'_>, from: usize) -> Option<SyntaxRun> {
      self.calls.fetch_add(1, Ordering::Relaxed);
      let start = line.span().start();
      if from == start {
        // First run is legal (`0..4`).
        Some(SyntaxRun::new(Span::new(start, start + 4), Syntax::Keyword))
      } else {
        // Law violation: ends at `from` rather than strictly after `from`.
        Some(SyntaxRun::new(Span::new(start, from), Syntax::Type))
      }
    }
  }

  struct SameRunForever {
    calls: AtomicUsize,
  }
  impl Highlight for SameRunForever {
    fn run(&self, line: Line<'_>, _from: usize) -> Option<SyntaxRun> {
      self.calls.fetch_add(1, Ordering::Relaxed);
      let start = line.span().start();
      Some(SyntaxRun::new(Span::new(start, start + 4), Syntax::Keyword))
    }
  }

  let text = "type Widget = Int;";
  let drawn_bytes = text.len();
  let source = Source::new(text);
  let msg = "broken highlighter";
  let diag = Diagnostic::new(
    "E001",
    Severity::Error,
    &msg,
    Location::new(0, Span::new(5, 11)),
  );
  let term = Terminal::plain().with_capability(ColorCapability::Ansi16);
  let html = Html::new();

  // Case 1: returns a run ending at `from` after the first legal run.
  let ends_at_from = EndsAtFrom {
    calls: AtomicUsize::new(0),
  };
  let input_1 = Input::new(source).with_highlight(&ends_at_from);
  let out_term_1 = render_term(&term, &diag, &[input_1]);
  let calls_term_1 = ends_at_from.calls.swap(0, Ordering::Relaxed);
  assert!(
    calls_term_1 <= drawn_bytes + 1,
    "terminal calls {calls_term_1} exceeded {}",
    drawn_bytes + 1
  );
  assert!(
    out_term_1
      .lines()
      .any(|line| line == "\x1b[90m1\x1b[0m \x1b[90m|\x1b[0m \x1b[35mtype\x1b[0m Widget = Int;"),
    "terminal must keep the legal prefix and colour no further:\n{out_term_1:?}"
  );

  let out_html_1 = render_html(&html, &diag, &[input_1]);
  let calls_html_1 = ends_at_from.calls.swap(0, Ordering::Relaxed);
  assert!(
    calls_html_1 <= drawn_bytes + 1,
    "HTML calls {calls_html_1} exceeded {}",
    drawn_bytes + 1
  );
  assert!(
    out_html_1.contains(
      r#"<span class="painty-syntax-keyword">type</span> <span class="painty-covered painty-primary">Widget</span> = Int;"#
    ),
    "HTML must keep the legal prefix and colour no further:\n{out_html_1}"
  );

  // Case 2: returns the exact same run forever.
  let forever = SameRunForever {
    calls: AtomicUsize::new(0),
  };
  let input_2 = Input::new(source).with_highlight(&forever);
  let out_term_2 = render_term(&term, &diag, &[input_2]);
  let calls_term_2 = forever.calls.swap(0, Ordering::Relaxed);
  assert!(
    calls_term_2 <= drawn_bytes + 1,
    "terminal calls {calls_term_2} exceeded {}",
    drawn_bytes + 1
  );
  assert!(
    out_term_2
      .lines()
      .any(|line| line == "\x1b[90m1\x1b[0m \x1b[90m|\x1b[0m \x1b[35mtype\x1b[0m Widget = Int;"),
    "terminal must stop after repeated run:\n{out_term_2:?}"
  );

  let out_html_2 = render_html(&html, &diag, &[input_2]);
  let calls_html_2 = forever.calls.swap(0, Ordering::Relaxed);
  assert!(
    calls_html_2 <= drawn_bytes + 1,
    "HTML calls {calls_html_2} exceeded {}",
    drawn_bytes + 1
  );
  assert!(
    out_html_2.contains(
      r#"<span class="painty-syntax-keyword">type</span> <span class="painty-covered painty-primary">Widget</span> = Int;"#
    ),
    "HTML must stop after repeated run:\n{out_html_2}"
  );
}

#[test]
fn a_highlighter_is_asked_about_drawn_rows_alone() {
  struct RecordingHighlighter {
    lines: Mutex<BTreeSet<u64>>,
  }
  impl Highlight for RecordingHighlighter {
    fn run(&self, line: Line<'_>, from: usize) -> Option<SyntaxRun> {
      self
        .lines
        .lock()
        .expect("lock not poisoned")
        .insert(line.number());
      let end = line.span().end();
      if from < end {
        Some(SyntaxRun::new(Span::new(from, end), Syntax::Comment))
      } else {
        None
      }
    }
  }

  let mut text = String::new();
  for i in 1..=1000 {
    use core::fmt::Write;
    writeln!(&mut text, "line {i:04}").expect("String write never fails");
  }
  let source = Source::new(&text);
  let last_line = source.line(1000).expect("line 1000 exists");
  let span = Span::new(0, last_line.span().end());

  let msg = "spans one thousand lines";
  let diag = Diagnostic::new("E001", Severity::Error, &msg, Location::new(0, span));
  let expected_lines: BTreeSet<u64> = [1, 2, 3, 4, 1000].into_iter().collect();

  // Terminal (opening + 3 trailing context + gap + closing = 6 rows, 5 source rows).
  let rec_term = RecordingHighlighter {
    lines: Mutex::new(BTreeSet::new()),
  };
  let _ = render_term(
    &Terminal::plain().with_capability(ColorCapability::Ansi16),
    &diag,
    &[Input::new(source).with_highlight(&rec_term)],
  );
  assert_eq!(
    *rec_term.lines.lock().expect("lock not poisoned"),
    expected_lines
  );

  // HTML draws the exact same rows and asks about the exact same source lines.
  let rec_html = RecordingHighlighter {
    lines: Mutex::new(BTreeSet::new()),
  };
  let _ = render_html(
    &Html::new(),
    &diag,
    &[Input::new(source).with_highlight(&rec_html)],
  );
  assert_eq!(
    *rec_html.lines.lock().expect("lock not poisoned"),
    expected_lines
  );
}

#[test]
fn the_rows_of_a_suggestion_have_no_syntax_colour() {
  struct AllKeyword {
    calls: AtomicUsize,
  }
  impl Highlight for AllKeyword {
    fn run(&self, line: Line<'_>, from: usize) -> Option<SyntaxRun> {
      self.calls.fetch_add(1, Ordering::Relaxed);
      let end = line.span().end();
      if from < end {
        Some(SyntaxRun::new(Span::new(from, end), Syntax::Keyword))
      } else {
        None
      }
    }
  }

  let text = "let old_name = 1;\n";
  let source = Source::new(text);
  let hl = AllKeyword {
    calls: AtomicUsize::new(0),
  };
  let input = Input::new(source).with_highlight(&hl);

  let edits = [Edit::new(0, Span::new(4, 12), "new_name")];
  let suggestions = [Suggestion::new("rename the binding", &edits)];
  let msg = "bad name";

  // 1. Suggestion-only diagnostic (entire-source primary draws no diagnostic block):
  // the highlighter must not be called at all.
  let suggest_only = Diagnostic::new("E001", Severity::Error, &msg, Location::entire(0))
    .with_suggestions(&suggestions);
  let term = Terminal::plain().with_capability(ColorCapability::Ansi16);
  let term_out = render_term(&term, &suggest_only, &[input]);
  assert_eq!(hl.calls.load(Ordering::Relaxed), 0);
  assert!(
    !term_out.contains("\x1b[35m"),
    "suggestion terminal rows must carry no syntax colour:\n{term_out:?}"
  );

  let html_out = render_html(&Html::new(), &suggest_only, &[input]);
  assert_eq!(hl.calls.load(Ordering::Relaxed), 0);
  assert!(
    !html_out.contains("painty-syntax-keyword"),
    "suggestion HTML rows must carry no syntax colour:\n{html_out}"
  );

  // 2. Diagnostic with BOTH a primary block and a suggestion: the primary block IS highlighted,
  // while the suggestion section carries NO syntax colour.
  let with_block = Diagnostic::new(
    "E001",
    Severity::Error,
    &msg,
    Location::new(0, Span::new(4, 12)),
  )
  .with_suggestions(&suggestions);
  let both_html = render_html(&Html::new(), &with_block, &[input]);
  let (before_suggest, suggest_part) = both_html
    .split_once(r#"<section class="painty-suggestion">"#)
    .expect("HTML contains suggestion section");
  assert!(
    before_suggest.contains("painty-syntax-keyword"),
    "diagnostic block should be highlighted"
  );
  assert!(
    !suggest_part.contains("painty-syntax-keyword"),
    "suggestion section must not be highlighted:\n{suggest_part}"
  );

  let both_term = render_term(&term, &with_block, &[input]);
  let (_, suggest_term) = both_term
    .split_once("rename the binding")
    .expect("terminal contains suggestion message");
  assert!(
    !suggest_term.contains("\x1b[35m"),
    "suggestion rows in terminal must not carry syntax colour:\n{suggest_term:?}"
  );
}

#[test]
fn an_input_keeps_its_auto_traits() {
  fn assert_traits<T: Send + Sync + Unpin + UnwindSafe + RefUnwindSafe>() {}
  assert_traits::<Input<'_>>();

  let source = Source::new("let x = 1;\n");
  let input = Input::new(source).with_highlight(&WordHighlighter);
  assert!(input.highlight().is_some());
  assert!(format!("{input:?}").contains("highlight: Some(..)"));
}

#[cfg(feature = "svg")]
#[test]
fn the_stylesheet_has_a_rule_for_each_class_the_image_uses_and_no_other() {
  let text = "type s = \"hi\";\n";
  let source = Source::new(text);
  let hl = TableHighlighter::new(vec![
    SyntaxRun::new(Span::new(0, 4), Syntax::Keyword),
    SyntaxRun::new(Span::new(9, 13), Syntax::String),
  ]);
  let input = Input::new(source).with_highlight(&hl);
  let msg = "type error";
  let diag = Diagnostic::new(
    "E001",
    Severity::Error,
    &msg,
    Location::new(0, Span::new(0, 4)),
  )
  .with_primary_label("here");

  // Give `SourceText` a concrete colour too so every class emitted in the SVG has a stylesheet
  // rule, letting us assert exact set equality between stylesheet rules and used classes.
  let theme = Theme::new().with(
    Role::SourceText,
    Style::plain().with_foreground(Color::Ansi16(Ansi16::White)),
  );
  let mut svg = String::new();
  Terminal::with_palette(theme)
    .render_svg(&diag, &[input], &mut svg)
    .expect("String writer never fails");

  let style_start = svg.find("<style>\n").expect("has <style>") + "<style>\n".len();
  let style_end = svg[style_start..].find("</style>").expect("closes <style>") + style_start;
  let style_block = &svg[style_start..style_end];
  let body = &svg[style_end..];

  let mut stylesheet_classes = BTreeSet::new();
  for line in style_block.lines() {
    if let Some(rest) = line.strip_prefix(".painty-")
      && let Some((name, _)) = rest.split_once('{')
    {
      stylesheet_classes.insert(format!("painty-{name}"));
    }
  }

  let mut used_classes = BTreeSet::new();
  let mut scan = body;
  while let Some(at) = scan.find("class=\"") {
    let rest = &scan[at + "class=\"".len()..];
    let end = rest.find('"').expect("closed class attribute");
    used_classes.insert(rest[..end].to_owned());
    scan = &rest[end + 1..];
  }

  assert!(
    used_classes.contains("painty-syntax-keyword") && used_classes.contains("painty-syntax-string"),
    "expected syntax classes in SVG body, got: {used_classes:?}"
  );
  assert!(
    !stylesheet_classes.contains("painty-syntax-type")
      && !stylesheet_classes.contains("painty-syntax-comment")
      && !stylesheet_classes.contains("painty-syntax-number"),
    "unused syntax classes must not appear in stylesheet: {stylesheet_classes:?}"
  );
  assert_eq!(
    stylesheet_classes, used_classes,
    "stylesheet rules must match the exact set of classes used in the SVG"
  );
}

#[test]
fn an_empty_run_past_from_advances_to_the_next_run() {
  struct EmptyThenKeyword;

  impl Highlight for EmptyThenKeyword {
    fn run(&self, _line: Line<'_>, from: usize) -> Option<SyntaxRun> {
      if from == 0 {
        Some(SyntaxRun::new(Span::empty(1), Syntax::Comment))
      } else if from < 3 {
        Some(SyntaxRun::new(Span::new(1, 3), Syntax::Keyword))
      } else {
        None
      }
    }
  }

  let text = "abc";
  let input = Input::new(Source::new(text)).with_highlight(&EmptyThenKeyword);
  let msg = "check";
  let diag = Diagnostic::new(
    "E001",
    Severity::Error,
    &msg,
    Location::new(0, Span::new(1, 3)),
  );

  // All four terminal styles must still colour `bc` as Keyword (Ansi16 Magenta = `\x1b[35m`).
  for (style_name, base_term) in styles() {
    let term = base_term.with_capability(ColorCapability::Ansi16);
    let rendered = render_term(&term, &diag, &[input]);
    assert!(
      rendered.contains("a\x1b[35mbc\x1b[0m"),
      "{style_name} dropped the keyword after an empty run:\n{rendered:?}"
    );
  }

  // HTML must colour `bc` as `painty-syntax-keyword` and emit no empty comment span.
  let html = render_html(&Html::new(), &diag, &[input]);
  assert!(
    html.contains(r#"a<span class="painty-covered painty-primary"><span class="painty-syntax-keyword">bc</span></span>"#),
    "HTML dropped the keyword after an empty run:\n{html}"
  );
  assert!(
    !html.contains("painty-syntax-comment"),
    "empty run should not emit a comment span:\n{html}"
  );

  // SVG must colour `bc` as `painty-syntax-keyword` and omit unused `painty-syntax-comment`.
  #[cfg(feature = "svg")]
  {
    let mut svg = String::new();
    Terminal::plain()
      .render_svg(&diag, &[input], &mut svg)
      .expect("String writer never fails");
    assert!(
      svg.contains(r#"class="painty-syntax-keyword""#),
      "SVG dropped the keyword after an empty run:\n{svg}"
    );
    assert!(
      !svg.contains("painty-syntax-comment"),
      "empty run should not emit a comment class in SVG:\n{svg}"
    );
  }

  // An empty run landing inside a multi-byte UTF-8 character (`Span::empty(1)` inside 2-byte `é`
  // of `"éx"`) must advance `from` to the next character boundary (`2`) before asking again.
  struct AssertCharBoundary;

  impl Highlight for AssertCharBoundary {
    fn run(&self, line: Line<'_>, from: usize) -> Option<SyntaxRun> {
      let rel = from - line.span().start();
      assert!(
        line.text().is_char_boundary(rel),
        "Highlight::run asked mid-character at byte {from} (rel {rel})"
      );
      if from == 0 {
        Some(SyntaxRun::new(Span::empty(1), Syntax::Comment))
      } else if from < line.span().end() {
        Some(SyntaxRun::new(Span::new(2, 3), Syntax::Keyword))
      } else {
        None
      }
    }
  }

  let mb_input = Input::new(Source::new("éx")).with_highlight(&AssertCharBoundary);
  let mb_diag = Diagnostic::new(
    "E001",
    Severity::Error,
    &msg,
    Location::new(0, Span::new(2, 3)),
  );
  let mb_term = render_term(
    &Terminal::plain().with_capability(ColorCapability::Ansi16),
    &mb_diag,
    &[mb_input],
  );
  assert!(
    mb_term.contains("é\x1b[35mx\x1b[0m"),
    "terminal failed to advance past mid-char empty run:\n{mb_term:?}"
  );
  let mb_html = render_html(&Html::new(), &mb_diag, &[mb_input]);
  assert!(
    mb_html.contains(r#"é<span class="painty-covered painty-primary"><span class="painty-syntax-keyword">x</span></span>"#),
    "HTML failed to advance past mid-char empty run:\n{mb_html}"
  );
}
