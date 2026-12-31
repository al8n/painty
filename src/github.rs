//! GitHub Actions workflow commands (`::error`, `::warning`, `::notice`).
//!
//! Streams one workflow command line per diagnostic (and per related diagnostic up to
//! [`Diagnostic::max_related_depth`] / [`Diagnostic::max_related`]) without heap allocation.

use core::fmt;

use crate::{Diagnostic, Input, NoteKind, Severity, control::control_picture, related};

/// Maximum integer accepted by the GitHub Actions runner's `int.TryParse` (`i32::MAX`).
const MAX_RUNNER_INT: u64 = 2_147_483_647;

/// Writes diagnostics as GitHub Actions workflow commands.
///
/// Each diagnostic and each related diagnostic produces one line ending in `\n`. Properties and
/// message bodies are escaped for the runner command parser, and control characters other than CR
/// and LF are replaced with visible Control Pictures so untrusted text cannot inject a second
/// command or terminal escape sequence.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Github;

impl Github {
  /// Creates a GitHub workflow command writer.
  #[inline]
  #[must_use]
  pub const fn new() -> Self {
    Self
  }

  /// Writes `diagnostic` and its related diagnostics into `out`, one workflow command per line.
  pub fn write(
    &self,
    diagnostic: &Diagnostic<'_>,
    inputs: &[Input<'_>],
    out: &mut impl fmt::Write,
  ) -> fmt::Result {
    related::walk(
      diagnostic,
      Diagnostic::max_related_depth(),
      |event| match event {
        related::Event::Enter(current, ..) => write_one(current, inputs, out),
        related::Event::Omitted(..) | related::Event::Leave => Ok(()),
      },
    )
  }

  /// Writes `diagnostic` and its related diagnostics into a [`std::io::Write`].
  ///
  /// Preserves the exact [`std::io::Error`] returned by `out`. If formatting fails without an I/O
  /// error from `out`, returns an error with [`std::io::ErrorKind::Other`].
  #[cfg(feature = "std")]
  #[cfg_attr(docsrs, doc(cfg(all(feature = "github", feature = "std"))))]
  pub fn write_io(
    &self,
    diagnostic: &Diagnostic<'_>,
    inputs: &[Input<'_>],
    out: &mut impl std::io::Write,
  ) -> std::io::Result<()> {
    let mut writer = crate::io::IoWriter::new(out);
    let result = self
      .write(diagnostic, inputs, &mut writer)
      .map_err(|_| std::io::ErrorKind::Other);
    writer.finish(result)
  }
}

/// Maps a [`Severity`] to its GitHub Actions workflow command word.
const fn command_word(severity: Severity) -> &'static str {
  match severity {
    Severity::Error => "error",
    Severity::Warning => "warning",
    Severity::Advice => "notice",
  }
}

/// Position coordinates extracted for GitHub workflow command properties.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PositionProps {
  None,
  SingleLine {
    line: u64,
    col: u64,
    end_col: Option<u64>,
  },
  MultiLine {
    line: u64,
    end_line: u64,
  },
}

