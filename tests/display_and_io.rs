//! Tests for `Display` wrappers (`Rendered`), `std::io::Write` adapters (`render_io*`), and
//! `alloc`-tier availability of `LineIndexBuf`.

#[cfg(any(feature = "std", feature = "alloc"))]
#[test]
fn line_index_buf_works_under_alloc_or_std() {
  use painty::{LineIndexBuf, Source};

  let text = "first\nsecond\r\nthird\rfourth";
  let buf = LineIndexBuf::build(text).expect("builds");
  let indexed = Source::with_index(text, buf.as_index());
  let unindexed = Source::new(text);
  assert_eq!(indexed.line_count(), unindexed.line_count());
  for n in 1..=unindexed.line_count() {
    assert_eq!(indexed.line(n), unindexed.line(n));
  }
}

#[cfg(feature = "terminal")]
mod terminal_doors {
  use painty::{
    Diagnostic, Input, Label, Location, Severity, Source, Span, Theme,
    terminal::{ColorCapability, Terminal},
  };

  #[test]
  fn terminal_display_matches_render_across_styles() {
    let text = "fn demo() {\n  let x = 1;\n}\n";
    let message = "type mismatch";
    let labels = [Label::new(Location::new(0, Span::new(14, 19)), "here")];
    let diagnostic = Diagnostic::new(
      "test::display",
      Severity::Error,
      &message,
      Location::new(0, Span::new(22, 23)),
    )
    .with_primary_label("expected `&str`")
    .with_labels(&labels)
    .with_help("quote the literal");
    let inputs = [Input::new(Source::new(text)).with_origin("demo.rs")];

    let base = Terminal::with_palette(Theme::new()).with_capability(ColorCapability::TrueColor);
    for terminal in [
      base.like_rustc(),
      base.like_miette(),
      base.like_ariadne(),
      base.like_codespan(),
    ] {
      let mut expected = String::new();
      terminal
        .render(&diagnostic, &inputs, &mut expected)
        .expect("render");
      let rendered = terminal.display(&diagnostic, &inputs);
      // Copy & Debug work on `Rendered`.
      let copy = rendered;
      assert!(!format!("{copy:?}").is_empty());
      assert_eq!(format!("{rendered}"), expected);
      assert_eq!(format!("{copy}"), expected);

      #[cfg(feature = "svg")]
      {
        let mut expected_svg = String::new();
        terminal
          .render_svg(&diagnostic, &inputs, &mut expected_svg)
          .expect("render_svg");
        let svg_rendered = terminal.display_svg(&diagnostic, &inputs);
        assert_eq!(format!("{svg_rendered}"), expected_svg);
      }
    }
  }

  #[cfg(feature = "std")]
  mod io_tests {
    use core::fmt;
    use std::io;

    use painty::{
      Diagnostic, Input, Location, Severity, Source, Span, Theme,
      terminal::{ColorCapability, Scratch, Terminal},
    };

    struct BrokenDisplay;
    impl fmt::Display for BrokenDisplay {
      fn fmt(&self, _f: &mut fmt::Formatter<'_>) -> fmt::Result {
        Err(fmt::Error)
      }
    }

    #[cfg(feature = "svg")]
    struct DeafOversizedDisplay {
      chunk: &'static str,
      target: usize,
    }

    #[cfg(feature = "svg")]
    impl fmt::Display for DeafOversizedDisplay {
      fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut written = 0;
        while written < self.target {
          let _ = f.write_str(self.chunk);
          written += self.chunk.len();
        }
        Ok(())
      }
    }

    struct FailingWriter {
      limit: usize,
      written: Vec<u8>,
      kind: io::ErrorKind,
      message: &'static str,
    }

    impl FailingWriter {
      fn new(limit: usize, kind: io::ErrorKind, message: &'static str) -> Self {
        Self {
          limit,
          written: Vec::new(),
          kind,
          message,
        }
      }
    }

    impl io::Write for FailingWriter {
      fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.written.len() + buf.len() > self.limit {
          return Err(io::Error::new(self.kind, self.message));
        }
        self.written.extend_from_slice(buf);
        Ok(buf.len())
      }

