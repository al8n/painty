use core::fmt;

use unicode_segmentation::{GraphemeCursor, GraphemeIndices, UnicodeSegmentation};
use unicode_width::UnicodeWidthStr;

use crate::{Line, Span};

/// A validated distance between tab stops, clamped to `1..=LineCells::max_tab_width()`.
///
/// Constructing this type is the single place tab widths are clamped; every internal reader accepts
/// `TabWidth` rather than a raw `u64`, so placing and writing cannot diverge and zero cannot reach
/// `%`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct TabWidth(u64);

impl TabWidth {
  /// Clamps a caller-supplied tab width into `1..=LineCells::max_tab_width()`.
  #[inline]
  pub(crate) const fn clamp(raw: u64) -> Self {
    // What the clamp buys is a property of the NUMBER, and nothing else here says what the number
    // has to be. Every other statement about the ceiling — this crate's and its tests' alike — is
    // written in terms of the function that returns it, and `tab_width() <= max_tab_width()` is as
    // true at `u64::MAX` as it is at 256: raise the ceiling and every one of them still holds while
    // everything they were describing is gone. So the requirement is stated here, against a
    // literal, where a wider ceiling has to argue with it rather than walk past it.
    //
    // Three things want the number small. One tab expands to `tab_width` writes in
    // `write_expanded`, so a large ceiling is a hang rather than a wide tab. The column arithmetic
    // adds it to a column, and `u64::MAX` panicked in `column_at` before this clamp existed. And
    // it is converted to a `usize` where an expansion is measured, which is exact for anything
    // under `u16::MAX` on every target, 16-bit included.
    //
    // The value itself is pinned in `tests::a_tab_width_is_bounded_at_both_ends`, which is where a
    // deliberate change has to be made a second time.
    const _: () = assert!(LineCells::max_tab_width() <= u16::MAX as u64);

    let max = LineCells::max_tab_width();
    if raw == 0 {
      Self(1)
    } else if raw > max {
      Self(max)
    } else {
      Self(raw)
    }
  }

  /// The default clamped tab width ([`LineCells::default_tab_width`]).
  #[inline]
  pub(crate) const fn default() -> Self {
    Self::clamp(LineCells::default_tab_width())
  }

  /// Returns the clamped tab width in display cells (`1..=LineCells::max_tab_width()`).
  #[inline]
  pub(crate) const fn get(self) -> u64 {
    self.0
  }
}

/// One source line, measured in the cells a fixed-width terminal will give it.
///
/// # Three units, and this is the third
///
/// A **byte offset** indexes the caller's text. A **character column** counts characters, and is
/// what [`Line::column_at`] reports. A **display column** counts the cells a terminal actually
/// paints, and it agrees with neither: a CJK ideograph is one character in two cells, a combining
/// mark is one character in none, and a tab is one character in however many cells the next tab
/// stop is away.
///
/// # The model, and what it promises
///
/// > A line is its sequence of UAX#29 extended grapheme clusters, after painty's sanitization. Each
/// > cluster occupies exactly `unicode-width`'s width of that cluster **measured in isolation**. A
/// > byte offset's column is one plus the cells of the whole clusters before it. A span widens
/// > outward to cluster boundaries. Cross-cluster width adjustments — `unicode-width`'s
/// > string-level script ligatures — are **rejected by specification**, because no
/// > cursor-addressable terminal can implement them: a grid device must have a definite cursor
/// > position between any two characters it receives, and the first cluster has closed and may
/// > already have been reported past before the second arrives.
///
/// **What that promises.** painty places markers in the logical cell grid of a grapheme-aware
/// fixed-width terminal. A marker covers exactly the cells of every cluster its span touches, and
/// on a terminal that advances the cursor per grapheme cluster the marker row aligns with the
/// source row cell for cell.
///
/// **Four things it does not promise**, each a real limit rather than a gap to close later:
///
/// 1. **Agreement with `unicode-width`'s whole-string width.** Its cross-cluster script ligatures
///    describe shaped text, not a cell grid. [`width`](Self::width) is the sum of the clusters'
///    widths and is not obliged to equal `str::width` of the same line — on current data six
///    families differ, and they are pinned at both values in the tests.
/// 2. **Visual alignment under bidi reordering.** Columns are logical. A terminal that reorders an
///    RTL run moves glyphs after painty has written both rows; no column model can place a caret
///    under a visually reordered glyph. This is where every grid diagnostic tool stands.
/// 3. **Font shaping and ligation.** A font may draw `لا`, or `=>`, as one glyph across the cells
///    the grid allotted. Underlining half of such a pair marks that half's cell — deliberately: the
///    two code points are two addressable source positions, and collapsing them would erase a
///    distinction the caller's span made.
/// 4. **Legacy per-codepoint cell counts.** On wcwidth-era terminals a ZWJ emoji sequence occupies
///    more cells than its cluster width, so markers after one sit left of the glyphs there. painty
///    matches where terminals are converging, not where they have been.
///
/// Two consequences the model settles rather than leaves open: a zero-width cluster occupies no
/// cell, and a marker for it is the never-empty caret on the following unit's cell; an empty span
/// at or inside a cluster anchors to the whole of that cluster.
///
/// Resolution stays free of this on purpose — measuring cells needs a Unicode table, and layer 2
/// has no dependencies. So the conversion lives here, behind the `terminal` feature, and it is
/// built **on** layer 2's answers rather than beside them: everything below is a function of the
/// text slices [`Line`] and [`RegionLine`](crate::RegionLine) already hand out, so no line, column
/// or span is ever recomputed here.
///
/// # What a display column is defined to be
///
/// `1` plus the cells of the whole grapheme clusters *before* an offset. Clusters, not characters
/// and not prefixes: a terminal draws a cluster or it draws none of it, so an offset in the middle
/// of one reports where that cluster begins. Which is where a cluster ends is UAX#29's question and
/// is asked of `unicode-segmentation` rather than inferred here — two rounds of review found two
/// different home-grown answers, and both put a marker in the wrong cell.
///
/// ```
/// use painty::{Source, terminal::LineCells};
///
/// let source = Source::new("\tabc");
/// let cells = LineCells::new(source.line(1).unwrap(), 4);
///
/// // The tab occupies whatever reaches the next stop, so `a` is not in column 2.
/// assert_eq!(cells.column_at(0), 1);
/// assert_eq!(cells.column_at(1), 5);
/// assert_eq!(cells.width(), 7);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LineCells<'a> {
  line: Line<'a>,
  tab_width: TabWidth,
}

impl<'a> LineCells<'a> {
  /// Measures `line` against a tab stop every `tab_width` cells.
  ///
  /// The tab width is caller-supplied and multiplies into every later column, so it is bounded at
  /// both ends rather than trusted. Zero would leave a tab advancing nowhere. The ceiling is
  /// [`max_tab_width`](Self::max_tab_width): an unbounded width overflows the column arithmetic —
  /// `u64::MAX` panicked here — and makes [`write_expanded`](Self::write_expanded) emit that many
  /// spaces, which is a hang rather than a wide tab.
  #[inline]
  #[must_use]
  pub const fn new(line: Line<'a>, tab_width: u64) -> Self {
    Self::from_clamped(line, TabWidth::clamp(tab_width))
  }

  /// Measures `line` against an already clamped [`TabWidth`].
  #[inline]
  pub(crate) const fn from_clamped(line: Line<'a>, tab_width: TabWidth) -> Self {
    Self { line, tab_width }
  }

  /// The furthest apart tab stops may be placed.
  ///
  /// Not a taste: the width is caller-supplied and multiplies into every column, so it needs a
  /// ceiling for the arithmetic to be total. Wider than any terminal anybody uses, and small
  /// enough that expanding a line of tabs cannot become a hang. A function rather than a
  /// `pub const` for the reason [`default_tab_width`](Self::default_tab_width) is one.
  #[inline]
  #[must_use]
  pub const fn max_tab_width() -> u64 {
    256
  }

