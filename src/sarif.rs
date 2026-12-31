//! SARIF 2.1.0 streaming JSON writer.
//!
//! Writes single `result` objects or full SARIF 2.1.0 log documents without heap allocation,
//! reporting `columnKind: "unicodeCodePoints"` and `newlineSequences: ["\r\n","\n","\r"]`.

use core::fmt;

use crate::{
  Diagnostic, Input, NoteKind, Severity, Source, Span,
  json::{self, JsonStringWriter},
  related, suggest,
};

/// SARIF 2.1.0 JSON schema URI written in the log head.
const SCHEMA_URI: &str =
  "https://docs.oasis-open.org/sarif/sarif/v2.1.0/errata01/os/schemas/sarif-schema-2.1.0.json";

/// One rule descriptor for SARIF's `tool.driver.rules` array.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Rule<'a> {
  id: &'a str,
  help_uri: Option<&'a str>,
}

impl<'a> Rule<'a> {
  /// Creates a rule descriptor with the given stable `id` and no `helpUri`.
  #[inline]
  #[must_use]
  pub const fn new(id: &'a str) -> Self {
    Self { id, help_uri: None }
  }

  /// Attaches a documentation URI (`helpUri`) to this rule descriptor.
  ///
  /// SARIF expects an absolute URI reference; `painty` writes the string as given.
  #[inline]
  #[must_use]
  pub const fn with_help_uri(mut self, help_uri: &'a str) -> Self {
    self.help_uri = Some(help_uri);
    self
  }

  /// Returns the rule's stable identifier.
  #[inline]
  #[must_use]
  pub const fn id(&self) -> &'a str {
    self.id
  }

  /// Returns the rule's documentation URI, if any.
  #[inline]
  #[must_use]
  pub const fn help_uri(&self) -> Option<&'a str> {
    self.help_uri
  }
}

/// Writes diagnostics as SARIF 2.1.0 results or complete streaming SARIF 2.1.0 logs.
///
/// Every emitted result carries a `ruleId`: when a diagnostic's `code` is empty, the tool name
/// given to [`Sarif::new`] is used as `ruleId` (and matched against [`Sarif::with_rules`] for
/// `ruleIndex`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Sarif<'a> {
  tool: &'a str,
  version: Option<&'a str>,
  rules: &'a [Rule<'a>],
}

impl<'a> Sarif<'a> {
  /// Creates a SARIF 2.1.0 writer for `tool` (`tool.driver.name`).
  #[inline]
  #[must_use]
  pub const fn new(tool: &'a str) -> Self {
    Self {
      tool,
      version: None,
      rules: &[],
    }
  }

  /// Sets `tool.driver.version`.
  #[inline]
  #[must_use]
  pub const fn with_version(mut self, version: &'a str) -> Self {
    self.version = Some(version);
    self
  }