      fn flush(&mut self) -> io::Result<()> {
        Ok(())
      }
    }

    #[test]
    fn terminal_render_io_matches_render_and_preserves_exact_io_error() {
      let text = "let x = 1;\n";
      let message = "bad value";
      let diagnostic = Diagnostic::new(
        "test::io",
        Severity::Error,
        &message,
        Location::new(0, Span::new(8, 9)),
      )
      .with_primary_label("here");
      let inputs = [Input::new(Source::new(text)).with_origin("io.rs")];
      let terminal =
        Terminal::with_palette(Theme::new()).with_capability(ColorCapability::TrueColor);

      let mut expected = String::new();
      terminal
        .render(&diagnostic, &inputs, &mut expected)
        .expect("render");

      let mut out = Vec::new();
      terminal
        .render_io(&diagnostic, &inputs, &mut out)
        .expect("render_io");
      assert_eq!(out, expected.as_bytes());

      let mut scratch = Scratch::new();
      let mut out_with = Vec::new();
      terminal
        .render_io_with(&mut scratch, &diagnostic, &inputs, &mut out_with)
        .expect("render_io_with");
      assert_eq!(out_with, expected.as_bytes());

      // Preserves exact `io::ErrorKind` and custom error message from `out`.
      for (limit, kind, msg) in [
        (0, io::ErrorKind::BrokenPipe, "pipe closed"),
        (12, io::ErrorKind::PermissionDenied, "denied mid-stream"),
      ] {
        let mut sink = FailingWriter::new(limit, kind, msg);
        let err = terminal
          .render_io(&diagnostic, &inputs, &mut sink)
          .expect_err("must propagate io::Error");
        assert_eq!(err.kind(), kind);
        assert_eq!(err.to_string(), msg);

        let mut sink2 = FailingWriter::new(limit, kind, msg);
        let err2 = terminal
          .render_io_with(&mut scratch, &diagnostic, &inputs, &mut sink2)
          .expect_err("must propagate io::Error");
        assert_eq!(err2.kind(), kind);
        assert_eq!(err2.to_string(), msg);
      }

      // A failing caller `Display` maps to `ErrorKind::Other`, not `OutOfMemory`.
      let bad = Diagnostic::new(
        "test::io_bad_display",
        Severity::Error,
        &BrokenDisplay,
        Location::new(0, Span::new(8, 9)),
      );
      let mut out_bad = Vec::new();
      let err = terminal
        .render_io(&bad, &inputs, &mut out_bad)
        .expect_err("failing Display must error");
      assert_eq!(err.kind(), io::ErrorKind::Other);

      let mut out_bad_with = Vec::new();
      let err_with = terminal
        .render_io_with(&mut scratch, &bad, &inputs, &mut out_bad_with)
        .expect_err("failing Display must error");
      assert_eq!(err_with.kind(), io::ErrorKind::Other);
    }

    #[cfg(feature = "svg")]
    #[test]
    fn terminal_render_svg_io_matches_render_svg_and_maps_errors() {
      let text = "let x = 1;\n";
      let message = "svg io";
      let diagnostic = Diagnostic::new(
        "test::svg_io",
        Severity::Error,
        &message,
        Location::new(0, Span::new(4, 5)),
      )
      .with_primary_label("here");
      let inputs = [Input::new(Source::new(text)).with_origin("svg.rs")];
      let terminal = Terminal::plain();

      let mut expected = String::new();
      terminal
        .render_svg(&diagnostic, &inputs, &mut expected)
        .expect("render_svg");

      let mut out = Vec::new();
      terminal
        .render_svg_io(&diagnostic, &inputs, &mut out)
        .expect("render_svg_io");
      assert_eq!(out, expected.as_bytes());

      let mut scratch = Scratch::new();
      let mut out_with = Vec::new();
      terminal
        .render_svg_io_with(&mut scratch, &diagnostic, &inputs, &mut out_with)
        .expect("render_svg_io_with");
      assert_eq!(out_with, expected.as_bytes());

      // Exact I/O error preserved.
      let mut sink = FailingWriter::new(10, io::ErrorKind::BrokenPipe, "svg pipe closed");
      let err = terminal
        .render_svg_io(&diagnostic, &inputs, &mut sink)
        .expect_err("must propagate io::Error");
      assert_eq!(err.kind(), io::ErrorKind::BrokenPipe);
      assert_eq!(err.to_string(), "svg pipe closed");

      // A failing caller `Display` maps to `ErrorKind::Other` with 0 bytes written.
      let bad = Diagnostic::new(
        "test::svg_bad_display",
        Severity::Error,
        &BrokenDisplay,
        Location::new(0, Span::new(0, 3)),
      );
      let mut bad_out = Vec::new();
      let err = terminal
        .render_svg_io(&bad, &inputs, &mut bad_out)
        .expect_err("failing Display must fail");
      assert_eq!(err.kind(), io::ErrorKind::Other);
      assert!(bad_out.is_empty());

      let mut bad_out_with = Vec::new();
      let err_with = terminal
        .render_svg_io_with(&mut scratch, &bad, &inputs, &mut bad_out_with)
        .expect_err("failing Display must fail");
      assert_eq!(err_with.kind(), io::ErrorKind::Other);
      assert!(bad_out_with.is_empty());

      // Message over `max_svg_message_bytes` maps to `InvalidInput` with 0 bytes written.
      let ceiling = usize::try_from(Terminal::<Theme>::max_svg_message_bytes()).unwrap();
      let huge = "x".repeat(ceiling + 1);
      let huge_diag = Diagnostic::new(
        "test::svg_too_large",
        Severity::Error,
        &huge,
        Location::new(0, Span::new(0, 3)),
      );
      let mut untouched = Vec::new();
      let err = terminal
        .render_svg_io(&huge_diag, &inputs, &mut untouched)
        .expect_err("oversized SVG message must fail");
      assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
      assert!(untouched.is_empty());

      let mut untouched_with = Vec::new();
      let err_with = terminal
        .render_svg_io_with(&mut scratch, &huge_diag, &inputs, &mut untouched_with)
        .expect_err("oversized SVG message must fail");
      assert_eq!(err_with.kind(), io::ErrorKind::InvalidInput);
      assert!(untouched_with.is_empty());

      // Even a `Display` that ignores write errors and returns `Ok(())` still maps to
      // `InvalidInput` with 0 bytes written.
      let deaf = DeafOversizedDisplay {
        chunk: "xxxxxxxxxxxxxxxx",
        target: ceiling + 16,
      };
      let deaf_diag = Diagnostic::new(
        "test::svg_deaf_too_large",
        Severity::Error,
        &deaf,
        Location::new(0, Span::new(0, 3)),
      );
      let mut deaf_out = Vec::new();
      let err = terminal
        .render_svg_io_with(&mut scratch, &deaf_diag, &inputs, &mut deaf_out)
        .expect_err("deaf oversized Display must fail");
      assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
      assert!(deaf_out.is_empty());
    }
  }
}