  /// The tab width used when a caller has no reason to choose one.
  ///
  /// A function rather than a `pub const`, so that the same function-pointer ascription pins it as
  /// pins everything else: a constant cannot be named by a `fn(..) -> ..` type, and one member is
  /// not worth a second pinning mechanism.
  #[inline]
  #[must_use]
  pub const fn default_tab_width() -> u64 {
    4
  }

  /// Returns the line being measured.
  #[inline]
  pub const fn line(&self) -> Line<'a> {
    self.line
  }

  /// Returns the distance between tab stops, in cells.
  ///
  /// `u64` by rule 1 of [the numeric widths](crate#numeric-widths): a measure in painty's own
  /// rendered geometry, which is what that rule widened to cover.
  #[inline]
  pub const fn tab_width(&self) -> u64 {
    self.tab_width.get()
  }

  /// Returns the 1-based display column where `offset`'s **placement unit** begins.
  ///
  /// Total, and clamping: an offset before the line answers `1`, an offset past its content answers
  /// one past the last cell, and an offset inside a unit answers where that unit starts, because
  /// that is where a terminal draws the whole of it.
  pub fn column_at(&self, offset: usize) -> u64 {
    let offset = self.clamp(offset);
    let mut last = 1;
    for unit in self.units() {
      if offset < unit.end {
        return unit.column;
      }
      last = unit.column + unit.cells;
    }
    last
  }

  /// Returns how many cells the whole line occupies.
  #[inline]
  pub fn width(&self) -> u64 {
    self
      .units()
      .last()
      .map_or(0, |unit| unit.column + unit.cells - 1)
  }

  /// Returns the display columns a span must be marked at, widened to whole units.
  ///
  /// A span reaching into a unit is widened to the whole of it, because a terminal has no way to
  /// draw part of one. Without that, a span over an interior component of a joined emoji has equal
  /// start and end columns, and the marker lands on whatever follows the cluster.
  pub fn columns_for(&self, span: Span) -> core::ops::Range<u64> {
    let start = self.clamp(span.start());
    let end = self.clamp(span.end());
    let mut first = None;
    let mut last = None;
    for unit in self.units() {
      // Half-open, except that a unit exactly at an empty span's offset still anchors it.
      let touches = unit.start < end || (unit.start <= start && start < unit.end);
      if touches && unit.end > start {
        first.get_or_insert(unit.column);
        last = Some(unit.column + unit.cells);
      }
    }
    match (first, last) {
      (Some(from), Some(to)) => from..to,
      _ => {
        let at = self.column_at(start);
        at..at
      }
    }
  }

  /// Returns how many cells the text between two byte offsets occupies, widened to whole units.
  #[inline]
  pub fn cells_between(&self, start: usize, end: usize) -> u64 {
    let columns = self.columns_for(Span::new(start, end));
    columns.end - columns.start
  }

  /// Returns whether `at` begins a grapheme cluster with at least one display cell within
  /// `budget_bytes`.
  pub(crate) fn starts_visible_cluster(&self, at: usize, budget_bytes: u64) -> bool {
    let text = self.line.text();
    let cap = usize::try_from(budget_bytes).unwrap_or(usize::MAX);
    if at >= text.len() || at >= cap || !text.is_char_boundary(at) {
      return false;
    }
    let mut end = cap.min(text.len());
    while end > at && !text.is_char_boundary(end) {
      end -= 1;
    }
    if at >= end {
      return false;
    }
    let window = &text[..end];
    let mut cursor = GraphemeCursor::new(at, window.len(), true);
    if !cursor.is_boundary(window, 0).unwrap_or(false) {
      return false;
    }
    let Some(cluster_end) = cursor.next_boundary(window, 0).ok().flatten() else {
      return false;
    };
    if end < text.len() && cluster_end == end {
      return false;
    }
    let cluster = &window[at..cluster_end];
    cluster == "\t" || width_of(cluster) > 0
  }

  /// Writes the line as a terminal is to draw it: tabs expanded to spaces, control characters
  /// replaced by a visible stand-in.
  ///
  /// Walks the same units [`column_at`](Self::column_at) does rather than re-deriving the tab
  /// arithmetic, so the two cannot drift: an underline is placed under the text this writes only
  /// because both are the same walk.
  ///
  /// Source text is caller-supplied and an ESC in it is an instruction to the terminal, so it does
  /// not reach one: `\x1b[38;5;196m` in a file would otherwise colour the rest of the frame. Each
  /// C0 character is written as its Control Pictures glyph — ESC reads as `␛` — DEL as `␡`, and C1,
  /// which has none, as the replacement character. A substitution and not a deletion, because a
  /// reader has to be able to see that something was there, and every stand-in is one cell so
  /// nothing placed against this line moves. It happens here rather than in the renderer because
  /// here is where the same walk measures it.
  ///
  /// Writes the whole line, however wide it is. A caller drawing its own excerpt owns the size of
  /// what it asked for; [`Terminal`](super::Terminal) bounds what IT draws instead — see
  /// [`Terminal::max_source_bytes`](super::Terminal::max_source_bytes).
  pub fn write_expanded(&self, out: &mut impl fmt::Write) -> fmt::Result {
    self.write_expanded_upto(&mut Plain(out), self.line.text().len())
  }

  /// Everything the renderer needs about one line and every mark on it, in a single walk that
  /// stops at `budget`.
  ///
  /// # Why this is one function and not three
  ///
  /// The obvious shape — ask [`columns_for`](Self::columns_for) for the exact span columns, then
  /// clip them to a separately computed stop — does work proportional to the WHOLE LINE for a span
  /// that is not going to be drawn at all. A span starting past the ceiling walked twenty million
  /// units to place one caret under an elision mark. So the budget is applied to the walk rather
  /// than to its result.
  ///
  /// Four things come out together because they have to agree. The stop is not the ceiling — a unit
  /// is drawn whole or not at all, and a tab can be 256 cells — the elision mark sits at
  /// `visible + 1`, and the marker row is placed against that same column. Two callers each
  /// deciding where the row ended would put the caret past the row.
  ///
  /// # Why it is one walk and not one per mark
  ///
  /// A line is DRAWN once, so it is WALKED once. Placing k marks by calling this k times would
  /// segment the window k times, and — the sharper half — would take the row's stop from whichever
  /// call the caller happened to keep. That the k answers agree today is a property of this
  /// implementation rather than of the type: the stop depends only on the budget, and a later edit
  /// that made it depend on the span would put the carets against a row nobody drew. One call
  /// produces one [`Row`] and every mark is placed against it, so there is nothing to agree about.
  ///
  /// The marks come in and their columns go out **on the same values**, for the same reason. A
  /// slice of spans in and a slice of columns out would have to be lined up by index, and an index
  /// that has to line up is a rule the type is not making.
  ///
  /// # The stop is a BYTE OFFSET, and that is the point
  ///
  /// [`drawn_end`](Row::drawn_end) is what the writer replays to, rather than a cell count it
  /// re-derives a stop from. Handing it a cell count is what let zero-width clusters through: a run
  /// of U+200B advances no cells, so a cell check never trips, and the writer walked and emitted the
  /// whole line while the geometry thought it had stopped. Two walks with different stopping rules
  /// is how that class recurs, so there is one rule and it produces one number.
  ///
  /// Inside the window the answer is [`columns_for`](Self::columns_for)'s, exactly; the tests hold
  /// the two together over the corpus so that bounding the walk cannot quietly change the geometry.
  pub(crate) fn place_marks<T>(&self, marks: &mut [Mark<T>], budget: Budget) -> Row {
    // Clamped here rather than where a mark was built, so a mark carries no line of its own and
    // cannot have been measured against a different one.
    for mark in marks.iter_mut() {
      let start = self.clamp(mark.covered.start());
      let end = self.clamp(mark.covered.end()).max(start);
      mark.within = start..end;
      mark.first = None;
      mark.last = None;
      mark.anchor = None;
      mark.in_window = false;
      mark.columns = 0..0;
    }

    let text = self.line.text();
    let byte_cap = usize::try_from(budget.bytes).unwrap_or(usize::MAX);

    // Fast path: when the whole line fits within both the byte budget and the cell width, place
    // every mark in a single pass with no cuts and no elision markers.
    if text.len() <= byte_cap {
      let mut drawn = 0u64;
      let mut fits = true;
      for unit in Units::from_column(text, self.tab_width, 1) {
        if budget.cells - drawn < unit.cells {
          fits = false;
          break;
        }
        for mark in marks.iter_mut() {
          let (start, end) = (mark.within.start, mark.within.end);
          let touches = unit.start < end || (unit.start <= start && start < unit.end);
          if touches && unit.end > start {
            mark.first.get_or_insert(unit.column);
            mark.last = Some(unit.column + unit.cells);
          }
          if mark.anchor.is_none() && start < unit.end {
            mark.anchor = Some(unit.column);
          }
        }
        drawn += unit.cells;
      }

      if fits {
        let stop = drawn + 1;
        for mark in marks.iter_mut() {
          mark.in_window = true;
          mark.columns = match (mark.first, mark.last) {
            (Some(from), Some(to)) => from..to,
            _ => {
              let at = mark.anchor.unwrap_or(stop);
              at..at
            }
          };
        }
        return Row {
          drawn_start: 0,
          drawn_end: text.len(),
          start_column: 1,
          left_elided: false,
          right_elided: false,
        };
      }

      // Reset partial mark state before computing the windowed row.
      for mark in marks.iter_mut() {
        mark.first = None;
        mark.last = None;
        mark.anchor = None;
      }
    }

    let row = self.choose_window(marks, budget, byte_cap);
    self.place_in_window(marks, row);
    row
  }

  /// Chooses a bounded byte window around `marks` whose rendered width, including any leading or
  /// trailing `…` (1 cell each), never exceeds `budget.cells`, examining at most `byte_cap` bytes.
  fn choose_window<T>(&self, marks: &[Mark<T>], budget: Budget, byte_cap: usize) -> Row {
    let text = self.line.text();
    let width = budget.cells;

    if width <= 1 {
      return Row {
        drawn_start: 0,
        drawn_end: 0,
        start_column: 1,
        left_elided: false,
        right_elided: true,
      };
    }

    // A context line with no marks on it anchors at column 1 and elides only the right edge.
    if marks.is_empty() {
      let (within, whole) = self.capped(budget.bytes);
      let limit = width - 1;
      let mut drawn = 0u64;
      let mut drawn_end = 0usize;
      for unit in Units::from_column(within, self.tab_width, 1) {
        if limit - drawn < unit.cells || (!whole && unit.end == within.len()) {
          break;
        }
        drawn += unit.cells;
        drawn_end = unit.end;
      }
      return Row {
        drawn_start: 0,
        drawn_end,
        start_column: 1,
        left_elided: false,
        right_elided: true,
      };
    }

    // Slice a bounded byte neighborhood centered on the anchor mark's focus point (`marks[0]`,
    // primary or earliest caller-order mark) so segmentation never examines more than
    // `budget.bytes` bytes.
    let anchor_focus = marks[0].focus_byte();
    let (raw_lo, raw_hi) = if text.len() <= byte_cap {
      (0, text.len())
    } else {
      let half = byte_cap / 2;
      let lo = anchor_focus.saturating_sub(half).min(text.len() - byte_cap);
      (lo, lo + byte_cap)
    };
    let mut slice_lo = raw_lo;
    while slice_lo < raw_hi && !text.is_char_boundary(slice_lo) {
      slice_lo += 1;
    }
    let mut slice_hi = raw_hi;
    while slice_hi > slice_lo && !text.is_char_boundary(slice_hi) {
      slice_hi -= 1;
    }

    let left_byte_cut = slice_lo > 0;
    let right_byte_cut = slice_hi < text.len();
    let slice = &text[slice_lo..slice_hi];

    // Drop the first grapheme cluster on a left byte cut and the last on a right byte cut, because
    // a byte cap can land inside a multi-codepoint cluster. For a cut at a regional indicator,
    // count preceding regional indicators so flag pairing is preserved across the cut.
    let safe_start = if left_byte_cut && !slice.is_empty() {
      if slice.chars().next().is_some_and(is_regional_indicator) {
        let preceding = text[..slice_lo]
          .chars()
          .rev()
          .take_while(|&ch| is_regional_indicator(ch))
          .count();
        if preceding % 2 == 1 {
          let pair_slice = &text[slice_lo - 4..slice_hi];
          GraphemeCursor::new(0, pair_slice.len(), true)
            .next_boundary(pair_slice, 0)
            .ok()
            .flatten()
            .map_or(slice.len(), |end| end.saturating_sub(4))
        } else {
          0
        }
      } else {
        GraphemeCursor::new(0, slice.len(), true)
          .next_boundary(slice, 0)
          .ok()
          .flatten()
          .unwrap_or(slice.len())
      }
    } else {
      0
    };
    let safe_end = if right_byte_cut && safe_start < slice.len() {
      let tail = &slice[safe_start..];
      GraphemeCursor::new(tail.len(), tail.len(), true)
        .prev_boundary(tail, 0)
        .ok()
        .flatten()
        .map_or(safe_start, |end| safe_start + end)
    } else {
      slice.len()
    };

    if safe_start >= safe_end {
      let left_elided = left_byte_cut;
      return Row {
        drawn_start: slice_lo,
        drawn_end: slice_lo,
        start_column: if left_elided { 2 } else { 1 },
        left_elided,
        right_elided: true,
      };
    }

    let safe_lo = slice_lo + safe_start;
    let safe_hi = slice_lo + safe_end;
    let safe = &text[safe_lo..safe_hi];

    // Snap the anchor mark's focus range to whole grapheme-cluster boundaries in `safe`.
    let (mut f_start, mut f_end) =
      focus_range_in(safe, safe_lo, safe_hi, &marks[0], self.tab_width);

    // Frame additional marks on the same line when their focus fits together with the anchor
    // inside the available window width; marks too far away stay outside and point at `…`.
    for mark in &marks[1..] {
      let focus = mark.focus_byte();
      let outside = match mark.focus {
        Focus::Whole => mark.within.end < safe_lo || mark.within.start > safe_hi,
        Focus::First | Focus::Last => focus < safe_lo || focus > safe_hi,
      };
      if outside {
        continue;
      }
      let (m_start, m_end) = focus_range_in(safe, safe_lo, safe_hi, mark, self.tab_width);
      let cand_s = f_start.min(m_start);
      let cand_e = f_end.max(m_end);
      let need_left = left_byte_cut || has_cells(&safe[..cand_s], self.tab_width);
      let need_right = right_byte_cut || has_cells(&safe[cand_e..], self.tab_width);
      let reserved = u64::from(need_left) + u64::from(need_right);
      let start_col = if need_left { 2 } else { 1 };
      if let Some(avail) = width.checked_sub(reserved)
        && fits_within(&safe[cand_s..cand_e], self.tab_width, start_col, avail).is_some()
      {
        f_start = cand_s;
        f_end = cand_e;
      }
    }

    let (rel_start, mut rel_end) =
      if !left_byte_cut && fits_within(&safe[..f_end], self.tab_width, 1, width - 1).is_some() {
        // Start of line fits with the focus and trailing `…`: do not left-elide.
        (0, extend_right(safe, 0, self.tab_width, 1, width - 1))
      } else if !right_byte_cut
        && fits_within(&safe[f_start..], self.tab_width, 2, width - 1).is_some()
      {
        // End of line fits with the focus and leading `…`: do not right-elide.
        let state = BackwardMeasure::of_slice(&safe[f_start..], self.tab_width);
        let start = extend_left(safe, f_start, state, 2, width - 1);
        (start, safe.len())
      } else {
        // Both ends cut, or a single focus wider than the window.
        let usable = width - 2;
        if usable > 0
          && let Some(focus_cells) = fits_within(&safe[f_start..f_end], self.tab_width, 2, usable)
        {
          let left_target = (usable - focus_cells) / 2;
          let state = BackwardMeasure::of_slice(&safe[f_start..f_end], self.tab_width);
          let start = extend_left(safe, f_start, state, 2, focus_cells + left_target);
          let end = extend_right(safe, start, self.tab_width, 2, usable);
          (start, end)
        } else {
          // Focus is wider than the usable window: show from near the focus start to trailing `…`.
          let mut start = if !left_byte_cut && !has_cells(&safe[..f_start], self.tab_width) {
            0
          } else {
            let left_ctx = if usable >= 16 { (usable / 8).min(8) } else { 0 };
            if left_ctx > 0 {
              extend_left(
                safe,
                f_start,
                BackwardMeasure::new(self.tab_width),
                2,
                left_ctx,
              )
            } else {
              f_start
            }
          };
          let left_elided = left_byte_cut || has_cells(&safe[..start], self.tab_width);
          let start_col = if left_elided { 2 } else { 1 };
          let limit = width - u64::from(left_elided) - 1;
          let mut end = extend_right(safe, start, self.tab_width, start_col, limit);
          if end <= f_start && start < f_start {
            start = f_start;
            let left_elided = left_byte_cut || has_cells(&safe[..start], self.tab_width);
            let start_col = if left_elided { 2 } else { 1 };
            let limit = width - u64::from(left_elided) - 1;
            end = extend_right(safe, start, self.tab_width, start_col, limit);
          }
          (start, end)
        }
      };

    // An edge is cut only where something with a cell is left out (or the byte budget cut the
    // line): draw trailing zero-width clusters with the row and skip leading ones without `…`.
    let left_elided = left_byte_cut || has_cells(&safe[..rel_start], self.tab_width);
    let right_elided = if !right_byte_cut && !has_cells(&safe[rel_end..], self.tab_width) {
      rel_end = safe.len();
      false
    } else {
      right_byte_cut || rel_end < safe.len()
    };

    let drawn_start = safe_lo + rel_start;
    let drawn_end = safe_lo + rel_end;
    Row {
      drawn_start,
      drawn_end,
      start_column: if left_elided { 2 } else { 1 },
      left_elided,
      right_elided,
    }
  }

  /// Places every mark against the chosen window in one forward pass matching
  /// [`write_expanded_range`](Self::write_expanded_range).
  fn place_in_window<T>(&self, marks: &mut [Mark<T>], row: Row) {
    let slice = &self.line.text()[row.drawn_start..row.drawn_end];
    let mut stop = row.start_column;
    for unit in Units::from_column(slice, self.tab_width, row.start_column) {
      let abs_start = row.drawn_start + unit.start;
      let abs_end = row.drawn_start + unit.end;
      for mark in marks.iter_mut() {
        let (start, end) = (mark.within.start, mark.within.end);
        let touches = abs_start < end || (abs_start <= start && start < abs_end);
        if touches && abs_end > start {
          mark.first.get_or_insert(unit.column);
          mark.last = Some(unit.column + unit.cells);
          if unit.cells > 0 {
            mark.in_window = true;
          }
        }
        // If the mark starts before a leading zero-width cluster that was skipped without `…`,
        // its visible anchor is column 1 (`row.start_column`).
        if mark.anchor.is_none() && start < abs_end {
          mark.anchor = Some(unit.column);
        }
      }
      stop = unit.column + unit.cells;
    }

    for mark in marks.iter_mut() {
      let starts_before = row.left_elided && mark.within.start < row.drawn_start;
      let starts_after = row.right_elided
        && (mark.within.start > row.drawn_end
          || (mark.within.start == row.drawn_end && mark.first.is_none()));
      // A mark covering at least one drawn cluster with a cell is visible in the window;
      // otherwise (empty or all-zero-width mark) fall back to whether its start offset sits inside.
      if starts_before || starts_after {
        mark.in_window = false;
      } else if !mark.in_window {
        mark.in_window = mark.within.end <= row.drawn_end || !row.right_elided;
      }

      if starts_before {
        mark.first = Some(1);
        mark.last.get_or_insert(2);
      }
      if row.right_elided
        && (mark.within.end > row.drawn_end
          || (mark.within.start == row.drawn_end && mark.first.is_none()))
      {
        mark.first.get_or_insert(stop);
        mark.last = Some(stop + 1);
      }
      mark.columns = match (mark.first, mark.last) {
        (Some(from), Some(to)) => from..to,
        _ => {
          let at = mark.anchor.unwrap_or(if starts_before {
            1
          } else if !row.left_elided && mark.within.start < row.drawn_start {
            row.start_column
          } else {
            stop
          });
          at..at
        }
      };
    }
  }

  /// The same walk as [`write_expanded`](Self::write_expanded), replaying to a byte offset.
  ///
  /// Takes [`Row::drawn_end`] — the offset the geometry walk already stopped at — rather than a
  /// budget it would have to re-derive a stop from. There is one stopping rule and this is not it;
  /// this only replays the decision, so the row drawn and the row measured cannot disagree about
  /// where it ended whatever the budget was denominated in.
  ///
  /// Replayed over the SLICE and not over the line with a check inside the loop, for the reason
  /// [`place_marks`](Self::place_marks) slices: a check sees a cluster only after the segmenter has
  /// read it, and the cluster starting at a stop can be the whole rest of the file. `drawn_end` is
  /// a cluster boundary of the line, so the slice segments to the same units the geometry measured.
  ///
  /// # It hands over units, not characters, and the cells with them
  ///
  /// The sink is an [`Advances`] rather than a [`fmt::Write`], so a cluster crosses it **whole**
  /// and carries the number this walk already computed for it. A medium that has to place the text
  /// itself — the SVG surface — therefore never re-derives the segmentation or the width, and
  /// cannot answer either differently from [`column_at`](Self::column_at): a `👩‍💻` is two cells
  /// here and two cells there because it is the same measurement and not two agreeing ones.
  ///
  /// Character by character is what this used to be, and it is exactly the defect that shape
  /// produces: a writer downstream saw `👩`, U+200D and `💻` as three fragments, measured 2 + 0 + 2,
  /// and stretched a row to four cells for a cluster the marker row was placed under at two.
  pub(crate) fn write_expanded_upto(
    &self,
    out: &mut impl Advances,
    byte_end: usize,
  ) -> fmt::Result {
    self.write_expanded_range(out, 0, byte_end, 1)
  }

  /// Writes `byte_start..byte_end` of this line with tabs expanded relative to 1-based
  /// `start_column` and control characters replaced by visible stand-ins.
  ///
  /// Uses the exact same [`Units::from_column`] walk as [`place_marks`](Self::place_marks) so
  /// rendered source text and marker rows stay aligned cell for cell across tabs, wide characters,
  /// and window cuts.
  pub(crate) fn write_expanded_range(
    &self,
    out: &mut impl Advances,
    byte_start: usize,
    byte_end: usize,
    start_column: u64,
  ) -> fmt::Result {
    let text = self.range(byte_start, byte_end);
    for unit in Units::from_column(text, self.tab_width, start_column) {
      write_unit(out, &text[unit.start..unit.end], unit.cells)?;
    }
    Ok(())
  }

  /// Writes `byte_start..byte_end` of this line with tabs expanded relative to 1-based
  /// `start_column`, routing each placement unit through `emit` together with its absolute byte
  /// start offset in the source.
  pub(crate) fn write_expanded_range_with(
    &self,
    byte_start: usize,
    byte_end: usize,
    start_column: u64,
    mut emit: impl FnMut(usize, &str, u64) -> fmt::Result,
  ) -> fmt::Result {
    let (start_rel, text) = self.range_with_start(byte_start, byte_end);
    let abs_base = self.line.span().start() + start_rel;
    for unit in Units::from_column(text, self.tab_width, start_column) {
      emit(
        abs_base + unit.start,
        &text[unit.start..unit.end],
        unit.cells,
      )?;
    }
    Ok(())
  }

  /// An absolute byte offset, clamped into the line and back onto a character boundary.
  fn clamp(&self, offset: usize) -> usize {
    let text = self.line.text();
    let base = self.line.span().start();
    let mut relative = offset.clamp(base, base + text.len()) - base;
    while !text.is_char_boundary(relative) {
      relative -= 1;
    }
    relative
  }

  /// The line's text up to a line-relative offset, moved back to a character boundary.
  ///
  /// Total rather than slicing whatever it is handed: a `&str` cannot be cut inside a character,
  /// and a renderer that panics on an offset is a diagnostic lost.
  fn upto(&self, byte_end: usize) -> &'a str {
    self.range(0, byte_end)
  }

  /// The line's text across `byte_start..byte_end`, moved onto character boundaries.
  fn range(&self, byte_start: usize, byte_end: usize) -> &'a str {
    self.range_with_start(byte_start, byte_end).1
  }

  /// The line's text across `byte_start..byte_end` together with the aligned line-relative start.
  fn range_with_start(&self, byte_start: usize, byte_end: usize) -> (usize, &'a str) {
    let text = self.line.text();
    let mut end = byte_end.min(text.len());
    while !text.is_char_boundary(end) {
      end -= 1;
    }
    let mut start = byte_start.min(end);
    while start < end && !text.is_char_boundary(start) {
      start += 1;
    }
    (start, &text[start..end])
  }

  /// The most of this line that `bytes` allows to be looked at, and whether that is all of it.
  ///
  /// The budget is denominated in bytes of the line, so it is spent by handing the segmenter fewer
  /// of them. A cap that falls inside a character moves back to its boundary; a cap that falls
  /// inside a grapheme CLUSTER cannot be seen from here, which is why the caller drops the last
  /// unit of a cut slice.
  fn capped(&self, bytes: u64) -> (&'a str, bool) {
    let text = self.line.text();
    let cap = usize::try_from(bytes).unwrap_or(usize::MAX);
    (self.upto(cap), cap >= text.len())
  }

  /// The placement units of this line, left to right.
  fn units(&self) -> Units<'a> {
    Units::new(self.line.text(), self.tab_width)
  }
}