/// Writes one diagnostic as a single GitHub Actions workflow command line ending in `\n`.
fn write_one(
  diagnostic: &Diagnostic<'_>,
  inputs: &[Input<'_>],
  out: &mut (impl fmt::Write + ?Sized),
) -> fmt::Result {
  out.write_str("::")?;
  out.write_str(command_word(diagnostic.severity()))?;

  let primary = diagnostic.primary();
  let input = usize::try_from(primary.source())
    .ok()
    .and_then(|idx| inputs.get(idx).copied());
  let origin = input.and_then(|inp| inp.origin());
  let pos_props = match (input, primary.span()) {
    (Some(inp), Some(span)) => {
      let region = inp.source().resolve(span);
      if region.is_multiline() {
        let start_line = region.start().line();
        let end_line = start_line + region.line_count() - 1;
        PositionProps::MultiLine {
          line: start_line,
          end_line,
        }
      } else {
        let start = region.start();
        let end_col = if region.span().is_empty() {
          None
        } else {
          region
            .lines()
            .next()
            .map(|rl| rl.columns().end)
            .filter(|&end| end > start.column())
        };
        PositionProps::SingleLine {
          line: start.line(),
          col: start.column(),
          end_col,
        }
      }
    }
    _ => PositionProps::None,
  };

  let title = (!diagnostic.code().is_empty()).then_some(diagnostic.code());
  write_properties(out, origin, pos_props, title)?;
  out.write_str("::")?;

  let mut msg = MessageWriter::new(out);
  msg.write_display(diagnostic.message())?;

  if let Some(primary_label) = diagnostic.primary_label() {
    msg.write_line(primary_label)?;
  }

  for label in diagnostic.labels() {
    let loc = label.location();
    let label_input = usize::try_from(loc.source())
      .ok()
      .and_then(|idx| inputs.get(idx).copied());
    let label_origin = label_input.and_then(|inp| inp.origin());
    let label_pos = match (label_input, loc.span()) {
      (Some(inp), Some(span)) => Some(inp.source().resolve(span).start()),
      _ => None,
    };
    msg.begin_line()?;
    match (label_origin, label_pos) {
      (Some(orig), Some(at)) => {
        msg.write_str(orig)?;
        fmt::Write::write_fmt(&mut msg, format_args!(":{}:{}: ", at.line(), at.column()))?;
      }
      (Some(orig), None) => {
        msg.write_str(orig)?;
        msg.write_str(": ")?;
      }
      (None, Some(at)) => {
        fmt::Write::write_fmt(&mut msg, format_args!("{}:{}: ", at.line(), at.column()))?;
      }
      (None, None) => {}
    }
    msg.write_str(label.text())?;
  }

  for note in diagnostic.notes() {
    msg.begin_line()?;
    match note.kind() {
      NoteKind::Help => msg.write_str("help: ")?,
      NoteKind::Note => msg.write_str("note: ")?,
    }
    msg.write_str(note.text())?;
  }

  for suggestion in diagnostic.suggestions() {
    msg.begin_line()?;
    msg.write_str("help: ")?;
    msg.write_str(suggestion.message())?;
  }

  if let Some(url) = diagnostic.url() {
    msg.write_line(url)?;
  }

  out.write_char('\n')
}

/// Writes the optional space-introduced comma-separated command properties in GitHub's order.
fn write_properties<W: fmt::Write + ?Sized>(
  out: &mut W,
  file: Option<&str>,
  position: PositionProps,
  title: Option<&str>,
) -> fmt::Result {
  let mut first = true;
  let mut sep = |out: &mut W| -> fmt::Result {
    if first {
      first = false;
      out.write_char(' ')
    } else {
      out.write_char(',')
    }
  };

  if let Some(origin) = file {
    sep(out)?;
    out.write_str("file=")?;
    write_escaped_property(out, origin)?;
  }

  match position {
    PositionProps::None => {}
    PositionProps::SingleLine { line, col, end_col } => {
      if line <= MAX_RUNNER_INT {
        sep(out)?;
        write!(out, "line={line}")?;
        if col <= MAX_RUNNER_INT {
          sep(out)?;
          write!(out, "col={col}")?;
          if let Some(end) = end_col
            && end <= MAX_RUNNER_INT
          {
            sep(out)?;
            write!(out, "endColumn={end}")?;
          }
        }
      }
    }
    PositionProps::MultiLine { line, end_line } => {
      if line <= MAX_RUNNER_INT {
        sep(out)?;
        write!(out, "line={line}")?;
        if end_line <= MAX_RUNNER_INT {
          sep(out)?;
          write!(out, "endLine={end_line}")?;
        }
      }
    }
  }

  if let Some(code) = title {
    sep(out)?;
    out.write_str("title=")?;
    write_escaped_property(out, code)?;
  }

  Ok(())
}

/// Writes a GitHub workflow command property value (`%`, CR, LF, `:`, `,`, and control chars).
fn write_escaped_property(out: &mut (impl fmt::Write + ?Sized), text: &str) -> fmt::Result {
  let mut buf = [0u8; 4];
  for ch in text.chars() {
    match ch {
      '%' => out.write_str("%25")?,
      '\r' => out.write_str("%0D")?,
      '\n' => out.write_str("%0A")?,
      ':' => out.write_str("%3A")?,
      ',' => out.write_str("%2C")?,
      _ => {
        if let Some(picture) = control_picture(ch) {
          out.write_str(picture.encode_utf8(&mut buf))?;
        } else {
          out.write_char(ch)?;
        }
      }
    }
  }
  Ok(())
}

/// Writes a GitHub workflow command message body, escaping `%`, CR, LF, and control characters and
/// tracking whether any bytes have been written so lines join cleanly with `%0A`.
struct MessageWriter<'a, W: ?Sized> {
  out: &'a mut W,
  wrote_any: bool,
}

