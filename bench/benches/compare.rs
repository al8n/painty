use std::{fmt, hint::black_box, ops::Range};

use annotate_snippets::{AnnotationKind, Level, Patch, Renderer, Snippet};
use ariadne::{Cache, Config as AriadneConfig, Label as AriadneLabel, Report, ReportKind};
use codespan_reporting::{
  diagnostic::{Diagnostic as CsDiagnostic, Label as CsLabel},
  files::SimpleFile,
  term::{self as cs_term, Config as CsConfig},
};
use criterion::{Criterion, criterion_group, criterion_main};
use miette::{
  Diagnostic as MietteDiagnostic, GraphicalReportHandler, GraphicalTheme, LabeledSpan, NamedSource,
  Severity as MietteSeverity, SourceCode, SpanContents,
  highlighters::{Highlighter as MietteHighlighter, HighlighterState},
};
use owo_colors::{Style as OwoStyle, Styled as OwoStyled};
use painty::{
  Applicability, Diagnostic, Edit, Highlight, Input, Label, Line, LineIndexBuf, Location, Note,
  Severity, Source, Span, Suggestion, Syntax, SyntaxRun,
  terminal::{ColorCapability, Scratch, Terminal},
};

const SMALL_SOURCE: &str = "\
type Widget {
  id: ID!
  width: Int
  height: Int
  width: String
}
";

// Byte ranges in SMALL_SOURCE:
// first `width`  = 26..31
// second `width` = 53..58
const SMALL_FIRST_SPAN: Range<usize> = 26..31;
const SMALL_SECOND_SPAN: Range<usize> = 53..58;

const HIGHLIGHT_SOURCE: &str = "\
fn compute(limit: usize, label: &str) -> usize {
  let total = limit + 42;
  if total > 100 { return label; }
  total
}
";
// `label` in `return label;` starts at byte 101..106.
const HIGHLIGHT_SPAN: Range<usize> = 101..106;

struct SingleAriadneCache<'a> {
  name: &'a str,
  source: ariadne::Source<&'a str>,
}

impl<'a> SingleAriadneCache<'a> {
  fn new(name: &'a str, text: &'a str) -> Self {
    Self {
      name,
      source: ariadne::Source::from(text),
    }
  }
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

#[derive(Debug)]
struct BenchMietteDiag<'a> {
  code: &'a str,
  message: &'a str,
  help: Option<&'a str>,
  source: &'a NamedSource<String>,
  labels: Vec<(Range<usize>, &'a str)>,
  related: Vec<BenchMietteDiag<'a>>,
}

impl fmt::Display for BenchMietteDiag<'_> {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(self.message)
  }
}

impl std::error::Error for BenchMietteDiag<'_> {}

impl MietteDiagnostic for BenchMietteDiag<'_> {
  fn code<'a>(&'a self) -> Option<Box<dyn fmt::Display + 'a>> {
    Some(Box::new(self.code))
  }

  fn severity(&self) -> Option<MietteSeverity> {
    Some(MietteSeverity::Error)
  }

  fn help<'a>(&'a self) -> Option<Box<dyn fmt::Display + 'a>> {
    self.help.map(|h| Box::new(h) as Box<dyn fmt::Display + 'a>)
  }

  fn source_code(&self) -> Option<&dyn SourceCode> {
    Some(self.source)
  }

  fn labels(&self) -> Option<Box<dyn Iterator<Item = LabeledSpan> + '_>> {
    let iter = self
      .labels
      .iter()
      .map(|(span, label)| LabeledSpan::at(span.clone(), *label));
    Some(Box::new(iter))
  }

  fn related<'a>(&'a self) -> Option<Box<dyn Iterator<Item = &'a dyn MietteDiagnostic> + 'a>> {
    if self.related.is_empty() {
      None
    } else {
      Some(Box::new(
        self.related.iter().map(|d| d as &'a dyn MietteDiagnostic),
      ))
    }
  }
}