/// Where a drawn line's placement units go, and what each of them was measured at.
///
/// # This is the seam an advance is carried across
///
/// A terminal does not need it: it moves its own cursor, so a row of text is a row of bytes and the
/// cells are the device's business. A medium that has to **place** the text itself does need it,
/// and there are only two ways it can get one — carried from the walk that already computed it, or
/// derived again downstream from whatever fragments happen to arrive.
///
/// The second is what the SVG surface did, and both halves of it were wrong. The fragments were
/// wrong, because [`Shown`](super::paint::Shown) forwarded one scalar at a time and a cluster is
/// not one scalar. And deriving at all is wrong even when the fragments are right, because it makes
/// "the row is as wide as its cells" a claim about two pieces of code agreeing rather than a
/// property of one measurement — the same argument [`Units`]' own documentation makes about
/// cross-checking two layers that share a model.
///
/// So the unit and its cells travel together. `cells` is the number
/// [`column_at`](LineCells::column_at) placed that unit's successor at, which is what makes a
/// marker row land under the glyph above it by construction.
pub(crate) trait Advances {
  /// One placement unit — a grapheme cluster as a terminal will draw it, already expanded against
  /// its tab stops and with any control character replaced — and the cells it occupies.
  ///
  /// Never a line break: a row's end is the writer's business and not a unit's.
  fn advance(&mut self, text: &str, cells: u64) -> fmt::Result;
}

