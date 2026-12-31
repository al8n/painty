//! Minimal, allocation-free JSON string escaping shared by the LSP and SARIF writers.

use core::fmt;

/// Lowercase hexadecimal digits for `\u00xx` control-character escapes.
const HEX: [u8; 16] = *b"0123456789abcdef";

/// A [`fmt::Write`] adapter that escapes everything written to it as the interior of a JSON
/// string literal (without emitting the surrounding quotes).
///
/// Escapes `"` and `\` with a backslash, `\b`, `\f`, `\n`, `\r`, `\t`, every other scalar below
/// `U+0020`, and `U+2028` / `U+2029` as `\u` followed by four lowercase hex digits.
pub(crate) struct JsonStringWriter<'a, W: ?Sized> {
  out: &'a mut W,
}

impl<'a, W: fmt::Write + ?Sized> JsonStringWriter<'a, W> {
  #[inline]
  pub(crate) fn new(out: &'a mut W) -> Self {
    Self { out }
  }
}

impl<W: fmt::Write + ?Sized> fmt::Write for JsonStringWriter<'_, W> {
  fn write_str(&mut self, text: &str) -> fmt::Result {
    let mut rest = text;
    while let Some(at) = rest.find(needs_json_escape) {
      let (plain, from) = rest.split_at(at);
      if !plain.is_empty() {
        self.out.write_str(plain)?;
      }
      let mut chars = from.chars();
      let ch = chars.next().expect("`find` matched a character");
      match ch {
        '"' => self.out.write_str("\\\"")?,
        '\\' => self.out.write_str("\\\\")?,
        '\u{08}' => self.out.write_str("\\b")?,
        '\u{0c}' => self.out.write_str("\\f")?,
        '\n' => self.out.write_str("\\n")?,
        '\r' => self.out.write_str("\\r")?,
        '\t' => self.out.write_str("\\t")?,
        '\u{2028}' => self.out.write_str("\\u2028")?,
        '\u{2029}' => self.out.write_str("\\u2029")?,
        '\0'..='\u{1f}' => {
          let byte = ch as u8;
          let buf = [
            b'\\',
            b'u',
            b'0',
            b'0',
            HEX[usize::from(byte >> 4)],
            HEX[usize::from(byte & 0x0f)],
          ];
          let escaped = core::str::from_utf8(&buf).expect("ASCII escape sequence");
          self.out.write_str(escaped)?;
        }
        _ => self.out.write_char(ch)?,
      }
      rest = chars.as_str();
    }
    if !rest.is_empty() {
      self.out.write_str(rest)?;
    }
    Ok(())
  }
}

/// Writes `text` as a quoted JSON string literal.
#[inline]
pub(crate) fn write_str(out: &mut (impl fmt::Write + ?Sized), text: &str) -> fmt::Result {
  out.write_char('"')?;
  fmt::Write::write_str(&mut JsonStringWriter::new(out), text)?;
  out.write_char('"')
}

#[inline]
const fn needs_json_escape(ch: char) -> bool {
  matches!(ch, '"' | '\\' | '\0'..='\u{1f}' | '\u{2028}' | '\u{2029}')
}