/// Minimal ASCII keyword/number/type/punctuation classifier used by both `painty` and `miette`
/// in the `highlighted_row` benchmark so both renderers highlight identical token boundaries.
fn classify_token(bytes: &[u8], start: usize) -> Option<(usize, usize, Syntax)> {
  let mut i = start;
  while i < bytes.len() && bytes[i].is_ascii_whitespace() {
    i += 1;
  }
  if i >= bytes.len() {
    return None;
  }
  let b = bytes[i];
  if b.is_ascii_digit() {
    let begin = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
      i += 1;
    }
    return Some((begin, i, Syntax::Number));
  }
  if b.is_ascii_alphabetic() || b == b'_' {
    let begin = i;
    while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
      i += 1;
    }
    let word = &bytes[begin..i];
    let syntax = match word {
      b"fn" | b"let" | b"if" | b"return" => Syntax::Keyword,
      b"usize" | b"str" => Syntax::Type,
      _ => Syntax::Variable,
    };
    return Some((begin, i, syntax));
  }
  let begin = i;
  let syntax = match b {
    b'+' | b'-' | b'>' | b'=' | b'&' => Syntax::Operator,
    _ => Syntax::Punctuation,
  };
  Some((begin, begin + 1, syntax))
}

struct SimplePaintyHighlighter;

impl Highlight for SimplePaintyHighlighter {
  fn run(&self, line: Line<'_>, from: usize) -> Option<SyntaxRun> {
    let line_start = line.span().start();
    let local_from = from.saturating_sub(line_start);
    let (start, end, syntax) = classify_token(line.text().as_bytes(), local_from)?;
    Some(SyntaxRun::new(
      Span::new(line_start + start, line_start + end),
      syntax,
    ))
  }
}

struct SimpleMietteHighlighter;

struct SimpleMietteHighlighterState;

impl MietteHighlighter for SimpleMietteHighlighter {
  fn start_highlighter_state<'h>(
    &'h self,
    _source: &dyn SpanContents<'_>,
  ) -> Box<dyn HighlighterState + 'h> {
    Box::new(SimpleMietteHighlighterState)
  }
}

impl HighlighterState for SimpleMietteHighlighterState {
  fn highlight_line<'s>(&mut self, line: &'s str) -> Vec<OwoStyled<&'s str>> {
    let bytes = line.as_bytes();
    let mut out = Vec::new();
    let mut pos = 0;
    while let Some((start, end, syntax)) = classify_token(bytes, pos) {
      if start > pos {
        out.push(OwoStyle::new().style(&line[pos..start]));
      }
      let style = match syntax {
        Syntax::Keyword => OwoStyle::new().magenta(),
        Syntax::Type => OwoStyle::new().cyan(),
        Syntax::Number => OwoStyle::new().yellow(),
        Syntax::Operator => OwoStyle::new().blue(),
        Syntax::Punctuation => OwoStyle::new().dimmed(),
        _ => OwoStyle::new(),
      };
      out.push(style.style(&line[start..end]));
      pos = end;
    }
    if pos < line.len() {
      out.push(OwoStyle::new().style(&line[pos..]));
    }
    out
  }
}

fn build_large_file() -> (String, Vec<Range<usize>>) {
  // ~32,000 lines (~1.7 MiB) with 1,000 evenly distributed error spans.
  const LINES: usize = 32_000;
  const ERRORS: usize = 1_000;
  const STEP: usize = LINES / ERRORS;

  let mut text = String::with_capacity(LINES * 56);
  let mut spans = Vec::with_capacity(ERRORS);
  for line_idx in 0..LINES {
    let prefix = format!("  field_{line_idx:05}: ");
    text.push_str(&prefix);
    let token_start = text.len();
    let token = "UnknownType";
    text.push_str(token);
    let token_end = text.len();
    text.push_str(" # generated schema field\n");
    if line_idx % STEP == 0 && spans.len() < ERRORS {
      spans.push(token_start..token_end);
    }
  }
  (text, spans)
}