/// A plain writer as a sink, for the callers that draw text without placing it.
///
/// [`LineCells::write_expanded`] is public and takes a [`fmt::Write`], because a caller drawing its
/// own excerpt into a terminal has a cursor and no use for the measure. The cells are dropped here
/// rather than at the walk, so that there is still only one walk.
pub(crate) struct Plain<'a, W: ?Sized>(pub(crate) &'a mut W);

impl<W: fmt::Write + ?Sized> Advances for Plain<'_, W> {
  #[inline]
  fn advance(&mut self, text: &str, _cells: u64) -> fmt::Result {
    self.0.write_str(text)
  }
}

/// What one excerpt may spend.
///
/// # Two budgets, because one resource was the wrong denomination
///
/// Four rounds of review each bounded the resource the previous round's defect had consumed, and
/// each was bypassed through one it had not: rows were materialised, then streamed, then streamed
/// without limit, then limited in cells — and a zero-width cluster walks past a cell limit without
/// touching it.
///
/// `cells` is a **layout rule**. It decides how wide a row is drawn and where the elision mark
/// goes. It is not a bound on anything, because a unit can cost bytes and time while costing no
/// cells at all.
///
/// `bytes` is the **resource bound**, and it is denominated in the one thing an adversary must
/// spend to reach any of the others. Tabs, long lines, off-window spans, zero-width runs and
/// combining sequences all have to be supplied as source bytes first, so a bound here is not one
/// more patch against the class that was just found — it is upstream of the class.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Budget {
  /// How many cells a row may occupy before it is cut and marked.
  pub(crate) cells: u64,
  /// How many bytes of the line may be examined at all.
  pub(crate) bytes: u64,
}

