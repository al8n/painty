//! Side-by-side plain-text rendering of ten diagnostic reports across `painty` and four
//! terminal diagnostic renderers (`ariadne`, `miette`, `codespan-reporting`, and
//! `annotate-snippets`).

use std::{fmt, ops::Range};

use annotate_snippets::{AnnotationKind, Group, Level, Patch, Renderer, Snippet};
use ariadne::{
  Cache, Config as AriadneConfig, IndexType, Label as AriadneLabel, Report, ReportKind,
};
use codespan_reporting::{
  diagnostic::{Diagnostic as CsDiagnostic, Label as CsLabel},
  files::SimpleFile,
  term::{self as cs_term, Config as CsConfig},
};
use miette::{
  Diagnostic as MietteDiagnostic, GraphicalReportHandler, GraphicalTheme, LabeledSpan, NamedSource,
  Severity as MietteSeverity, SourceCode,
};
use painty::{
  Applicability, Diagnostic, Edit, Input, Label, Location, Note, Severity, Source, Span,
  Suggestion, terminal::Terminal,
};

/// Shared target terminal width in display cells for renderers that accept a width.
pub const TERMINAL_WIDTH: usize = 80;

/// Shared tab stop width in display cells for renderers that accept a tab width.
pub const TAB_WIDTH: usize = 4;

/// One of the five terminal diagnostic renderers compared by this crate.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RendererId {
  /// `painty` (`Terminal::plain()`, default rustc-like style).
  Painty,
  /// `ariadne` (`0.6`, color off, byte indexing).
  Ariadne,
  /// `miette` (`7.6`, `GraphicalTheme::unicode_nocolor()`).
  Miette,
  /// `codespan-reporting` (`0.13`, plain `emit_to_string`).
  CodespanReporting,
  /// `annotate-snippets` (`0.12`, `Renderer::plain()`).
  AnnotateSnippets,
}

impl RendererId {
  /// All five compared renderers in snapshot order.
  pub const ALL: [Self; 5] = [
    Self::Painty,
    Self::Ariadne,
    Self::Miette,
    Self::CodespanReporting,
    Self::AnnotateSnippets,
  ];

  /// Stable identifier used in snapshot section headers.
  #[must_use]
  pub const fn name(self) -> &'static str {
    match self {
      Self::Painty => "painty",
      Self::Ariadne => "ariadne",
      Self::Miette => "miette",
      Self::CodespanReporting => "codespan-reporting",
      Self::AnnotateSnippets => "annotate-snippets",
    }
  }
}

/// A structured single-span replacement suggestion attached to a report.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SuggestionSpec {
  /// Explanation shown alongside the suggested edit.
  pub message: &'static str,
  /// Byte range in the report's source to replace.
  pub span: Range<usize>,
  /// Replacement text for `span`.
  pub replacement: &'static str,
}

/// One diagnostic scenario rendered identically across all five crates.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReportSpec {
  /// File-safe identifier (`01_one_place` .. `10_suggestion`).
  pub id: &'static str,
  /// Short description of the diagnostic scenario.
  pub title: &'static str,
  /// Display file path for the input source.
  pub origin: &'static str,
  /// Full source text.
  pub source: &'static str,
  /// Diagnostic code.
  pub code: &'static str,
  /// Top-level diagnostic message.
  pub message: &'static str,
  /// Primary byte range in `source`.
  pub primary: Range<usize>,
  /// Label text attached to `primary`.
  pub primary_label: &'static str,
  /// Secondary `(span, label)` annotations in caller order.
  pub secondary: Vec<(Range<usize>, &'static str)>,
  /// Footnote `note:` lines in order.
  pub notes: Vec<&'static str>,
  /// Footnote `help:` lines in order.
  pub helps: Vec<&'static str>,
  /// Optional structured replacement suggestion.
  pub suggestion: Option<SuggestionSpec>,
}

