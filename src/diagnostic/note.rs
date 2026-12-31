use core::fmt;

/// What kind of line a [`Note`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum NoteKind {
  /// Something else worth knowing.
  Note,
  /// What the reader can do about it.
  Help,
}

impl NoteKind {
  /// Returns the canonical lowercase name of this kind (`"note"` or `"help"`).
  #[inline]
  #[must_use]
  pub const fn as_str(&self) -> &'static str {
    match self {
      Self::Note => "note",
      Self::Help => "help",
    }
  }
}

impl fmt::Display for NoteKind {
  #[inline]
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(self.as_str())
  }
}

/// One line under a [`Diagnostic`](super::Diagnostic).
///
/// Notes are kept in one ordered list rather than split by kind so renderers and machine formats
/// preserve the order the author wrote. A note is one line; two lines are two notes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Note<'a> {
  kind: NoteKind,
  text: &'a str,
}

impl<'a> Note<'a> {
  /// Creates a note of the given `kind` carrying `text`.
  #[inline]
  #[must_use]
  pub const fn new(kind: NoteKind, text: &'a str) -> Self {
    Self { kind, text }
  }

  /// Creates an informational note (`NoteKind::Note`).
  #[expect(
    clippy::self_named_constructors,
    reason = "`Note::note` pairs with `Note::help` to mirror the `NoteKind` variants"
  )]
  #[inline]
  #[must_use]
  pub const fn note(text: &'a str) -> Self {
    Self {
      kind: NoteKind::Note,
      text,
    }
  }

  /// Creates an actionable help note (`NoteKind::Help`).
  #[inline]
  #[must_use]
  pub const fn help(text: &'a str) -> Self {
    Self {
      kind: NoteKind::Help,
      text,
    }
  }

  /// Returns what kind of note this is.
  #[inline]
  #[must_use]
  pub const fn kind(&self) -> NoteKind {
    self.kind
  }

  /// Returns the note's text.
  #[inline]
  #[must_use]
  pub const fn text(&self) -> &'a str {
    self.text
  }
}
