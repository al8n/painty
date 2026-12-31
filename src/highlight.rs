//! Pull-based syntax highlighting over drawn source rows.
//!
//! painty knows no language. A caller attaches a [`Highlight`] implementation to an
//! [`Input`](crate::Input), and each renderer pulls runs lazily across only the byte range it
//! actually draws, enforcing monotonicity so a misbehaving highlighter cannot stall a render.

use core::panic::RefUnwindSafe;

use crate::{Line, Span, Syntax};

/// Some bytes of one line, and what they are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SyntaxRun {
  span: Span,
  syntax: Syntax,
}

impl SyntaxRun {
  /// Creates a syntax run covering `span` with `syntax`.
  #[inline]
  #[must_use]
  pub const fn new(span: Span, syntax: Syntax) -> Self {
    Self { span, syntax }
  }

  /// Returns the byte span covered by this run.
  #[inline]
  pub const fn span(&self) -> Span {
    self.span
  }

  /// Returns the syntax category of this run.
  #[inline]
  pub const fn syntax(&self) -> Syntax {
    self.syntax
  }
}

/// Says what the source text is, one run at a time.
pub trait Highlight: Sync + RefUnwindSafe {
  /// The run that holds the byte `from`, or else the first that begins after it on `line`;
  /// `None` when nothing from `from` to the end of `line` has a colour.
  ///
  /// Offsets are bytes of the input, as everywhere. A renderer may ask for the same place more
  /// than once (for example, SVG walks rows once to measure and once to draw), and each call for
  /// the same `(line, from)` must return the same answer; the per-row call bound applies to each
  /// pass. `from` is the next byte that still needs a colour and may lie past the previous run's
  /// end when that run ended mid-character or mid-cluster, because the renderer colours the whole
  /// unit and never asks again for bytes already coloured. The terminal styles and SVG colour by
  /// grapheme cluster, whereas HTML colours by Unicode scalar value (character).
  fn run(&self, line: Line<'_>, from: usize) -> Option<SyntaxRun>;
}

/// Bounded pull cursor over a [`Highlight`] for one drawn byte range `drawn_start..drawn_end` of
/// `line`.
///
/// Enforces the progress law (`end > from`): any run with `end <= from` or starting at or past
/// `drawn_end` terminates querying for the remainder of the row, while an empty run whose `end`
/// lies strictly after `from` advances `from` to `end` and continues, bounding calls per pass to
/// at most `(drawn_end - drawn_start) + 1`.
#[cfg(any(feature = "terminal", feature = "html"))]
pub(crate) struct RunCursor<'a> {
  highlight: Option<&'a dyn Highlight>,
  line: Line<'a>,
  drawn_end: usize,
  from: usize,
  current: Option<(usize, usize, Syntax)>,
  done: bool,
}

#[cfg(any(feature = "terminal", feature = "html"))]
impl<'a> RunCursor<'a> {
  /// Creates a pull cursor covering absolute bytes `drawn_start..drawn_end` of `line`.
  #[inline]
  pub(crate) const fn new(
    highlight: Option<&'a dyn Highlight>,
    line: Line<'a>,
    drawn_start: usize,
    drawn_end: usize,
  ) -> Self {
    Self {
      highlight,
      line,
      drawn_end,
      from: drawn_start,
      current: None,
      done: highlight.is_none() || drawn_start >= drawn_end,
    }
  }

  /// Pulls the next valid run with bytes to colour at or after `self.from`, or marks the cursor
  /// done.
  fn pull(&mut self) {
    let base = self.line.span().start();
    let text = self.line.text();
    loop {
      // Advance `self.from` forward to a UTF-8 character boundary on `self.line` before asking
      // so `Highlight::run` is never asked at a mid-character byte offset.
      if self.from >= base && self.from < base + text.len() {
        let mut rel = self.from - base;
        while rel < text.len() && !text.is_char_boundary(rel) {
          rel += 1;
        }
        self.from = base + rel;
      }
      if self.done || self.from >= self.drawn_end {
        self.done = true;
        self.current = None;
        return;
      }
      let Some(highlight) = self.highlight else {
        self.done = true;
        self.current = None;
        return;
      };
      let Some(run) = highlight.run(self.line, self.from) else {
        self.done = true;
        self.current = None;
        return;
      };
      let span = run.span();
      // Only `end <= from` (no forward progress) and `start >= drawn_end` (past the drawn window)
      // end querying. An empty run with `end > from` obeys the progress law, so advance to `end`
      // and ask again.
      if span.end() <= self.from || span.start() >= self.drawn_end {
        self.done = true;
        self.current = None;
        return;
      }
      let start = span.start().max(self.from);
      let end = span.end().min(self.drawn_end);
      self.from = end;
      if start < end {
        self.current = Some((start, end, run.syntax()));
        return;
      }
    }
  }

  /// Ensures `self.current` either covers `byte`, starts strictly after `byte`, or is `None`.
  fn advance_to(&mut self, byte: usize) {
    loop {
      match self.current {
        Some((_, end, _)) if end <= byte => {
          self.current = None;
        }
        Some(_) => return,
        None => {
          if self.done || byte >= self.drawn_end {
            self.done = true;
            return;
          }
          if self.from < byte {
            self.from = byte;
          }
          self.pull();
          if self.current.is_none() {
            return;
          }
        }
      }
    }
  }

  /// Returns the [`Syntax`] covering `byte` (used per grapheme cluster in terminal rendering).
  #[cfg(feature = "terminal")]
  pub(crate) fn syntax_at(&mut self, byte: usize) -> Option<Syntax> {
    self.advance_to(byte);
    match self.current {
      Some((start, end, syntax)) if start <= byte && byte < end => Some(syntax),
      _ => None,
    }
  }

  /// Returns `(seg_end, syntax)` for the next maximal uniform-syntax slice beginning at `pos` and
  /// ending at or before `limit`, rounding any mid-character run boundary forward to a UTF-8
  /// character boundary so each character keeps the colour of the run holding its first byte.
  #[cfg(feature = "html")]
  pub(crate) fn next_segment(&mut self, pos: usize, limit: usize) -> (usize, Option<Syntax>) {
    self.advance_to(pos);
    let base = self.line.span().start();
    let text = self.line.text();

    let ceil_boundary = |abs: usize| -> usize {
      let mut rel = abs.clamp(base, base + text.len()) - base;
      while rel < text.len() && !text.is_char_boundary(rel) {
        rel += 1;
      }
      base + rel
    };

    match self.current {
      Some((start, end, syntax)) if start <= pos && pos < end => {
        let seg_end = ceil_boundary(end).min(limit);
        (seg_end.max(ceil_boundary(pos + 1).min(limit)), Some(syntax))
      }
      Some((start, _, _)) if start < limit => {
        let seg_end = ceil_boundary(start).min(limit);
        if seg_end > pos {
          (seg_end, None)
        } else {
          // `start` rounded down to `pos` cannot happen since `ceil_boundary(start) >= start > pos`.
          (limit, None)
        }
      }
      _ => (limit, None),
    }
  }
}