/// Byte range of `needle`'s first occurrence in `text`.
fn first(text: &str, needle: &str) -> Range<usize> {
  let at = text
    .find(needle)
    .unwrap_or_else(|| panic!("{text:?} does not contain {needle:?}"));
  at..(at + needle.len())
}

/// Byte range of `needle`'s last occurrence in `text`.
fn last(text: &str, needle: &str) -> Range<usize> {
  let at = text
    .rfind(needle)
    .unwrap_or_else(|| panic!("{text:?} does not contain {needle:?}"));
  at..(at + needle.len())
}

/// Byte range reaching from the first occurrence of `opens` through the end of the last `closes`.
fn between(text: &str, opens: &str, closes: &str) -> Range<usize> {
  first(text, opens).start..last(text, closes).end
}

/// Builds the ten comparison reports.
#[must_use]
pub fn reports() -> Vec<ReportSpec> {
  const ONE_PLACE: &str = "\
fn connect(host: &str, port: u16) -> Result<(), Error> {
  let retries = \"three\";
  dial(host, port, retries)
}
";

  const SEVERAL_ONE_LINE: &str = "let sum = add(count, limit, scale);\n";

  const SEVERAL_LINES: &str = "\
let header = \"ok\";
let value = if ready {
  fetch(primary)
} else {
  fetch(backup)
};
";

  const OVERLAPPING: &str = "\
let sum = alpha + beta + gamma;
let a = read(buf);
let b = edit(buf);
close(a);
close(b);
";

  // Line 1: double-width CJK ideographs before a second span.
  // Line 2: combining acute accent (`e` + U+0301, 1 cell across 2 Unicode scalars) before a span.
  // Line 3: ZWJ emoji sequence (`woman scientist`, 1 grapheme / 2 cells across 3 scalars) before a
  //         span.
  const WIDE_CHARS: &str = concat!(
    "let label = \"\u{65e5}\u{672c}\u{8a9e}\"; let tag = \"ok\";\n",
    "let name = \"cafe\u{0301}\"; let id = 42;\n",
    "let icon = \"\u{1f469}\u{200d}\u{1f52c}\"; let end = 7;\n",
  );

  // Leading tab (col 0 -> 4) plus mid-line tabs after non-multiple-of-4 prefixes:
  // line 1: `\t` (0->4), `let a` (4->9), `\t` (9->12, 3 spaces)
  // line 2: `\t` (0->4), `key` (4->7),   `\t` (7->8,  1 space)
  const TABS: &str = "\tlet a\t= value;\n\tkey\t= other;\n";

  const EMPTY_FILE: &str = "";

  // Single ~330-byte line with the error near column 187 — well past the 80-cell terminal width on
  // both sides so horizontal windowing elides both prefix and suffix.
  const VERY_LONG_LINE: &str = concat!(
    "{\"alpha\":1,\"beta\":2,\"gamma\":3,\"delta\":4,\"epsilon\":5,\"zeta\":6,\"eta\":7,",
    "\"theta\":8,\"iota\":9,\"kappa\":10,\"lambda\":11,\"mu\":12,\"nu\":13,\"xi\":14,",
    "\"omicron\":15,\"pi\":16,\"rho\":17,\"sigma\":18,\"bad_key\":oops,\"tau\":19,",
    "\"upsilon\":20,\"phi\":21,\"chi\":22,\"psi\":23,\"omega\":24,\"aleph\":25,",
    "\"beth\":26,\"gimel\":27,\"daleth\":28,\"he\":29,\"waw\":30,\"zayin\":31}\n",
  );

  const NOTES_AND_HELP: &str = "\
fn divide(a: u32, b: u32) -> u32 {
  a / b
}
";

  const SUGGESTION: &str = "\
fn show(owner: String) -> usize {
  let view: &str = owner;
  view.len()
}
";

  vec![
    ReportSpec {
      id: "01_one_place",
      title: "one place",
      origin: "connect.lang",
      source: ONE_PLACE,
      code: "R0001",
      message: "expected integer, found string",
      primary: first(ONE_PLACE, "\"three\""),
      primary_label: "expected `u32`",
      secondary: Vec::new(),
      notes: Vec::new(),
      helps: Vec::new(),
      suggestion: None,
    },
    ReportSpec {
      id: "02_several_in_one_line",
      title: "several in one line",
      origin: "math.lang",
      source: SEVERAL_ONE_LINE,
      code: "R0002",
      message: "mismatched argument types in call",
      primary: first(SEVERAL_ONE_LINE, "scale"),
      primary_label: "expected integer, found boolean",
      secondary: vec![
        (first(SEVERAL_ONE_LINE, "count"), "first integer argument"),
        (first(SEVERAL_ONE_LINE, "limit"), "second integer argument"),
      ],
      notes: Vec::new(),
      helps: Vec::new(),
      suggestion: None,
    },
    ReportSpec {
      id: "03_several_lines",
      title: "several lines",
      origin: "branch.lang",
      source: SEVERAL_LINES,
      code: "R0003",
      message: "branches return incompatible types",
      primary: between(SEVERAL_LINES, "if ready", "}"),
      primary_label: "conditional spans five lines",
      secondary: vec![
        (
          first(SEVERAL_LINES, "fetch(primary)"),
          "this branch returns integer",
        ),
        (
          first(SEVERAL_LINES, "fetch(backup)"),
          "this branch returns text",
        ),
      ],
      notes: Vec::new(),
      helps: Vec::new(),
      suggestion: None,
    },
    ReportSpec {
      id: "04_overlapping",
      title: "overlapping",
      origin: "overlap.lang",
      source: OVERLAPPING,
      code: "R0004",
      message: "overlapping spans conflict",
      primary: between(OVERLAPPING, "read(buf)", "close(a)"),
      primary_label: "first borrow active here",
      secondary: vec![
        (first(OVERLAPPING, "alpha + beta"), "left pair uses `beta`"),
        (
          first(OVERLAPPING, "beta + gamma"),
          "right pair overlaps `beta`",
        ),
        (
          between(OVERLAPPING, "edit(buf)", "close(b)"),
          "second borrow overlaps first",
        ),
      ],
      notes: Vec::new(),
      helps: Vec::new(),
      suggestion: None,
    },
    ReportSpec {
      id: "05_wide_characters",
      title: "wide characters",
      origin: "unicode.lang",
      source: WIDE_CHARS,
      code: "R0005",
      message: "type mismatch after non-ASCII text",
      primary: last(WIDE_CHARS, "7"),
      primary_label: "after ZWJ emoji",
      secondary: vec![
        (
          first(WIDE_CHARS, "\u{65e5}\u{672c}\u{8a9e}"),
          "three wide ideographs",
        ),
        (first(WIDE_CHARS, "\"ok\""), "after wide ideographs"),
        (first(WIDE_CHARS, "42"), "after combining accent"),
      ],
      notes: Vec::new(),
      helps: Vec::new(),
      suggestion: None,
    },
    ReportSpec {
      id: "06_tabs",
      title: "tabs",
      origin: "tabs.lang",
      source: TABS,
      code: "R0006",
      message: "unknown identifier after tab-aligned column",
      primary: first(TABS, "other"),
      primary_label: "after 1-space tab stop",
      secondary: vec![(first(TABS, "value"), "after 3-space tab stop")],
      notes: Vec::new(),
      helps: Vec::new(),
      suggestion: None,
    },
    ReportSpec {
      id: "07_empty_file",
      title: "an empty file",
      origin: "empty.lang",
      source: EMPTY_FILE,
      code: "R0007",
      message: "unexpected end of input",
      primary: 0..0,
      primary_label: "expected at least one declaration",
      secondary: Vec::new(),
      notes: Vec::new(),
      helps: Vec::new(),
      suggestion: None,
    },
    ReportSpec {
      id: "08_very_long_line",
      title: "a very long line",
      origin: "minified.json",
      source: VERY_LONG_LINE,
      code: "R0008",
      message: "invalid token in JSON object",
      primary: first(VERY_LONG_LINE, "oops"),
      primary_label: "expected a JSON value",
      secondary: Vec::new(),
      notes: Vec::new(),
      helps: Vec::new(),
      suggestion: None,
    },
    ReportSpec {
      id: "09_notes_and_help",
      title: "notes and help",
      origin: "divide.lang",
      source: NOTES_AND_HELP,
      code: "R0009",
      message: "unchecked integer division",
      primary: first(NOTES_AND_HELP, "a / b"),
      primary_label: "divisor may be zero",
      secondary: Vec::new(),
      notes: vec![
        "unsigned division traps when the divisor is zero",
        "parameter `b` is not constrained before this expression",
      ],
      helps: vec!["guard with `if b == 0` or call `a.checked_div(b)`"],
      suggestion: None,
    },
    ReportSpec {
      id: "10_suggestion",
      title: "a suggestion",
      origin: "borrow.lang",
      source: SUGGESTION,
      code: "R0010",
      message: "expected `&str`, found `String`",
      primary: last(SUGGESTION, "owner"),
      primary_label: "expected `&str`",
      secondary: Vec::new(),
      notes: Vec::new(),
      helps: Vec::new(),
      suggestion: Some(SuggestionSpec {
        message: "borrow the string as a slice",
        span: last(SUGGESTION, "owner"),
        replacement: "owner.as_str()",
      }),
    },
  ]
}