/// Which part of a [`Mark`] row windowing centers on when a long line must be cut.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Focus {
  /// Focus on the mark's entire covered span (used for single-line marks).
  Whole,
  /// Focus on the first grapheme cluster covered by the mark (used for multi-line opening marks
  /// whose covered suffix runs to the end of the line).
  First,
  /// Focus on the last grapheme cluster covered by the mark (used for multi-line closing marks
  /// whose covered prefix starts at byte 0 of the line).
  Last,
}

/// One span to be marked on a line, whatever the caller needs to remember about it, and the display
/// columns [`LineCells::place_marks`] gave it.
///
/// One value carries the question and the answer. Handing the walk a slice of spans and taking a
/// slice of columns back would leave the two to be paired by index, and every marker row on the
/// line would then be one silent off-by-one away from pointing at the wrong text.
#[derive(Debug, Clone)]
pub(crate) struct Mark<T> {
  /// The bytes to mark, as the caller knows them: absolute, and not yet clamped to any line.
  covered: Span,
  /// Which part of `covered` windowing keeps visible when the line does not fit.
  focus: Focus,
  /// Those bytes as the walk compares them — line-relative and clamped in. Set by
  /// [`LineCells::place_marks`], which is the only thing that knows which line this is against.
  within: core::ops::Range<usize>,
  /// Where the mark's first and last drawn units sat, while the walk is running.
  first: Option<u64>,
  last: Option<u64>,
  /// What [`LineCells::column_at`] would answer for the start, for a mark that touches no drawn
  /// unit at all.
  anchor: Option<u64>,
  /// Whether the cell the mark STARTS at is one the row drew. Set by
  /// [`LineCells::place_marks`] — see [`starts_in_window`](Self::starts_in_window).
  in_window: bool,
  /// What the walk settled on. Empty at column zero — a column no line has — until it has run.
  columns: core::ops::Range<u64>,
  payload: T,
}

impl<T> Mark<T> {
  /// A mark over `covered`, not yet placed, focusing on the whole covered span.
  #[cfg(test)]
  #[inline]
  pub(crate) const fn new(covered: Span, payload: T) -> Self {
    Self::with_focus(covered, Focus::Whole, payload)
  }

