use core::fmt;

use super::line;

/// Why building a [`LineIndex`] or `LineIndexBuf` failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum LineIndexError {
  /// The caller's buffer had fewer slots than the text has lines.
  BufferTooSmall,
  /// The text is longer than `u32::MAX` bytes, so 32-bit offsets cannot address all of it.
  TextTooLong,
}

impl fmt::Display for LineIndexError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::BufferTooSmall => {
        f.write_str("line index buffer has fewer slots than the text has lines")
      }
      Self::TextTooLong => {
        f.write_str("text exceeds u32::MAX bytes and cannot be indexed in 32-bit offsets")
      }
    }
  }
}

impl core::error::Error for LineIndexError {}

/// Checks that `len` fits in a 32-bit offset and returns it as `u32`.
#[inline]
pub(super) fn check_text_len(len: usize) -> Result<u32, LineIndexError> {
  u32::try_from(len).map_err(|_| LineIndexError::TextTooLong)
}

/// A borrowed table of the byte offset at which each line of a text begins.
///
/// Built once in a single pass and handed to [`Source::with_index`](crate::Source::with_index) so
/// that lookups by offset binary-search the line starts instead of scanning from the top of the
/// text. Because it borrows caller-supplied storage (`&'i [u32]`), it allocates nothing and works
/// in `no_std` builds; with the `alloc` or `std` feature, `LineIndexBuf` owns its own buffer.
///
/// Offsets are stored as `u32` to keep the table compact. [`build`](Self::build) refuses any text
/// longer than `u32::MAX` bytes with [`LineIndexError::TextTooLong`] rather than clamping; callers
/// with larger texts can still use [`Source::new`](crate::Source::new), which imposes no 32-bit
/// limit.
///
/// ```
/// use painty::{LineIndex, Source};
///
/// let text = "first\nsecond\r\nthird\rfourth";
/// let mut storage = [0u32; 8];
/// let index = LineIndex::build(text, &mut storage).unwrap();
/// let source = Source::with_index(text, index);
///
/// assert_eq!(source.line_count(), 4);
/// assert_eq!(source.position(14).line(), 3);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LineIndex<'i> {
  starts: &'i [u32],
  text_len: u32,
}

impl<'i> LineIndex<'i> {
  /// Returns how many `u32` slots [`build`](Self::build) needs to index `text`.
  ///
  /// Always at least `1`, because even an empty text has one empty line, and a trailing line break
  /// adds a final empty line — matching [`Source::line_count`](crate::Source::line_count).
  pub fn count(text: &str) -> usize {
    let bytes = text.as_bytes();
    let mut start = 0;
    let mut lines = 1usize;
    while let (end, Some(line_break)) = line::find_end(bytes, start) {
      start = end + line_break.byte_len();
      lines += 1;
    }
    lines
  }

  /// Indexes the starting byte offset of every line in `text` into `buf` in a single pass.
  ///
  /// `buf` must have at least [`count(text)`](Self::count) slots; extra trailing slots are ignored
  /// and not borrowed by the returned index.
  ///
  /// # Errors
  ///
  /// - [`LineIndexError::TextTooLong`] if `text.len()` exceeds `u32::MAX` bytes.
  /// - [`LineIndexError::BufferTooSmall`] if `buf` has fewer slots than `text` has lines.
  pub fn build(text: &str, buf: &'i mut [u32]) -> Result<Self, LineIndexError> {
    let text_len = check_text_len(text.len())?;
    let Some(first) = buf.first_mut() else {
      return Err(LineIndexError::BufferTooSmall);
    };
    *first = 0;

    let bytes = text.as_bytes();
    let mut start = 0;
    let mut written = 1usize;
    while let (end, Some(line_break)) = line::find_end(bytes, start) {
      start = end + line_break.byte_len();
      let Some(slot) = buf.get_mut(written) else {
        return Err(LineIndexError::BufferTooSmall);
      };
      *slot = u32::try_from(start).map_err(|_| LineIndexError::TextTooLong)?;
      written += 1;
    }

    Ok(Self {
      starts: &buf[..written],
      text_len,
    })
  }

  /// Returns the recorded 0-based byte offsets of every line start.
  #[inline]
  pub(super) const fn starts(self) -> &'i [u32] {
    self.starts
  }

  /// Returns the byte length of the text this index was built from.
  #[inline]
  pub(super) const fn text_len(self) -> u32 {
    self.text_len
  }
}

/// An owned [`LineIndex`] that keeps its own buffer.
///
/// Built in one pass over the text and lent to [`Source::with_index`](crate::Source::with_index)
/// through [`as_index`](Self::as_index).
///
/// ```
/// # #[cfg(any(feature = "std", feature = "alloc"))] {
/// use painty::{LineIndexBuf, Source};
///
/// let text = "alpha\nbeta\ngamma\n";
/// let index = LineIndexBuf::build(text).unwrap();
/// let source = Source::with_index(text, index.as_index());
///
/// assert_eq!(source.line_count(), 4);
/// assert_eq!(source.line(3).unwrap().text(), "gamma");
/// # }
/// ```
#[cfg(any(feature = "std", feature = "alloc"))]
#[cfg_attr(docsrs, doc(cfg(any(feature = "std", feature = "alloc"))))]
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct LineIndexBuf {
  starts: std::vec::Vec<u32>,
  text_len: u32,
}

#[cfg(any(feature = "std", feature = "alloc"))]
impl LineIndexBuf {
  /// Indexes the starting byte offset of every line in `text` in a single pass.
  ///
  /// # Errors
  ///
  /// - [`LineIndexError::TextTooLong`] if `text.len()` exceeds `u32::MAX` bytes.
  pub fn build(text: &str) -> Result<Self, LineIndexError> {
    let text_len = check_text_len(text.len())?;
    let mut starts = std::vec::Vec::new();
    starts.push(0);

    let bytes = text.as_bytes();
    let mut start = 0;
    while let (end, Some(line_break)) = line::find_end(bytes, start) {
      start = end + line_break.byte_len();
      starts.push(u32::try_from(start).map_err(|_| LineIndexError::TextTooLong)?);
    }

    Ok(Self { starts, text_len })
  }

  /// Returns a borrowed [`LineIndex`] over this buffer.
  #[inline]
  pub fn as_index(&self) -> LineIndex<'_> {
    LineIndex {
      starts: &self.starts,
      text_len: self.text_len,
    }
  }
}