/// Renders `report` using `renderer` without ANSI color codes.
#[must_use]
pub fn render(report: &ReportSpec, renderer: RendererId) -> String {
  match renderer {
    RendererId::Painty => render_painty(report),
    RendererId::Ariadne => render_ariadne(report),
    RendererId::Miette => render_miette(report),
    RendererId::CodespanReporting => render_codespan(report),
    RendererId::AnnotateSnippets => render_annotate_snippets(report),
  }
}

/// Formats all five renderers for `report` into one snapshot document.
#[must_use]
pub fn render_snapshot(report: &ReportSpec) -> String {
  let mut out = String::new();
  for (idx, renderer) in RendererId::ALL.iter().enumerate() {
    if idx > 0 {
      out.push('\n');
    }
    out.push_str("=== ");
    out.push_str(renderer.name());
    out.push_str(" ===\n");
    let rendered = render(report, *renderer);
    out.push_str(&rendered);
    if !rendered.ends_with('\n') {
      out.push('\n');
    }
  }
  out
}

fn fallback_suggestion_text(report: &ReportSpec, suggestion: &SuggestionSpec) -> String {
  let original = &report.source[suggestion.span.clone()];
  format!(
    "{}: replace `{original}` with `{}`",
    suggestion.message, suggestion.replacement
  )
}

