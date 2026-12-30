//! Adapter bridging [`std::io::Write`] to [`core::fmt::Write`] while preserving the underlying
//! [`std::io::Error`].

use core::fmt;
use std::io;

/// Streams formatted UTF-8 text into a [`std::io::Write`], recording the first [`io::Error`].
///
/// Subsequent writes after an error are still forwarded so that terminal SGR resets offered by
/// `Painter::styled_with` can reach a bounded sink when room remains, while
/// [`finish`](Self::finish) always returns the first recorded [`io::Error`].
pub(crate) struct IoWriter<'a, W: ?Sized> {
  out: &'a mut W,
  error: Option<io::Error>,
}

impl<'a, W: io::Write + ?Sized> IoWriter<'a, W> {
  #[inline]
  pub(crate) fn new(out: &'a mut W) -> Self {
    Self { out, error: None }
  }

  /// Resolves a render outcome into an [`io::Result`], returning the underlying I/O error if the
  /// writer failed, or `io::Error::from(kind)` without heap allocation if rendering failed without
  /// an I/O error.
  #[inline]
  pub(crate) fn finish(self, result: Result<(), io::ErrorKind>) -> io::Result<()> {
    match (result, self.error) {
      (Ok(()), None) => Ok(()),
      (_, Some(error)) => Err(error),
      // `io::Error::from(ErrorKind)` stores the kind inline with zero heap allocation, so returning
      // `OutOfMemory` under memory pressure cannot itself fail to allocate and abort.
      (Err(kind), None) => Err(io::Error::from(kind)),
    }
  }
}

impl<W: io::Write + ?Sized> fmt::Write for IoWriter<'_, W> {
  fn write_str(&mut self, text: &str) -> fmt::Result {
    match self.out.write_all(text.as_bytes()) {
      Ok(()) => Ok(()),
      Err(error) => {
        self.error.get_or_insert(error);
        Err(fmt::Error)
      }
    }
  }
}