fn build_long_line() -> (String, Range<usize>) {
  // Single line with the error around column 5,001 inside a 10,000-byte JSON payload.
  let mut text = String::with_capacity(10_500);
  text.push('{');
  let mut target = 0..0;
  for i in 0..450 {
    if i > 0 {
      text.push_str(", ");
    }
    let entry = format!("\"field_{i:04}\": {i:04}");
    if target.is_empty() && text.len() >= 4_995 {
      let start = text.len() + 1;
      text.push_str(&entry);
      target = start..(start + 10);
    } else {
      text.push_str(&entry);
    }
  }
  text.push('}');
  (text, target)
}

fn bench_one_error(c: &mut Criterion) {
  let mut group = c.benchmark_group("one_error");

  let painty_source = Source::new(SMALL_SOURCE);
  let painty_inputs = [Input::new(painty_source).with_origin("widget.graphql")];
  let painty_labels = [Label::new(
    Location::new(0, Span::new(SMALL_FIRST_SPAN.start, SMALL_FIRST_SPAN.end)),
    "first defined here",
  )];
  let painty_notes = [Note::help("rename one of the two definitions")];
  let painty_msg = "`width` is defined twice";
  let painty_diag = Diagnostic::new(
    "E0001",
    Severity::Error,
    &painty_msg,
    Location::new(0, Span::new(SMALL_SECOND_SPAN.start, SMALL_SECOND_SPAN.end)),
  )
  .with_primary_label("redefined here")
  .with_labels(&painty_labels)
  .with_notes(&painty_notes);
  let terminal = Terminal::plain().with_width(140);

  group.bench_function("painty", |b| {
    let mut scratch = Scratch::new();
    let mut out = String::with_capacity(512);
    b.iter(|| {
      out.clear();
      terminal
        .render_with(
          &mut scratch,
          black_box(&painty_diag),
          black_box(&painty_inputs),
          &mut out,
        )
        .unwrap();
      black_box(out.len())
    });
  });

  group.bench_function("painty_fresh", |b| {
    let mut out = String::with_capacity(512);
    b.iter(|| {
      out.clear();
      terminal
        .render(black_box(&painty_diag), black_box(&painty_inputs), &mut out)
        .unwrap();
      black_box(out.len())
    });
  });

  let as_renderer = Renderer::plain().term_width(140);
  group.bench_function("annotate_snippets", |b| {
    b.iter(|| {
      let report = [Level::ERROR
        .primary_title("`width` is defined twice")
        .element(
          Snippet::source(black_box(SMALL_SOURCE))
            .path("widget.graphql")
            .annotation(
              AnnotationKind::Context
                .span(SMALL_FIRST_SPAN.clone())
                .label("first defined here"),
            )
            .annotation(
              AnnotationKind::Primary
                .span(SMALL_SECOND_SPAN.clone())
                .label("redefined here"),
            ),
        )
        .element(Level::HELP.message("rename one of the two definitions"))];
      black_box(as_renderer.render(&report))
    });
  });

  let ariadne_cache = SingleAriadneCache::new("widget.graphql", SMALL_SOURCE);
  let ariadne_cfg = AriadneConfig::default().with_color(false);
  group.bench_function("ariadne", |b| {
    let mut buf = Vec::with_capacity(512);
    b.iter(|| {
      buf.clear();
      Report::build(
        ReportKind::Error,
        ("widget.graphql", SMALL_SECOND_SPAN.clone()),
      )
      .with_code("E0001")
      .with_message("`width` is defined twice")
      .with_config(ariadne_cfg)
      .with_label(
        AriadneLabel::new(("widget.graphql", SMALL_FIRST_SPAN.clone()))
          .with_message("first defined here"),
      )
      .with_label(
        AriadneLabel::new(("widget.graphql", SMALL_SECOND_SPAN.clone()))
          .with_message("redefined here"),
      )
      .with_help("rename one of the two definitions")
      .finish()
      .write(&ariadne_cache, &mut buf)
      .unwrap();
      black_box(buf.len())
    });
  });

  let cs_file = SimpleFile::new("widget.graphql", SMALL_SOURCE);
  let cs_cfg = CsConfig::default();
  let cs_diag = CsDiagnostic::error()
    .with_code("E0001")
    .with_message("`width` is defined twice")
    .with_labels(vec![
      CsLabel::secondary((), SMALL_FIRST_SPAN.clone()).with_message("first defined here"),
      CsLabel::primary((), SMALL_SECOND_SPAN.clone()).with_message("redefined here"),
    ])
    .with_notes(vec!["help: rename one of the two definitions".to_owned()]);
  group.bench_function("codespan_reporting", |b| {
    let mut out = String::with_capacity(512);
    b.iter(|| {
      out.clear();
      cs_term::emit_to_string(&mut out, &cs_cfg, &cs_file, black_box(&cs_diag)).unwrap();
      black_box(out.len())
    });
  });

  let miette_src = NamedSource::new("widget.graphql", SMALL_SOURCE.to_owned());
  let miette_diag = BenchMietteDiag {
    code: "E0001",
    message: "`width` is defined twice",
    help: Some("rename one of the two definitions"),
    source: &miette_src,
    labels: vec![
      (SMALL_FIRST_SPAN.clone(), "first defined here"),
      (SMALL_SECOND_SPAN.clone(), "redefined here"),
    ],
    related: Vec::new(),
  };
  let miette_handler = GraphicalReportHandler::new_themed(GraphicalTheme::unicode_nocolor())
    .with_width(140)
    .with_context_lines(0);
  group.bench_function("miette", |b| {
    let mut out = String::with_capacity(512);
    b.iter(|| {
      out.clear();
      miette_handler
        .render_report(&mut out, black_box(&miette_diag))
        .unwrap();
      black_box(out.len())
    });
  });

  group.finish();
}