  /// Sets `tool.driver.rules`, enabling `ruleIndex` resolution on matching result `ruleId`s.
  ///
  /// Each rule identifier should appear once; `painty` writes the slice as given and matches the
  /// first entry with a given `id`.
  #[inline]
  #[must_use]
  pub const fn with_rules(mut self, rules: &'a [Rule<'a>]) -> Self {
    self.rules = rules;
    self
  }

  /// Writes `diagnostic` as one compact SARIF 2.1.0 `result` JSON object.
  pub fn write_result(
    &self,
    diagnostic: &Diagnostic<'_>,
    inputs: &[Input<'_>],
    out: &mut impl fmt::Write,
  ) -> fmt::Result {
    self.write_result_dyn(diagnostic, inputs, out)
  }

  /// Writes `diagnostic` as one SARIF 2.1.0 `result` JSON object into a [`std::io::Write`].
  #[cfg(feature = "std")]
  #[cfg_attr(docsrs, doc(cfg(all(feature = "sarif", feature = "std"))))]
  pub fn write_result_io(
    &self,
    diagnostic: &Diagnostic<'_>,
    inputs: &[Input<'_>],
    out: &mut impl std::io::Write,
  ) -> std::io::Result<()> {
    let mut writer = crate::io::IoWriter::new(out);
    let result = self
      .write_result_dyn(diagnostic, inputs, &mut writer)
      .map_err(|_| std::io::ErrorKind::Other);
    writer.finish(result)
  }

  /// Writes the SARIF 2.1.0 log header up to `"results":[` and returns a streaming [`Log`].
  pub fn begin<W: fmt::Write>(&self, mut out: W) -> Result<Log<'_, W>, fmt::Error> {
    self.write_head(&mut out)?;
    Ok(Log {
      sarif: self,
      out,
      has_results: false,
      failed: false,
    })
  }

  /// Writes the SARIF 2.1.0 log header into a [`std::io::Write`] and returns a streaming [`Log`].
  #[cfg(feature = "std")]
  #[cfg_attr(docsrs, doc(cfg(all(feature = "sarif", feature = "std"))))]
  pub fn begin_io<W: std::io::Write>(&self, mut out: W) -> std::io::Result<Log<'_, W>> {
    let mut writer = crate::io::IoWriter::new(&mut out);
    let result = self
      .write_head(&mut writer)
      .map_err(|_| std::io::ErrorKind::Other);
    writer.finish(result)?;
    Ok(Log {
      sarif: self,
      out,
      has_results: false,
      failed: false,
    })
  }

  fn write_head(&self, out: &mut (impl fmt::Write + ?Sized)) -> fmt::Result {
    out.write_str("{\"version\":\"2.1.0\",\"$schema\":\"")?;
    out.write_str(SCHEMA_URI)?;
    out.write_str("\",\"runs\":[{\"tool\":{\"driver\":{\"name\":")?;
    json::write_str(out, self.tool)?;
    if let Some(version) = self.version {
      out.write_str(",\"version\":")?;
      json::write_str(out, version)?;
    }
    if !self.rules.is_empty() {
      out.write_str(",\"rules\":[")?;
      for (idx, rule) in self.rules.iter().enumerate() {
        if idx > 0 {
          out.write_char(',')?;
        }
        out.write_str("{\"id\":")?;
        json::write_str(out, rule.id)?;
        if let Some(help_uri) = rule.help_uri {
          out.write_str(",\"helpUri\":")?;
          json::write_str(out, help_uri)?;
        }
        out.write_char('}')?;
      }
      out.write_char(']')?;
    }
    out.write_str(
      "}},\"columnKind\":\"unicodeCodePoints\",\"newlineSequences\":[\"\\r\\n\",\"\\n\",\"\\r\"],\"results\":[",
    )
  }

  fn write_result_dyn<W: fmt::Write + ?Sized>(
    &self,
    diagnostic: &Diagnostic<'_>,
    inputs: &[Input<'_>],
    out: &mut W,
  ) -> fmt::Result {
    out.write_char('{')?;
    let code = diagnostic.code();
    let rule_id = if code.is_empty() { self.tool } else { code };
    out.write_str("\"ruleId\":")?;
    json::write_str(out, rule_id)?;
    if let Some(index) = self.rules.iter().position(|rule| rule.id == rule_id) {
      write!(out, ",\"ruleIndex\":{index}")?;
    }

    out.write_str(",\"level\":\"")?;
    out.write_str(level_word(diagnostic.severity()))?;
    out.write_char('"')?;

    out.write_str(",\"message\":{\"text\":\"")?;
    write_sarif_diagnostic_message(diagnostic, out)?;
    out.write_str("\"}")?;

    if let Some((input, uri)) = input_with_origin(diagnostic.primary(), inputs) {
      out.write_str(",\"locations\":[{\"physicalLocation\":")?;
      write_physical_location(uri, input.source(), diagnostic.primary().span(), out)?;
      out.write_str("}]")?;
    }

    let mut related_id = 0u64;
    let open_related = |out: &mut W, id: u64| -> fmt::Result {
      if id == 0 {
        out.write_str(",\"relatedLocations\":[")
      } else {
        out.write_char(',')
      }
    };

    for label in diagnostic.labels() {
      open_related(out, related_id)?;
      write_related_label(related_id, label, inputs, out)?;
      related_id += 1;
    }

    related::walk(
      diagnostic,
      Diagnostic::max_related_depth(),
      |event| match event {
        related::Event::Enter(current, depth) if depth > 0 => {
          open_related(out, related_id)?;
          write!(out, "{{\"id\":{related_id}")?;
          if let Some((input, uri)) = input_with_origin(current.primary(), inputs) {
            out.write_str(",\"physicalLocation\":")?;
            write_physical_location(uri, input.source(), current.primary().span(), out)?;
          }
          out.write_str(",\"message\":{\"text\":\"")?;
          write_sarif_diagnostic_message(current, out)?;
          out.write_str("\"}}")?;
          related_id += 1;

          for label in current.labels() {
            open_related(out, related_id)?;
            write_related_label(related_id, label, inputs, out)?;
            related_id += 1;
          }
          Ok(())
        }
        related::Event::Enter(_, _) | related::Event::Omitted(..) | related::Event::Leave => Ok(()),
      },
    )?;

    if related_id > 0 {
      out.write_char(']')?;
    }

    let mut wrote_fix = false;
    for suggestion in diagnostic.suggestions() {
      let edits = suggestion.edits();
      if !suggest::is_writable(edits, inputs) || edits_touch_bom(edits, inputs) {
        continue;
      }
      if !wrote_fix {
        wrote_fix = true;
        out.write_str(",\"fixes\":[")?;
      } else {
        out.write_char(',')?;
      }

      out.write_str("{\"description\":{\"text\":\"")?;
      {
        let mut msg = SarifMessageWriter::new(out);
        msg.write_str(suggestion.message())?;
        if !msg.wrote_any {
          msg.write_str("-")?;
        }
      }
      out.write_str("\"},\"artifactChanges\":[")?;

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

        out.write_str("{\"artifactLocation\":{\"uri\":")?;
        json::write_str(out, uri)?;
        out.write_str("},\"replacements\":[")?;

        let mut first_edit = true;
        let mut cursor = None;
        while let Some(edit_idx) = suggest::next_edit_in(edits, source_idx, cursor) {
          cursor = Some(edit_idx);
          let edit = edits[edit_idx];
          if !first_edit {
            out.write_char(',')?;
          }
          first_edit = false;

          out.write_str("{\"deletedRegion\":")?;
          write_sarif_region(input.source(), edit.span(), out)?;
          if !edit.replacement().is_empty() {
            out.write_str(",\"insertedContent\":{\"text\":")?;
            json::write_str(out, edit.replacement())?;
            out.write_char('}')?;
          }
          out.write_char('}')?;
        }

        out.write_str("]}")?;
      }

      out.write_str("]}")?;
    }
    if wrote_fix {
      out.write_char(']')?;
    }

    match (diagnostic.is_unnecessary(), diagnostic.is_deprecated()) {
      (true, true) => {
        out.write_str(",\"properties\":{\"tags\":[\"unnecessary\",\"deprecated\"]}")?
      }
      (true, false) => out.write_str(",\"properties\":{\"tags\":[\"unnecessary\"]}")?,
      (false, true) => out.write_str(",\"properties\":{\"tags\":[\"deprecated\"]}")?,
      (false, false) => {}
    }

    out.write_char('}')
  }
}