  /// A mark over `covered` with an explicit windowing [`Focus`].
  #[inline]
  pub(crate) const fn with_focus(covered: Span, focus: Focus, payload: T) -> Self {
    Self {
      covered,
      focus,
      within: 0..0,
      first: None,
      last: None,
      anchor: None,
      in_window: false,
      columns: 0..0,
      payload,
    }
  }

  /// The line-relative byte offset this mark wants kept in view when cutting a line.
  #[inline]
  const fn focus_byte(&self) -> usize {
    match self.focus {
      Focus::Whole | Focus::First => self.within.start,
      Focus::Last => self.within.end,
    }
  }

  /// Returns what the caller attached to it.
  #[inline]
  pub(crate) const fn payload(&self) -> &T {
    &self.payload
  }

  /// Mutably accesses what the caller attached to it.
  #[inline]
  pub(crate) const fn payload_mut(&mut self) -> &mut T {
    &mut self.payload
  }

  /// Returns the display columns the mark occupies, already inside the drawable window.
  #[inline]
  pub(crate) fn columns(&self) -> core::ops::Range<u64> {
    self.columns.clone()
  }

  /// Returns whether the cell this mark starts at is one the row DREW, rather than the elision mark
  /// standing where the rest of the line would have been.
  ///
  /// [`columns`](Self::columns) cannot answer this and is not a weaker version of it: a mark past
  /// the cut and a mark that starts on the last drawn cell and runs out past it are given
  /// overlapping columns on purpose, because both are drawn over the `…`. This says which of the
  /// two happened, and only the walk that placed them knows.
  ///
  /// True of every mark on a row the budget did not cut — including the never-empty caret one past
  /// the last cell, which is where an empty span at the end of a line belongs.
  ///
  /// Why the renderer needs it: a decision about whether a reader can SEE a mark is a decision
  /// about the drawn row, and [`Budget`] has two numbers because the row is bounded in cells while
  /// the walk is bounded in bytes. Anything asking that question off the byte budget is asking
  /// about a row that may have been cut somewhere else entirely.
  #[inline]
  pub(crate) const fn starts_in_window(&self) -> bool {
    self.in_window
  }
}

/// Where one line's drawn row begins and ends, and whether either side was elided.
///
/// One [`Row`] per walk and one walk per line, so every mark on the line is placed against the same
/// window — see [`LineCells::place_marks`].
#[derive(Debug, Clone, Copy)]
pub(crate) struct Row {
  /// The line-relative byte offset where the drawn source slice begins.
  pub(crate) drawn_start: usize,
  /// The line-relative byte offset where the drawn source slice ends.
  pub(crate) drawn_end: usize,
  /// The 1-based display column where the drawn source slice begins (`1`, or `2` after a leading
  /// `…`). Passed to [`LineCells::write_expanded_range`] so tab stops match [`LineCells::place_marks`].
  pub(crate) start_column: u64,
  /// Whether characters before `drawn_start` were omitted and represented by a leading `…`.
  pub(crate) left_elided: bool,
  /// Whether characters after `drawn_end` were omitted and represented by a trailing `…`.
  pub(crate) right_elided: bool,
}

impl Row {
  /// Whether either edge of the line was cut.
  #[cfg(test)]
  pub(crate) const fn elided(&self) -> bool {
    self.left_elided || self.right_elided
  }
}

/// One grapheme cluster, and the cells a terminal gives it.
///
/// # Where a unit ends is asked, not inferred
///
/// Two rounds of review found two different home-grown answers to that question, and both were
/// wrong in the same way. The first sliced the text up to an offset and measured the prefix, so
/// every interior boundary of a joined emoji measured alike and a span over one component widened
/// into the *following* character's cell. The second fixed a unit's width from its first character
/// and extended while the measured width held — which reads a joiner's zero width as a signal, and
/// so cuts any sequence whose final shaped width differs from its base. A variation selector
/// (`☃` + U+FE0F) is exactly that: one cluster, two cells, and a base that measures one. Every
/// marker after it landed a cell early.
///
/// Both derived a unit's **extent** from **incremental prefix measurement**, which is how neither
/// grapheme segmentation nor display width is defined. A heuristic that needs tuning a third time
/// is not a heuristic that needs tuning. So the extent is asked of the authority for it —
/// `unicode-segmentation`, which implements UAX#29 — for the same reason `syn` and not a line
/// scanner decides what a public item is, and each whole cluster is then measured once.
///
/// The review that found the first made the sharper point about how it survived. The invariant
/// meant to catch it cross-checked the renderer against this very layer, and both were built on
/// prefix slicing, so they agreed while the marker was visibly wrong. **A cross-check between two
/// layers is evidence only if the layers do not share the model being checked.** The numbers that
/// hold this file now are in the tests' `PLACEMENTS` table: cells a terminal paints, written by
/// hand, agreeing with no library.
///
/// # Why the string-level rules are rejected, and not merely unimplemented
///
/// `unicode-width` also applies rules **across** cluster boundaries — Arabic lam followed by alef
/// scores 1 for the pair where the clusters score 1 + 1 — and painty does not. That is a decision,
/// with a reason no future review should have to rediscover.
///
/// **No cursor-addressable terminal can implement them.** A grid terminal must have a definite
/// cursor position between any two characters it receives: `CSI 6n` can be issued between the lam
/// and the alef, and the lam's cell can be painted, wrapped past, or addressed before the alef
/// arrives. The lam's cluster *closes* when the alef arrives, because the alef starts a new one.
/// For the pair to occupy one cell the alef would have to advance zero cells into a cell the
/// terminal may already have reported past — cursor regression against the device's own report.
/// Legacy per-codepoint terminals advance 1 + 1 here too. Terminals that visually ligate Arabic do
/// it by glyph substitution *inside* the two cells the grid already allotted, exactly as a font
/// draws `=>` as one glyph across two cells.
///
/// So the cluster boundary is not a convenience. It is the **maximum lookahead a cursor-addressable
/// device can hold without contradicting its own cursor reports**, which is why it is the unit.
///
/// Two further reasons, either sufficient on its own. Adopting the string model would not fix
/// placement, it would *remove* it: a column is a prefix sum, and a non-compositional width
/// function has no fact of the matter about where a string's interior is. And a rule that coalesced
/// clusters when the concatenation measures narrower would infer structure from a width
/// measurement — the exact shape of the two defects above — over a rule set `unicode-width`'s own
/// documentation calls string-only exceptions that "may be tweaked in the future".
///
/// Six families diverge on the Unicode 18 data both crates carry: Arabic lam-alef, Hebrew
/// alef-ZWJ-lamed, Buginese, Lisu, Old Turkic and Tifinagh. That list is a **survey result**, and
/// the suite does not recompute it — which is worth stating exactly, because "the divergence set is
/// pinned" is true of three different things to three different extents:
///
/// * **A change to one of the six**: caught. Each is asserted at both its clustered and its
///   whole-string width, so a rule that is dropped, reshaped, or moved under a shifted boundary
///   fails with the input in hand.
/// * **A seventh family**: *not* caught by those pins, and caught by the corpus only if its input
///   happens to be in it. Enumerating the set instead would mean measuring strings, since
///   `unicode-width` exposes only `UNICODE_VERSION` and two sealed traits — its rules are a private
///   state machine, not a table anything can read — and the pairs alone are the square of the code
///   space, before the Arabic rule's arbitrarily many interposed transparents. Restricting the
///   search to plausible scripts would re-derive the rule list being checked, so finding no seventh
///   family would be a measurement of the restriction rather than evidence about the set.
/// * **The trigger**: pinned instead of the result. A Unicode release is what adds a script
///   ligature rule, and the data version is asserted at a literal, so the update stops the suite
///   and asks for the survey to be run again. The residual gap is a `unicode-width` release that
///   changes a rule on unchanged data — its own documentation reserves that right.
///
/// Khmer coeng is one sample of the same question, kept because it has already moved once: it is
/// listed among those rules and agrees on this data.
#[derive(Debug, Clone, Copy)]
struct Unit {
  start: usize,
  end: usize,
  column: u64,
  cells: u64,
}