#[cfg(feature = "html")]
mod html_doors {
  use painty::{Diagnostic, Input, Location, Severity, Source, Span, html::Html};

  #[test]
  fn html_display_matches_render() {
    let text = "type T {\n  x: Int\n}\n";
    let message = "duplicate field";
    let diagnostic = Diagnostic::new(
      "test::html_display",
      Severity::Error,
      &message,
      Location::new(0, Span::new(11, 12)),
    )
    .with_primary_label("here");
    let inputs = [Input::new(Source::new(text)).with_origin("schema.graphql")];
    let html = Html::new().with_context_lines(1, 1);

    let mut expected = String::new();
    html
      .render(&diagnostic, &inputs, &mut expected)
      .expect("render");
    let rendered = html.display(&diagnostic, &inputs);
    let copy = rendered;
    assert!(!format!("{copy:?}").is_empty());
    assert_eq!(format!("{rendered}"), expected);
    assert_eq!(format!("{copy}"), expected);
  }

  #[cfg(feature = "std")]
  #[test]
  fn html_render_io_matches_render_and_preserves_errors() {
    use core::fmt;
    use std::io;

    struct BrokenDisplay;
    impl fmt::Display for BrokenDisplay {
      fn fmt(&self, _f: &mut fmt::Formatter<'_>) -> fmt::Result {
        Err(fmt::Error)
      }
    }

    struct BrokenPipe;
    impl io::Write for BrokenPipe {
      fn write(&mut self, _buf: &[u8]) -> io::Result<usize> {
        Err(io::Error::new(io::ErrorKind::BrokenPipe, "html pipe"))
      }
      fn flush(&mut self) -> io::Result<()> {
        Ok(())
      }
    }

    let text = "let x = 1;\n";
    let message = "ok";
    let diagnostic = Diagnostic::new(
      "test::html_io",
      Severity::Error,
      &message,
      Location::new(0, Span::new(4, 5)),
    );
    let inputs = [Input::new(Source::new(text))];
    let html = Html::new();

    let mut expected = String::new();
    html
      .render(&diagnostic, &inputs, &mut expected)
      .expect("render");
    let mut out = Vec::new();
    html
      .render_io(&diagnostic, &inputs, &mut out)
      .expect("render_io");
    assert_eq!(out, expected.as_bytes());

    let err = html
      .render_io(&diagnostic, &inputs, &mut BrokenPipe)
      .expect_err("must preserve io::Error");
    assert_eq!(err.kind(), io::ErrorKind::BrokenPipe);
    assert_eq!(err.to_string(), "html pipe");

    let bad = Diagnostic::new(
      "test::html_fmt_err",
      Severity::Error,
      &BrokenDisplay,
      Location::new(0, Span::new(0, 1)),
    );
    let mut sink = Vec::new();
    let err = html
      .render_io(&bad, &inputs, &mut sink)
      .expect_err("failing Display must error");
    assert_eq!(err.kind(), io::ErrorKind::Other);
  }
}