/// A SARIF 2.1.0 log that is being streamed: the head has been written and results follow.
///
/// Once any write fails, the log records the failure; subsequent calls to [`Log::result`],
/// [`Log::finish`], and their `_io` counterparts return an error without writing further bytes.
#[derive(Debug)]
pub struct Log<'s, W> {
  sarif: &'s Sarif<'s>,
  out: W,
  has_results: bool,
  failed: bool,
}

impl<W: fmt::Write> Log<'_, W> {
  /// Writes the next `result` object, prepending a comma when it is not the first.
  pub fn result(&mut self, diagnostic: &Diagnostic<'_>, inputs: &[Input<'_>]) -> fmt::Result {
    if self.failed {
      return Err(fmt::Error);
    }
    let write_res = (|| {
      if self.has_results {
        self.out.write_char(',')?;
      }
      self.has_results = true;
      self
        .sarif
        .write_result_dyn(diagnostic, inputs, &mut self.out)
    })();
    if write_res.is_err() {
      self.failed = true;
    }
    write_res
  }

  /// Writes the SARIF log tail (`]}]}`) and returns the underlying writer.
  pub fn finish(mut self) -> Result<W, fmt::Error> {
    if self.failed {
      return Err(fmt::Error);
    }
    if self.out.write_str("]}]}").is_err() {
      self.failed = true;
      return Err(fmt::Error);
    }
    Ok(self.out)
  }
}