struct Units<'a> {
  clusters: GraphemeIndices<'a>,
  tab_width: TabWidth,
  column: u64,
}

impl<'a> Units<'a> {
  /// The units of `text`, starting at display column 1.
  fn new(text: &'a str, tab_width: TabWidth) -> Self {
    Self::from_column(text, tab_width, 1)
  }

  /// The units of `text`, starting at 1-based display column `start_column`.
  fn from_column(text: &'a str, tab_width: TabWidth, start_column: u64) -> Self {
    Self {
      clusters: text.grapheme_indices(true),
      tab_width,
      column: start_column.max(1),
    }
  }
}

/// Exact cell-width tracker for extending a window leftwards one grapheme cluster at a time.
///
/// Because any tab aligns the cursor to a tab stop, the width of everything after the leftmost tab
/// is invariant when clusters are prepended on the left. Each prepended cluster therefore updates
/// the exact width from `start_column` in O(1), and the width is monotonically non-decreasing.
#[derive(Debug, Clone, Copy)]
struct BackwardMeasure {
  tab_width: TabWidth,
  before_tab: u64,
  after_first_tab: Option<u64>,
}

impl BackwardMeasure {
  const fn new(tab_width: TabWidth) -> Self {
    Self {
      tab_width,
      before_tab: 0,
      after_first_tab: None,
    }
  }

  fn of_slice(slice: &str, tab_width: TabWidth) -> Self {
    let mut state = Self::new(tab_width);
    let mut cursor = GraphemeCursor::new(slice.len(), slice.len(), true);
    let mut end = slice.len();
    while let Ok(Some(start)) = cursor.prev_boundary(slice, 0) {
      state.prepend(&slice[start..end]);
      end = start;
    }
    state
  }

  fn prepend(&mut self, cluster: &str) {
    if cluster == "\t" {
      self.after_first_tab = Some(match self.after_first_tab {
        None => self.before_tab,
        Some(tail) => next_stop(self.before_tab, self.tab_width) + tail,
      });
      self.before_tab = 0;
    } else {
      self.before_tab += width_of(cluster);
    }
  }

  const fn cells(&self, start_column: u64) -> u64 {
    match self.after_first_tab {
      None => self.before_tab,
      Some(tail) => {
        let base = start_column - 1;
        next_stop(base + self.before_tab, self.tab_width) - base + tail
      }
    }
  }
}

fn prev_cluster(safe: &str, pos: usize) -> Option<usize> {
  GraphemeCursor::new(pos, safe.len(), true)
    .prev_boundary(safe, 0)
    .ok()
    .flatten()
}

#[inline]
const fn is_regional_indicator(ch: char) -> bool {
  matches!(ch, '\u{1F1E6}'..='\u{1F1FF}')
}

fn has_cells(slice: &str, tab_width: TabWidth) -> bool {
  fits_within(slice, tab_width, 1, 0).is_none()
}

fn focus_range_in<T>(
  safe: &str,
  safe_lo: usize,
  safe_hi: usize,
  mark: &Mark<T>,
  tab_width: TabWidth,
) -> (usize, usize) {
  let lo = mark.within.start.clamp(safe_lo, safe_hi) - safe_lo;
  let hi = mark.within.end.clamp(safe_lo, safe_hi) - safe_lo;
  match mark.focus {
    Focus::Whole => {
      let start = cluster_start_at(safe, lo);
      let end = if hi == lo {
        next_cluster(safe, start).unwrap_or(start)
      } else {
        cluster_end_at(safe, hi)
      };
      (start, end)
    }
    Focus::First => {
      let start = cluster_start_at(safe, lo);
      let end_limit = if hi == lo {
        next_cluster(safe, start).unwrap_or(start)
      } else {
        cluster_end_at(safe, hi)
      };
      for unit in Units::from_column(&safe[start..end_limit], tab_width, 1) {
        if unit.cells > 0 {
          return (start + unit.start, start + unit.end);
        }
      }
      let end = next_cluster(safe, start).unwrap_or(start);
      (start, end)
    }
    Focus::Last => {
      if mark.within.start == mark.within.end {
        let start = cluster_start_at(safe, hi);
        let end = next_cluster(safe, start).unwrap_or(start);
        (start, end)
      } else {
        let start_limit = cluster_start_at(safe, lo);
        let end_limit = cluster_end_at(safe, hi);
        let mut cursor = GraphemeCursor::new(end_limit, safe.len(), true);
        let mut end = end_limit;
        while end > start_limit
          && let Ok(Some(prev)) = cursor.prev_boundary(safe, 0)
        {
          let cluster = &safe[prev..end];
          if cluster == "\t" || width_of(cluster) > 0 {
            return (prev, end);
          }
          end = prev;
        }
        let start = prev_cluster(safe, end_limit).unwrap_or(end_limit);
        (start, end_limit)
      }
    }
  }
}

fn next_cluster(safe: &str, pos: usize) -> Option<usize> {
  GraphemeCursor::new(pos, safe.len(), true)
    .next_boundary(safe, 0)
    .ok()
    .flatten()
}

fn cluster_start_at(safe: &str, pos: usize) -> usize {
  let mut cursor = GraphemeCursor::new(pos, safe.len(), true);
  if cursor.is_boundary(safe, 0).unwrap_or(true) {
    pos
  } else {
    cursor.prev_boundary(safe, 0).ok().flatten().unwrap_or(0)
  }
}

fn cluster_end_at(safe: &str, pos: usize) -> usize {
  let mut cursor = GraphemeCursor::new(pos, safe.len(), true);
  if cursor.is_boundary(safe, 0).unwrap_or(true) {
    pos
  } else {
    cursor
      .next_boundary(safe, 0)
      .ok()
      .flatten()
      .unwrap_or(safe.len())
  }
}

fn fits_within(slice: &str, tab_width: TabWidth, start_column: u64, limit: u64) -> Option<u64> {
  let mut drawn = 0u64;
  for unit in Units::from_column(slice, tab_width, start_column) {
    if limit - drawn < unit.cells {
      return None;
    }
    drawn += unit.cells;
  }
  Some(drawn)
}

fn extend_left(
  safe: &str,
  from: usize,
  mut state: BackwardMeasure,
  start_column: u64,
  limit: u64,
) -> usize {
  let mut start = from;
  let mut cursor = GraphemeCursor::new(from, safe.len(), true);
  while let Ok(Some(prev)) = cursor.prev_boundary(safe, 0) {
    let mut candidate = state;
    candidate.prepend(&safe[prev..start]);
    if candidate.cells(start_column) > limit {
      break;
    }
    state = candidate;
    start = prev;
  }
  start
}

fn extend_right(
  safe: &str,
  from: usize,
  tab_width: TabWidth,
  start_column: u64,
  limit: u64,
) -> usize {
  let mut drawn = 0u64;
  let mut end = from;
  for unit in Units::from_column(&safe[from..], tab_width, start_column) {
    if limit - drawn < unit.cells {
      break;
    }
    drawn += unit.cells;
    end = from + unit.end;
  }
  end
}

/// One measured grapheme cluster from [`units_from`].
#[derive(Debug, Clone, Copy)]
pub(super) struct ExpandedUnit<'a> {
  pub(super) start: usize,
  pub(super) end: usize,
  pub(super) cluster: &'a str,
  pub(super) column: u64,
  pub(super) cells: u64,
}

/// Walks the grapheme clusters of `text` starting at 1-based `start_column`, measuring tabs against
/// `tab_width` and control characters at one cell each.
pub(super) fn units_from(
  text: &str,
  tab_width: TabWidth,
  start_column: u64,
) -> impl Iterator<Item = ExpandedUnit<'_>> {
  Units::from_column(text, tab_width, start_column).map(move |unit| ExpandedUnit {
    start: unit.start,
    end: unit.end,
    cluster: &text[unit.start..unit.end],
    column: unit.column,
    cells: unit.cells,
  })
}