fn bench_thousand_in_file(c: &mut Criterion) {
  let mut group = c.benchmark_group("thousand_in_file");
  group.sample_size(10);

  let (text, spans) = build_large_file();
  let msg = "unknown type `UnknownType`";
  let terminal = Terminal::plain().with_width(140);

  let index = LineIndexBuf::build(&text).expect("1.7 MiB fits in u32");
  let indexed_inputs =
    [Input::new(Source::with_index(&text, index.as_index())).with_origin("big.graphql")];
  let unindexed_inputs = [Input::new(Source::new(&text)).with_origin("big.graphql")];

  group.bench_function("painty_indexed", |b| {
    let mut scratch = Scratch::new();
    let mut out = String::with_capacity(256 * 1024);
    b.iter(|| {
      out.clear();
      for span in &spans {
        let diag = Diagnostic::new(
          "E0002",
          Severity::Error,
          &msg,
          Location::new(0, Span::new(span.start, span.end)),
        )
        .with_primary_label("not found in this schema");
        terminal
          .render_with(&mut scratch, &diag, &indexed_inputs, &mut out)
          .unwrap();
      }
      black_box(out.len())
    });
  });

  group.bench_function("painty_unindexed", |b| {
    let mut scratch = Scratch::new();
    let mut out = String::with_capacity(256 * 1024);
    b.iter(|| {
      out.clear();
      for span in &spans {
        let diag = Diagnostic::new(
          "E0002",
          Severity::Error,
          &msg,
          Location::new(0, Span::new(span.start, span.end)),
        )
        .with_primary_label("not found in this schema");
        terminal
          .render_with(&mut scratch, &diag, &unindexed_inputs, &mut out)
          .unwrap();
      }
      black_box(out.len())
    });
  });

  let as_renderer = Renderer::plain().term_width(140);
  group.bench_function("annotate_snippets", |b| {
    b.iter(|| {
      let mut total = 0usize;
      for span in &spans {
        let report = [Level::ERROR.primary_title(msg).element(
          Snippet::source(&text).path("big.graphql").annotation(
            AnnotationKind::Primary
              .span(span.clone())
              .label("not found in this schema"),
          ),
        )];
        total += as_renderer.render(&report).len();
      }
      black_box(total)
    });
  });

  let ariadne_cache = SingleAriadneCache::new("big.graphql", &text);
  let ariadne_cfg = AriadneConfig::default().with_color(false);
  group.bench_function("ariadne", |b| {
    let mut buf = Vec::with_capacity(256 * 1024);
    b.iter(|| {
      buf.clear();
      for span in &spans {
        Report::build(ReportKind::Error, ("big.graphql", span.clone()))
          .with_code("E0002")
          .with_message(msg)
          .with_config(ariadne_cfg)
          .with_label(
            AriadneLabel::new(("big.graphql", span.clone()))
              .with_message("not found in this schema"),
          )
          .finish()
          .write(&ariadne_cache, &mut buf)
          .unwrap();
      }
      black_box(buf.len())
    });
  });

  let cs_file = SimpleFile::new("big.graphql", text.as_str());
  let cs_cfg = CsConfig::default();
  group.bench_function("codespan_reporting", |b| {
    let mut out = String::with_capacity(256 * 1024);
    b.iter(|| {
      out.clear();
      for span in &spans {
        let diag = CsDiagnostic::error()
          .with_code("E0002")
          .with_message(msg)
          .with_labels(vec![
            CsLabel::primary((), span.clone()).with_message("not found in this schema"),
          ]);
        cs_term::emit_to_string(&mut out, &cs_cfg, &cs_file, &diag).unwrap();
      }
      black_box(out.len())
    });
  });

  let miette_src = NamedSource::new("big.graphql", text.clone());
  let miette_handler = GraphicalReportHandler::new_themed(GraphicalTheme::unicode_nocolor())
    .with_width(140)
    .with_context_lines(0);
  group.bench_function("miette", |b| {
    let mut out = String::with_capacity(256 * 1024);
    b.iter(|| {
      out.clear();
      for span in &spans {
        let diag = BenchMietteDiag {
          code: "E0002",
          message: msg,
          help: None,
          source: &miette_src,
          labels: vec![(span.clone(), "not found in this schema")],
          related: Vec::new(),
        };
        miette_handler.render_report(&mut out, &diag).unwrap();
      }
      black_box(out.len())
    });
  });

  group.finish();
}