#[cfg(feature = "std")]
impl<W: std::io::Write> Log<'_, W> {
  /// Writes the next `result` object into the underlying [`std::io::Write`].
  #[cfg_attr(docsrs, doc(cfg(all(feature = "sarif", feature = "std"))))]
  pub fn result_io(
    &mut self,
    diagnostic: &Diagnostic<'_>,
    inputs: &[Input<'_>],
  ) -> std::io::Result<()> {
    if self.failed {
      return Err(std::io::Error::new(
        std::io::ErrorKind::Other,
        "SARIF log writer previously failed",
      ));
    }
    let mut writer = crate::io::IoWriter::new(&mut self.out);
    let write_res = (|| {
      if self.has_results {
        fmt::Write::write_char(&mut writer, ',')?;
      }
      self.has_results = true;
      self.sarif.write_result_dyn(diagnostic, inputs, &mut writer)
    })()
    .map_err(|_| std::io::ErrorKind::Other);
    let final_res = writer.finish(write_res);
    if final_res.is_err() {
      self.failed = true;
    }
    final_res
  }

  /// Writes the SARIF log tail (`]}]}`) into the underlying [`std::io::Write`] and returns it.
  #[cfg_attr(docsrs, doc(cfg(all(feature = "sarif", feature = "std"))))]
  pub fn finish_io(mut self) -> std::io::Result<W> {
    if self.failed {
      return Err(std::io::Error::new(
        std::io::ErrorKind::Other,
        "SARIF log writer previously failed",
      ));
    }
    let mut writer = crate::io::IoWriter::new(&mut self.out);
    let result = fmt::Write::write_str(&mut writer, "]}]}").map_err(|_| std::io::ErrorKind::Other);
    if let Err(err) = writer.finish(result) {
      self.failed = true;
      return Err(err);
    }
    Ok(self.out)
  }
}

const fn level_word(severity: Severity) -> &'static str {
  match severity {
    Severity::Error => "error",
    Severity::Warning => "warning",
    Severity::Advice => "note",
  }
}

fn input_with_origin<'a>(
  location: crate::Location,
  inputs: &[Input<'a>],
) -> Option<(Input<'a>, &'a str)> {
  let idx = usize::try_from(location.source()).ok()?;
  let input = *inputs.get(idx)?;
  let origin = input.origin()?;
  Some((input, origin))
}

