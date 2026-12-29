//! How many lines are left out between two drawn ones, stated once for every output.
//!
//! # Why this is a module and not a rule each renderer keeps
//!
//! It was two copies for exactly one review round, and the divergence they produced is the reason
//! this file exists. The terminal decided elision over a whole input's **anchors** — every line an
//! end of any span falls on — while the HTML renderer decided it inside each mark, from that span's
//! own two ends. A seven-line span with a secondary label on line five came out as all seven lines
//! in one output and as `1 2 3 4 ⋮ 7` in the other, with **line six in neither**.
//!
//! That was not a drift between two statements of one rule. Both copies computed the same
//! arithmetic; they applied it to different inputs. So the repair is both halves: the arithmetic
//! lives here, and both renderers feed it the same thing — the anchors of one input, in order.
//!
//! # The rule needs three numbers, and finding that out is what made it shareable
//!
//! The terminal used to carry a sorted `Vec<(first, reach)>` of every multi-line span's context
//! reach, where `reach = min(first + CONTEXT, last - 1)`, and look up the maximum reach at the
//! previous anchor. **None of that survives contact with the clamp it feeds.** The result is
//! immediately clamped to `next - 1`, and `last` is itself an anchor strictly greater than the
//! `previous` the span opens at — so `last >= next`, so `last - 1 >= next - 1`, so the `last` term
//! is always dominated and drops out. Every span opening at one anchor therefore reaches the same
//! place, and the maximum over them is that place.
//!
//! What is left is [`shown_between`]: the previous anchor, the next anchor, and one boolean saying
//! whether any bracket opens at the previous one. Three numbers, no allocation, no ordering — which
//! is why a renderer with no heap can call the same function a renderer with one does. The `Vec`
//! and the binary search are gone from the terminal as well; a linear scan over the caller's own
//! labels replaces them, and it costs nothing at the sizes a diagnostic has.

#[cfg(test)]
mod tests;

/// How many lines after a bracket's opening are shown before the rest are elided.
///
/// Three, and it is a layout rule rather than a budget. What it buys is that the drawn row count is
/// a function of the LABEL count: a two-byte span reaching across a ten-megabyte file costs its
/// opening, three lines, a gap and its closing, and not ten million rows.
pub(crate) const CONTEXT: u64 = 3;

/// How lines between two strictly increasing anchors `previous` and `next` are drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Between {
  /// Draw every line between `previous` and `next` with no elision row (either the two context
  /// regions meet/overlap or at most one line would be hidden).
  All,
  /// Draw lines `(previous + 1)..=after_previous`, then one elision row, then lines
  /// `before_next..next`. Always satisfies `previous <= after_previous`,
  /// `after_previous.saturating_add(2) < before_next`, and `before_next <= next`.
  Gap {
    after_previous: u64,
    before_next: u64,
  },
}

/// Returns the first 1-based line number to draw before the first anchor `first`.
///
/// Clamps at line 1 without underflowing for any `before` up to `u64::MAX`.
pub(crate) const fn context_before(first: u64, before: u64) -> u64 {
  let earliest = first.saturating_sub(before);
  if earliest < 1 { 1 } else { earliest }
}

/// Returns the last 1-based line number to attempt to draw after the last anchor `last`.
///
/// Saturates at `u64::MAX`; callers stop when `Source::line_after` reaches the end of the text.
pub(crate) const fn context_after(last: u64, after: u64) -> u64 {
  last.saturating_add(after)
}

/// Decides which lines to draw between two anchors `previous` and `next`.
///
/// `opens_a_bracket` says whether any multi-line span opens on `previous` (which earns at least
/// [`CONTEXT`] trailing lines). Caller-configured `after` and `before` extend trailing and leading
/// context respectively; whenever the two regions meet, overlap, or leave a single omitted line in
/// between, [`Between::All`] draws every intervening line with no elision row.
pub(crate) const fn between(
  previous: u64,
  next: u64,
  opens_a_bracket: bool,
  before: u64,
  after: u64,
) -> Between {
  if next <= previous {
    return Between::All;
  }
  let trail = if opens_a_bracket && CONTEXT > after {
    CONTEXT
  } else {
    after
  };
  let after_previous = previous.saturating_add(trail);
  let before_next = next.saturating_sub(before);
  if after_previous.saturating_add(2) < before_next {
    Between::Gap {
      after_previous,
      before_next,
    }
  } else {
    Between::All
  }
}

/// The last line drawn between two anchors when no extra caller context is requested, which is
/// `previous` itself when nothing is drawn between them.
#[cfg(test)]
pub(crate) const fn shown_between(previous: u64, next: u64, opens_a_bracket: bool) -> u64 {
  if next <= previous {
    return previous;
  }
  match between(previous, next, opens_a_bracket, 0, 0) {
    Between::All => next - 1,
    Between::Gap { after_previous, .. } => after_previous,
  }
}