impl<'a, W: fmt::Write + ?Sized> MessageWriter<'a, W> {
  #[inline]
  fn new(out: &'a mut W) -> Self {
    Self {
      out,
      wrote_any: false,
    }
  }

  fn write_display(&mut self, value: &dyn fmt::Display) -> fmt::Result {
    fmt::Write::write_fmt(self, format_args!("{value}"))
  }

  fn begin_line(&mut self) -> fmt::Result {
    if self.wrote_any {
      self.out.write_str("%0A")?;
    }
    self.wrote_any = true;
    Ok(())
  }

  fn write_line(&mut self, text: &str) -> fmt::Result {
    self.begin_line()?;
    self.write_str(text)
  }

  fn write_str(&mut self, text: &str) -> fmt::Result {
    fmt::Write::write_str(self, text)
  }
}

impl<W: fmt::Write + ?Sized> fmt::Write for MessageWriter<'_, W> {
  fn write_str(&mut self, text: &str) -> fmt::Result {
    if text.is_empty() {
      return Ok(());
    }
    self.wrote_any = true;
    let mut buf = [0u8; 4];
    for ch in text.chars() {
      match ch {
        '%' => self.out.write_str("%25")?,
        '\r' => self.out.write_str("%0D")?,
        '\n' => self.out.write_str("%0A")?,
        _ => {
          if let Some(picture) = control_picture(ch) {
            self.out.write_str(picture.encode_utf8(&mut buf))?;
          } else {
            self.out.write_char(ch)?;
          }
        }
      }
    }
    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use std::string::String;

  use super::{MAX_RUNNER_INT, PositionProps, write_properties};

  #[test]
  fn properties_above_runner_int_max_are_omitted_with_dependents() {
    let mut at_max = String::new();
    write_properties(
      &mut at_max,
      Some("a.rs"),
      PositionProps::SingleLine {
        line: MAX_RUNNER_INT,
        col: MAX_RUNNER_INT,
        end_col: Some(MAX_RUNNER_INT),
      },
      Some("E1"),
    )
    .unwrap();
    assert_eq!(
      at_max,
      " file=a.rs,line=2147483647,col=2147483647,endColumn=2147483647,title=E1"
    );

    // Line past MAX_RUNNER_INT drops line, col, and endColumn.
    let mut over_line = String::new();
    write_properties(
      &mut over_line,
      Some("a.rs"),
      PositionProps::SingleLine {
        line: MAX_RUNNER_INT + 1,
        col: 1,
        end_col: Some(5),
      },
      Some("E1"),
    )
    .unwrap();
    assert_eq!(over_line, " file=a.rs,title=E1");

    // Col past MAX_RUNNER_INT keeps line and drops col and endColumn.
    let mut over_col = String::new();
    write_properties(
      &mut over_col,
      Some("a.rs"),
      PositionProps::SingleLine {
        line: 10,
        col: MAX_RUNNER_INT + 1,
        end_col: Some(MAX_RUNNER_INT + 2),
      },
      None,
    )
    .unwrap();
    assert_eq!(over_col, " file=a.rs,line=10");

    // endColumn past MAX_RUNNER_INT keeps line and col and drops endColumn alone.
    let mut over_end_col = String::new();
    write_properties(
      &mut over_end_col,
      None,
      PositionProps::SingleLine {
        line: 10,
        col: 5,
        end_col: Some(MAX_RUNNER_INT + 1),
      },
      None,
    )
    .unwrap();
    assert_eq!(over_end_col, " line=10,col=5");

    // Multi-line: endLine past MAX_RUNNER_INT keeps line and drops endLine.
    let mut over_end_line = String::new();
    write_properties(
      &mut over_end_line,
      Some("a.rs"),
      PositionProps::MultiLine {
        line: 10,
        end_line: MAX_RUNNER_INT + 1,
      },
      None,
    )
    .unwrap();
    assert_eq!(over_end_line, " file=a.rs,line=10");
  }
}