fn write_related_label(
  id: u64,
  label: &crate::Label<'_>,
  inputs: &[Input<'_>],
  out: &mut (impl fmt::Write + ?Sized),
) -> fmt::Result {
  write!(out, "{{\"id\":{id}")?;
  if let Some((input, uri)) = input_with_origin(label.location(), inputs) {
    out.write_str(",\"physicalLocation\":")?;
    write_physical_location(uri, input.source(), label.location().span(), out)?;
  }
  out.write_str(",\"message\":{\"text\":\"")?;
  {
    let mut msg = SarifMessageWriter::new(out);
    msg.write_str(label.text())?;
    if !msg.wrote_any {
      msg.write_str("-")?;
    }
  }
  out.write_str("\"}}")
}

fn write_physical_location(
  uri: &str,
  source: Source<'_>,
  span: Option<Span>,
  out: &mut (impl fmt::Write + ?Sized),
) -> fmt::Result {
  out.write_str("{\"artifactLocation\":{\"uri\":")?;
  json::write_str(out, uri)?;
  out.write_char('}')?;
  if let Some(span) = span {
    out.write_str(",\"region\":")?;
    write_sarif_region(source, span, out)?;
  }
  out.write_char('}')
}

/// Returns whether any edit starts inside the leading 3-byte UTF-8 BOM of its input.
///
/// SARIF columns do not count a leading BOM, so a replacement touching bytes `< 3` cannot be
/// expressed accurately as a `region`; such suggestions are omitted from `fixes` and kept in the
/// message.
fn edits_touch_bom(edits: &[crate::Edit<'_>], inputs: &[Input<'_>]) -> bool {
  edits.iter().any(|edit| {
    usize::try_from(edit.source())
      .ok()
      .and_then(|idx| inputs.get(idx))
      .is_some_and(|input| input.source().text().starts_with('\u{feff}') && edit.span().start() < 3)
  })
}

/// Computes a 1-based SARIF `(line, column)` for `offset` in `source`.
///
/// For a text ending in a line break, SARIF places the end-of-file position on the last line one
/// column past its line break (for example, `"abcd\r\nefg\r\nhijk\r\nlmn\r\n"` ends at `4:6`).
/// Per SARIF 2.1.0 §3.30.2, a leading UTF-8 BOM (`U+FEFF`) does not count toward column positions
/// on line 1, so line-1 columns are reduced by 1 with a minimum of 1.
fn sarif_position(source: Source<'_>, offset: usize) -> (u64, u64) {
  let has_bom = source.text().starts_with('\u{feff}');
  let (line_no, mut col) = if offset == source.len() && offset > 0 {
    let line = source.line_at(offset);
    if line.number() > 1
      && line.span().is_empty()
      && let Some(prev) = source.line_before(line)
    {
      let break_chars = prev
        .line_break()
        .map_or(0u64, |lb| u64::try_from(lb.byte_len()).unwrap_or(0));
      (prev.number(), prev.char_count() + 1 + break_chars)
    } else {
      let at = source.position(offset);
      (at.line(), at.column())
    }
  } else {
    let at = source.position(offset);
    (at.line(), at.column())
  };
  if has_bom && line_no == 1 && col > 1 {
    col -= 1;
  }
  (line_no, col)
}

fn write_sarif_region(
  source: Source<'_>,
  span: Span,
  out: &mut (impl fmt::Write + ?Sized),
) -> fmt::Result {
  let clamped = source.resolve(span).span();
  let (sl, sc) = sarif_position(source, clamped.start());
  let (el, ec) = if clamped.is_empty() {
    (sl, sc)
  } else {
    sarif_position(source, clamped.end())
  };
  write!(
    out,
    "{{\"startLine\":{sl},\"startColumn\":{sc},\"endLine\":{el},\"endColumn\":{ec}}}"
  )
}

/// Streams a diagnostic's `M` into a SARIF `message.text` JSON string (doubling `{` and `}`, and
/// falling back to the diagnostic code or `"-"` if `M` produced zero bytes).
fn write_sarif_diagnostic_message(
  diagnostic: &Diagnostic<'_>,
  out: &mut (impl fmt::Write + ?Sized),
) -> fmt::Result {
  let mut msg = SarifMessageWriter::new(out);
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
  if !msg.wrote_any {
    if !diagnostic.code().is_empty() {
      msg.write_str(diagnostic.code())?;
    } else {
      msg.write_str("-")?;
    }
  }
  Ok(())
}

/// Escapes SARIF message text (doubling `{` and `}` and JSON-escaping everything written).
struct SarifMessageWriter<'a, W: ?Sized> {
  out: &'a mut W,
  wrote_any: bool,
}

impl<'a, W: fmt::Write + ?Sized> SarifMessageWriter<'a, W> {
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

impl<W: fmt::Write + ?Sized> fmt::Write for SarifMessageWriter<'_, W> {
  fn write_str(&mut self, text: &str) -> fmt::Result {
    if text.is_empty() {
      return Ok(());
    }
    self.wrote_any = true;
    let mut json_writer = JsonStringWriter::new(self.out);
    let mut rest = text;
    while let Some(at) = rest.find(['{', '}']) {
      let (before, from) = rest.split_at(at);
      if !before.is_empty() {
        fmt::Write::write_str(&mut json_writer, before)?;
      }
      let brace = from.as_bytes()[0];
      if brace == b'{' {
        fmt::Write::write_str(&mut json_writer, "{{")?;
      } else {
        fmt::Write::write_str(&mut json_writer, "}}")?;
      }
      rest = &from[1..];
    }
    if !rest.is_empty() {
      fmt::Write::write_str(&mut json_writer, rest)?;
    }
    Ok(())
  }
}