fn bench_long_line(c: &mut Criterion) {
  let mut group = c.benchmark_group("long_line");

  let (text, span) = build_long_line();
  let msg = "duplicate object key";
  let terminal = Terminal::plain().with_width(140);
  let inputs = [Input::new(Source::new(&text)).with_origin("minified.json")];
  let diag = Diagnostic::new(
    "E0003",
    Severity::Error,
    &msg,
    Location::new(0, Span::new(span.start, span.end)),
  )
  .with_primary_label("duplicate key here");

  group.bench_function("painty", |b| {
    let mut scratch = Scratch::new();
    let mut out = String::with_capacity(512);
    b.iter(|| {
      out.clear();
      terminal
        .render_with(&mut scratch, black_box(&diag), black_box(&inputs), &mut out)
        .unwrap();
      black_box(out.len())
    });
  });

  let as_renderer = Renderer::plain().term_width(140);
  group.bench_function("annotate_snippets", |b| {
    b.iter(|| {
      let report = [Level::ERROR.primary_title(msg).element(
        Snippet::source(black_box(&text))
          .path("minified.json")
          .annotation(
            AnnotationKind::Primary
              .span(span.clone())
              .label("duplicate key here"),
          ),
      )];
      black_box(as_renderer.render(&report))
    });
  });

  let ariadne_cache = SingleAriadneCache::new("minified.json", &text);
  let ariadne_cfg = AriadneConfig::default().with_color(false);
  group.bench_function("ariadne", |b| {
    let mut buf = Vec::with_capacity(16 * 1024);
    b.iter(|| {
      buf.clear();
      Report::build(ReportKind::Error, ("minified.json", span.clone()))
        .with_code("E0003")
        .with_message(msg)
        .with_config(ariadne_cfg)
        .with_label(
          AriadneLabel::new(("minified.json", span.clone())).with_message("duplicate key here"),
        )
        .finish()
        .write(&ariadne_cache, &mut buf)
        .unwrap();
      black_box(buf.len())
    });
  });

  let cs_file = SimpleFile::new("minified.json", text.as_str());
  let cs_cfg = CsConfig::default();
  let cs_diag = CsDiagnostic::error()
    .with_code("E0003")
    .with_message(msg)
    .with_labels(vec![
      CsLabel::primary((), span.clone()).with_message("duplicate key here"),
    ]);
  group.bench_function("codespan_reporting", |b| {
    let mut out = String::with_capacity(16 * 1024);
    b.iter(|| {
      out.clear();
      cs_term::emit_to_string(&mut out, &cs_cfg, &cs_file, black_box(&cs_diag)).unwrap();
      black_box(out.len())
    });
  });

  let miette_src = NamedSource::new("minified.json", text.clone());
  let miette_diag = BenchMietteDiag {
    code: "E0003",
    message: msg,
    help: None,
    source: &miette_src,
    labels: vec![(span.clone(), "duplicate key here")],
    related: Vec::new(),
  };
  let miette_handler = GraphicalReportHandler::new_themed(GraphicalTheme::unicode_nocolor())
    .with_width(140)
    .with_context_lines(0);
  group.bench_function("miette", |b| {
    let mut out = String::with_capacity(16 * 1024);
    b.iter(|| {
      out.clear();
      miette_handler
        .render_report(&mut out, black_box(&miette_diag))
        .unwrap();
      black_box(out.len())
    });
  });

  group.finish();
}