/// Writes one measured grapheme cluster onto `out`, expanding tabs and substituting control
/// characters with visible stand-ins.
pub(super) fn write_unit(out: &mut impl Advances, cluster: &str, cells: u64) -> fmt::Result {
  let mut picture = [0; 4];
  if cluster == "\t" {
    for _ in 0..cells {
      out.advance(" ", 1)?;
    }
  } else if holds_a_control(cluster) {
    for character in cluster.chars() {
      let stand_in = control_picture(character).unwrap_or(character);
      out.advance(stand_in.encode_utf8(&mut picture), 1)?;
    }
  } else {
    out.advance(cluster, cells)?;
  }
  Ok(())
}

/// The placement units of a fragment that is already being drawn, and the cells each occupies.
///
/// Deliberately this walk rather than one of its own. Everything that has to place text has to
/// agree with [`LineCells`] about where a cell is — a marker row is placed against the row above
/// it, and a document sized by one rule and filled by another puts the two on different grids — so
/// the segmentation and the width come from the same iterator that answers
/// [`column_at`](LineCells::column_at), and the answers are one measurement rather than two that
/// happen to match.
///
/// This is the *fallback*. Text painty already measured crosses [`Advances`] with its number
/// attached and never reaches here; what does reach here is painty's own frame — bars, brackets,
/// digits, padding — whose fragments are the crate's own literals.
///
/// # There is no tab stop here, because no tab reaches this
///
/// A tab is the one unit whose width depends on where it already is, so a measure of a fragment
/// would need the running column to price one. It does not get one, and the reason is upstream:
/// source text is expanded against its stops by
/// [`write_expanded_upto`](LineCells::write_expanded_upto) before it is written, and every other
/// string reaches the writer through the sanitizer, which replaces U+0009 with a one-cell picture
/// like every other control character. So the stop is fixed at one — an inert answer for a unit
/// nothing can deliver — rather than a running column threaded through a surface to price it.
///
/// **Asserted rather than defended.** A branch here for a tab would be a branch no plant can kill;
/// `no_row_of_a_render_carries_a_tab` is what says the precondition holds, over every style and
/// every case in the corpus.
pub(super) fn measured(text: &str) -> impl Iterator<Item = (&str, u64)> {
  Units::new(text, TabWidth::clamp(1)).map(move |unit| (&text[unit.start..unit.end], unit.cells))
}

/// How many cells `text` occupies, for the tests that need the number and not the units.
#[cfg(all(test, feature = "svg"))]
pub(super) fn cells_from(text: &str) -> u64 {
  measured(text).map(|(_, cells)| cells).sum()
}

impl Iterator for Units<'_> {
  type Item = Unit;

  fn next(&mut self) -> Option<Unit> {
    let (start, cluster) = self.clusters.next()?;

    // A tab is the one unit whose width is not a property of its text, so it is the one this file
    // measures itself. UAX#29 puts it in a cluster of its own — a tab is `Control`, and GB4/GB5
    // break on both sides of one — so this arm never sees a tab attached to anything.
    let cells = if cluster == "\t" {
      next_stop(self.column - 1, self.tab_width) + 1 - self.column
    } else {
      // Control characters are measured as they are, not as the stand-ins that will be written in
      // their place, and that is safe only because the two are the same width: the table gives
      // every control character one cell and every stand-in is one cell. A branch here that
      // measured the substitution instead would be unreachable — no input can tell the two apart —
      // so the property is asserted in the tests rather than defended by code no plant can kill.
      width_of(cluster)
    };

    let unit = Unit {
      start,
      end: start + cluster.len(),
      column: self.column,
      cells,
    };
    self.column += cells;
    Some(unit)
  }
}

/// The visible stand-in for a control character, or `None` for anything drawable as it is.
///
/// A control character in caller-supplied text is an instruction to the terminal, and a renderer
/// whose whole promise is deciding what the terminal is told cannot forward one unread. ESC is the
/// sharp case — `\x1b[38;5;196m` sitting in a source file would colour the rest of the frame, and
/// would do it under [`ColorCapability::None`](super::ColorCapability::None), which is exactly the
/// guarantee the capability gate exists to make. It is not the only one: U+009B is a single-byte
/// CSI on terminals that honour C1, and a bare newline needs no escape at all to break the frame.
///
/// Shown rather than swallowed. A reader has to be able to tell that something was there, so C0
/// becomes its Control Pictures glyph — ESC reads as `␛` — DEL becomes `␡`, and C1, which has no
/// pictures, becomes the replacement character.
///
/// Every stand-in is one cell and one grapheme cluster, and the width table gives every control
/// character one cell too, so the substitution moves nothing. That is asserted rather than assumed:
/// a marker's column is compared across a line with a control character and one without.
///
/// Tab included, and deliberately so — a `None` for it here would be a defect rather than a
/// refinement. `␉` is the standard picture for U+0009 as much as `␛` is for ESC. What makes a tab
/// different is not the character but one of its callers: SOURCE text expands a tab against a stop
/// instead of drawing it, so [`write_expanded`](LineCells::write_expanded) matches the tab cluster
/// before it consults this and [`Units`] prices it. The exception belongs to the caller that has a
/// stop, not to the lookup that every caller shares.
///
/// Sited here instead, it cost the guarantee above. Text that is not source — a message, a code, an
/// origin, a label, a help line, a caller's own [`fmt::Display`] — has no stop to expand against and
/// reaches the terminal through a sanitizer that asks this and nothing else, so a live C0 cursor
/// movement went into the frame at every capability. A lookup that answers "what is this
/// character's picture" cannot also answer "does this caller expand it".
pub(crate) fn control_picture(character: char) -> Option<char> {
  /// The Control Pictures block, U+2400 upwards, in code point order — so the picture for a C0
  /// character is at its own index. Written out rather than computed as `0x2400 + n`, because that
  /// arithmetic needs a `u32` and the numeric rule places every integer in `src/`; a scalar value
  /// is `char`'s business and not one of painty's numbers. A test walks the table against
  /// `char::from_u32` so the transcription is checked rather than trusted.
  const C0: [char; 32] = [
    '␀', '␁', '␂', '␃', '␄', '␅', '␆', '␇', '␈', '␉', '␊', '␋', '␌', '␍', '␎', '␏', '␐', '␑', '␒',
    '␓', '␔', '␕', '␖', '␗', '␘', '␙', '␚', '␛', '␜', '␝', '␞', '␟',
  ];
  match character {
    '\0'..='\u{1f}' => C0.get(character as usize).copied(),
    '\u{7f}' => Some('\u{2421}'),
    '\u{80}'..='\u{9f}' => Some('\u{fffd}'),
    _ => None,
  }
}

/// Whether any character in `cluster` needs a stand-in.
///
/// Measurement and writing consult this same predicate, which is what keeps the cells counted and
/// the characters written in agreement.
///
/// **Any**, rather than "is one", and UAX#29 is why the two are almost the same question: GB4 and
/// GB5 break on both sides of a `Control`, so the only cluster that can hold a control character
/// alongside anything else is `CR LF`, which GB3 joins. Every other cluster this answers `true` for
/// is one character long.
pub(super) fn holds_a_control(cluster: &str) -> bool {
  cluster.chars().any(|c| control_picture(c).is_some())
}

/// The next tab stop at or after `column`, counting from zero.
#[inline]
const fn next_stop(column: u64, tab_width: TabWidth) -> u64 {
  let width = tab_width.get();
  column + (width - column % width)
}

/// The cells `text` occupies, ignoring tabs.
///
/// Measured over the whole slice rather than character by character, because a table lookup per
/// `char` cannot see a sequence: a joined emoji is several code points and one drawn glyph, and
/// summing their individual widths overstates it.
#[inline]
fn width_of(text: &str) -> u64 {
  text.width() as u64
}