fn render_painty(report: &ReportSpec) -> String {
  let inputs = [Input::new(Source::new(report.source)).with_origin(report.origin)];
  let labels: Vec<Label<'_>> = report
    .secondary
    .iter()
    .map(|(span, text)| Label::new(Location::new(0, Span::new(span.start, span.end)), text))
    .collect();
  let mut notes: Vec<Note<'_>> = report.notes.iter().copied().map(Note::note).collect();
  notes.extend(report.helps.iter().copied().map(Note::help));

  let edits: Vec<Edit<'_>> = report
    .suggestion
    .iter()
    .map(|s| Edit::new(0, Span::new(s.span.start, s.span.end), s.replacement))
    .collect();
  let suggestions: Vec<Suggestion<'_>> = report
    .suggestion
    .iter()
    .map(|s| {
      Suggestion::new(s.message, &edits).with_applicability(Applicability::MachineApplicable)
    })
    .collect();

  let msg = report.message;
  let mut diag = Diagnostic::new(
    report.code,
    Severity::Error,
    &msg,
    Location::new(0, Span::new(report.primary.start, report.primary.end)),
  )
  .with_primary_label(report.primary_label)
  .with_labels(&labels)
  .with_notes(&notes);
  if !suggestions.is_empty() {
    diag = diag.with_suggestions(&suggestions);
  }

  let mut out = String::new();
  Terminal::plain()
    .with_width(u64::try_from(TERMINAL_WIDTH).expect("terminal width fits in u64"))
    .with_tab_width(u64::try_from(TAB_WIDTH).expect("tab width fits in u64"))
    .render(&diag, &inputs, &mut out)
    .expect("writing to String cannot fail");
  out
}