fn bench_notes_suggestion_related(c: &mut Criterion) {
  let mut group = c.benchmark_group("notes_suggestion_related");

  let painty_inputs = [Input::new(Source::new(SMALL_SOURCE)).with_origin("widget.graphql")];
  let notes = [
    Note::note("each object field name must be unique within its type"),
    Note::note("earlier declaration has type `Int`, duplicate has type `String`"),
    Note::help("rename or remove the second field"),
  ];
  let edits = [Edit::new(
    0,
    Span::new(SMALL_SECOND_SPAN.start, SMALL_SECOND_SPAN.end),
    "widthLabel",
  )];
  let suggestions = [Suggestion::new("rename the second field", &edits)
    .with_applicability(Applicability::MaybeIncorrect)];
  let rel1_msg = "first declaration is here";
  let rel2_msg = "type `Widget` fails validation";
  let related = [
    Diagnostic::new(
      "E0001::first",
      Severity::Warning,
      &rel1_msg,
      Location::new(0, Span::new(SMALL_FIRST_SPAN.start, SMALL_FIRST_SPAN.end)),
    )
    .with_primary_label("originally declared as `Int`"),
    Diagnostic::new(
      "E0001::enclosing",
      Severity::Advice,
      &rel2_msg,
      Location::new(0, Span::new(5, 11)),
    )
    .with_primary_label("enclosing object type"),
  ];
  let root_msg = "`width` is defined twice";
  let painty_diag = Diagnostic::new(
    "E0001",
    Severity::Error,
    &root_msg,
    Location::new(0, Span::new(SMALL_SECOND_SPAN.start, SMALL_SECOND_SPAN.end)),
  )
  .with_primary_label("redefined here")
  .with_notes(&notes)
  .with_suggestions(&suggestions)
  .with_related(&related);
  let terminal = Terminal::plain().with_width(140);

  group.bench_function("painty", |b| {
    let mut scratch = Scratch::new();
    let mut out = String::with_capacity(1024);
    b.iter(|| {
      out.clear();
      terminal
        .render_with(
          &mut scratch,
          black_box(&painty_diag),
          black_box(&painty_inputs),
          &mut out,
        )
        .unwrap();
      black_box(out.len())
    });
  });

  let as_renderer = Renderer::plain().term_width(140);
  group.bench_function("annotate_snippets", |b| {
    b.iter(|| {
      let report = [
        Level::ERROR
          .primary_title("`width` is defined twice")
          .element(
            Snippet::source(black_box(SMALL_SOURCE))
              .path("widget.graphql")
              .annotation(
                AnnotationKind::Primary
                  .span(SMALL_SECOND_SPAN.clone())
                  .label("redefined here"),
              ),
          )
          .element(Level::NOTE.message("each object field name must be unique within its type"))
          .element(
            Level::NOTE.message("earlier declaration has type `Int`, duplicate has type `String`"),
          )
          .element(Level::HELP.message("rename or remove the second field")),
        Level::HELP
          .secondary_title("rename the second field")
          .element(
            Snippet::source(SMALL_SOURCE)
              .path("widget.graphql")
              .patch(Patch::new(SMALL_SECOND_SPAN.clone(), "widthLabel")),
          ),
        Level::NOTE
          .secondary_title("first declaration is here")
          .element(
            Snippet::source(SMALL_SOURCE)
              .path("widget.graphql")
              .annotation(
                AnnotationKind::Primary
                  .span(SMALL_FIRST_SPAN.clone())
                  .label("originally declared as `Int`"),
              ),
          ),
        Level::INFO
          .secondary_title("type `Widget` fails validation")
          .element(
            Snippet::source(SMALL_SOURCE)
              .path("widget.graphql")
              .annotation(
                AnnotationKind::Primary
                  .span(5..11)
                  .label("enclosing object type"),
              ),
          ),
      ];
      black_box(as_renderer.render(&report))
    });
  });

  // miette supports native `related()` diagnostics; notes and suggestion text are carried in
  // `help` since miette has no separate multi-note or structured edit model.
  let miette_src = NamedSource::new("widget.graphql", SMALL_SOURCE.to_owned());
  let miette_diag = BenchMietteDiag {
    code: "E0001",
    message: "`width` is defined twice",
    help: Some(
      "each object field name must be unique within its type\n\
       earlier declaration has type `Int`, duplicate has type `String`\n\
       rename or remove the second field (try `widthLabel`)",
    ),
    source: &miette_src,
    labels: vec![(SMALL_SECOND_SPAN.clone(), "redefined here")],
    related: vec![
      BenchMietteDiag {
        code: "E0001::first",
        message: "first declaration is here",
        help: None,
        source: &miette_src,
        labels: vec![(SMALL_FIRST_SPAN.clone(), "originally declared as `Int`")],
        related: Vec::new(),
      },
      BenchMietteDiag {
        code: "E0001::enclosing",
        message: "type `Widget` fails validation",
        help: None,
        source: &miette_src,
        labels: vec![(5..11, "enclosing object type")],
        related: Vec::new(),
      },
    ],
  };
  let miette_handler = GraphicalReportHandler::new_themed(GraphicalTheme::unicode_nocolor())
    .with_width(140)
    .with_context_lines(0);
  group.bench_function("miette", |b| {
    let mut out = String::with_capacity(1024);
    b.iter(|| {
      out.clear();
      miette_handler
        .render_report(&mut out, black_box(&miette_diag))
        .unwrap();
      black_box(out.len())
    });
  });

  // ariadne and codespan-reporting do not model structured suggestions or nested related
  // diagnostics; their closest equivalents carry the extra spans as labels and text as notes.
  let ariadne_cache = SingleAriadneCache::new("widget.graphql", SMALL_SOURCE);
  let ariadne_cfg = AriadneConfig::default().with_color(false);
  group.bench_function("ariadne", |b| {
    let mut buf = Vec::with_capacity(1024);
    b.iter(|| {
      buf.clear();
      Report::build(
        ReportKind::Error,
        ("widget.graphql", SMALL_SECOND_SPAN.clone()),
      )
      .with_code("E0001")
      .with_message("`width` is defined twice")
      .with_config(ariadne_cfg)
      .with_label(
        AriadneLabel::new(("widget.graphql", SMALL_SECOND_SPAN.clone()))
          .with_message("redefined here"),
      )
      .with_label(
        AriadneLabel::new(("widget.graphql", SMALL_FIRST_SPAN.clone()))
          .with_message("originally declared as `Int`"),
      )
      .with_label(
        AriadneLabel::new(("widget.graphql", 5..11)).with_message("enclosing object type"),
      )
      .with_note("each object field name must be unique within its type")
      .with_note("earlier declaration has type `Int`, duplicate has type `String`")
      .with_help("rename or remove the second field (try `widthLabel`)")
      .finish()
      .write(&ariadne_cache, &mut buf)
      .unwrap();
      black_box(buf.len())
    });
  });

  let cs_file = SimpleFile::new("widget.graphql", SMALL_SOURCE);
  let cs_cfg = CsConfig::default();
  let cs_diag = CsDiagnostic::error()
    .with_code("E0001")
    .with_message("`width` is defined twice")
    .with_labels(vec![
      CsLabel::primary((), SMALL_SECOND_SPAN.clone()).with_message("redefined here"),
      CsLabel::secondary((), SMALL_FIRST_SPAN.clone()).with_message("originally declared as `Int`"),
      CsLabel::secondary((), 5..11).with_message("enclosing object type"),
    ])
    .with_notes(vec![
      "note: each object field name must be unique within its type".to_owned(),
      "note: earlier declaration has type `Int`, duplicate has type `String`".to_owned(),
      "help: rename or remove the second field (try `widthLabel`)".to_owned(),
    ]);
  group.bench_function("codespan_reporting", |b| {
    let mut out = String::with_capacity(1024);
    b.iter(|| {
      out.clear();
      cs_term::emit_to_string(&mut out, &cs_cfg, &cs_file, black_box(&cs_diag)).unwrap();
      black_box(out.len())
    });
  });

  group.finish();
}

