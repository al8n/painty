//! Bounded, allocation-free pre-order walk over a diagnostic and its related diagnostics.
//!
//! Uses a fixed stack sized to [`Diagnostic::max_related_depth`] so every output visits the exact
//! same subset in the exact same order without recursion or heap allocation.

use crate::Diagnostic;

const MAX_DEPTH: usize = Diagnostic::max_related_depth();
const MAX_RELATED: usize = Diagnostic::max_related();

/// One step of a bounded pre-order walk over a diagnostic tree.
pub(crate) enum Event<'a> {
  /// Entering a drawn diagnostic (`depth == 0` for the root under features that inspect nesting).
  Enter(
    &'a Diagnostic<'a>,
    #[cfg(any(
      feature = "terminal",
      feature = "html",
      feature = "lsp",
      feature = "sarif"
    ))]
    usize,
  ),
  /// Related diagnostics were omitted by the depth or count ceiling; under `terminal`, carries
  /// the depth where the first omitted diagnostic would have begun (`parent_depth + 1`).
  Omitted(#[cfg(feature = "terminal")] usize),
  /// Leaving a drawn diagnostic after its children and any omitted marker under it.
  Leave,
}

/// Walks `root` and its related diagnostics up to `max_depth` (clamped to
/// [`Diagnostic::max_related_depth`]) and at most [`Diagnostic::max_related`] related diagnostics
/// across all depths together.
pub(crate) fn walk<'a, E>(
  root: &'a Diagnostic<'a>,
  max_depth: usize,
  mut visit: impl FnMut(Event<'a>) -> Result<(), E>,
) -> Result<(), E> {
  let max_depth = max_depth.min(MAX_DEPTH);
  let mut stack: [(&'a [Diagnostic<'a>], usize); MAX_DEPTH] = [(&[], 0); MAX_DEPTH];
  let mut drawn_related: usize = 0;

  visit(Event::Enter(
    root,
    #[cfg(any(
      feature = "terminal",
      feature = "html",
      feature = "lsp",
      feature = "sarif"
    ))]
    0,
  ))?;
  if root.related().is_empty() {
    visit(Event::Leave)?;
    return Ok(());
  }
  if max_depth == 0 {
    visit(Event::Omitted(
      #[cfg(feature = "terminal")]
      1,
    ))?;
    visit(Event::Leave)?;
    return Ok(());
  }
  stack[0] = (root.related(), 0);
  let mut depth: usize = 1;

  while depth > 0 {
    let frame = &mut stack[depth - 1];
    if frame.1 >= frame.0.len() {
      depth -= 1;
      visit(Event::Leave)?;
      continue;
    }
    if drawn_related >= MAX_RELATED {
      visit(Event::Omitted(
        #[cfg(feature = "terminal")]
        depth,
      ))?;
      while depth > 0 {
        depth -= 1;
        visit(Event::Leave)?;
      }
      return Ok(());
    }

    let child = &frame.0[frame.1];
    frame.1 += 1;
    drawn_related += 1;

    let child_depth = depth;
    visit(Event::Enter(
      child,
      #[cfg(any(
        feature = "terminal",
        feature = "html",
        feature = "lsp",
        feature = "sarif"
      ))]
      child_depth,
    ))?;

    if child.related().is_empty() {
      visit(Event::Leave)?;
    } else if child_depth == max_depth {
      visit(Event::Omitted(
        #[cfg(feature = "terminal")]
        (child_depth + 1),
      ))?;
      visit(Event::Leave)?;
    } else {
      stack[depth] = (child.related(), 0);
      depth += 1;
    }
  }

  Ok(())
}