struct SingleAriadneCache<'a> {
  name: &'a str,
  source: ariadne::Source<&'a str>,
}

impl<'a> Cache<&'a str> for &SingleAriadneCache<'a> {
  type Storage = &'a str;

  fn fetch(&mut self, _id: &&'a str) -> Result<&ariadne::Source<Self::Storage>, impl fmt::Debug> {
    Ok::<_, ()>(&self.source)
  }

  fn display<'b>(&self, _id: &'b &'a str) -> Option<impl fmt::Display + 'b> {
    Some(self.name.to_owned())
  }
}

fn render_ariadne(report: &ReportSpec) -> String {
  let cache = SingleAriadneCache {
    name: report.origin,
    source: ariadne::Source::from(report.source),
  };
  let config = AriadneConfig::default()
    .with_color(false)
    .with_index_type(IndexType::Byte)
    .with_tab_width(TAB_WIDTH);

  let mut builder = Report::build(ReportKind::Error, (report.origin, report.primary.clone()))
    .with_code(report.code)
    .with_message(report.message)
    .with_config(config)
    .with_label(
      AriadneLabel::new((report.origin, report.primary.clone())).with_message(report.primary_label),
    );

  for (span, text) in &report.secondary {
    builder =
      builder.with_label(AriadneLabel::new((report.origin, span.clone())).with_message(*text));
  }
  for note in &report.notes {
    builder = builder.with_note(*note);
  }
  for help in &report.helps {
    builder = builder.with_help(*help);
  }
  if let Some(suggestion) = &report.suggestion {
    builder = builder.with_help(fallback_suggestion_text(report, suggestion));
  }

  let mut buf = Vec::new();
  builder
    .finish()
    .write(&cache, &mut buf)
    .expect("writing to Vec cannot fail");
  String::from_utf8(buf).expect("ariadne emits UTF-8")
}

#[derive(Debug)]
struct MietteDiag<'a> {
  code: &'a str,
  message: &'a str,
  help: Option<String>,
  source: NamedSource<String>,
  primary: (Range<usize>, &'a str),
  secondary: &'a [(Range<usize>, &'a str)],
}

impl fmt::Display for MietteDiag<'_> {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(self.message)
  }
}

impl std::error::Error for MietteDiag<'_> {}

impl MietteDiagnostic for MietteDiag<'_> {
  fn code<'a>(&'a self) -> Option<Box<dyn fmt::Display + 'a>> {
    Some(Box::new(self.code))
  }

  fn severity(&self) -> Option<MietteSeverity> {
    Some(MietteSeverity::Error)
  }

  fn help<'a>(&'a self) -> Option<Box<dyn fmt::Display + 'a>> {
    self
      .help
      .as_deref()
      .map(|h| Box::new(h) as Box<dyn fmt::Display + 'a>)
  }

  fn source_code(&self) -> Option<&dyn SourceCode> {
    Some(&self.source)
  }

  fn labels(&self) -> Option<Box<dyn Iterator<Item = LabeledSpan> + '_>> {
    let primary = std::iter::once(LabeledSpan::new_primary_with_span(
      Some(self.primary.1.to_owned()),
      self.primary.0.clone(),
    ));
    let secondary = self
      .secondary
      .iter()
      .map(|(span, text)| LabeledSpan::new_with_span(Some((*text).to_owned()), span.clone()));
    Some(Box::new(primary.chain(secondary)))
  }
}