fn bench_highlighted_row(c: &mut Criterion) {
  let mut group = c.benchmark_group("highlighted_row");

  let highlighter = SimplePaintyHighlighter;
  let inputs_highlighted = [Input::new(Source::new(HIGHLIGHT_SOURCE))
    .with_origin("compute.rs")
    .with_highlight(&highlighter)];
  let inputs_plain = [Input::new(Source::new(HIGHLIGHT_SOURCE)).with_origin("compute.rs")];
  let msg = "mismatched types: expected `usize`, found `&str`";
  let diag = Diagnostic::new(
    "E0308",
    Severity::Error,
    &msg,
    Location::new(0, Span::new(HIGHLIGHT_SPAN.start, HIGHLIGHT_SPAN.end)),
  )
  .with_primary_label("expected `usize`");
  let terminal = Terminal::plain()
    .with_width(140)
    .with_capability(ColorCapability::Ansi16);

  group.bench_function("painty", |b| {
    let mut scratch = Scratch::new();
    let mut out = String::with_capacity(512);
    b.iter(|| {
      out.clear();
      terminal
        .render_with(
          &mut scratch,
          black_box(&diag),
          black_box(&inputs_highlighted),
          &mut out,
        )
        .unwrap();
      black_box(out.len())
    });
  });

  group.bench_function("painty_no_highlight", |b| {
    let mut scratch = Scratch::new();
    let mut out = String::with_capacity(512);
    b.iter(|| {
      out.clear();
      terminal
        .render_with(
          &mut scratch,
          black_box(&diag),
          black_box(&inputs_plain),
          &mut out,
        )
        .unwrap();
      black_box(out.len())
    });
  });

  // Among the four comparison crates, only `miette` exposes a source syntax-highlighter trait.
  let miette_src = NamedSource::new("compute.rs", HIGHLIGHT_SOURCE.to_owned());
  let miette_diag = BenchMietteDiag {
    code: "E0308",
    message: msg,
    help: None,
    source: &miette_src,
    labels: vec![(HIGHLIGHT_SPAN.clone(), "expected `usize`")],
    related: Vec::new(),
  };
  let miette_handler = GraphicalReportHandler::new_themed(GraphicalTheme::unicode())
    .with_width(140)
    .with_context_lines(0)
    .with_syntax_highlighting(SimpleMietteHighlighter);
  group.bench_function("miette", |b| {
    let mut out = String::with_capacity(512);
    b.iter(|| {
      out.clear();
      miette_handler
        .render_report(&mut out, black_box(&miette_diag))
        .unwrap();
      black_box(out.len())
    });
  });

  group.finish();
}

criterion_group!(
  benches,
  bench_one_error,
  bench_thousand_in_file,
  bench_long_line,
  bench_notes_suggestion_related,
  bench_highlighted_row,
);
criterion_main!(benches);
