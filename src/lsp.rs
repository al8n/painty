//! Language Server Protocol (`Diagnostic` and `CodeAction[]`) JSON writer.
//!
//! Streams compact, allocation-free JSON into any [`fmt::Write`] (or [`std::io::Write`] with
//! `std`), honoring the caller's negotiated [`PositionEncoding`].

use core::fmt;

use crate::{
  Applicability, Diagnostic, Input, NoteKind, Severity, Source, Span,
  json::{self, JsonStringWriter},
  link, related, suggest,
};

/// Maximum value representable by LSP's `uinteger` (`2^31 - 1`).
const MAX_UINTEGER: u64 = 2_147_483_647;

/// How LSP counts character offsets within a line (`PositionEncodingKind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum PositionEncoding {
  /// UTF-16 code units (LSP's default).
  #[default]
  Utf16,
  /// UTF-8 bytes.
  Utf8,
  /// Unicode scalar values (characters).
  Utf32,
}

/// Writes diagnostics as LSP `Diagnostic` JSON objects and suggestions as `CodeAction[]` JSON
/// arrays.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Lsp<'a> {
  encoding: PositionEncoding,
  source: Option<&'a str>,
}

impl<'a> Lsp<'a> {
  /// Creates an LSP writer using [`PositionEncoding::Utf16`] and no `source` tool name.
  #[inline]
  #[must_use]
  pub const fn new() -> Self {
    Self {
      encoding: PositionEncoding::Utf16,
      source: None,
    }
  }

  /// Sets the character offset encoding used for LSP `Position.character`.
  #[inline]
  #[must_use]
  pub const fn with_encoding(mut self, encoding: PositionEncoding) -> Self {
    self.encoding = encoding;
    self
  }

  /// Sets LSP's `Diagnostic.source` (the name of the producing tool).
  #[inline]
  #[must_use]
  pub const fn with_source(mut self, source: &'a str) -> Self {
    self.source = Some(source);
    self
  }