fn render_miette(report: &ReportSpec) -> String {
  let mut help_lines = Vec::new();
  for note in &report.notes {
    help_lines.push(format!("note: {note}"));
  }
  for help in &report.helps {
    help_lines.push((*help).to_owned());
  }
  if let Some(suggestion) = &report.suggestion {
    help_lines.push(fallback_suggestion_text(report, suggestion));
  }
  let help = (!help_lines.is_empty()).then(|| help_lines.join("\n"));

  let diag = MietteDiag {
    code: report.code,
    message: report.message,
    help,
    source: NamedSource::new(report.origin, report.source.to_owned()),
    primary: (report.primary.clone(), report.primary_label),
    secondary: &report.secondary,
  };
  // Keep miette's default `context_lines = 1`: `with_context_lines(0)` trims single-line sources to
  // the raw span slice rather than the full source line.
  let handler = GraphicalReportHandler::new_themed(GraphicalTheme::unicode_nocolor())
    .with_width(TERMINAL_WIDTH)
    .tab_width(TAB_WIDTH)
    .with_urls(false);

  let mut out = String::new();
  handler
    .render_report(&mut out, &diag)
    .expect("writing to String cannot fail");
  out
}

fn render_codespan(report: &ReportSpec) -> String {
  let file = SimpleFile::new(report.origin, report.source);
  let config = CsConfig {
    tab_width: TAB_WIDTH,
    ..CsConfig::default()
  };

  let mut labels = Vec::with_capacity(1 + report.secondary.len());
  labels.push(CsLabel::primary((), report.primary.clone()).with_message(report.primary_label));
  for (span, text) in &report.secondary {
    labels.push(CsLabel::secondary((), span.clone()).with_message(*text));
  }

  let mut notes = Vec::new();
  for note in &report.notes {
    notes.push(format!("note: {note}"));
  }
  for help in &report.helps {
    notes.push(format!("help: {help}"));
  }
  if let Some(suggestion) = &report.suggestion {
    notes.push(format!(
      "help: {}",
      fallback_suggestion_text(report, suggestion)
    ));
  }

  let diag = CsDiagnostic::error()
    .with_code(report.code)
    .with_message(report.message)
    .with_labels(labels)
    .with_notes(notes);

  let mut out = String::new();
  cs_term::emit_to_string(&mut out, &config, &file, &diag).expect("writing to String cannot fail");
  out
}

fn render_annotate_snippets(report: &ReportSpec) -> String {
  let mut snippet = Snippet::source(report.source)
    .path(report.origin)
    .annotation(
      AnnotationKind::Primary
        .span(report.primary.clone())
        .label(report.primary_label),
    );
  for (span, text) in &report.secondary {
    snippet = snippet.annotation(AnnotationKind::Context.span(span.clone()).label(*text));
  }

  let mut primary_group =
    Group::with_title(Level::ERROR.primary_title(report.message).id(report.code)).element(snippet);
  for note in &report.notes {
    primary_group = primary_group.element(Level::NOTE.message(*note));
  }
  for help in &report.helps {
    primary_group = primary_group.element(Level::HELP.message(*help));
  }

  let mut groups = vec![primary_group];
  if let Some(suggestion) = &report.suggestion {
    groups.push(
      Level::HELP.secondary_title(suggestion.message).element(
        Snippet::source(report.source)
          .path(report.origin)
          .patch(Patch::new(suggestion.span.clone(), suggestion.replacement)),
      ),
    );
  }

  Renderer::plain().term_width(TERMINAL_WIDTH).render(&groups)
}
