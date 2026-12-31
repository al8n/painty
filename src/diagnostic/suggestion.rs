use super::Span;

/// How far a tool may trust a [`Suggestion`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum Applicability {
  /// Nothing is known about whether the suggestion is safe to apply automatically.
  #[default]
  Unspecified,
  /// What the author meant, or the same meaning: a tool may apply it without asking.
  MachineApplicable,
  /// Produces valid text, though it may not be what the author meant.
  MaybeIncorrect,
  /// Contains a placeholder that a person has to fill in.
  HasPlaceholders,
}

/// One change to one input: the byte range `span` becomes `replacement`.
///
/// Takes `(source, span)` rather than a [`Location`](super::Location) so a whole-input edit that
/// names no bytes to replace cannot be constructed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Edit<'a> {
  source: u32,
  span: Span,
  replacement: &'a str,
}

impl<'a> Edit<'a> {
  /// Creates an edit replacing `span` in `source` with `replacement`.
  #[inline]
  #[must_use]
  pub const fn new(source: u32, span: Span, replacement: &'a str) -> Self {
    Self {
      source,
      span,
      replacement,
    }
  }

  /// Returns the caller-defined input identifier this edit targets.
  #[inline]
  #[must_use]
  pub const fn source(&self) -> u32 {
    self.source
  }

  /// Returns the byte range in the unchanged input to replace.
  #[inline]
  #[must_use]
  pub const fn span(&self) -> Span {
    self.span
  }

  /// Returns the replacement text.
  #[inline]
  #[must_use]
  pub const fn replacement(&self) -> &'a str {
    self.replacement
  }
}

/// A suggested change: a sentence explaining what to do, and the [`Edit`]s that do it.
///
/// A suggestion carrying more than [`Suggestion::max_edits`] edits does not fit and is drawn as
/// its message alone in every output.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Suggestion<'a> {
  message: &'a str,
  edits: &'a [Edit<'a>],
  applicability: Applicability,
}

impl<'a> Suggestion<'a> {
  /// Creates a suggestion with [`Applicability::Unspecified`].
  #[inline]
  #[must_use]
  pub const fn new(message: &'a str, edits: &'a [Edit<'a>]) -> Self {
    Self {
      message,
      edits,
      applicability: Applicability::Unspecified,
    }
  }

  /// Sets how far a tool may trust this suggestion.
  #[inline]
  #[must_use]
  pub const fn with_applicability(mut self, applicability: Applicability) -> Self {
    self.applicability = applicability;
    self
  }

  /// Returns the sentence describing the suggestion.
  #[inline]
  #[must_use]
  pub const fn message(&self) -> &'a str {
    self.message
  }

  /// Returns the edits that apply this suggestion.
  #[inline]
  #[must_use]
  pub const fn edits(&self) -> &'a [Edit<'a>] {
    self.edits
  }

  /// Returns how far a tool may trust this suggestion.
  #[inline]
  #[must_use]
  pub const fn applicability(&self) -> Applicability {
    self.applicability
  }

  /// How many edits one suggestion may carry before outputs draw its message alone.
  ///
  /// A suggestion with more edits than this ceiling does not fit and is rendered as its message
  /// alone in every output.
  #[inline]
  #[must_use]
  pub const fn max_edits() -> usize {
    1_024
  }
}
