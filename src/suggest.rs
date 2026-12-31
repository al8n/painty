//! Shared validation, ordering, hunk grouping, and row generation for code suggestions.
//!
//! Used by the terminal renderer, HTML renderer, and machine writers without heap allocation so
//! every output applies the exact same rules for fit checking, edit ordering, hunk merging,
//! joined-line absorption, form classification, unchanged-edge trimming, and elision.

use core::cmp::Ordering;

use crate::{Edit, Input, Suggestion};

/// Compares two edits in canonical suggestion order: `(source, start, end, caller_index)`.
#[inline]
fn cmp_edit(a: Edit<'_>, a_idx: usize, b: Edit<'_>, b_idx: usize) -> Ordering {
  a.source()
    .cmp(&b.source())
    .then_with(|| a.span().start().cmp(&b.span().start()))
    .then_with(|| a.span().end().cmp(&b.span().end()))
    .then_with(|| a_idx.cmp(&b_idx))
}

/// Returns the index of the next edit in canonical `(source, start, end, index)` order after
/// `after`, using an allocation-free selection scan.
pub(crate) fn next_edit(edits: &[Edit<'_>], after: Option<usize>) -> Option<usize> {
  let mut best: Option<usize> = None;
  for (idx, &edit) in edits.iter().enumerate() {
    if let Some(prev) = after
      && cmp_edit(edit, idx, edits[prev], prev) != Ordering::Greater
    {
      continue;
    }
    if best.is_none_or(|b| cmp_edit(edit, idx, edits[b], b) == Ordering::Less) {
      best = Some(idx);
    }
  }
  best
}

/// Returns the index of the next edit targeting `source_idx` in canonical order after `after`.
pub(crate) fn next_edit_in(
  edits: &[Edit<'_>],
  source_idx: usize,
  after: Option<usize>,
) -> Option<usize> {
  let mut best: Option<usize> = None;
  for (idx, &edit) in edits.iter().enumerate() {
    if usize::try_from(edit.source()).ok() != Some(source_idx) {
      continue;
    }
    if let Some(prev) = after
      && cmp_edit(edit, idx, edits[prev], prev) != Ordering::Greater
    {
      continue;
    }
    if best.is_none_or(|b| cmp_edit(edit, idx, edits[b], b) == Ordering::Less) {
      best = Some(idx);
    }
  }
  best
}

/// Returns `(first_edit_idx, source_idx)` for the next distinct input referenced by `edits` after
/// `after_first`, in the order inputs first appear in the caller's slice.
pub(crate) fn next_input(edits: &[Edit<'_>], after_first: Option<usize>) -> Option<(usize, usize)> {
  let start = after_first.map_or(0, |idx| idx + 1);
  for idx in start..edits.len() {
    let source = edits[idx].source();
    if edits[..idx]
      .iter()
      .any(|earlier| earlier.source() == source)
    {
      continue;
    }
    let Ok(source_idx) = usize::try_from(source) else {
      continue;
    };
    return Some((idx, source_idx));
  }
  None
}

/// Returns whether `edits` is within [`Suggestion::max_edits`] and every edit fits `inputs`
/// without clamping and without overlap.
pub(crate) fn fits(edits: &[Edit<'_>], inputs: &[Input<'_>]) -> bool {
  if edits.len() > Suggestion::max_edits() {
    return false;
  }
  if edits.is_empty() {
    return true;
  }
  for &edit in edits {
    let Ok(source_idx) = usize::try_from(edit.source()) else {
      return false;
    };
    let Some(input) = inputs.get(source_idx) else {
      return false;
    };
    let span = edit.span();
    if input.source().clamped(span) != span {
      return false;
    }
  }
  let mut prev: Option<(usize, usize)> = None;
  let mut cursor = None;
  while let Some(idx) = next_edit(edits, cursor) {
    cursor = Some(idx);
    let edit = edits[idx];
    let Ok(src) = usize::try_from(edit.source()) else {
      return false;
    };
    if let Some((prev_src, prev_end)) = prev
      && prev_src == src
      && edit.span().start() < prev_end
    {
      return false;
    }
    prev = Some((src, edit.span().end()));
  }
  true
}

/// Returns whether a suggestion with `edits` can be emitted as machine edits: non-empty, fits
/// `inputs`, every touched input carries an origin, and no two distinct touched inputs share the
/// same origin string (which would emit duplicate artifact/document keys in JSON).
#[cfg(any(feature = "lsp", feature = "sarif"))]
pub(crate) fn is_writable(edits: &[Edit<'_>], inputs: &[Input<'_>]) -> bool {
  if edits.is_empty() || !fits(edits, inputs) {
    return false;
  }
  let mut after_a = None;
  while let Some((first_a, src_a)) = next_input(edits, after_a) {
    after_a = Some(first_a);
    let Some(origin_a) = inputs.get(src_a).and_then(|input| input.origin()) else {
      return false;
    };
    let mut after_b = Some(first_a);
    while let Some((first_b, src_b)) = next_input(edits, after_b) {
      after_b = Some(first_b);
      let Some(origin_b) = inputs.get(src_b).and_then(|input| input.origin()) else {
        return false;
      };
      if origin_a == origin_b {
        return false;
      }
    }
  }
  true
}

#[cfg(any(feature = "terminal", feature = "html"))]
pub(crate) use rows::*;

#[cfg(any(feature = "terminal", feature = "html"))]
mod rows {
  use super::{fits, next_edit_in, next_input};
  #[cfg(feature = "terminal")]
  use crate::Span;
  use crate::{Edit, Input, Line, Source, elide, source::Walk};

  /// Returns whether `edits` fits `inputs` and produces at least one drawable row in at least one
  /// input block.
  pub(crate) fn has_drawable_blocks(edits: &[Edit<'_>], inputs: &[Input<'_>]) -> bool {
    if edits.is_empty() || !fits(edits, inputs) {
      return false;
    }
    let mut after = None;
    while let Some((first_idx, source_idx)) = next_input(edits, after) {
      after = Some(first_idx);
      if input_has_rows(edits, source_idx, inputs[source_idx].source()) {
        return true;
      }
    }
    false
  }

  /// Returns whether `source_idx` has at least one non-empty hunk (and thus at least one row).
  pub(crate) fn input_has_rows(edits: &[Edit<'_>], source_idx: usize, source: Source<'_>) -> bool {
    let mut walk = Walk::new(source);
    let mut next = next_edit_in(edits, source_idx, None);
    next_nonempty_hunk(edits, source_idx, source, &mut walk, &mut next).is_some()
  }

  /// Where a piece of a new suggestion row came from.
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub(crate) enum PieceOrigin {
    /// Unchanged bytes sliced from `source.text()` starting at `start`.
    Source {
      #[cfg(feature = "terminal")]
      start: usize,
    },
    /// Replacement text contributed by an edit whose original source span was `span`.
    Edit {
      #[cfg(feature = "terminal")]
      span: Span,
    },
  }

  /// One contiguous slice of a new row, carrying no line breaks (`\r` or `\n`).
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub(crate) struct Segment<'a> {
    pub(crate) text: &'a str,
    pub(crate) origin: PieceOrigin,
  }

  impl Segment<'_> {
    /// Returns whether this segment came from an edit replacement rather than unchanged source.
    #[inline]
    pub(crate) const fn is_changed(&self) -> bool {
      matches!(self.origin, PieceOrigin::Edit { .. })
    }
  }

  /// One contiguous slice of an old row, split at edit removal boundaries.
  #[cfg(feature = "html")]
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub(crate) struct OldSegment<'a> {
    pub(crate) text: &'a str,
    pub(crate) removed: bool,
  }

  /// The presentation form of a suggestion hunk.
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  enum Form {
    /// Form A: every edit is an insertion with no line break and at least one is non-empty.
    Insert,
    /// Form B: every edit removes non-empty text with empty replacement inside one line's content.
    Remove,
    /// Form C: old rows (`-`) followed by new rows (`+`), trimming identical first/last rows.
    Replace,
  }

  /// One coalesced suggestion hunk within a single input.
  #[derive(Clone, Copy)]
  pub(crate) struct Hunk<'a> {
    source: Source<'a>,
    edits: &'a [Edit<'a>],
    source_idx: usize,
    first_line: Line<'a>,
    last_line: Line<'a>,
    old_start: usize,
    old_end: usize,
    first_edit: usize,
    edit_count: usize,
    form: Form,
    old_total: u64,
    new_total: u64,
    skip_first: bool,
    skip_last: bool,
  }

  impl<'a> Hunk<'a> {
    /// Returns the hunk's first source line (before edge-row trimming).
    #[cfg(feature = "terminal")]
    #[inline]
    pub(crate) const fn first_line(&self) -> Line<'a> {
      self.first_line
    }

    /// Returns the hunk's first edit in canonical order, if any.
    #[cfg(feature = "terminal")]
    #[inline]
    pub(crate) const fn first_edit(&self) -> Option<Edit<'a>> {
      if self.edit_count > 0 {
        Some(self.edits[self.first_edit])
      } else {
        None
      }
    }

    /// Visits every edit belonging to this hunk in canonical order.
    #[cfg(feature = "terminal")]
    pub(crate) fn for_each_edit(&self, mut visit: impl FnMut(Edit<'a>)) {
      let mut current = Some(self.first_edit);
      for _ in 0..self.edit_count {
        let Some(idx) = current else {
          break;
        };
        visit(self.edits[idx]);
        current = next_edit_in(self.edits, self.source_idx, Some(idx));
      }
    }

    /// Calls `visit` with the clipped span of each edit in this hunk that touches `line`.
    #[cfg(feature = "terminal")]
    pub(crate) fn for_each_touching_span(&self, line: Line<'a>, mut visit: impl FnMut(Span)) {
      let line_start = line.span().start();
      let line_end = line.span().end();
      let line_full_end = line_end + line.line_break().map_or(0, |lb| lb.byte_len());
      self.for_each_edit(|edit| {
        let span = edit.span();
        let touches = if span.is_empty() {
          span.start() >= line_start && span.start() <= line_end
        } else {
          span.start() < line_full_end && span.end() > line_start
        };
        if touches {
          let lo = span.start().clamp(line_start, line_end);
          let hi = span.end().clamp(line_start, line_end).max(lo);
          visit(Span::new(lo, hi));
        }
      });
    }

    /// Returns whether any non-empty edit in this hunk removes any byte overlapping `start..end`.
    #[cfg(feature = "terminal")]
    pub(crate) fn is_removed(&self, start: usize, end: usize) -> bool {
      self.edits.iter().any(|edit| {
        usize::try_from(edit.source()).ok() == Some(self.source_idx)
          && !edit.span().is_empty()
          && edit.span().start() >= self.old_start
          && edit.span().end() <= self.old_end
          && edit.span().start() < end
          && edit.span().end() > start
      })
    }

    /// Streams `line.text()` as coalesced unchanged and removed segments.
    #[cfg(feature = "html")]
    pub(crate) fn old_segments(&self, line: Line<'a>) -> OldSegments<'a> {
      OldSegments {
        hunk: *self,
        line,
        pos: line.span().start(),
        end: line.span().end(),
      }
    }

    /// Creates a [`PieceCursor`] positioned at the start of this hunk's new text.
    fn new_cursor(&self) -> PieceCursor<'a> {
      PieceCursor::new(PieceIter {
        source: self.source,
        edits: self.edits,
        source_idx: self.source_idx,
        src_pos: self.old_start,
        old_end: self.old_end,
        current_edit: (self.edit_count > 0).then_some(self.first_edit),
        remaining_edits: self.edit_count,
        phase: PiecePhase::BeforeEdit,
      })
    }
  }

  /// Iterator over coalesced unchanged / removed slices of one old suggestion line.
  #[cfg(feature = "html")]
  pub(crate) struct OldSegments<'a> {
    hunk: Hunk<'a>,
    line: Line<'a>,
    pos: usize,
    end: usize,
  }

  #[cfg(feature = "html")]
  impl<'a> Iterator for OldSegments<'a> {
    type Item = OldSegment<'a>;

    fn next(&mut self) -> Option<OldSegment<'a>> {
      if self.pos >= self.end {
        return None;
      }
      let line_start = self.line.span().start();
      let text = self.line.text();

      // Find the earliest non-empty removal span overlapping `self.pos..self.end`.
      let mut covering_end: Option<usize> = None;
      let mut next_removal_start: Option<usize> = None;
      for edit in self.hunk.edits {
        if usize::try_from(edit.source()).ok() != Some(self.hunk.source_idx) {
          continue;
        }
        let span = edit.span();
        if span.is_empty() || span.end() <= self.pos || span.start() >= self.end {
          continue;
        }
        if span.start() <= self.pos {
          let end = span.end().min(self.end);
          covering_end = Some(covering_end.map_or(end, |prev| prev.max(end)));
        } else {
          let start = span.start();
          next_removal_start = Some(next_removal_start.map_or(start, |prev| prev.min(start)));
        }
      }

      if let Some(mut run_end) = covering_end {
        // Extend through any touching removal edits so adjacent deletions stay one `<del>`.
        loop {
          let mut extended = run_end;
          for edit in self.hunk.edits {
            if usize::try_from(edit.source()).ok() != Some(self.hunk.source_idx) {
              continue;
            }
            let span = edit.span();
            if !span.is_empty() && span.start() <= run_end && span.end() > extended {
              extended = span.end().min(self.end);
            }
          }
          if extended == run_end {
            break;
          }
          run_end = extended;
        }
        let from = self.pos - line_start;
        let to = run_end - line_start;
        self.pos = run_end;
        return Some(OldSegment {
          text: &text[from..to],
          removed: true,
        });
      }

      let run_end = next_removal_start.map_or(self.end, |s| s.min(self.end));
      let from = self.pos - line_start;
      let to = run_end - line_start;
      self.pos = run_end;
      Some(OldSegment {
        text: &text[from..to],
        removed: false,
      })
    }
  }

  /// A replayable handle to one line of a hunk's new text, carrying zero heap allocations.
  #[derive(Clone, Copy)]
  pub(crate) struct NewRow<'a> {
    cursor: PieceCursor<'a>,
  }

  impl<'a> NewRow<'a> {
    /// Streams the segments of this row up to (and excluding) its line break.
    #[inline]
    pub(crate) const fn segments(&self) -> RowSegments<'a> {
      RowSegments {
        cursor: self.cursor,
        done: false,
      }
    }

    /// Returns whether this row's concatenated text equals `expected`.
    fn eq_str(&self, mut expected: &str) -> bool {
      for segment in self.segments() {
        let Some(rest) = expected.strip_prefix(segment.text) else {
          return false;
        };
        expected = rest;
      }
      expected.is_empty()
    }
  }

  /// Iterator over the [`Segment`]s of one [`NewRow`].
  #[derive(Clone, Copy)]
  pub(crate) struct RowSegments<'a> {
    cursor: PieceCursor<'a>,
    done: bool,
  }

  impl<'a> Iterator for RowSegments<'a> {
    type Item = Segment<'a>;

    fn next(&mut self) -> Option<Segment<'a>> {
      if self.done {
        return None;
      }
      self.cursor.ensure();
      let piece = self.cursor.cur?;
      if let Some(break_at) = find_line_break(piece.text.as_bytes()) {
        self.done = true;
        if break_at == 0 {
          return None;
        }
        return Some(Segment {
          text: &piece.text[..break_at],
          origin: piece.origin,
        });
      }
      self.cursor.cur = None;
      Some(Segment {
        text: piece.text,
        origin: piece.origin,
      })
    }
  }

  /// One row emitted by [`walk_input_rows`] for a suggestion block.
  #[derive(Clone, Copy)]
  pub(crate) enum RowEvent<'a> {
    /// Unchanged context line before, between, or after hunks.
    Context(Line<'a>),
    /// Elision gap row between hunks or inside a long run of removed rows.
    Gap,
    /// Form A: single-line insertion (new row + `+` marker row in terminal, `painty-added` in HTML).
    Insert {
      #[cfg(feature = "terminal")]
      hunk: Hunk<'a>,
      number: u64,
      row: NewRow<'a>,
    },
    /// Form B: single-line removal inside content (old row + `-` marker row in terminal,
    /// `painty-removed` in HTML).
    Remove { hunk: Hunk<'a>, line: Line<'a> },
    /// Form C old row (`-` wall in terminal, `painty-removed` in HTML).
    Old { hunk: Hunk<'a>, line: Line<'a> },
    /// Form C new row (`+` wall in terminal, `painty-added` in HTML).
    New {
      #[cfg(feature = "terminal")]
      hunk: Hunk<'a>,
      number: u64,
      /// `true` iff this new row stands for `hunk.first_line()`, so terminal windowing opens it at
      /// the same byte offset as `hunk.first_line()`.
      #[cfg(feature = "terminal")]
      is_first_line: bool,
      row: NewRow<'a>,
    },
  }

  /// Walks every row of one input's suggestion block in display order, invoking `visit` for each row.
  ///
  /// Precondition: `fits(edits, inputs)` holds and `source_idx` has at least one edit in `edits`.
  /// If every hunk in `source_idx` trims to zero rows (for example, a no-op or line-break-only
  /// change), `visit` is never called.
  pub(crate) fn walk_input_rows<'a, E>(
    edits: &'a [Edit<'a>],
    source_idx: usize,
    source: Source<'a>,
    context_before: u64,
    context_after: u64,
    mut visit: impl FnMut(RowEvent<'a>) -> Result<(), E>,
  ) -> Result<(), E> {
    let mut walk = Walk::new(source);
    let mut next = next_edit_in(edits, source_idx, None);
    let mut prev_hunk: Option<Hunk<'a>> = None;

    while let Some(hunk) = next_nonempty_hunk(edits, source_idx, source, &mut walk, &mut next) {
      if let Some(previous) = prev_hunk {
        emit_between(
          source,
          previous.last_line,
          hunk.first_line,
          context_before,
          context_after,
          &mut visit,
        )?;
      } else if context_before > 0 {
        emit_leading_context(source, hunk.first_line, context_before, &mut visit)?;
      }

      emit_hunk(source, hunk, &mut visit)?;
      prev_hunk = Some(hunk);
    }

    if let Some(last) = prev_hunk
      && context_after > 0
    {
      let until = elide::context_after(last.last_line.number(), context_after);
      let mut line = last.last_line;
      while line.number() < until {
        let Some(after) = source.line_after(line) else {
          break;
        };
        line = after;
        visit(RowEvent::Context(line))?;
      }
    }

    Ok(())
  }

  /// Emits context lines before the first hunk of an input.
  fn emit_leading_context<'a, E>(
    source: Source<'a>,
    first: Line<'a>,
    context_before: u64,
    visit: &mut impl FnMut(RowEvent<'a>) -> Result<(), E>,
  ) -> Result<(), E> {
    let from = elide::context_before(first.number(), context_before);
    let mut lead = first;
    while lead.number() > from {
      let Some(before) = source.line_before(lead) else {
        break;
      };
      lead = before;
    }
    while lead.number() < first.number() {
      visit(RowEvent::Context(lead))?;
      let Some(after) = source.line_after(lead) else {
        break;
      };
      lead = after;
    }
    Ok(())
  }

  /// Emits context lines and any elision gap between two consecutive hunks.
  fn emit_between<'a, E>(
    source: Source<'a>,
    previous: Line<'a>,
    next: Line<'a>,
    context_before: u64,
    context_after: u64,
    visit: &mut impl FnMut(RowEvent<'a>) -> Result<(), E>,
  ) -> Result<(), E> {
    match elide::between(
      previous.number(),
      next.number(),
      false,
      context_before,
      context_after,
    ) {
      elide::Between::All => {
        let mut line = previous;
        while line.number() + 1 < next.number() {
          let Some(after) = source.line_after(line) else {
            break;
          };
          line = after;
          visit(RowEvent::Context(line))?;
        }
      }
      elide::Between::Gap {
        after_previous,
        before_next,
      } => {
        let mut line = previous;
        while line.number() < after_previous {
          let Some(after) = source.line_after(line) else {
            break;
          };
          line = after;
          visit(RowEvent::Context(line))?;
        }

        let mut lead = next;
        while lead.number() > before_next {
          let Some(before) = source.line_before(lead) else {
            break;
          };
          lead = before;
        }

        if line.number() + 1 < lead.number() {
          visit(RowEvent::Gap)?;
        }
        while lead.number() < next.number() {
          visit(RowEvent::Context(lead))?;
          let Some(after) = source.line_after(lead) else {
            break;
          };
          lead = after;
        }
      }
    }
    Ok(())
  }

  /// Emits the rows of one non-empty [`Hunk`].
  fn emit_hunk<'a, E>(
    source: Source<'a>,
    hunk: Hunk<'a>,
    visit: &mut impl FnMut(RowEvent<'a>) -> Result<(), E>,
  ) -> Result<(), E> {
    match hunk.form {
      Form::Insert => {
        let cursor = hunk.new_cursor();
        visit(RowEvent::Insert {
          #[cfg(feature = "terminal")]
          hunk,
          number: hunk.first_line.number(),
          row: NewRow { cursor },
        })
      }
      Form::Remove => visit(RowEvent::Remove {
        hunk,
        line: hunk.first_line,
      }),
      Form::Replace => {
        let old_lo = u64::from(hunk.skip_first);
        let old_hi = hunk.old_total - u64::from(hunk.skip_last);
        if old_lo < old_hi {
          let rem_first = if hunk.skip_first {
            source.line_after(hunk.first_line)
          } else {
            Some(hunk.first_line)
          };
          let rem_last = last_old_line(source, hunk.last_line, hunk.old_total).and_then(|last| {
            if hunk.skip_last {
              source.line_before(last)
            } else {
              Some(last)
            }
          });
          if let (Some(first), Some(last)) = (rem_first, rem_last) {
            emit_old_rows(source, hunk, first, last, visit)?;
          }
        }

        let new_lo = u64::from(hunk.skip_first);
        let new_hi = hunk.new_total - u64::from(hunk.skip_last);
        if new_lo < new_hi {
          let mut cursor = hunk.new_cursor();
          let mut row_idx = 0u64;
          while cursor.peek_byte().is_some() {
            let row = NewRow { cursor };
            if row_idx >= new_lo && row_idx < new_hi {
              visit(RowEvent::New {
                #[cfg(feature = "terminal")]
                hunk,
                number: hunk.first_line.number() + row_idx,
                #[cfg(feature = "terminal")]
                is_first_line: row_idx == 0,
                row,
              })?;
            }
            if !advance_past_row(&mut cursor) {
              break;
            }
            row_idx += 1;
            if row_idx >= new_hi {
              break;
            }
          }
        }
        Ok(())
      }
    }
  }

  /// Emits old rows of a Form C hunk from `first..=last`, eliding long runs via
  /// `elide::between(first, last, true, 0, 0)`.
  fn emit_old_rows<'a, E>(
    source: Source<'a>,
    hunk: Hunk<'a>,
    first: Line<'a>,
    last: Line<'a>,
    visit: &mut impl FnMut(RowEvent<'a>) -> Result<(), E>,
  ) -> Result<(), E> {
    visit(RowEvent::Old { hunk, line: first })?;
    if first.number() >= last.number() {
      return Ok(());
    }
    match elide::between(first.number(), last.number(), true, 0, 0) {
      elide::Between::All => {
        let mut line = first;
        while line.number() < last.number() {
          let Some(after) = source.line_after(line) else {
            break;
          };
          line = after;
          visit(RowEvent::Old { hunk, line })?;
        }
      }
      elide::Between::Gap {
        after_previous,
        before_next,
      } => {
        let mut line = first;
        while line.number() < after_previous {
          let Some(after) = source.line_after(line) else {
            break;
          };
          line = after;
          visit(RowEvent::Old { hunk, line })?;
        }
        visit(RowEvent::Gap)?;
        let mut lead = last;
        while lead.number() > before_next {
          let Some(before) = source.line_before(lead) else {
            break;
          };
          lead = before;
        }
        loop {
          visit(RowEvent::Old { hunk, line: lead })?;
          if lead.number() >= last.number() {
            break;
          }
          let Some(after) = source.line_after(lead) else {
            break;
          };
          lead = after;
        }
      }
    }
    Ok(())
  }

  /// Advances `next` and returns the next hunk for `source_idx` that produces at least one row.
  fn next_nonempty_hunk<'a>(
    edits: &'a [Edit<'a>],
    source_idx: usize,
    source: Source<'a>,
    walk: &mut Walk<'a>,
    next: &mut Option<usize>,
  ) -> Option<Hunk<'a>> {
    while let Some(first_edit) = *next {
      let hunk = build_hunk(edits, source_idx, source, walk, first_edit, next);
      let has_rows = match hunk.form {
        Form::Insert | Form::Remove => true,
        Form::Replace => {
          let old_drawn = hunk
            .old_total
            .saturating_sub(u64::from(hunk.skip_first) + u64::from(hunk.skip_last));
          let new_drawn = hunk
            .new_total
            .saturating_sub(u64::from(hunk.skip_first) + u64::from(hunk.skip_last));
          old_drawn > 0 || new_drawn > 0
        }
      };
      if has_rows {
        return Some(hunk);
      }
    }
    None
  }

  /// Resolves the first and last line touched by one validated `edit`.
  fn edit_lines<'a>(walk: &mut Walk<'a>, edit: Edit<'a>) -> (Line<'a>, Line<'a>) {
    let span = edit.span();
    let first = walk.opens_on(span.start());
    let last = if span.is_empty() {
      first
    } else {
      walk.closes_on(span.end())
    };
    (first, last)
  }

  /// Builds one hunk starting at `first_edit`, advancing `next` past all edits absorbed into it.
  fn build_hunk<'a>(
    edits: &'a [Edit<'a>],
    source_idx: usize,
    source: Source<'a>,
    walk: &mut Walk<'a>,
    first_edit: usize,
    next: &mut Option<usize>,
  ) -> Hunk<'a> {
    let (first_line, mut last_line) = edit_lines(walk, edits[first_edit]);
    let mut edit_count = 1usize;
    let mut lookahead = next_edit_in(edits, source_idx, Some(first_edit));

    loop {
      while let Some(idx) = lookahead {
        let (cand_first, cand_last) = edit_lines(walk, edits[idx]);
        if cand_first.number() <= last_line.number() {
          if cand_last.number() > last_line.number() {
            last_line = cand_last;
          }
          edit_count += 1;
          lookahead = next_edit_in(edits, source_idx, Some(idx));
        } else {
          break;
        }
      }

      // Rule 4: if the old text ends in a break, and the new text is not empty and does not end in
      // one, absorb the following line (if any) so joined lines are shown together.
      if last_line.line_break().is_some() {
        let old_start = first_line.span().start();
        let old_end = last_line.span().end() + last_line.line_break().map_or(0, |lb| lb.byte_len());
        let trailing = last_new_byte(PieceIter {
          source,
          edits,
          source_idx,
          src_pos: old_start,
          old_end,
          current_edit: Some(first_edit),
          remaining_edits: edit_count,
          phase: PiecePhase::BeforeEdit,
        });
        let joins_next = match trailing {
          Some(b'\n') | None => false,
          Some(b'\r') => {
            next_post_edit_byte(source, edits, source_idx, old_end, lookahead) == Some(b'\n')
          }
          Some(_) => true,
        };
        if joins_next && let Some(following) = source.line_after(last_line) {
          last_line = following;
          continue;
        }
      }
      break;
    }

    *next = lookahead;

    let old_start = first_line.span().start();
    let old_end = last_line.span().end() + last_line.line_break().map_or(0, |lb| lb.byte_len());
    let old_total = if last_line.text().is_empty() && last_line.line_break().is_none() {
      last_line.number() - first_line.number()
    } else {
      last_line.number() - first_line.number() + 1
    };

    let form = classify_form(
      edits, source_idx, first_edit, edit_count, first_line, last_line,
    );

    let mut hunk = Hunk {
      source,
      edits,
      source_idx,
      first_line,
      last_line,
      old_start,
      old_end,
      first_edit,
      edit_count,
      form,
      old_total,
      new_total: 0,
      skip_first: false,
      skip_last: false,
    };

    if form == Form::Replace {
      let mut cursor = hunk.new_cursor();
      let mut first_new: Option<NewRow<'a>> = None;
      let mut last_new: Option<NewRow<'a>> = None;
      let mut new_total = 0u64;
      while cursor.peek_byte().is_some() {
        let row = NewRow { cursor };
        if first_new.is_none() {
          first_new = Some(row);
        }
        last_new = Some(row);
        new_total += 1;
        if !advance_past_row(&mut cursor) {
          break;
        }
      }
      hunk.new_total = new_total;

      if old_total > 0
        && new_total > 0
        && let Some(first_row) = first_new
        && first_row.eq_str(first_line.text())
      {
        hunk.skip_first = true;
      }

      let rem_old = old_total - u64::from(hunk.skip_first);
      let rem_new = new_total - u64::from(hunk.skip_first);
      if rem_old > 0
        && rem_new > 0
        && let (Some(last_old), Some(last_row)) =
          (last_old_line(source, last_line, old_total), last_new)
        && last_row.eq_str(last_old.text())
      {
        hunk.skip_last = true;
      }
    } else {
      hunk.new_total = 1;
    }

    hunk
  }

  /// Returns the final old row's [`Line`] when `old_total > 0`.
  fn last_old_line<'a>(
    source: Source<'a>,
    last_line: Line<'a>,
    old_total: u64,
  ) -> Option<Line<'a>> {
    if old_total == 0 {
      return None;
    }
    if last_line.text().is_empty() && last_line.line_break().is_none() {
      source.line_before(last_line)
    } else {
      Some(last_line)
    }
  }

  /// Classifies a hunk into Form A (`Insert`), Form B (`Remove`), or Form C (`Replace`).
  fn classify_form(
    edits: &[Edit<'_>],
    source_idx: usize,
    first_edit: usize,
    edit_count: usize,
    first_line: Line<'_>,
    last_line: Line<'_>,
  ) -> Form {
    if first_line.number() != last_line.number() {
      return Form::Replace;
    }
    let line_content_end = first_line.span().end();

    let mut all_insert_no_break = true;
    let mut any_nonempty_insert = false;
    let mut all_remove_in_content = true;

    let mut current = Some(first_edit);
    for _ in 0..edit_count {
      let Some(idx) = current else {
        break;
      };
      let edit = edits[idx];
      let span = edit.span();
      let repl = edit.replacement();

      if !span.is_empty() || repl.contains(['\n', '\r']) {
        all_insert_no_break = false;
      }
      if !repl.is_empty() {
        any_nonempty_insert = true;
      }

      if span.is_empty() || !repl.is_empty() || span.end() > line_content_end {
        all_remove_in_content = false;
      }

      current = next_edit_in(edits, source_idx, Some(idx));
    }

    if all_insert_no_break && any_nonempty_insert {
      Form::Insert
    } else if all_remove_in_content {
      Form::Remove
    } else {
      Form::Replace
    }
  }

  /// Returns the first byte of the post-edit text at or after `pos`, accounting for edits starting
  /// at `pos` (for detecting when a trailing `\r` fuses with a following `\n` into one CRLF break).
  fn next_post_edit_byte(
    source: Source<'_>,
    edits: &[Edit<'_>],
    source_idx: usize,
    mut pos: usize,
    mut lookahead: Option<usize>,
  ) -> Option<u8> {
    while let Some(idx) = lookahead {
      let edit = edits[idx];
      if edit.span().start() > pos {
        break;
      }
      if let Some(&first) = edit.replacement().as_bytes().first() {
        return Some(first);
      }
      pos = edit.span().end();
      lookahead = next_edit_in(edits, source_idx, Some(idx));
    }
    source.text().as_bytes().get(pos).copied()
  }

  /// Returns the final byte of a piece stream, or `None` if the stream is empty.
  fn last_new_byte(mut iter: PieceIter<'_>) -> Option<u8> {
    let mut last = None;
    while let Some(piece) = iter.next() {
      if let Some(&byte) = piece.text.as_bytes().last() {
        last = Some(byte);
      }
    }
    last
  }

  /// Returns the byte offset of the first `\n` or `\r` in `bytes`.
  #[inline]
  fn find_line_break(bytes: &[u8]) -> Option<usize> {
    bytes.iter().position(|&b| b == b'\n' || b == b'\r')
  }

  /// Advances `cursor` across one row and its terminating line break (including a `\r` followed by
  /// `\n` across a piece boundary). Returns `false` if `cursor` was already at EOF.
  fn advance_past_row(cursor: &mut PieceCursor<'_>) -> bool {
    if cursor.peek_byte().is_none() {
      return false;
    }
    loop {
      cursor.ensure();
      let Some(piece) = cursor.cur else {
        return true;
      };
      if let Some(break_at) = find_line_break(piece.text.as_bytes()) {
        let break_byte = piece.text.as_bytes()[break_at];
        cursor.consume_bytes(break_at + 1);
        if break_byte == b'\r' && cursor.peek_byte() == Some(b'\n') {
          cursor.consume_bytes(1);
        }
        return true;
      }
      cursor.cur = None;
    }
  }

  #[derive(Clone, Copy)]
  enum PiecePhase {
    BeforeEdit,
    Replacement,
    Tail,
    Done,
  }

  #[derive(Clone, Copy)]
  struct RawPiece<'a> {
    text: &'a str,
    origin: PieceOrigin,
  }

  #[derive(Clone, Copy)]
  struct PieceIter<'a> {
    source: Source<'a>,
    edits: &'a [Edit<'a>],
    source_idx: usize,
    src_pos: usize,
    old_end: usize,
    current_edit: Option<usize>,
    remaining_edits: usize,
    phase: PiecePhase,
  }

  impl<'a> PieceIter<'a> {
    fn next(&mut self) -> Option<RawPiece<'a>> {
      loop {
        match self.phase {
          PiecePhase::BeforeEdit => {
            if self.remaining_edits == 0 {
              self.phase = PiecePhase::Tail;
              continue;
            }
            let idx = self.current_edit?;
            let edit = self.edits[idx];
            let start = edit.span().start();
            self.phase = PiecePhase::Replacement;
            if start > self.src_pos {
              let from = self.src_pos;
              let text = &self.source.text()[from..start];
              self.src_pos = start;
              return Some(RawPiece {
                text,
                origin: PieceOrigin::Source {
                  #[cfg(feature = "terminal")]
                  start: from,
                },
              });
            }
          }
          PiecePhase::Replacement => {
            let idx = self.current_edit?;
            let edit = self.edits[idx];
            self.src_pos = edit.span().end();
            self.remaining_edits -= 1;
            self.current_edit = if self.remaining_edits > 0 {
              next_edit_in(self.edits, self.source_idx, Some(idx))
            } else {
              None
            };
            self.phase = if self.remaining_edits > 0 {
              PiecePhase::BeforeEdit
            } else {
              PiecePhase::Tail
            };
            let repl = edit.replacement();
            if !repl.is_empty() {
              return Some(RawPiece {
                text: repl,
                origin: PieceOrigin::Edit {
                  #[cfg(feature = "terminal")]
                  span: edit.span(),
                },
              });
            }
          }
          PiecePhase::Tail => {
            self.phase = PiecePhase::Done;
            if self.src_pos < self.old_end {
              let from = self.src_pos;
              let text = &self.source.text()[from..self.old_end];
              self.src_pos = self.old_end;
              return Some(RawPiece {
                text,
                origin: PieceOrigin::Source {
                  #[cfg(feature = "terminal")]
                  start: from,
                },
              });
            }
          }
          PiecePhase::Done => return None,
        }
      }
    }
  }

  #[derive(Clone, Copy)]
  struct PieceCursor<'a> {
    iter: PieceIter<'a>,
    cur: Option<RawPiece<'a>>,
  }

  impl<'a> PieceCursor<'a> {
    const fn new(iter: PieceIter<'a>) -> Self {
      Self { iter, cur: None }
    }

    fn ensure(&mut self) {
      if self.cur.is_none() {
        self.cur = self.iter.next();
      }
    }

    fn peek_byte(&mut self) -> Option<u8> {
      self.ensure();
      self.cur.map(|piece| piece.text.as_bytes()[0])
    }

    fn consume_bytes(&mut self, count: usize) {
      if let Some(mut piece) = self.cur {
        if count >= piece.text.len() {
          self.cur = None;
        } else {
          piece.text = &piece.text[count..];
          #[cfg(feature = "terminal")]
          if let PieceOrigin::Source { start } = &mut piece.origin {
            *start += count;
          }
          self.cur = Some(piece);
        }
      }
    }
  }
}