  /// Writes `diagnostic` as one compact LSP `Diagnostic` JSON object.
  pub fn write_diagnostic<W: fmt::Write>(
    &self,
    diagnostic: &Diagnostic<'_>,
    inputs: &[Input<'_>],
    out: &mut W,
  ) -> fmt::Result {
    out.write_str("{\"range\":")?;
    write_location_range(diagnostic.primary(), inputs, self.encoding, out)?;

    out.write_str(",\"severity\":")?;
    write!(out, "{}", severity_number(diagnostic.severity()))?;

    if !diagnostic.code().is_empty() {
      out.write_str(",\"code\":")?;
      json::write_str(out, diagnostic.code())?;
    }

    if let Some(url) = diagnostic.url().filter(|u| link::is_allowed(u)) {
      out.write_str(",\"codeDescription\":{\"href\":")?;
      json::write_str(out, url)?;
      out.write_char('}')?;
    }

    if let Some(source) = self.source {
      out.write_str(",\"source\":")?;
      json::write_str(out, source)?;
    }

    out.write_str(",\"message\":\"")?;
    {
      let mut msg = JsonMessageWriter::new(out);
      write_diagnostic_message(diagnostic, &mut msg)?;

      // Fold any label or related diagnostic that lacks a URI into `message` so nothing is lost
      // and each diagnostic's `Display` message is formatted once.
      for label in diagnostic.labels() {
        if input_with_origin(label.location(), inputs).is_none() {
          msg.write_line(label.text())?;
        }
      }
      related::walk(
        diagnostic,
        Diagnostic::max_related_depth(),
        |event| match event {
          related::Event::Enter(current, depth) if depth > 0 => {
            if input_with_origin(current.primary(), inputs).is_none() {
              msg.begin_line()?;
              write_diagnostic_message(current, &mut msg)?;
            }
            for label in current.labels() {
              if input_with_origin(label.location(), inputs).is_none() {
                msg.write_line(label.text())?;
              }
            }
            Ok(())
          }
          related::Event::Enter(_, _) | related::Event::Omitted(..) | related::Event::Leave => {
            Ok(())
          }
        },
      )?;
    }
    out.write_char('"')?;

    match (diagnostic.is_unnecessary(), diagnostic.is_deprecated()) {
      (true, true) => out.write_str(",\"tags\":[1,2]")?,
      (true, false) => out.write_str(",\"tags\":[1]")?,
      (false, true) => out.write_str(",\"tags\":[2]")?,
      (false, false) => {}
    }

    let mut wrote_related = false;
    let mut open_related = |out: &mut W| -> fmt::Result {
      if !wrote_related {
        wrote_related = true;
        out.write_str(",\"relatedInformation\":[")
      } else {
        out.write_char(',')
      }
    };

    for label in diagnostic.labels() {
      if let Some((input, uri)) = input_with_origin(label.location(), inputs) {
        open_related(out)?;
        out.write_str("{\"location\":{\"uri\":")?;
        json::write_str(out, uri)?;
        out.write_str(",\"range\":")?;
        write_span_or_entire(input.source(), label.location().span(), self.encoding, out)?;
        out.write_str("},\"message\":")?;
        json::write_str(out, label.text())?;
        out.write_char('}')?;
      }
    }

    related::walk(
      diagnostic,
      Diagnostic::max_related_depth(),
      |event| match event {
        related::Event::Enter(current, depth) if depth > 0 => {
          if let Some((input, uri)) = input_with_origin(current.primary(), inputs) {
            open_related(out)?;
            out.write_str("{\"location\":{\"uri\":")?;
            json::write_str(out, uri)?;
            out.write_str(",\"range\":")?;
            write_span_or_entire(input.source(), current.primary().span(), self.encoding, out)?;
            out.write_str("},\"message\":\"")?;
            {
              let mut msg = JsonMessageWriter::new(out);
              write_diagnostic_message(current, &mut msg)?;
            }
            out.write_str("\"}")?;
          }
          for label in current.labels() {
            if let Some((input, uri)) = input_with_origin(label.location(), inputs) {
              open_related(out)?;
              out.write_str("{\"location\":{\"uri\":")?;
              json::write_str(out, uri)?;
              out.write_str(",\"range\":")?;
              write_span_or_entire(input.source(), label.location().span(), self.encoding, out)?;
              out.write_str("},\"message\":")?;
              json::write_str(out, label.text())?;
              out.write_char('}')?;
            }
          }
          Ok(())
        }
        related::Event::Enter(_, _) | related::Event::Omitted(..) | related::Event::Leave => Ok(()),
      },
    )?;

    if wrote_related {
      out.write_char(']')?;
    }

    out.write_char('}')
  }

  /// Writes `diagnostic` as an LSP `Diagnostic` JSON object into a [`std::io::Write`].
  #[cfg(feature = "std")]
  #[cfg_attr(docsrs, doc(cfg(all(feature = "lsp", feature = "std"))))]
  pub fn write_diagnostic_io(
    &self,
    diagnostic: &Diagnostic<'_>,
    inputs: &[Input<'_>],
    out: &mut impl std::io::Write,
  ) -> std::io::Result<()> {
    let mut writer = crate::io::IoWriter::new(out);
    let result = self
      .write_diagnostic(diagnostic, inputs, &mut writer)
      .map_err(|_| std::io::ErrorKind::Other);
    writer.finish(result)
  }

  /// Writes a JSON array of LSP `CodeAction` objects for every writable suggestion attached to
  /// `diagnostic` and its related diagnostics.
  pub fn write_code_actions(
    &self,
    diagnostic: &Diagnostic<'_>,
    inputs: &[Input<'_>],
    out: &mut impl fmt::Write,
  ) -> fmt::Result {
    out.write_char('[')?;
    let mut first_action = true;

    related::walk(
      diagnostic,
      Diagnostic::max_related_depth(),
      |event| match event {
        related::Event::Enter(current, _) => {
          for suggestion in current.suggestions() {
            let edits = suggestion.edits();
            if !suggest::is_writable(edits, inputs)
              || !edits_within_uinteger(edits, inputs, self.encoding)
            {
              continue;
            }
            if !first_action {
              out.write_char(',')?;
            }
            first_action = false;

            out.write_str("{\"title\":")?;
            json::write_str(out, suggestion.message())?;
            out.write_str(",\"kind\":\"quickfix\"")?;
            if suggestion.applicability() == Applicability::MachineApplicable {
              out.write_str(",\"isPreferred\":true")?;
            }
            out.write_str(",\"edit\":{\"changes\":{")?;

            let mut first_input = true;
            let mut after_input = None;
            while let Some((first_idx, source_idx)) = suggest::next_input(edits, after_input) {
              after_input = Some(first_idx);
              let input = inputs[source_idx];
              let uri = input
                .origin()
                .expect("`is_writable` verified every touched input has an origin");
              if !first_input {
                out.write_char(',')?;
              }
              first_input = false;

              json::write_str(out, uri)?;
              out.write_str(":[")?;

              let mut first_edit = true;
              let mut cursor = None;
              while let Some(edit_idx) = suggest::next_edit_in(edits, source_idx, cursor) {
                cursor = Some(edit_idx);
                let edit = edits[edit_idx];
                if !first_edit {
                  out.write_char(',')?;
                }
                first_edit = false;

                out.write_str("{\"range\":")?;
                write_span_range(input.source(), edit.span(), self.encoding, out)?;
                out.write_str(",\"newText\":")?;
                json::write_str(out, edit.replacement())?;
                out.write_char('}')?;
              }

              out.write_char(']')?;
            }

            out.write_str("}}}")?;
          }
          Ok(())
        }
        related::Event::Omitted(..) | related::Event::Leave => Ok(()),
      },
    )?;

    out.write_char(']')
  }

  /// Writes the LSP `CodeAction[]` JSON array into a [`std::io::Write`].
  #[cfg(feature = "std")]
  #[cfg_attr(docsrs, doc(cfg(all(feature = "lsp", feature = "std"))))]
  pub fn write_code_actions_io(
    &self,
    diagnostic: &Diagnostic<'_>,
    inputs: &[Input<'_>],
    out: &mut impl std::io::Write,
  ) -> std::io::Result<()> {
    let mut writer = crate::io::IoWriter::new(out);
    let result = self
      .write_code_actions(diagnostic, inputs, &mut writer)
      .map_err(|_| std::io::ErrorKind::Other);
    writer.finish(result)
  }
}

/// Maps [`Severity`] to LSP's `DiagnosticSeverity` (`Error = 1`, `Warning = 2`, `Information = 3`).
const fn severity_number(severity: Severity) -> u8 {
  match severity {
    Severity::Error => 1,
    Severity::Warning => 2,
    Severity::Advice => 3,
  }
}

/// Resolves a location's source into `(Input, uri)` only when the input exists and carries an
/// origin.
fn input_with_origin<'a>(
  location: crate::Location,
  inputs: &[Input<'a>],
) -> Option<(Input<'a>, &'a str)> {
  let idx = usize::try_from(location.source()).ok()?;
  let input = *inputs.get(idx)?;
  let origin = input.origin()?;
  Some((input, origin))
}

/// Computes the unclamped 0-based LSP `(line, character)` at byte `offset` in `source`.
fn lsp_position_raw(source: Source<'_>, offset: usize, encoding: PositionEncoding) -> (u64, u64) {
  let at = source.position(offset);
  let line = source.line_at(offset);
  let byte_in_line = at.offset() - line.span().start();
  let prefix = &line.text()[..byte_in_line];

  let character = match encoding {
    PositionEncoding::Utf16 => u64::try_from(prefix.encode_utf16().count()).unwrap_or(u64::MAX),
    PositionEncoding::Utf8 => u64::try_from(byte_in_line).unwrap_or(u64::MAX),
    PositionEncoding::Utf32 => at.column() - 1,
  };

  (at.line() - 1, character)
}

/// Computes a clamped 0-based LSP `(line, character)` at byte `offset` in `source`.
fn lsp_position(source: Source<'_>, offset: usize, encoding: PositionEncoding) -> (u64, u64) {
  let (line, character) = lsp_position_raw(source, offset, encoding);
  clamp_position(line, character)
}

/// Returns whether a 0-based `(line, character)` pair fits inside LSP's `uinteger` without
/// clamping.
#[inline]
const fn position_fits_uinteger(line: u64, character: u64) -> bool {
  line <= MAX_UINTEGER && character <= MAX_UINTEGER
}

/// Returns whether every edit endpoint in `edits` fits inside LSP's `uinteger` without clamping.
///
/// Display ranges in `Diagnostic` may safely clamp past `2^31 - 1`, whereas a clamped `TextEdit`
/// range would silently alter which bytes the client replaces.
fn edits_within_uinteger(
  edits: &[crate::Edit<'_>],
  inputs: &[Input<'_>],
  encoding: PositionEncoding,
) -> bool {
  edits.iter().all(|edit| {
    let Ok(idx) = usize::try_from(edit.source()) else {
      return false;
    };
    let Some(input) = inputs.get(idx) else {
      return false;
    };
    let span = edit.span();
    let (sl, sc) = lsp_position_raw(input.source(), span.start(), encoding);
    let (el, ec) = lsp_position_raw(input.source(), span.end(), encoding);
    position_fits_uinteger(sl, sc) && position_fits_uinteger(el, ec)
  })
}

/// Clamps an LSP `(line, character)` pair to `0..=MAX_UINTEGER`.
///
/// A position past the last representable line clamps both coordinates to `(MAX_UINTEGER,
/// MAX_UINTEGER)` so an end position never sorts before a start position on line `MAX_UINTEGER`.
#[inline]
const fn clamp_position(line: u64, character: u64) -> (u64, u64) {
  if line > MAX_UINTEGER {
    (MAX_UINTEGER, MAX_UINTEGER)
  } else if character > MAX_UINTEGER {
    (line, MAX_UINTEGER)
  } else {
    (line, character)
  }
}

fn write_location_range(
  location: crate::Location,
  inputs: &[Input<'_>],
  encoding: PositionEncoding,
  out: &mut (impl fmt::Write + ?Sized),
) -> fmt::Result {
  let input = usize::try_from(location.source())
    .ok()
    .and_then(|idx| inputs.get(idx).copied());
  match input {
    Some(inp) => write_span_or_entire(inp.source(), location.span(), encoding, out),
    None => write_range_coords((0, 0), (0, 0), out),
  }
}

fn write_span_or_entire(
  source: Source<'_>,
  span: Option<Span>,
  encoding: PositionEncoding,
  out: &mut (impl fmt::Write + ?Sized),
) -> fmt::Result {
  match span {
    Some(span) => write_span_range(source, span, encoding, out),
    None => {
      let end = lsp_position(source, source.len(), encoding);
      write_range_coords((0, 0), end, out)
    }
  }
}

fn write_span_range(
  source: Source<'_>,
  span: Span,
  encoding: PositionEncoding,
  out: &mut (impl fmt::Write + ?Sized),
) -> fmt::Result {
  let clamped = source.resolve(span).span();
  let start = lsp_position(source, clamped.start(), encoding);
  let end = lsp_position(source, clamped.end(), encoding);
  write_range_coords(start, end, out)
}

fn write_range_coords(
  (sl, sc): (u64, u64),
  (el, ec): (u64, u64),
  out: &mut (impl fmt::Write + ?Sized),
) -> fmt::Result {
  write!(
    out,
    "{{\"start\":{{\"line\":{sl},\"character\":{sc}}},\"end\":{{\"line\":{el},\"character\":{ec}}}}}"
  )
}

/// Streams `M` (message, primary label, notes, suggestions) joined with `\n` into a JSON string
/// writer.
fn write_diagnostic_message(
  diagnostic: &Diagnostic<'_>,
  msg: &mut JsonMessageWriter<'_, impl fmt::Write + ?Sized>,
) -> fmt::Result {
  msg.write_display(diagnostic.message())?;
  if let Some(primary_label) = diagnostic.primary_label() {
    msg.write_line(primary_label)?;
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
  Ok(())
}

/// Streaming JSON-escaped multi-line message builder that tracks whether any bytes were emitted.
struct JsonMessageWriter<'a, W: ?Sized> {
  out: &'a mut W,
  wrote_any: bool,
}

impl<'a, W: fmt::Write + ?Sized> JsonMessageWriter<'a, W> {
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
      self.out.write_str("\\n")?;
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

impl<W: fmt::Write + ?Sized> fmt::Write for JsonMessageWriter<'_, W> {
  fn write_str(&mut self, text: &str) -> fmt::Result {
    if text.is_empty() {
      return Ok(());
    }
    self.wrote_any = true;
    fmt::Write::write_str(&mut JsonStringWriter::new(self.out), text)
  }
}

#[cfg(test)]
mod tests {
  use super::{MAX_UINTEGER, clamp_position, position_fits_uinteger};

  #[test]
  fn positions_above_lsp_uinteger_clamp_to_max() {
    assert_eq!(
      clamp_position(MAX_UINTEGER, MAX_UINTEGER),
      (2_147_483_647, 2_147_483_647)
    );
    assert_eq!(clamp_position(MAX_UINTEGER, 42), (2_147_483_647, 42));
    assert_eq!(clamp_position(10, MAX_UINTEGER + 1), (10, 2_147_483_647));
    assert_eq!(
      clamp_position(MAX_UINTEGER + 1, 0),
      (2_147_483_647, 2_147_483_647)
    );
    assert_eq!(
      clamp_position(MAX_UINTEGER + 1, u64::MAX),
      (2_147_483_647, 2_147_483_647)
    );
  }

  #[test]
  fn edit_position_predicate_rejects_coordinates_past_lsp_uinteger() {
    assert!(position_fits_uinteger(0, 0));
    assert!(position_fits_uinteger(MAX_UINTEGER, MAX_UINTEGER));
    assert!(!position_fits_uinteger(MAX_UINTEGER + 1, 0));
    assert!(!position_fits_uinteger(0, MAX_UINTEGER + 1));
    assert!(!position_fits_uinteger(u64::MAX, u64::MAX));
  }
}
