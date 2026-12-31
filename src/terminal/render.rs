use core::{
  cmp::Reverse,
  fmt,
  panic::{RefUnwindSafe, UnwindSafe},
};
#[cfg(feature = "svg")]
use std::string::String;
use std::vec::Vec;

use super::{
  ColorCapability, LineCells,
  ariadne::Ariadne,
  codespan::Codespan,
  miette::Miette,
  paint::{Ansi, Indented, Painter, Surface},
  present::{Drawn, FooterContext, FooterRow, Frame, Onset, Part, Presentation, Standing, Wall},
  rustc::Rustc,
  width::{Budget, Focus, Mark, Row, TabWidth, units_from, write_unit},
};
#[cfg(test)]
use crate::RegionLine;
use crate::{
  Diagnostic, Input, Label, Line, LineBreak, Palette, Role, Source, Span, Theme, elide,
  highlight::RunCursor, link, related, source::Walk, suggest,
};

/// Lifetime-free description of one resolved [`Line`], reconstructed in O(1) against its
/// [`Source`] during emission.
#[derive(Debug, Clone, Copy)]
struct LineRecord {
  number: u64,
  span: Span,
  line_break: Option<LineBreak>,
}

impl LineRecord {
  #[inline]
  const fn of(line: Line<'_>) -> Self {
    Self {
      number: line.number(),
      span: line.span(),
      line_break: line.line_break(),
    }
  }

  #[inline]
  fn resolve<'a>(self, source: Source<'a>) -> Line<'a> {
    source.line_from_parts(self.number, self.span, self.line_break)
  }
}

/// Lifetime-free record of one drawable position in caller and source order.
#[derive(Debug, Clone, Copy)]
struct DrawableRecord {
  at: usize,
  input: usize,
  span: Span,
  primary: bool,
}

/// Lifetime-free record of the closing line of a multi-line span.
#[derive(Debug, Clone, Copy)]
struct ClosingRecord {
  line: LineRecord,
  covered: Span,
}

/// Lifetime-free record of one resolved placement before lines are gathered into excerpts.
#[derive(Debug, Clone, Copy)]
struct PlacementRecord {
  at: usize,
  primary: bool,
  opening_column: u64,
  opening_span: Span,
  opening_line: LineRecord,
  opening_covered: Span,
  closing: Option<ClosingRecord>,
  depth: u64,
  compact: bool,
}

impl PlacementRecord {
  #[inline]
  const fn first(&self) -> u64 {
    self.opening_line.number
  }

  #[inline]
  const fn last(&self) -> u64 {
    match self.closing {
      Some(closing) => closing.line.number,
      None => self.first(),
    }
  }
}

/// Lifetime-free record of one marker row, paired with `diagnostic` during emission to recover
/// the label text in O(1).
#[derive(Debug, Clone, Copy)]
struct PhraseRecord {
  primary: bool,
  at: usize,
  line: u64,
  ends: Ends,
  depth: u64,
  compact: bool,
}

/// Lifetime-free record of one drawn source line and its slice of marks.
#[derive(Debug, Clone)]
struct ExcerptRecord {
  line: LineRecord,
  marks: core::ops::Range<usize>,
  after: Option<u64>,
}

/// Lifetime-free record of one input's block.
#[derive(Debug, Clone)]
struct BlockRecord {
  input: usize,
  line: u64,
  column: u64,
  at: usize,
  depth: u64,
  excerpts: core::ops::Range<usize>,
  connectors: core::ops::Range<usize>,
}

/// Lifetime-free record of one diagnostic in the walked tree.
#[derive(Debug, Clone)]
struct DiagnosticRecord {
  blocks: core::ops::Range<usize>,
  gutter: u64,
}

/// Internal classification of why a terminal or SVG render failed.
///
/// Mapped to [`fmt::Error`] on [`fmt::Write`] entry points and to distinct
/// `std::io::ErrorKind` values on `std::io::Write` entry points.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RenderError {
  /// The allocator refused memory while growing a plan or capture buffer.
  OutOfMemory,
  /// The formatted SVG message exceeded `Terminal::max_svg_message_bytes`.
  #[cfg(feature = "svg")]
  MessageTooLarge,
  /// The writer refused a write or a caller's [`fmt::Display`] returned [`fmt::Error`].
  Format,
}

impl RenderError {
  #[inline]
  const fn into_fmt(self) -> fmt::Error {
    match self {
      Self::OutOfMemory | Self::Format => fmt::Error,
      #[cfg(feature = "svg")]
      Self::MessageTooLarge => fmt::Error,
    }
  }

  #[cfg(feature = "std")]
  #[inline]
  const fn io_kind(self) -> std::io::ErrorKind {
    match self {
      Self::OutOfMemory => std::io::ErrorKind::OutOfMemory,
      #[cfg(feature = "svg")]
      Self::MessageTooLarge => std::io::ErrorKind::InvalidInput,
      Self::Format => std::io::ErrorKind::Other,
    }
  }
}

/// Fallible binary min-heap over `(offset, placement_index)` backed by a reusable [`Vec`].
#[derive(Debug, Default)]
pub(super) struct PendingEnds(Vec<(usize, usize)>);

impl PendingEnds {
  pub(super) const fn new() -> Self {
    Self(Vec::new())
  }

  pub(super) fn clear(&mut self) {
    self.0.clear();
  }

  pub(super) fn peek(&self) -> Option<(usize, usize)> {
    self.0.first().copied()
  }

  pub(super) fn try_push(&mut self, item: (usize, usize)) -> Result<(), RenderError> {
    try_push(&mut self.0, item)?;
    let mut child = self.0.len() - 1;
    while child > 0 {
      let parent = (child - 1) / 2;
      if self.0[child] >= self.0[parent] {
        break;
      }
      self.0.swap(child, parent);
      child = parent;
    }
    Ok(())
  }

  pub(super) fn pop(&mut self) -> Option<(usize, usize)> {
    if self.0.is_empty() {
      return None;
    }
    let min = self.0.swap_remove(0);
    let len = self.0.len();
    let mut parent = 0;
    loop {
      let left = parent * 2 + 1;
      if left >= len {
        break;
      }
      let right = left + 1;
      let smallest = if right < len && self.0[right] < self.0[left] {
        right
      } else {
        left
      };
      if self.0[parent] <= self.0[smallest] {
        break;
      }
      self.0.swap(parent, smallest);
      parent = smallest;
    }
    Some(min)
  }
}

/// Fallible `Vec::push` returning [`RenderError::OutOfMemory`] instead of aborting on allocation
/// failure.
///
/// Allocates exact capacity when growing from empty (keeping one-shot single-label renders small)
/// and uses amortized growth once capacity is already allocated (preserving O(n) growth across
/// larger diagnostics).
#[inline]
fn try_push<T>(vec: &mut Vec<T>, value: T) -> Result<(), RenderError> {
  if vec.len() == vec.capacity() {
    if vec.capacity() == 0 {
      vec
        .try_reserve_exact(1)
        .map_err(|_| RenderError::OutOfMemory)?;
    } else {
      vec.try_reserve(1).map_err(|_| RenderError::OutOfMemory)?;
    }
  }
  vec.push(value);
  Ok(())
}

/// Fallible reservation mapped to [`RenderError::OutOfMemory`]: exact when empty, amortized when
/// already warm.
#[inline]
fn try_reserve_for<T>(vec: &mut Vec<T>, additional: usize) -> Result<(), RenderError> {
  if additional <= vec.capacity() - vec.len() {
    return Ok(());
  }
  if vec.capacity() == 0 {
    vec
      .try_reserve_exact(additional)
      .map_err(|_| RenderError::OutOfMemory)
  } else {
    vec
      .try_reserve(additional)
      .map_err(|_| RenderError::OutOfMemory)
  }
}

/// Reusable scratch space for [`Terminal::render_with`] and `Terminal::render_svg_with`.
///
/// Stores lifetime-free internal plan buffers so callers rendering many diagnostics can hoist one
/// `Scratch` outside the loop and reuse its capacity without repeated heap allocations. Every
/// internal growth uses fallible reservation and returns [`fmt::Error`] if the allocator refuses
/// memory rather than aborting.
#[derive(Debug, Default)]
pub struct Scratch {
  plan: Plan,
  #[cfg(feature = "svg")]
  svg_message: String,
  #[cfg(feature = "svg")]
  svg_ends: Vec<usize>,
}

impl Scratch {
  /// Creates an empty scratch buffer with no pre-allocated capacity.
  #[inline]
  #[must_use]
  pub const fn new() -> Self {
    Self {
      plan: Plan::new(),
      #[cfg(feature = "svg")]
      svg_message: String::new(),
      #[cfg(feature = "svg")]
      svg_ends: Vec::new(),
    }
  }

  /// Clears all retained records while keeping allocated capacity for reuse.
  pub fn clear(&mut self) {
    self.plan.clear();
    #[cfg(feature = "svg")]
    {
      self.svg_message.clear();
      self.svg_ends.clear();
    }
  }
}

/// Every auto trait [`Scratch`] carries, pinned alongside [`Terminal`].
const _: fn() = || {
  fn carries<T: 'static + Send + Sync + Unpin + UnwindSafe + RefUnwindSafe>() {}
  carries::<Scratch>();
};

/// A [`fmt::Display`] wrapper returned by [`Terminal::display`].
///
/// Streams the render directly into the formatter without buffering an intermediate string; if the
/// allocator refuses memory while building the plan, falls back to the render against no inputs
/// followed by `(source not shown: out of memory)` rather than failing [`fmt::Display::fmt`].
#[derive(Debug)]
pub struct Rendered<'a, P> {
  terminal: &'a Terminal<P>,
  diagnostic: &'a Diagnostic<'a>,
  inputs: &'a [Input<'a>],
}

impl<P> Clone for Rendered<'_, P> {
  #[inline]
  fn clone(&self) -> Self {
    *self
  }
}

impl<P> Copy for Rendered<'_, P> {}

impl<P: Palette> fmt::Display for Rendered<'_, P> {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    let mut scratch = Scratch::new();
    match self
      .terminal
      .render_with_error(&mut scratch, self.diagnostic, self.inputs, f)
    {
      Ok(()) => Ok(()),
      Err(RenderError::OutOfMemory) => {
        scratch.clear();
        let mut surface = Ansi::new(f);
        let mut target = EmitTarget {
          surface: &mut surface,
          capability: self.terminal.capability,
          #[cfg(feature = "svg")]
          captured: None,
        };
        self
          .terminal
          .emit(&mut scratch.plan, self.diagnostic, &[], &mut target)?;
        f.write_str("(source not shown: out of memory)\n")
      }
      Err(err) => Err(err.into_fmt()),
    }
  }
}

/// Which part of a span one mark draws.
///
/// A span drawn on one line is marked over the whole of what it covers there. A span drawn on more
/// than one is marked at its two ENDS and joined between them, so each end is a mark of its own on
/// a different line and the two are the same span — which is why this is a property of the mark
/// rather than of the row it lands in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Ends {
  /// The whole of a span that is drawn on one line.
  Whole,
  /// Where a span that reaches a later line begins.
  Opens,
  /// Where it finishes, and where its label is said.
  Closes,
}

/// What one marker row says, and where the position under it starts.
#[derive(Debug, Clone, Copy)]
pub(super) struct Phrase<'a> {
  pub(super) text: Option<&'a str>,
  pub(super) primary: bool,
  #[cfg(test)]
  pub(super) line: u64,
  pub(super) ends: Ends,
  /// The connector column the span was given, counting from 1, or zero for a span that needs none.
  pub(super) depth: u64,
  /// Opens in the margin rather than with a row of its own — see
  /// [`Presentation::opens_in_margin`].
  pub(super) compact: bool,
}

impl Phrase<'_> {
  /// The style everything this mark draws is written in — the marker, the label, and the connector
  /// that joins them.
  pub(super) const fn role(&self) -> Role {
    if self.primary {
      Role::PrimaryLabel
    } else {
      Role::SecondaryLabel
    }
  }
}

/// One multi-line span's connector: the rows it runs down, the column it runs in, and how it starts.
#[derive(Debug, Clone, Copy)]
pub(super) struct Connector {
  pub(super) first: u64,
  pub(super) last: u64,
  /// Counting from 1. Two spans open at the same row never share one — see [`Plan::block`].
  pub(super) depth: u64,
  pub(super) role: Role,
  /// Opens in the margin rather than with a row of its own — see
  /// [`Presentation::opens_in_margin`].
  pub(super) compact: bool,
}

impl Connector {
  /// Which part of this bracket the source row of `line` shows, and `None` where the bracket is
  /// not open at all.
  ///
  /// Arithmetic over the connector's two ends, so it is the renderer's and not a style's: a style
  /// that worked out for itself which line was which could disagree with the plan about where a
  /// span ends. What the style is asked is only what to DRAW for the answer.
  pub(super) const fn part_on(&self, line: u64) -> Option<Part> {
    if line < self.first || line > self.last {
      None
    } else if line == self.first {
      Some(Part::Opens)
    } else if line == self.last {
      Some(Part::Closes)
    } else {
      Some(Part::Runs)
    }
  }

  /// Whether the connector runs through the lines left out between `above` and `below`.
  ///
  /// A span's ends are both drawn, so neither can be inside a gap — which is what makes this a
  /// comparison against the two lines that bound it rather than against the lines it hides.
  pub(super) const fn spans_the_gap(&self, above: u64, below: u64) -> bool {
    self.first <= above && self.last >= below
  }
}

/// One input's block header handed to [`Presentation::open_block`].
#[derive(Debug, Clone, Copy)]
pub(super) struct Block<'a> {
  pub(super) origin: Option<&'a str>,
  /// Where the input's earliest caller position is, in the units the `-->` line reports.
  pub(super) line: u64,
  pub(super) column: u64,
}

/// Renders a diagnostic and its source to a fixed-width terminal.
///
/// # What this draws, and what it does not yet
///
/// One excerpt per source LINE: the line, drawn once, and a row of markers under it for every
/// position that falls there. `^` for the primary position, `-` for a secondary one, which is the
/// convention a reader already knows. Marker rows are in the order the caller gave the labels, so
/// the primary leads whether or not it is the leftmost thing on the line.
///
/// A span covering more than one line is **bracketed**: its two ends are marked on the lines they
/// fall on, a connector runs down the margin between them, and its label is said where it closes.
/// So the lines of one input are drawn in SOURCE order, which is what lets a connector mean
/// anything — a row between a span's ends is a line that span covers, and a reader can read the
/// extent off the margin rather than off two line numbers. Their caller order survives where it
/// still says something: it orders the inputs, it chooses what the `-->` line points at, and it
/// orders the marker rows under one line.
///
/// Overlapping spans get **separate connector columns**, assigned so that a span opening later runs
/// to the right of every span already open. One column would leave a reader unable to tell which
/// opening a closing belongs to, which is a wrong answer rather than a plainer one.
///
/// What is not here: several markers **merged onto one row**. Two positions on a line still get a
/// marker row each, which is a row-assignment problem of the same kind and is the next one.
///
/// # What k labels cost, and what a span covering a million lines costs
///
/// Per input: **one forward pass** over its text, whatever the label count — layer 2 walks
/// forwards, and a span's two ends are visited in one merged ascending order off a carried cursor.
/// Per drawn line: **one** scan for where the line ends, **one** bounded walk over its geometry,
/// and **one** source row. Per label: one marker row, and the label's own text once — and, for a
/// label whose span reaches another line, **one** further bounded walk over the line it opens on.
///
/// That last walk is counted here rather than folded into the row's, because it happens before any
/// row exists: whether an opening needs a marker row of its own depends on whether the row will
/// DRAW the cell it opens at, and the plan settles that ahead of writing anything. It is bounded by
/// the same [`max_source_bytes`](Self::max_source_bytes), and it is at most one per multi-line
/// label — so it is the same k the marker rows already are, on lines the render was going to walk
/// regardless.
///
/// The marker row is the honest floor rather than a gap. Two labels on a line are two things to
/// point at and two things to say, and no arrangement of rows makes them one. Everything that is
/// painty's — the resolve, the line scan, the geometry, the excerpt — is once per line.
///
/// **Rows do not scale with lines covered**, and that is a decision rather than a happy accident.
/// A row costs a bounded walk — [`max_source_bytes`](Self::max_source_bytes) — so drawing every
/// line a span touches would be a product of a bounded per-row cost and an *unbounded* row count,
/// which is the shape that bounds nothing: a two-byte span reaching across a ten-megabyte file
/// would ask for ten million rows. So the lines drawn for a multi-line span are its opening, its
/// closing, and at most the three after the opening; everything else is one `...` row. The drawn
/// count is therefore a function of the LABEL count, which is the k the marker rows already cost,
/// and no new budget is needed to say so.
///
/// What that does not reach is unchanged and is stated where it was:
/// [`max_source_bytes`](Self::max_source_bytes) bounds no walk that layer 2 does to find a line in
/// the first place, and finding a span's far end is linear in that end's offset exactly as finding
/// its start is.
///
/// ```
/// use painty::{Diagnostic, Location, Severity, Source, Span, terminal::{Input, Terminal}};
///
/// let text = "type Widget {\n  width: Int\n}\n";
/// let message = "`width` is defined twice";
/// let diagnostic = Diagnostic::new(
///   "mylang::schema::duplicate-field",
///   Severity::Error,
///   &message,
///   Location::new(0, Span::new(16, 21)),
/// )
/// .with_primary_label("redefined here");
///
/// let mut out = String::new();
/// Terminal::plain()
///   .render(&diagnostic, &[Input::new(Source::new(text))], &mut out)
///   .unwrap();
///
/// assert!(out.starts_with("error[mylang::schema::duplicate-field]: `width` is defined twice\n"));
/// assert!(out.contains("2 |   width: Int\n"));
/// assert!(out.contains("  |   ^^^^^ redefined here\n"));
/// ```
#[derive(Debug, Clone, Copy)]
pub struct Terminal<P> {
  palette: P,
  capability: ColorCapability,
  tab_width: TabWidth,
  width: u64,
  context_before: u64,
  context_after: u64,
  related_depth: usize,
  hyperlinks: bool,
  link_line: bool,
  /// How the rows are drawn — see [`like_rustc`](Self::like_rustc).
  ///
  /// A value rather than a type parameter on `Terminal`, and a `&'static dyn` rather than an
  /// enum matched at every hook. A caller reading `--style` out of a flag keeps ONE renderer
  /// type, which a type parameter would not have given it, and nothing in this crate's public
  /// signatures mentions the trait — which is what keeps the seam unfrozen until HTML has been
  /// through it.
  presentation: &'static dyn Presentation,
}

/// Every auto trait a [`Terminal`] carries, pinned rather than left to be inherited.
///
/// A `dyn` field forwards only what its trait promises, and `presentation` above is the first field
/// here that is not plain data. Bounded by `Debug` alone it took FOUR of these off a public type —
/// `Send` and `Sync`, which a caller sharing one configured renderer between worker threads needs,
/// and `UnwindSafe` and `RefUnwindSafe`, which one rendering inside `catch_unwind` needs. `Unpin`
/// was the only one that survived, and only because a reference is `Unpin` whatever it points at.
///
/// So the whole set is named, not the subset a reader thinks to check. Two of the four went
/// unnoticed through a review that caught the other two, which is the argument for asserting the
/// set rather than the pair: the next field of this kind should fail the build instead of a
/// caller's.
///
/// Both forms, because they fail differently. The concrete one is the type the documentation hands
/// out; the generic one says the renderer adds nothing of its own to whatever the palette already
/// was, and stays true for a palette this crate has never seen.
const _: fn() = || {
  fn carries<T: Send + Sync + Unpin + UnwindSafe + RefUnwindSafe>() {}
  fn over_any_palette<P: Send + Sync + Unpin + UnwindSafe + RefUnwindSafe>() {
    carries::<Terminal<P>>();
  }
  carries::<Terminal<Theme>>();
  over_any_palette::<Theme>();
};

impl Terminal<Theme> {
  /// The built-in theme, with no colour until a caller asks for some.
  ///
  /// [`ColorCapability::None`] rather than a guess: a renderer constructed without being told what
  /// it is writing to should produce something that is correct everywhere, and escapes in a file
  /// are not that.
  #[must_use]
  pub fn plain() -> Self {
    Self {
      palette: Theme::new(),
      capability: ColorCapability::None,
      tab_width: TabWidth::default(),
      width: Self::default_width(),
      context_before: 0,
      context_after: 0,
      related_depth: Diagnostic::max_related_depth(),
      hyperlinks: false,
      link_line: false,
      presentation: &Rustc,
    }
  }
}

impl<P: Palette> Terminal<P> {
  /// A renderer over any palette.
  #[must_use]
  pub fn with_palette(palette: P) -> Self {
    Self {
      palette,
      capability: ColorCapability::None,
      tab_width: TabWidth::default(),
      width: Self::default_width(),
      context_before: 0,
      context_after: 0,
      related_depth: Diagnostic::max_related_depth(),
      hyperlinks: false,
      link_line: false,
      presentation: &Rustc,
    }
  }

  /// Draws in the shape `rustc` does — the default.
  ///
  /// An arrow to the location, an indented gutter, `^` and `-` under the cells a span occupies,
  /// and a multi-line span reaching back into the source to mark the cell it ends at.
  ///
  /// Named for the renderer whose shape it follows, and not byte-compatible with it. What painty
  /// promises is the arrangement, not the bytes.
  #[must_use]
  pub fn like_rustc(mut self) -> Self {
    self.presentation = &Rustc;
    self
  }

  /// Draws in the shape `miette` does.
  ///
  /// A boxed location line, a box-drawing wall, a label hanging from its own row, and a
  /// multi-line span bracketed down the margin instead of reaching into the source.
  ///
  /// The two differ in **glyphs and layout only**. Colour is [`Theme`]'s and is unchanged by
  /// this, which is the split [`Role`] exists to make; and *what* is pointed at is the plan's, so
  /// a style cannot move a mark onto text the diagnostic is not about. The one thing it does
  /// change is whether a multi-line span's end is marked on a CELL at all: this style says it in
  /// the margin, so it is not.
  ///
  /// Named for the renderer whose shape it follows, and not byte-compatible with it.
  #[must_use]
  pub fn like_miette(mut self) -> Self {
    self.presentation = &Miette;
    self
  }

  /// Draws in the shape `ariadne` does.
  ///
  /// One frame around the whole report rather than one per input, an arrow drawn into the source
  /// row where a multi-line span opens and closes, and a label hanging from a corner below.
  ///
  /// It distinguishes the position a diagnostic is ABOUT by **colour alone** — ariadne gives every
  /// label a colour of its own — so at [`ColorCapability::None`] a primary and a secondary label
  /// are drawn with the same glyphs. The other two styles reach for a second character or a
  /// heavier one instead; a caller who needs the distinction without colour wants one of those.
  ///
  /// Named for the renderer whose shape it follows, and not byte-compatible with it.
  #[must_use]
  pub fn like_ariadne(mut self) -> Self {
    self.presentation = &Ariadne;
    self
  }

  /// Draws in the shape `codespan-reporting` does.
  ///
  /// The arrangement [`like_rustc`](Self::like_rustc) draws — an arrow to the location, carets
  /// under the cells, the label on the marker's own row — in box-drawing characters, with a
  /// multi-line span's two corners reaching back into the source behind whatever they cross.
  ///
  /// Named for the renderer whose shape it follows, and not byte-compatible with it. One departure
  /// is deliberate rather than incidental: that crate announces a multi-line span in the margin
  /// whenever the span begins at or before its line's first non-blank, which cannot distinguish two
  /// spans opening at two columns of the same indentation. painty uses the rule
  /// [`like_rustc`](Self::like_rustc) uses.
  #[must_use]
  pub fn like_codespan(mut self) -> Self {
    self.presentation = &Codespan;
    self
  }

  /// The renderer drawn by a presentation the crate's own tests supply.
  ///
  /// **`#[cfg(test)]`, and that is the whole of its exposure**: it does not exist in a build a
  /// caller can make, so it adds nothing to the public surface and cannot be reached by one.
  ///
  /// It is here because the thing worth asserting about this seam is not what a style DRAWS but
  /// what the renderer HANDS it. Every property before this one read a style's output back and
  /// inferred the state behind it, which is an oracle that can only see what a style happens to
  /// put on the page — and a connector the renderer got wrong is invisible to a parser looking for
  /// marks. A presentation that draws nothing and records its arguments asserts the contract
  /// itself; see `what_a_style_is_handed_below_a_source_row_is_the_running_state`.
  #[cfg(test)]
  #[must_use]
  pub(super) fn with_presentation(mut self, presentation: &'static dyn Presentation) -> Self {
    self.presentation = presentation;
    self
  }

  /// Sets how much colour the output can carry — see [`ColorChoice::resolve`](super::ColorChoice).
  #[must_use]
  pub fn with_capability(mut self, capability: ColorCapability) -> Self {
    self.capability = capability;
    self
  }

  /// Sets the distance between tab stops, clamped to `1..=`[`LineCells::max_tab_width`].
  #[must_use]
  pub fn with_tab_width(mut self, tab_width: u64) -> Self {
    self.tab_width = TabWidth::clamp(tab_width);
    self
  }

  /// The default excerpt width in display cells when a caller does not call
  /// [`with_width`](Self::with_width).
  #[inline]
  #[must_use]
  pub const fn default_width() -> u64 {
    140
  }

  /// Sets the maximum displayed width of a source excerpt row in cells, including any leading or
  /// trailing `…`.
  ///
  /// Lines that fit within `width` cells are drawn whole from column 1. Longer lines are windowed
  /// around their marks with `…` wherever characters were omitted. Clamped to
  /// `1..=`[`max_rendered_width`](Self::max_rendered_width).
  #[must_use]
  pub fn with_width(mut self, width: u64) -> Self {
    self.width = width.clamp(1, Self::max_rendered_width());
    self
  }

  /// Sets how many lines of source context to show before and after each marked region.
  ///
  /// Defaults to `(0, 0)`. Context stops at line 1 and the end of the input, and a single omitted
  /// line between two context regions is drawn as that line rather than as an elision row.
  #[must_use]
  pub fn with_context_lines(mut self, before: u64, after: u64) -> Self {
    self.context_before = before;
    self.context_after = after;
    self
  }

  /// Sets how deep related diagnostics are drawn.
  ///
  /// Clamped to `0..=`[`Diagnostic::max_related_depth`] (default 8). `0` draws no related
  /// diagnostics.
  #[inline]
  #[must_use]
  pub fn with_related_depth(mut self, depth: usize) -> Self {
    self.related_depth = depth.min(Diagnostic::max_related_depth());
    self
  }

  /// Enables or disables OSC 8 hyperlinks around the diagnostic code when
  /// [`Diagnostic::url`] is set and allowed.
  ///
  /// Defaults to `false`. Even when enabled, no hyperlink escape is emitted at
  /// [`ColorCapability::None`].
  #[inline]
  #[must_use]
  pub fn with_hyperlinks(mut self, hyperlinks: bool) -> Self {
    self.hyperlinks = hyperlinks;
    self
  }

  /// Enables or disables a trailing note line printing [`Diagnostic::url`] when the code was not
  /// emitted as a hyperlink.
  ///
  /// Defaults to `false`.
  #[inline]
  #[must_use]
  pub fn with_link_line(mut self, link_line: bool) -> Self {
    self.link_line = link_line;
    self
  }

  /// Returns the display columns the marker row occupies for a single mark alone on one drawn line.
  ///
  /// Internal to tests: with windowed rows, a mark's rendered columns can depend on other marks on
  /// the same line and on whether it opens or closes a multi-line span.
  #[cfg(test)]
  pub(super) fn underline(&self, drawn: RegionLine<'_>) -> core::ops::Range<u64> {
    let measure = self.measure();
    let mut marks = [Mark::new(drawn.covered(), ())];
    measure
      .cells(drawn.line())
      .place_marks(&mut marks, measure.budget);
    never_empty(marks[0].columns())
  }

  /// The widest an excerpt is drawn, in cells.
  ///
  /// # A budget on one factor of a product bounds nothing
  ///
  /// A rendered row is the source line's length times the tab width, and three rounds of review
  /// bounded neither. The tab width is clamped by [`LineCells::max_tab_width`] — that is the
  /// multiplier. The line length is the caller's, and it is the other factor. Neither cap reaches
  /// the product, so a file of tabs a few tens of MiB long asks for billions of cells: first as an
  /// allocation, and then, once the rows were streamed instead, as output to any writer willing to
  /// take it. A writer that refuses early stops it. A `String` or a log sink says yes to all of it.
  ///
  /// So the bound is on the thing that actually grows. Past this many cells an excerpt stops and
  /// says so with `…` rather than cutting in silence, and the marker row is clipped to the same
  /// window — a diagnostic that quietly truncates is worse than one that admits it. Beyond the
  /// ceiling the output is a function of this number rather than of the input: two files an order
  /// of magnitude apart in width render byte for byte the same.
  ///
  /// Wider than any terminal anybody uses, so no real diagnostic reaches it, and small enough that
  /// a row cannot become a denial of service. It bounds what this renderer DRAWS;
  /// [`LineCells::write_expanded`] still writes whatever it is handed, because a caller drawing its
  /// own excerpt owns the size of what it asked for.
  ///
  /// # What it covers: the excerpt, and not the caller's own words
  ///
  /// This bounds **source-excerpt geometry**. It does not bound the message, the code, the origin,
  /// the labels or the help text, and that is a decision rather than a gap. A whole render is
  /// therefore
  ///
  /// > a bound from this number, **plus** whatever the caller passed in.
  ///
  /// The two halves differ in kind. An excerpt **amplifies**: 257 bytes of tabs become 65,536
  /// cells, two hundred and fifty times what was handed over and nothing the caller could have
  /// predicted from it. Bounding that is painty's job because painty created it. Caller text
  /// **passes through**: a ten-megabyte label is printed once and produces ten megabytes, the
  /// caller already knows how long its own string is, and it can pass a shorter one.
  ///
  /// Truncating it would be the worse failure. A diagnostic exists to say something, and one that
  /// silently drops the part its author wrote is lying about what it was asked to report — an
  /// invisible loss, in exchange for bounding a size the caller had already chosen. `rustc` does not
  /// cut your error message either.
  ///
  /// Both halves are pinned in `tests/writer_discipline.rs`: that no small input yields a large
  /// excerpt, and that a large label really does come out whole.
  ///
  /// # Where "passes through" stops being true, which is one renderer and one input
  ///
  /// [`render_svg`](Self::render_svg) **retains** the message instead of printing it — it renders
  /// twice and may only ask a [`Display`](fmt::Display) once — and the message is the one caller
  /// input that is not a `&str` the caller had to allocate. So neither reason above survives there:
  /// it does not stream past a writer that could refuse it, and a caller value of two words can
  /// synthesize a gigabyte of it. That renderer, and only that renderer, bounds one caller input,
  /// with [`max_svg_message_bytes`](Self::max_svg_message_bytes) — which refuses rather than
  /// truncates, so the paragraph above still holds about what a diagnostic may quietly drop.
  ///
  /// Nor does it bound the **connector margin** a bracketed span adds to the left of every row,
  /// which is one column per multi-line span and so is a function of the label count rather than of
  /// the source. That is the same k a marker row per label already is, and it is bounded for the
  /// same reason: the caller chose how many labels to send.
  #[inline]
  #[must_use]
  pub const fn max_rendered_width() -> u64 {
    4096
  }

  /// How many bytes of a source line an excerpt will examine.
  ///
  /// # This is the bound; the cell ceiling is a layout rule
  ///
  /// [`max_rendered_width`](Self::max_rendered_width) says how wide a row is DRAWN. It does not
  /// bound cost, and treating it as though it did is how five rounds of review kept finding one
  /// class a door along. Each budget was denominated in the resource the previous defect had
  /// consumed — allocation, then emission, then cells — and each was walked past through one it was
  /// not. A run of `U+200B` occupies no cells at all, so a cell ceiling is structurally unable to
  /// see it, and so would be a sixth ceiling denominated in whatever the sixth defect costs.
  ///
  /// Bytes are different in kind. Every input that has cost painty anything — tabs amplifying into
  /// cells, long lines, spans past the window, zero-width runs, combining sequences — first had to
  /// be **supplied**, and supplying it costs the caller a byte. A bound here sits upstream of the
  /// class rather than beside it: in this layer nothing consumes unbounded work without unbounded
  /// input, so one number bounds the walk, the row, the marker row and the segmentation under them.
  ///
  /// # It is spent by slicing, because a check is one cluster too late
  ///
  /// The budget used to be a test inside the loop, and a test runs *after* the segmenter has read
  /// the unit it rejects. A grapheme cluster has no length limit — a base with eight megabytes of
  /// combining marks is one — so the first unit could cost eight megabytes against a budget of
  /// sixty-four kilobytes, and it did: measured against a one-megabyte cluster, 8.21×. "Bytes
  /// examined" was false by up to one cluster, and one cluster is unbounded.
  ///
  /// So the segmenter is handed this many bytes and no more. What that costs is precision at the
  /// edge, in the safe direction: the last unit of a cut slice may be half of a cluster that
  /// continues past the cap, so it is not drawn, and a cluster that happened to end exactly at the
  /// cap is elided one unit early on a row that was being elided anyway. Half a cluster is not
  /// something a terminal can draw, and drawing it would be the other kind of wrong.
  ///
  /// # What it does not reach
  ///
  /// Written down rather than left to be discovered. Resolving a byte offset to a line and column
  /// is layer 2's scan, linear in the offset, as is finding where the line ENDS — and that one is
  /// linear in the line however small the span. Both are 1× in input the caller supplied, so they
  /// are pass-through rather than amplification — the distinction
  /// [`max_rendered_width`](Self::max_rendered_width) draws — but neither is bounded by this
  /// number, and no number placed here could bound them.
  ///
  /// Sixteen times the cell ceiling, so a line reaches it only by averaging under one cell per
  /// sixteen bytes. Ordinary text does not come close: ASCII is one to one, CJK three bytes to two
  /// cells, a long emoji sequence far denser than that. A line that trips this was built to.
  ///
  /// The renderer reads 32 KiB on each side of what it shows. Where they take at least 4,096
  /// cells, or the line ends before them, each cluster is drawn whole and each mark stands on its
  /// text, and no single cluster is longer than 32 KiB. Below that, a cluster at the edge may be
  /// drawn in part or left out.
  #[inline]
  #[must_use]
  pub const fn max_source_bytes() -> u64 {
    65_536
  }

  /// How many bytes of the caller's formatted message [`render_svg`](Self::render_svg) will hold.
  ///
  /// # Why this renderer bounds caller text when the others deliberately do not
  ///
  /// [`max_rendered_width`](Self::max_rendered_width) settles that painty does not bound the
  /// caller's own words, and gives two reasons: caller text **passes through** — printed once,
  /// straight to the writer, so a writer unwilling to take it refuses it — and the caller already
  /// spent the memory it is asking painty to spend, so it can pass something shorter. That holds
  /// for [`render`](Self::render) and for `painty::html`. Both halves of it are
  /// false here, and this is the only place they are.
  ///
  /// It does not pass through. An SVG states its size in its root element, so the render runs
  /// twice, and a [`Display`](fmt::Display) may not be asked twice — so the message is formatted
  /// once and **retained** across both passes. None of it streams, and `out` is offered nothing
  /// until all of it is in memory.
  ///
  /// And it is not the caller's memory. Every other input a [`Diagnostic`] carries is a `&str` the
  /// caller allocated, so supplying a megabyte cost the caller a megabyte. The message is a
  /// `&dyn Display`: two words that can synthesize a gigabyte, and the one input in this crate
  /// whose size is not already bounded by memory the caller has spent.
  ///
  /// # What it costs a caller nowhere near it
  ///
  /// Nothing. This is a ceiling and not a size: nothing is reserved against this number up front,
  /// so an ordinary message costs an ordinary message.
  ///
  /// It bounds the **allocation** and not only the length. The capture grows geometrically, which
  /// is what keeps a message accumulated one scalar at a time from costing a quadratic amount of
  /// copying, and that growth is clamped here — so the capacity behind a message is at most this
  /// number rather than the next power of two above it.
  ///
  /// # What a caller sees, and how it tells this apart from its own writer refusing
  ///
  /// `Err(`[`fmt::Error`]`)` — and **`out` was never offered a byte**. The message is captured
  /// before the root element is written, so a refusal here happens before the writer is consulted
  /// at all, which is what distinguishes the two: [`fmt::Error`] carries no payload, so an untouched
  /// `out` beside an `Err` is what says the message was the reason.
  ///
  /// It is also predictable before the call, which is the stronger half — a caller knows its own
  /// message and can read this number.
  ///
  /// The refusal is whole rather than partial. Truncating a message to fit would be the failure
  /// [`max_rendered_width`](Self::max_rendered_width) already refuses for a label: a diagnostic
  /// that silently drops the part its author wrote lies about what it was asked to report.
  ///
  /// # What it does not promise, said plainly
  ///
  /// That a message under this number renders. It bounds what the capture will *attempt*; whether
  /// the machine can serve the attempt is the allocator's answer, and under memory pressure it may
  /// be no. On [`render_svg`](Self::render_svg) and [`render_svg_with`](Self::render_svg_with)
  /// that arrives as the same [`fmt::Error`] with `out` untouched, rather than as the process
  /// aborting — which is what an ordinary `String` would have done, in the middle of reporting a
  /// failure that had already happened. On `std::io::Write` entry points the two causes map to
  /// `std::io::ErrorKind::InvalidInput` and `std::io::ErrorKind::OutOfMemory`.
  ///
  /// # The number
  ///
  /// A mebibyte — sixteen times [`max_source_bytes`](Self::max_source_bytes), on the reasoning that
  /// already makes that one sixteen times the cell ceiling: far enough past any honest value that
  /// reaching it means something built it. A message that long is a pathological *image* well
  /// before it is a pathological allocation, since the document spends about twenty-two bytes a
  /// cell and a mebibyte of prose is a twenty-eight-megabyte SVG. Sizing it to make the output
  /// reasonable would be answering the wrong question — the writer can refuse the output, which is
  /// exactly what it cannot do about the capture.
  ///
  /// Fixed rather than configurable, like the two budgets above it.
  #[cfg(feature = "svg")]
  #[cfg_attr(docsrs, doc(cfg(feature = "svg")))]
  #[inline]
  #[must_use]
  pub const fn max_svg_message_bytes() -> u64 {
    1_048_576
  }

  /// How this renderer measures a line, and what measuring one may spend.
  pub(super) fn measure(&self) -> Measure {
    Measure {
      tab_width: self.tab_width,
      budget: Budget {
        cells: self.width,
        bytes: Self::max_source_bytes(),
      },
    }
  }

  /// Writes `diagnostic` against the caller's inputs.
  ///
  /// # Why a list, and not one source
  ///
  /// This took a single [`Source`](crate::Source) and resolved every span against it, ignoring
  /// [`Location::source`](crate::Location::source) entirely. A diagnostic whose label points into
  /// a *different* input — "first defined here", in another file, which is the commonest
  /// multi-file diagnostic there is — was rendered against the wrong text, with a confident line
  /// number and a marker under whatever happened to be there. Silently wrong output, which is the
  /// failure this crate exists to prevent.
  ///
  /// So a location's `source` is used for what it is: an index into the list the producer was
  /// numbering. Out of range draws no excerpt rather than a fabricated one, on the same terms as
  /// [`Location::entire`](crate::Location::entire).
  ///
  /// painty still owns no mapping from an index to a filename — [`Input::origin`] is the caller's
  /// name for its own input, supplied because only the caller has it.
  pub fn render(
    &self,
    diagnostic: &Diagnostic<'_>,
    inputs: &[Input<'_>],
    out: &mut impl fmt::Write,
  ) -> fmt::Result {
    let mut scratch = Scratch::new();
    self.render_with(&mut scratch, diagnostic, inputs, out)
  }

  /// Writes `diagnostic` against the caller's inputs, reusing the internal workspace in `scratch`.
  ///
  /// Produces output byte-for-byte identical to [`render`](Self::render). Reusing one [`Scratch`]
  /// across diagnostics avoids repeated heap allocations when the retained capacity covers the new
  /// diagnostic. Returns [`fmt::Error`] if either `out` refuses a write or the allocator refuses
  /// memory, leaving `out` untouched on allocation failure.
  pub fn render_with(
    &self,
    scratch: &mut Scratch,
    diagnostic: &Diagnostic<'_>,
    inputs: &[Input<'_>],
    out: &mut impl fmt::Write,
  ) -> fmt::Result {
    self
      .render_with_error(scratch, diagnostic, inputs, out)
      .map_err(RenderError::into_fmt)
  }

  fn render_with_error(
    &self,
    scratch: &mut Scratch,
    diagnostic: &Diagnostic<'_>,
    inputs: &[Input<'_>],
    out: &mut impl fmt::Write,
  ) -> Result<(), RenderError> {
    let mut surface = Ansi::new(out);
    self.draw_with(
      &mut scratch.plan,
      diagnostic,
      inputs,
      &mut surface,
      self.capability,
    )
  }

  /// Returns a [`fmt::Display`] adapter that streams this render when formatted.
  ///
  /// Matches [`render`](Self::render) when allocation succeeds, and if the allocator refuses
  /// memory while building the plan, falls back to the render against no inputs followed by
  /// `(source not shown: out of memory)` so `to_string()` and `format!` do not panic.
  #[inline]
  #[must_use]
  pub const fn display<'a>(
    &'a self,
    diagnostic: &'a Diagnostic<'a>,
    inputs: &'a [Input<'a>],
  ) -> Rendered<'a, P> {
    Rendered {
      terminal: self,
      diagnostic,
      inputs,
    }
  }

  /// Writes `diagnostic` against the caller's inputs into a [`std::io::Write`].
  ///
  /// Preserves the exact [`std::io::Error`] returned by `out`. Otherwise returns
  /// [`std::io::ErrorKind::OutOfMemory`] if allocation is refused, or
  /// [`std::io::ErrorKind::Other`] if a caller [`fmt::Display`] fails.
  #[cfg(feature = "std")]
  #[cfg_attr(docsrs, doc(cfg(all(feature = "terminal", feature = "std"))))]
  pub fn render_io(
    &self,
    diagnostic: &Diagnostic<'_>,
    inputs: &[Input<'_>],
    out: &mut impl std::io::Write,
  ) -> std::io::Result<()> {
    let mut scratch = Scratch::new();
    self.render_io_with(&mut scratch, diagnostic, inputs, out)
  }

  /// Writes `diagnostic` against the caller's inputs into a [`std::io::Write`], reusing `scratch`.
  ///
  /// Preserves the exact [`std::io::Error`] returned by `out`. Otherwise returns
  /// [`std::io::ErrorKind::OutOfMemory`] if allocation is refused, or
  /// [`std::io::ErrorKind::Other`] if a caller [`fmt::Display`] fails.
  #[cfg(feature = "std")]
  #[cfg_attr(docsrs, doc(cfg(all(feature = "terminal", feature = "std"))))]
  pub fn render_io_with(
    &self,
    scratch: &mut Scratch,
    diagnostic: &Diagnostic<'_>,
    inputs: &[Input<'_>],
    out: &mut impl std::io::Write,
  ) -> std::io::Result<()> {
    let mut writer = crate::io::IoWriter::new(out);
    let result = self
      .render_with_error(scratch, diagnostic, inputs, &mut writer)
      .map_err(RenderError::io_kind);
    writer.finish(result)
  }

  /// Writes the same SVG image as [`render_svg`](Self::render_svg) into a [`std::io::Write`].
  ///
  /// Preserves the exact [`std::io::Error`] returned by `out`. Otherwise returns
  /// [`std::io::ErrorKind::OutOfMemory`] if allocation is refused,
  /// [`std::io::ErrorKind::InvalidInput`] if the formatted message exceeds
  /// [`max_svg_message_bytes`](Self::max_svg_message_bytes), or [`std::io::ErrorKind::Other`] if a
  /// caller [`fmt::Display`] fails.
  #[cfg(all(feature = "svg", feature = "std"))]
  #[cfg_attr(docsrs, doc(cfg(all(feature = "svg", feature = "std"))))]
  pub fn render_svg_io(
    &self,
    diagnostic: &Diagnostic<'_>,
    inputs: &[Input<'_>],
    out: &mut impl std::io::Write,
  ) -> std::io::Result<()> {
    let mut scratch = Scratch::new();
    self.render_svg_io_with(&mut scratch, diagnostic, inputs, out)
  }

  /// Writes the same SVG image as [`render_svg_with`](Self::render_svg_with) into a
  /// [`std::io::Write`], reusing `scratch`.
  ///
  /// Preserves the exact [`std::io::Error`] returned by `out`. Otherwise returns
  /// [`std::io::ErrorKind::OutOfMemory`] if allocation is refused,
  /// [`std::io::ErrorKind::InvalidInput`] if the formatted message exceeds
  /// [`max_svg_message_bytes`](Self::max_svg_message_bytes), or [`std::io::ErrorKind::Other`] if a
  /// caller [`fmt::Display`] fails.
  #[cfg(all(feature = "svg", feature = "std"))]
  #[cfg_attr(docsrs, doc(cfg(all(feature = "svg", feature = "std"))))]
  pub fn render_svg_io_with(
    &self,
    scratch: &mut Scratch,
    diagnostic: &Diagnostic<'_>,
    inputs: &[Input<'_>],
    out: &mut impl std::io::Write,
  ) -> std::io::Result<()> {
    let mut writer = crate::io::IoWriter::new(out);
    let result = self
      .render_svg_with_error(scratch, diagnostic, inputs, &mut writer)
      .map_err(RenderError::io_kind);
    writer.finish(result)
  }

  /// Writes the same render as [`render`](Self::render), as an SVG image of a terminal.
  ///
  /// # It is a surface, not a second renderer
  ///
  /// The plan, the style, the elision and the geometry are [`render`](Self::render)'s — the same
  /// call, writing to a different medium. So every style already has an SVG:
  /// [`like_rustc`](Self::like_rustc), [`like_miette`](Self::like_miette),
  /// [`like_ariadne`](Self::like_ariadne) and [`like_codespan`](Self::like_codespan) draw here with
  /// nothing added, and the invariant that a style changes appearance and never changes which
  /// source is marked is inherited rather than restated. The document's rows are, character for
  /// character, the rows [`render`](Self::render) writes.
  ///
  /// A **monospace image of a terminal**, deliberately, and not a drawing with real geometry: SVG
  /// has no layout engine, so placing a label under a span of variable-width text needs that text's
  /// advance in the font that will draw it — a measurement this crate has no font to take and does
  /// not intend to acquire. What it does have is the cell each grapheme cluster was assigned, so
  /// every cluster is drawn at an absolute coordinate computed from that: no font metric enters the
  /// placement, and a caret is under its glyph in any face at all.
  ///
  /// # The stylesheet, and the class per [`Role`]
  ///
  /// The document carries a `<style>` element generated from this renderer's palette, so it stands
  /// alone in a README with no stylesheet attached; the runs carry **classes**, so an outer sheet
  /// still overrides it. The names are `painty::html`'s, so one list of selectors themes both:
  ///
  /// | class | [`Role`] |
  /// |---|---|
  /// | `painty-error`, `painty-warning`, `painty-advice` | `Role::Severity` |
  /// | `painty-code` | `Role::Code` |
  /// | `painty-gutter` | `Role::Gutter` |
  /// | `painty-number` | `Role::LineNumber` |
  /// | `painty-text` | `Role::SourceText` |
  /// | `painty-primary`, `painty-secondary` | `Role::PrimaryLabel`, `Role::SecondaryLabel` |
  /// | `painty-help` | `Role::Help` |
  /// | `painty-note` | `Role::Note` |
  /// | `painty-insertion` | `Role::Insertion` |
  /// | `painty-deletion` | `Role::Deletion` |
  ///
  /// The stylesheet emits rules only for roles the image actually uses, and a role the palette
  /// asks nothing of gets no rule, which is what leaves `painty-text` free for an embedder to
  /// claim. [`Style::background`](crate::Style::background) is the one property with no
  /// equivalent — SVG text has no background, and drawing one means a rectangle as wide as a run
  /// that has not been written yet — so it is dropped. None of painty's built-in themes sets one.
  ///
  /// # Two passes over the diagnostic, and exactly one formatting of its message
  ///
  /// An SVG declares its size in its root element, and the size is a function of the whole render.
  /// The alternative is materialising the document to measure it, which would take from a bounded
  /// writer the ability to refuse something it never saw — the property [`render`](Self::render) is
  /// built around, and `tests/writer_discipline.rs` holds it to. So the render runs twice and no
  /// document is ever held.
  ///
  /// Running it twice used to mean **formatting the caller's message twice**, and that is not an
  /// assumption a renderer is entitled to make. A [`Display`](fmt::Display) may be stateful — a
  /// counter, a cursor over a stream, a value that reports how many times it has been asked — and
  /// nothing in its contract says two formattings agree. One that did not was silently given a
  /// viewport measured against text the document does not contain.
  ///
  /// So the message is formatted **once**, into a string, and both passes read that string. It is
  /// the only input a render has that is not already a `&str`: the code, the labels, the origins,
  /// the help and every byte of source text are borrowed data that reads the same however often it
  /// is walked. What it costs is that string — the same bytes [`render`](Self::render) would have
  /// handed the writer, held instead of streamed — and what it buys is that the two passes are two
  /// walks over one value rather than two invocations of a caller's code.
  ///
  /// # What the first pass spends before the writer is asked anything, and what bounds it
  ///
  /// Written down rather than left to be found. The measuring pass builds the render's plan and
  /// walks every drawn row before `out` is offered its first byte, so a writer that refuses after a
  /// fixed count cannot stop it. What that costs is bounded by data the caller already holds — a
  /// plan is linear in the labels, and a row is bounded by
  /// [`max_source_bytes`](Self::max_source_bytes) — with one exception, which is the message.
  ///
  /// Formatting it once bounds how often a `Display` is asked. It does not bound what the `Display`
  /// answers, and holding it between the passes turns the answer into retained memory: a
  /// `&dyn Display` is two words that may synthesize a gigabyte, so a caller's value smaller than
  /// this sentence could make the render allocate a gigabyte and spend a gigabyte of work before
  /// `out` was offered anything to refuse. That is not a hypothetical shape for a crate whose whole
  /// job is reporting a failure that has already happened.
  ///
  /// So the capture is bounded: past
  /// [`max_svg_message_bytes`](Self::max_svg_message_bytes) it refuses, **before** the bytes are
  /// appended rather than after, and the render returns [`fmt::Error`] with `out` never offered a
  /// byte. With that in place every input to the first pass is bounded by memory the caller has
  /// already spent, which is what the paragraph above claims and what a synthesizing `Display` was
  /// the one counterexample to.
  ///
  /// # The capability is not consulted
  ///
  /// [`ColorCapability`] decides which escape sequences a *terminal* may be sent. This medium has
  /// none, so the palette is read at full fidelity and `Terminal::plain()` produces a coloured
  /// image. Asking for no colour is [`Theme::monochrome`](crate::Theme::monochrome), which is the
  /// same answer [`Style::without_color`](crate::Style::without_color) already gives.
  ///
  /// ```
  /// use painty::{Diagnostic, Location, Severity, Source, Span, terminal::{Input, Terminal}};
  ///
  /// let text = "type Widget {\n  width: Int\n}\n";
  /// let diagnostic = Diagnostic::new(
  ///   "mylang::schema::duplicate-field",
  ///   Severity::Error,
  ///   &"`width` is defined twice",
  ///   Location::new(0, Span::new(16, 21)),
  /// )
  /// .with_primary_label("redefined here");
  ///
  /// let mut out = String::new();
  /// Terminal::plain()
  ///   .render_svg(&diagnostic, &[Input::new(Source::new(text))], &mut out)
  ///   .unwrap();
  ///
  /// assert!(out.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\""));
  /// assert!(out.ends_with("</svg>\n"));
  ///
  /// // The five cells `width` occupies, each carrying its own coordinate — which is what puts
  /// // them under the five cells of the word above whatever face draws the image.
  /// assert!(out.contains(r#"<tspan class="painty-primary">"#));
  /// assert_eq!(out.matches(r#">^</tspan>"#).count(), 5);
  /// ```
  #[cfg(feature = "svg")]
  #[cfg_attr(docsrs, doc(cfg(feature = "svg")))]
  pub fn render_svg(
    &self,
    diagnostic: &Diagnostic<'_>,
    inputs: &[Input<'_>],
    out: &mut impl fmt::Write,
  ) -> fmt::Result {
    let mut scratch = Scratch::new();
    self.render_svg_with(&mut scratch, diagnostic, inputs, out)
  }

  /// Writes the same SVG image as [`render_svg`](Self::render_svg), reusing the internal workspace
  /// and message capture buffer in `scratch`.
  ///
  /// Reusing one [`Scratch`] across diagnostics avoids repeated heap allocations when the retained
  /// capacity covers the new diagnostic and formatted message. Returns [`fmt::Error`] with `out`
  /// untouched if the message exceeds [`max_svg_message_bytes`](Self::max_svg_message_bytes) or
  /// if the allocator refuses memory.
  #[cfg(feature = "svg")]
  #[cfg_attr(docsrs, doc(cfg(feature = "svg")))]
  pub fn render_svg_with(
    &self,
    scratch: &mut Scratch,
    diagnostic: &Diagnostic<'_>,
    inputs: &[Input<'_>],
    out: &mut impl fmt::Write,
  ) -> fmt::Result {
    self
      .render_svg_with_error(scratch, diagnostic, inputs, out)
      .map_err(RenderError::into_fmt)
  }

  #[cfg(feature = "svg")]
  fn render_svg_with_error(
    &self,
    scratch: &mut Scratch,
    diagnostic: &Diagnostic<'_>,
    inputs: &[Input<'_>],
    out: &mut impl fmt::Write,
  ) -> Result<(), RenderError> {
    use super::svg::{Captured, Document, Extent, close_document, open_document};

    let Scratch {
      plan,
      svg_message,
      svg_ends,
    } = scratch;
    plan.clear();
    svg_ends.clear();

    // Format every drawn diagnostic's message once into the reusable scratch buffer, bounded by
    // `max_svg_message_bytes` across the whole tree.
    let ceiling = usize::try_from(Self::max_svg_message_bytes()).unwrap_or(usize::MAX);
    let mut captured = Captured::new(svg_message, ceiling);
    related::walk(diagnostic, self.related_depth, |event| match event {
      related::Event::Enter(current, _) => {
        let formatted = fmt::Write::write_fmt(&mut captured, format_args!("{}", current.message()));
        let end = captured.check_step(formatted)?;
        try_push(svg_ends, end)
      }
      related::Event::Omitted(_) | related::Event::Leave => Ok(()),
    })?;
    let messages = captured.into_str();

    let config = BuildConfig {
      measure: self.measure(),
      style: self.presentation,
      context_before: self.context_before,
      context_after: self.context_after,
      related_depth: self.related_depth,
    };
    plan.build(diagnostic, inputs, config)?;

    let mut extent = Extent::new();
    let mut target = EmitTarget {
      surface: &mut extent,
      capability: ColorCapability::TrueColor,
      captured: Some((messages, svg_ends.as_slice())),
    };
    self
      .emit(plan, diagnostic, inputs, &mut target)
      .map_err(|_| RenderError::Format)?;
    let (cells, rows, used_roles) = extent.finish();

    open_document(out, cells, rows, used_roles, &self.palette).map_err(|_| RenderError::Format)?;
    let mut document = Document::new(out);
    let mut target = EmitTarget {
      surface: &mut document,
      capability: ColorCapability::TrueColor,
      captured: Some((messages, svg_ends.as_slice())),
    };
    self
      .emit(plan, diagnostic, inputs, &mut target)
      .map_err(|_| RenderError::Format)?;
    document.finish().map_err(|_| RenderError::Format)?;
    close_document(out).map_err(|_| RenderError::Format)
  }

  /// One render, onto whatever surface it is given, reusing `plan`.
  fn draw_with(
    &self,
    plan: &mut Plan,
    diagnostic: &Diagnostic<'_>,
    inputs: &[Input<'_>],
    surface: &mut dyn Surface,
    capability: ColorCapability,
  ) -> Result<(), RenderError> {
    let config = BuildConfig {
      measure: self.measure(),
      style: self.presentation,
      context_before: self.context_before,
      context_after: self.context_after,
      related_depth: self.related_depth,
    };
    plan.build(diagnostic, inputs, config)?;
    let mut target = EmitTarget {
      surface,
      capability,
      #[cfg(feature = "svg")]
      captured: None,
    };
    self
      .emit(plan, diagnostic, inputs, &mut target)
      .map_err(|_| RenderError::Format)
  }

  /// Streams a built [`Plan`] onto `target` without allocating.
  fn emit(
    &self,
    plan: &mut Plan,
    diagnostic: &Diagnostic<'_>,
    inputs: &[Input<'_>],
    target: &mut EmitTarget<'_>,
  ) -> fmt::Result {
    let mut diag_index = 0usize;
    related::walk(diagnostic, self.related_depth, |event| match event {
      related::Event::Enter(current, depth) => {
        let index = diag_index;
        diag_index += 1;
        #[cfg(feature = "svg")]
        let message_slice = target.captured.map(|(text, ends)| {
          let start = index.checked_sub(1).map_or(0, |prev| ends[prev]);
          let end = ends[index];
          &text[start..end]
        });

        let mut indented;
        let surface: &mut dyn Surface = if depth > 0 {
          indented = Indented::new(target.surface, depth * 2);
          &mut indented
        } else {
          target.surface
        };

        #[cfg(feature = "svg")]
        if let Some(captured) = message_slice {
          let verbatim = super::svg::Verbatim(captured);
          return self.emit_one(
            plan,
            EmitDiagnostic {
              index,
              diagnostic: current,
              message: &verbatim,
            },
            inputs,
            surface,
            target.capability,
          );
        }

        self.emit_one(
          plan,
          EmitDiagnostic {
            index,
            diagnostic: current,
            message: current.message(),
          },
          inputs,
          surface,
          target.capability,
        )
      }
      related::Event::Omitted(omitted_depth) => {
        let mut indented = Indented::new(target.surface, omitted_depth * 2);
        let mut paint = Painter::new(&mut indented, &self.palette, target.capability);
        paint.styled(Role::Note, "(more related diagnostics not shown)")?;
        paint.newline()
      }
      related::Event::Leave => Ok(()),
    })
  }

  /// Streams one diagnostic from `plan` onto `surface` without allocating.
  fn emit_one(
    &self,
    plan: &mut Plan,
    current: EmitDiagnostic<'_>,
    inputs: &[Input<'_>],
    surface: &mut dyn Surface,
    capability: ColorCapability,
  ) -> fmt::Result {
    let measure = self.measure();
    let diagnostic = current.diagnostic;
    let message = current.message;
    let style = self.presentation;
    let (block_range, gutter) = plan
      .diagnostics
      .get(current.index)
      .map_or((0..0, 1), |record| (record.blocks.clone(), record.gutter));
    let link = if self.hyperlinks && capability != ColorCapability::None && surface.supports_links()
    {
      diagnostic.url().filter(|url| link::is_allowed(url))
    } else {
      None
    };

    let mut paint = Painter::new(surface, &self.palette, capability);

    style.header(&mut paint, diagnostic, message, link)?;

    let Plan {
      blocks,
      excerpts,
      marks,
      connectors,
      margin,
      suggest_marks,
      ..
    } = plan;

    let diag_blocks = &blocks[block_range];
    for (index, block) in diag_blocks.iter().enumerate() {
      let input = inputs[block.input];
      let header = Block {
        origin: input.origin(),
        line: block.line,
        column: block.column,
      };
      style.open_block(&mut paint, gutter, &header, index == 0)?;

      let running = &connectors[block.connectors.clone()];
      margin.clear();
      // `plan.build` already pre-reserved `margin` to the maximum block depth before emission
      // began, so this resize never allocates.
      margin.resize(slot(block.depth), None);

      let source = input.source();
      for index in block.excerpts.clone() {
        let excerpt = &excerpts[index];
        let line = excerpt.line.resolve(source);
        let number = line.number();
        let cells = measure.cells(line);
        let placed = &mut marks[excerpt.marks.clone()];
        let row = cells.place_marks(placed, measure.budget);

        if let Some(above) = excerpt.after {
          fill(margin, running, |connector| {
            connector
              .spans_the_gap(above, number)
              .then(|| style.bracket(Part::Gap, connector.role, connector.compact))
              .flatten()
              .map(|glyph| Standing::new(glyph, connector.role, Part::Gap))
          });
          style.elision_row(&mut paint, Frame::new(gutter, block.depth, margin))?;
        }

        fill(margin, running, |connector| {
          let part = connector.part_on(number)?;
          style
            .bracket(part, connector.role, connector.compact)
            .map(|glyph| Standing::new(glyph, connector.role, part))
        });

        style.line_field(&mut paint, gutter, number, Wall::Source)?;
        style.margin(&mut paint, Frame::new(gutter, block.depth, margin))?;
        if let Some(highlight) = input.highlight() {
          let line_start = line.span().start();
          let mut cursor = RunCursor::new(
            Some(highlight),
            line,
            line_start + row.drawn_start,
            line_start + row.drawn_end,
          );
          paint.styled_runs(|runs| {
            if row.left_elided {
              runs.write_in(Role::SourceText, |shown| {
                fmt::Write::write_char(shown, '\u{2026}')
              })?;
            }
            cells.write_expanded_range_with(
              row.drawn_start,
              row.drawn_end,
              row.start_column,
              |abs_start, cluster, unit_cells| {
                let role = cursor
                  .syntax_at(abs_start)
                  .map_or(Role::SourceText, Role::Syntax);
                runs.write_in(role, |shown| write_unit(shown, cluster, unit_cells))
              },
            )?;
            if row.right_elided {
              runs.write_in(Role::SourceText, |shown| {
                fmt::Write::write_char(shown, '\u{2026}')
              })?;
            }
            Ok(())
          })?;
        } else {
          paint.styled_with(Role::SourceText, |shown| {
            if row.left_elided {
              fmt::Write::write_char(shown, '\u{2026}')?;
            }
            cells.write_expanded_range(shown, row.drawn_start, row.drawn_end, row.start_column)?;
            if row.right_elided {
              fmt::Write::write_char(shown, '\u{2026}')?;
            }
            Ok(())
          })?;
        }
        paint.newline()?;

        fill(margin, running, |connector| {
          matches!(connector.part_on(number), Some(Part::Opens | Part::Runs))
            .then(|| style.bracket(Part::Runs, connector.role, connector.compact))
            .flatten()
            .map(|glyph| Standing::new(glyph, connector.role, Part::Runs))
        });

        let frame = Frame::new(gutter, block.depth, margin);
        for mark in placed.iter() {
          let record = *mark.payload();
          let text = if record.ends == Ends::Opens {
            None
          } else if record.at == 0 {
            diagnostic.primary_label()
          } else {
            diagnostic.labels().get(record.at - 1).map(Label::text)
          };
          let phrase = Phrase {
            text,
            primary: record.primary,
            #[cfg(test)]
            line: record.line,
            ends: record.ends,
            depth: record.depth,
            compact: record.compact,
          };
          let columns = never_empty(mark.columns());
          match phrase.ends {
            Ends::Whole => style.whole(&mut paint, frame, columns, phrase)?,
            Ends::Opens => style.opens(&mut paint, frame, columns.start, phrase)?,
            Ends::Closes => style.closes(&mut paint, frame, columns.end - 1, phrase)?,
          }
        }
      }
      style.close_block(&mut paint, gutter)?;
    }

    let mut drawn = if diag_blocks.is_empty() {
      Drawn::Nothing
    } else {
      Drawn::Blocks
    };
    let mut footer = match drawn {
      Drawn::Blocks => FooterContext::AfterBlock,
      Drawn::Nothing => FooterContext::AfterHeader,
    };

    for &note in diagnostic.notes() {
      style.note(&mut paint, gutter, FooterRow::from_note(note), footer)?;
      if footer == FooterContext::AfterBlock {
        footer = FooterContext::AfterNoteInFrame;
      }
    }

    if self.link_line
      && link.is_none()
      && let Some(url) = diagnostic.url()
    {
      style.note(&mut paint, gutter, FooterRow::see(url), footer)?;
      if footer == FooterContext::AfterBlock {
        footer = FooterContext::AfterNoteInFrame;
      }
    }

    for suggestion in diagnostic.suggestions() {
      style.note(
        &mut paint,
        gutter,
        FooterRow::help(suggestion.message()),
        footer,
      )?;
      if footer == FooterContext::AfterBlock {
        footer = FooterContext::AfterNoteInFrame;
      }

      let edits = suggestion.edits();
      if !suggest::has_drawable_blocks(edits, inputs) {
        continue;
      }

      let mut emitter = SuggestionEmitter {
        style,
        gutter,
        measure,
        marks: suggest_marks,
      };

      let mut after = None;
      while let Some((first_idx, source_idx)) = suggest::next_input(edits, after) {
        after = Some(first_idx);
        let input = inputs[source_idx];
        let source = input.source();
        if !suggest::input_has_rows(edits, source_idx, source) {
          continue;
        }

        let position = source.position(edits[first_idx].span().start());
        let header = Block {
          origin: input.origin(),
          line: position.line(),
          column: position.column(),
        };
        let first_block = drawn == Drawn::Nothing;
        style.open_block(&mut paint, gutter, &header, first_block)?;
        drawn = Drawn::Blocks;

        suggest::walk_input_rows(
          edits,
          source_idx,
          source,
          self.context_before,
          self.context_after,
          |event| emitter.emit_row(&mut paint, event),
        )?;

        style.close_block(&mut paint, gutter)?;
        footer = FooterContext::AfterBlock;
      }
    }

    style.close_render(&mut paint, gutter, drawn)?;
    Ok(())
  }
}

/// Streams suggestion rows onto a [`Painter`] using pre-reserved mark scratch space.
struct SuggestionEmitter<'a> {
  style: &'static dyn Presentation,
  gutter: u64,
  measure: Measure,
  marks: &'a mut Vec<Mark<()>>,
}

impl SuggestionEmitter<'_> {
  fn emit_row(&mut self, paint: &mut Painter<'_>, event: suggest::RowEvent<'_>) -> fmt::Result {
    match event {
      suggest::RowEvent::Context(line) => self.emit_context_row(paint, line),
      suggest::RowEvent::Gap => self
        .style
        .elision_row(paint, Frame::new(self.gutter, 0, &[])),
      suggest::RowEvent::Insert { hunk, number, row } => self.emit_new_row(
        paint,
        NewRowSpec {
          wall: Wall::Source,
          hunk,
          number,
          is_first_line: true,
          row,
          with_markers: true,
        },
      ),
      suggest::RowEvent::Remove { hunk, line } => {
        self.emit_old_row(paint, Wall::Source, hunk, line, true)
      }
      suggest::RowEvent::Old { hunk, line } => {
        self.emit_old_row(paint, Wall::Removed, hunk, line, false)
      }
      suggest::RowEvent::New {
        hunk,
        number,
        is_first_line,
        row,
      } => self.emit_new_row(
        paint,
        NewRowSpec {
          wall: Wall::Added,
          hunk,
          number,
          is_first_line,
          row,
          with_markers: false,
        },
      ),
    }
  }

  fn place_line(&mut self, hunk: suggest::Hunk<'_>, line: Line<'_>) -> Row {
    self.marks.clear();
    hunk.for_each_touching_span(line, |span| {
      self.marks.push(Mark::with_focus(span, Focus::Whole, ()));
    });
    self
      .measure
      .cells(line)
      .place_marks(self.marks, self.measure.budget)
  }

  fn emit_context_row(&self, paint: &mut Painter<'_>, line: Line<'_>) -> fmt::Result {
    let cells = self.measure.cells(line);
    let row = cells.place_marks::<()>(&mut [], self.measure.budget);
    self
      .style
      .line_field(paint, self.gutter, line.number(), Wall::Source)?;
    paint.styled_with(Role::SourceText, |shown| {
      if row.left_elided {
        fmt::Write::write_char(shown, '\u{2026}')?;
      }
      cells.write_expanded_range(shown, row.drawn_start, row.drawn_end, row.start_column)?;
      if row.right_elided {
        fmt::Write::write_char(shown, '\u{2026}')?;
      }
      Ok(())
    })?;
    paint.newline()
  }

  fn emit_old_row(
    &mut self,
    paint: &mut Painter<'_>,
    wall: Wall,
    hunk: suggest::Hunk<'_>,
    line: Line<'_>,
    with_markers: bool,
  ) -> fmt::Result {
    let row = self.place_line(hunk, line);
    let drawn = &line.text()[row.drawn_start..row.drawn_end];
    let abs_base = line.span().start() + row.drawn_start;

    self
      .style
      .line_field(paint, self.gutter, line.number(), wall)?;
    paint.styled_runs(|runs| {
      if row.left_elided {
        runs.write_in(Role::SourceText, |shown| {
          fmt::Write::write_char(shown, '\u{2026}')
        })?;
      }
      for unit in units_from(drawn, self.measure.tab_width, row.start_column) {
        let role = if hunk.is_removed(abs_base + unit.start, abs_base + unit.end) {
          Role::Deletion
        } else {
          Role::SourceText
        };
        runs.write_in(role, |shown| write_unit(shown, unit.cluster, unit.cells))?;
      }
      if row.right_elided {
        runs.write_in(Role::SourceText, |shown| {
          fmt::Write::write_char(shown, '\u{2026}')
        })?;
      }
      Ok(())
    })?;
    paint.newline()?;

    if !with_markers {
      return Ok(());
    }

    let any_marked = self.marks.iter().any(|mark| {
      let cols = mark.columns();
      cols.start < cols.end
    });
    if !any_marked {
      return Ok(());
    }

    self.style.suggestion_marker_field(paint, self.gutter)?;
    // Take placed columns directly from `place_marks` (including marks placed on leading or
    // trailing `…`), merging adjacent or overlapping ranges in ascending source order.
    let mut cursor = 1u64;
    let mut run: Option<(u64, u64)> = None;
    for mark in self.marks.iter() {
      let cols = mark.columns();
      if cols.start >= cols.end {
        continue;
      }
      match run {
        Some((start, end)) if cols.start <= end => {
          run = Some((start, end.max(cols.end)));
        }
        Some((start, end)) => {
          if start > cursor {
            paint.pad(start - cursor)?;
          }
          write_marker_run(paint, Role::Deletion, '-', end - start)?;
          cursor = end;
          run = Some((cols.start, cols.end));
        }
        None => {
          run = Some((cols.start, cols.end));
        }
      }
    }
    if let Some((start, end)) = run {
      if start > cursor {
        paint.pad(start - cursor)?;
      }
      write_marker_run(paint, Role::Deletion, '-', end - start)?;
    }
    paint.newline()
  }

  fn emit_new_row(&mut self, paint: &mut Painter<'_>, spec: NewRowSpec<'_>) -> fmt::Result {
    let width = self.measure.budget.cells;
    let byte_cap = usize::try_from(self.measure.budget.bytes).unwrap_or(usize::MAX);

    let (mut left_elided, mut cut_abs) = if spec.is_first_line {
      let first_line = spec.hunk.first_line();
      let first_window = self.place_line(spec.hunk, first_line);
      (
        first_window.left_elided,
        (first_window.drawn_start > 0)
          .then_some(first_line.span().start() + first_window.drawn_start),
      )
    } else {
      (false, None)
    };

    let (mut draw_left_elided, mut right_elided, mut content_limit) = measure_new_row_window(
      spec.row,
      left_elided,
      cut_abs,
      self.measure.tab_width,
      width,
      byte_cap,
    );

    // For Form A and the first new row of Form C, ensure the first visible cell inserted by the
    // hunk's first edit stands inside the window whenever `width` has room for at least one cell
    // and `…` (`width >= 2`). An insertion of zero cells does not move the window.
    if spec.is_first_line
      && width >= 2
      && let Some(first_edit) = spec.hunk.first_edit()
      && first_edit_inserts_cells_on_first_row(first_edit, self.measure.tab_width)
    {
      let start_col = if draw_left_elided { 2 } else { 1 };
      let visible = first_changed_cell_fits(
        spec.row,
        NewRowWindow {
          cut_abs,
          tab_width: self.measure.tab_width,
          start_col,
          content_limit,
          byte_cap,
        },
      );
      if !visible
        && let Some((shifted_left, shifted_cut)) = shift_window_for_first_insertion(
          spec.row,
          spec.hunk.first_line(),
          self.measure.tab_width,
          width,
          byte_cap,
        )
      {
        left_elided = shifted_left;
        cut_abs = shifted_cut;
        (draw_left_elided, right_elided, content_limit) = measure_new_row_window(
          spec.row,
          left_elided,
          cut_abs,
          self.measure.tab_width,
          width,
          byte_cap,
        );
      }
    }

    let window = NewRowWindow {
      cut_abs,
      tab_width: self.measure.tab_width,
      start_col: if draw_left_elided { 2 } else { 1 },
      content_limit,
      byte_cap,
    };

    self
      .style
      .line_field(paint, self.gutter, spec.number, spec.wall)?;
    paint.styled_runs(|runs| {
      if draw_left_elided {
        runs.write_in(Role::SourceText, |shown| {
          fmt::Write::write_char(shown, '\u{2026}')
        })?;
      }
      visit_drawn_new_units(spec.row, window, |cluster, cells, changed| {
        let role = if changed {
          Role::Insertion
        } else {
          Role::SourceText
        };
        runs.write_in(role, |shown| write_unit(shown, cluster, cells))
      })?;
      if right_elided {
        runs.write_in(Role::SourceText, |shown| {
          fmt::Write::write_char(shown, '\u{2026}')
        })?;
      }
      Ok(())
    })?;
    paint.newline()?;

    if !spec.with_markers {
      return Ok(());
    }

    let mut any_marked = false;
    let _ = visit_drawn_new_units(spec.row, window, |_cluster, cells, changed| {
      if changed && cells > 0 {
        any_marked = true;
      }
      Ok(())
    });
    if !any_marked {
      return Ok(());
    }

    self.style.suggestion_marker_field(paint, self.gutter)?;
    let mut pending_spaces = u64::from(draw_left_elided);
    let mut pending_marks = 0u64;
    visit_drawn_new_units(spec.row, window, |_cluster, cells, changed| {
      if changed {
        if cells > 0 {
          if pending_marks == 0 && pending_spaces > 0 {
            paint.pad(pending_spaces)?;
            pending_spaces = 0;
          }
          pending_marks += cells;
        }
      } else {
        if pending_marks > 0 {
          write_marker_run(paint, Role::Insertion, '+', pending_marks)?;
          pending_marks = 0;
        }
        pending_spaces += cells;
      }
      Ok(())
    })?;
    if pending_marks > 0 {
      write_marker_run(paint, Role::Insertion, '+', pending_marks)?;
    }
    paint.newline()
  }
}

/// Computes `(draw_left_elided, right_elided, content_limit)` for a new suggestion row starting
/// at `(left_elided, cut_abs)` within `width` cells and `byte_cap` examined bytes.
fn measure_new_row_window(
  row: suggest::NewRow<'_>,
  left_elided: bool,
  cut_abs: Option<usize>,
  tab_width: TabWidth,
  width: u64,
  byte_cap: usize,
) -> (bool, bool, u64) {
  let prefix_cells = u64::from(left_elided);
  let mut fits = true;
  let mut drawn_cells = prefix_cells;
  let mut col = if left_elided { 2u64 } else { 1u64 };
  let mut examined_bytes = 0usize;
  'fit: for (text, _changed) in trimmed_new_segments(row, cut_abs) {
    if text.len() > byte_cap.saturating_sub(examined_bytes) {
      fits = false;
      break;
    }
    examined_bytes += text.len();
    for unit in units_from(text, tab_width, col) {
      if width.saturating_sub(drawn_cells) < unit.cells {
        fits = false;
        break 'fit;
      }
      drawn_cells += unit.cells;
      col = unit.column + unit.cells;
    }
  }

  if fits {
    (left_elided, false, width.saturating_sub(prefix_cells))
  } else if width <= 1 {
    (false, true, 0)
  } else {
    (left_elided, true, width.saturating_sub(prefix_cells + 1))
  }
}

/// Returns whether the hunk's first edit inserts at least one visible cell (`cells > 0`) before
/// any line break in its replacement text.
fn first_edit_inserts_cells_on_first_row(edit: crate::Edit<'_>, tab_width: TabWidth) -> bool {
  let repl = edit.replacement();
  let first_part = repl
    .find(['\n', '\r'])
    .map_or(repl, |break_at| &repl[..break_at]);
  units_from(first_part, tab_width, 1).any(|unit| unit.cells > 0)
}

/// Returns whether the hunk's first changed segment has at least one unit with `cells > 0`
/// emitted within `window`.
fn first_changed_cell_fits(row: suggest::NewRow<'_>, window: NewRowWindow) -> bool {
  let mut col = window.start_col;
  let mut emitted_cells = 0u64;
  let mut emitted_bytes = 0usize;

  for (text, changed) in trimmed_new_segments(row, window.cut_abs) {
    let rem_bytes = window.byte_cap.saturating_sub(emitted_bytes);
    if rem_bytes == 0 {
      break;
    }
    let (slice, byte_cut) = if text.len() <= rem_bytes {
      (text, false)
    } else {
      let mut end = rem_bytes;
      while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
      }
      (&text[..end], true)
    };
    for unit in units_from(slice, window.tab_width, col) {
      if byte_cut && unit.end == slice.len() {
        return false;
      }
      if window.content_limit.saturating_sub(emitted_cells) < unit.cells {
        return false;
      }
      if changed && unit.cells > 0 {
        return true;
      }
      emitted_cells += unit.cells;
      col = unit.column + unit.cells;
    }
    if changed {
      return false;
    }
    emitted_bytes += slice.len();
    if byte_cut {
      break;
    }
  }
  false
}

/// Shifts the left window cut on `first_line` forward so the first visible cell inserted by the
/// hunk's first edit fits inside `width`, returning the minimal left cut (`Some((left_elided,
/// cut_abs))`) that makes the insertion visible.
fn shift_window_for_first_insertion(
  row: suggest::NewRow<'_>,
  first_line: Line<'_>,
  tab_width: TabWidth,
  width: u64,
  byte_cap: usize,
) -> Option<(bool, Option<usize>)> {
  // Find the unchanged source prefix on `first_line` preceding the first changed segment.
  let mut prefix_start: Option<usize> = None;
  let mut prefix_text: Option<&str> = None;
  let mut saw_edit = false;
  for segment in row.segments() {
    match segment.origin {
      suggest::PieceOrigin::Source { start } => {
        if prefix_text.is_none() {
          prefix_start = Some(start);
          prefix_text = Some(segment.text);
        }
      }
      suggest::PieceOrigin::Edit { .. } => {
        saw_edit = true;
        break;
      }
    }
  }
  if !saw_edit {
    return None;
  }
  let (Some(src_start), Some(prefix)) = (prefix_start, prefix_text) else {
    return None;
  };
  if prefix.is_empty() {
    return None;
  }
  let line_start = first_line.span().start();
  let line_end = first_line.span().end();
  if src_start < line_start || src_start + prefix.len() > line_end {
    return None;
  }

  // Bound work to the last `byte_cap` bytes of `prefix` before the edit so even a multi-megabyte
  // line stays within the row's byte budget.
  let scan_start = if prefix.len() > byte_cap {
    let mut lo = prefix.len() - byte_cap;
    while lo < prefix.len() && !prefix.is_char_boundary(lo) {
      lo += 1;
    }
    lo
  } else {
    0
  };
  let tail = &prefix[scan_start..];
  let tail_abs = src_start + scan_start;

  // Walk unit boundaries of `tail` using a column-independent lower bound per unit (`1` for a
  // tab, whose actual width depends on column and can shrink at later cuts) so no cut that can
  // actually fit inside `width` is ever skipped. The first candidate left-to-right where the
  // edit's first visible cell fits preserves as much left context as possible.
  let min_unit_cells = |cluster: &str, cells: u64| if cluster == "\t" { 1 } else { cells };
  let total_min_cells: u64 = units_from(tail, tab_width, 2)
    .map(|u| min_unit_cells(u.cluster, u.cells))
    .sum();
  let mut remaining_min_cells = total_min_cells;
  let mut prev_has_cells = scan_start > 0;
  for unit in units_from(tail, tab_width, 2) {
    if remaining_min_cells <= width {
      let cut = tail_abs + unit.start;
      let left_elided = prev_has_cells;
      let (draw_left, _right, limit) =
        measure_new_row_window(row, left_elided, Some(cut), tab_width, width, byte_cap);
      let candidate = NewRowWindow {
        cut_abs: Some(cut),
        tab_width,
        start_col: if draw_left { 2 } else { 1 },
        content_limit: limit,
        byte_cap,
      };
      if first_changed_cell_fits(row, candidate) {
        return Some((left_elided, Some(cut)));
      }
    }
    if unit.cells > 0 {
      prev_has_cells = true;
    }
    remaining_min_cells =
      remaining_min_cells.saturating_sub(min_unit_cells(unit.cluster, unit.cells));
  }

  // Fallback: cut right at the end of `prefix` so the edit begins immediately after `…`.
  let cut = src_start + prefix.len();
  let left_elided = prev_has_cells;
  let (draw_left, _right, limit) =
    measure_new_row_window(row, left_elided, Some(cut), tab_width, width, byte_cap);
  let candidate = NewRowWindow {
    cut_abs: Some(cut),
    tab_width,
    start_col: if draw_left { 2 } else { 1 },
    content_limit: limit,
    byte_cap,
  };
  if first_changed_cell_fits(row, candidate) {
    Some((left_elided, Some(cut)))
  } else {
    None
  }
}

/// Parameters describing one new suggestion row emitted by [`SuggestionEmitter`].
#[derive(Clone, Copy)]
struct NewRowSpec<'a> {
  wall: Wall,
  hunk: suggest::Hunk<'a>,
  number: u64,
  is_first_line: bool,
  row: suggest::NewRow<'a>,
  with_markers: bool,
}

/// Window bounds applied when streaming a new suggestion row.
#[derive(Clone, Copy)]
struct NewRowWindow {
  cut_abs: Option<usize>,
  tab_width: TabWidth,
  start_col: u64,
  content_limit: u64,
  byte_cap: usize,
}

/// Writes `count` copies of `marker` in `role` onto `paint`.
fn write_marker_run(paint: &mut Painter<'_>, role: Role, marker: char, count: u64) -> fmt::Result {
  paint.styled_with(role, |shown| {
    for _ in 0..count {
      fmt::Write::write_char(shown, marker)?;
    }
    Ok(())
  })
}

/// Yields `(text, is_changed)` slices of `row`, optionally sliced past `cut_abs` on the left.
fn trimmed_new_segments<'a>(
  row: suggest::NewRow<'a>,
  cut_abs: Option<usize>,
) -> impl Iterator<Item = (&'a str, bool)> {
  row.segments().filter_map(move |segment| {
    let Some(cut) = cut_abs else {
      return (!segment.text.is_empty()).then_some((segment.text, segment.is_changed()));
    };
    match segment.origin {
      suggest::PieceOrigin::Source { start } => {
        let end = start + segment.text.len();
        if end <= cut {
          None
        } else if start < cut {
          let sliced = &segment.text[cut - start..];
          (!sliced.is_empty()).then_some((sliced, false))
        } else {
          (!segment.text.is_empty()).then_some((segment.text, false))
        }
      }
      suggest::PieceOrigin::Edit { span } => {
        if (span.end() > cut || span.start() >= cut) && !segment.text.is_empty() {
          Some((segment.text, true))
        } else {
          None
        }
      }
    }
  })
}

/// Streams each drawn unit of a windowed new row within `window`.
fn visit_drawn_new_units(
  row: suggest::NewRow<'_>,
  window: NewRowWindow,
  mut visit: impl FnMut(&str, u64, bool) -> fmt::Result,
) -> fmt::Result {
  let mut col = window.start_col;
  let mut emitted_cells = 0u64;
  let mut emitted_bytes = 0usize;

  'segments: for (text, changed) in trimmed_new_segments(row, window.cut_abs) {
    let rem_bytes = window.byte_cap.saturating_sub(emitted_bytes);
    if rem_bytes == 0 {
      break;
    }
    let (slice, byte_cut) = if text.len() <= rem_bytes {
      (text, false)
    } else {
      let mut end = rem_bytes;
      while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
      }
      (&text[..end], true)
    };
    for unit in units_from(slice, window.tab_width, col) {
      if byte_cut && unit.end == slice.len() {
        break 'segments;
      }
      if window.content_limit.saturating_sub(emitted_cells) < unit.cells {
        break 'segments;
      }
      emitted_cells += unit.cells;
      col = unit.column + unit.cells;
      visit(unit.cluster, unit.cells, changed)?;
    }
    emitted_bytes += slice.len();
    if byte_cut {
      break;
    }
  }
  Ok(())
}

/// Destination surface, capability, and optional SVG captured-message table for [`Terminal::emit`].
struct EmitTarget<'a> {
  surface: &'a mut dyn Surface,
  capability: ColorCapability,
  #[cfg(feature = "svg")]
  captured: Option<(&'a str, &'a [usize])>,
}

/// One diagnostic entry handed to [`Terminal::emit_one`].
struct EmitDiagnostic<'a> {
  index: usize,
  diagnostic: &'a Diagnostic<'a>,
  message: &'a dyn fmt::Display,
}

/// Renderer configuration handed to [`Plan::build`].
#[derive(Clone, Copy)]
struct BuildConfig {
  measure: Measure,
  style: &'static dyn Presentation,
  context_before: u64,
  context_after: u64,
  related_depth: usize,
}

/// How a line is measured, and what measuring it may spend.
///
/// One value rather than two parameters, and it exists because the PLAN takes a decision about a
/// row it does not draw. Whether a span's opening needs a marker row of its own is settled before
/// anything is written, and it is settled by asking what the drawn row will look like — so the two
/// have to measure the line identically, and a caller pairing a tab width with somebody else's
/// budget is a caret placed against a row nobody drew.
#[derive(Debug, Clone, Copy)]
pub(super) struct Measure {
  pub(super) tab_width: TabWidth,
  pub(super) budget: Budget,
}

impl Measure {
  /// One line, as this render measures it.
  pub(super) const fn cells<'a>(&self, line: Line<'a>) -> LineCells<'a> {
    LineCells::from_clamped(line, self.tab_width)
  }
}

/// Lifetime-free internal buffers for building and streaming a render plan.
///
/// All vectors and queues are kept across renders inside [`Scratch`] and grown exclusively via
/// fallible reservation so allocation refusal returns [`RenderError::OutOfMemory`] instead of
/// aborting.
#[derive(Debug, Default)]
pub(super) struct Plan {
  diagnostics: Vec<DiagnosticRecord>,
  blocks: Vec<BlockRecord>,
  excerpts: Vec<ExcerptRecord>,
  marks: Vec<Mark<PhraseRecord>>,
  connectors: Vec<Connector>,
  margin: Vec<Option<Standing>>,
  drawable: Vec<DrawableRecord>,
  pending: PendingEnds,
  placements: Vec<PlacementRecord>,
  order: Vec<usize>,
  open: Vec<(u64, u64)>,
  anchors: Vec<LineRecord>,
  by_at: Vec<(usize, usize)>,
  opens: Vec<u64>,
  suggest_marks: Vec<Mark<()>>,
}

impl Plan {
  const fn new() -> Self {
    Self {
      diagnostics: Vec::new(),
      blocks: Vec::new(),
      excerpts: Vec::new(),
      marks: Vec::new(),
      connectors: Vec::new(),
      margin: Vec::new(),
      drawable: Vec::new(),
      pending: PendingEnds::new(),
      placements: Vec::new(),
      order: Vec::new(),
      open: Vec::new(),
      anchors: Vec::new(),
      by_at: Vec::new(),
      opens: Vec::new(),
      suggest_marks: Vec::new(),
    }
  }

  fn clear(&mut self) {
    self.diagnostics.clear();
    self.blocks.clear();
    self.excerpts.clear();
    self.marks.clear();
    self.connectors.clear();
    self.margin.clear();
    self.drawable.clear();
    self.pending.clear();
    self.placements.clear();
    self.order.clear();
    self.open.clear();
    self.anchors.clear();
    self.by_at.clear();
    self.opens.clear();
    self.suggest_marks.clear();
  }

  /// Populates this plan for `diagnostic` and every drawn related diagnostic against `inputs`,
  /// clearing any previous state first.
  ///
  /// Every internal allocation uses fallible reservation and returns [`RenderError::OutOfMemory`]
  /// on refusal.
  fn build(
    &mut self,
    diagnostic: &Diagnostic<'_>,
    inputs: &[Input<'_>],
    config: BuildConfig,
  ) -> Result<(), RenderError> {
    self.clear();

    let mut max_suggest_edits = 0usize;
    related::walk(diagnostic, config.related_depth, |event| match event {
      related::Event::Enter(current, _) => {
        for suggestion in current.suggestions() {
          let len = suggestion.edits().len();
          if len <= crate::Suggestion::max_edits() {
            max_suggest_edits = max_suggest_edits.max(len);
          }
        }
        self.build_one(current, inputs, config)
      }
      related::Event::Omitted(_) | related::Event::Leave => Ok(()),
    })?;

    // Pre-reserve the connector margin and suggestion mark scratch buffers up to the widest
    // requirements across the whole tree before emitting a single byte to the surface so OOM can
    // never happen mid-render.
    let max_depth = self
      .blocks
      .iter()
      .map(|block| slot(block.depth))
      .max()
      .unwrap_or(0);
    try_reserve_for(&mut self.margin, max_depth)?;
    try_reserve_for(&mut self.suggest_marks, max_suggest_edits)?;
    Ok(())
  }

  /// Builds the blocks and per-diagnostic gutter for one diagnostic in the walked tree.
  fn build_one(
    &mut self,
    diagnostic: &Diagnostic<'_>,
    inputs: &[Input<'_>],
    config: BuildConfig,
  ) -> Result<(), RenderError> {
    self.drawable.clear();
    let blocks_from = self.blocks.len();
    let excerpts_from = self.excerpts.len();

    let total_positions = 1usize.saturating_add(diagnostic.labels().len());
    try_reserve_for(&mut self.drawable, total_positions)?;

    // Compile-time pins matching the `u32` -> `usize` input index conversion below.
    const _: () = assert!(crate::Location::entire(u32::MAX).source() == u32::MAX);
    const _: () = assert!(usize::BITS >= u32::BITS);

    let mut push_location =
      |at: usize, location: crate::Location, primary: bool| -> Result<(), RenderError> {
        let input = location.source() as usize;
        if inputs.get(input).is_some()
          && let Some(span) = location.span()
        {
          try_push(
            &mut self.drawable,
            DrawableRecord {
              at,
              input,
              span,
              primary,
            },
          )?;
        }
        Ok(())
      };

    push_location(0, diagnostic.primary(), true)?;
    for (index, label) in diagnostic.labels().iter().enumerate() {
      push_location(index + 1, label.location(), false)?;
    }

    // Resolution order: by input, ascending span start, then caller order.
    self
      .drawable
      .sort_unstable_by_key(|position| (position.input, position.span.start(), position.at));

    let mut run = 0;
    while run < self.drawable.len() {
      let input = self.drawable[run].input;
      let mut end = run;
      while end < self.drawable.len() && self.drawable[end].input == input {
        end += 1;
      }
      self.block(
        run..end,
        inputs,
        config.measure,
        config.style,
        config.context_before,
        config.context_after,
      )?;
      run = end;
    }

    // Order this diagnostic's blocks by the earliest caller position in each input.
    self.blocks[blocks_from..].sort_unstable_by_key(|block| block.at);

    let mut gutter = self.excerpts[excerpts_from..]
      .iter()
      .map(|excerpt| digits(excerpt.line.number))
      .max()
      .unwrap_or(1);

    for suggestion in diagnostic.suggestions() {
      let edits = suggestion.edits();
      if !suggest::has_drawable_blocks(edits, inputs) {
        continue;
      }
      let mut after = None;
      while let Some((first_idx, source_idx)) = suggest::next_input(edits, after) {
        after = Some(first_idx);
        let source = inputs[source_idx].source();
        let _ = suggest::walk_input_rows(
          edits,
          source_idx,
          source,
          config.context_before,
          config.context_after,
          |event| -> Result<(), ()> {
            let number = match event {
              suggest::RowEvent::Context(line)
              | suggest::RowEvent::Remove { line, .. }
              | suggest::RowEvent::Old { line, .. } => Some(line.number()),
              suggest::RowEvent::Insert { number, .. } | suggest::RowEvent::New { number, .. } => {
                Some(number)
              }
              suggest::RowEvent::Gap => None,
            };
            if let Some(n) = number {
              gutter = gutter.max(digits(n));
            }
            Ok(())
          },
        );
      }
    }

    try_push(
      &mut self.diagnostics,
      DiagnosticRecord {
        blocks: blocks_from..self.blocks.len(),
        gutter,
      },
    )
  }

  /// Works out one input's block: where each of its spans is drawn, which lines that puts on the
  /// page, and which column each multi-line connector runs down.
  fn block(
    &mut self,
    range: core::ops::Range<usize>,
    inputs: &[Input<'_>],
    measure: Measure,
    style: &dyn Presentation,
    context_before: u64,
    context_after: u64,
  ) -> Result<(), RenderError> {
    if range.is_empty() {
      return Ok(());
    }
    let input_index = self.drawable[range.start].input;
    let source = inputs[input_index].source();

    // ── Both ends of every span, in ONE forward walk ────────────────────────────────────────
    let mut walk = Walk::new(source);
    self.pending.clear();
    self.placements.clear();
    try_reserve_for(&mut self.placements, range.len())?;

    let mut reached = 0;
    for drawable_idx in range.clone() {
      let position = self.drawable[drawable_idx];
      let start = walk.clamped(position.span).start();
      while let Some((at, index)) = self.pending.peek() {
        if at > start {
          break;
        }
        self.pending.pop();
        debug_assert!(
          at >= reached,
          "a closing at {at} behind a stop at {reached}"
        );
        reached = at;
        close(&mut walk, &mut self.placements[index]);
      }
      debug_assert!(
        start >= reached,
        "an opening at {start} behind a stop at {reached}"
      );
      reached = start;
      let opening = walk.open(position.span);
      if opening.reaches_another_line() {
        self
          .pending
          .try_push((opening.span().end(), self.placements.len()))?;
      }
      try_push(
        &mut self.placements,
        PlacementRecord {
          at: position.at,
          primary: position.primary,
          opening_column: opening.at().column(),
          opening_span: opening.span(),
          opening_line: LineRecord::of(opening.line().line()),
          opening_covered: opening.line().covered(),
          closing: None,
          depth: 0,
          compact: false,
        },
      )?;
    }
    while let Some((at, index)) = self.pending.pop() {
      debug_assert!(
        at >= reached,
        "a closing at {at} behind a stop at {reached}"
      );
      reached = at;
      close(&mut walk, &mut self.placements[index]);
    }

    // ── A connector column each, and never two open at once in one column ───────────────────
    self.order.clear();
    for index in 0..self.placements.len() {
      if self.placements[index].closing.is_some() {
        try_push(&mut self.order, index)?;
      }
    }
    let placements_ref = &self.placements;
    self.order.sort_unstable_by_key(|&index| {
      let placement = &placements_ref[index];
      (placement.first(), Reverse(placement.last()), placement.at)
    });

    self.open.clear();
    let mut deepest = 0;
    for order_idx in 0..self.order.len() {
      let index = self.order[order_idx];
      let (first, last) = (
        self.placements[index].first(),
        self.placements[index].last(),
      );
      while let Some(&(closes, _)) = self.open.last() {
        if closes >= first {
          break;
        }
        self.open.pop();
      }
      let depth = self.open.last().map_or(0, |&(_, depth)| depth) + 1;
      self.placements[index].depth = depth;
      try_push(&mut self.open, (last, depth))?;
      deepest = deepest.max(depth);
    }

    // ── Which lines are drawn, and which openings need no row of their own ──────────────────
    self.anchors.clear();
    try_reserve_for(&mut self.anchors, self.placements.len().saturating_mul(2))?;
    for index in 0..self.placements.len() {
      let placement = self.placements[index];
      try_push(&mut self.anchors, placement.opening_line)?;
      if let Some(closing) = placement.closing {
        try_push(&mut self.anchors, closing.line)?;
      }
    }
    self.anchors.sort_unstable_by_key(|line| line.number);
    self.anchors.dedup_by_key(|line| line.number);

    // ── What is marked, and on which line ───────────────────────────────────────────────────
    let marks_from = self.marks.len();
    try_reserve_for(&mut self.marks, self.placements.len().saturating_mul(2))?;
    for index in 0..self.placements.len() {
      let placement = self.placements[index];
      let (ends, focus) = if placement.closing.is_some() {
        (Ends::Opens, Focus::First)
      } else {
        (Ends::Whole, Focus::Whole)
      };
      try_push(
        &mut self.marks,
        Mark::with_focus(
          placement.opening_covered,
          focus,
          PhraseRecord {
            primary: placement.primary,
            at: placement.at,
            line: placement.first(),
            ends,
            depth: placement.depth,
            compact: false,
          },
        ),
      )?;
      if let Some(closing) = placement.closing {
        try_push(
          &mut self.marks,
          Mark::with_focus(
            closing.covered,
            Focus::Last,
            PhraseRecord {
              primary: placement.primary,
              at: placement.at,
              line: closing.line.number,
              ends: Ends::Closes,
              depth: placement.depth,
              compact: false,
            },
          ),
        )?;
      }
    }
    // In-place sort (zero heap allocation); `(line, at)` is unique within a block.
    self.marks[marks_from..].sort_unstable_by_key(|mark| (mark.payload().line, mark.payload().at));

    // Map caller order `at` -> placement index in O(k log k).
    self.by_at.clear();
    try_reserve_for(&mut self.by_at, self.placements.len())?;
    for index in 0..self.placements.len() {
      try_push(&mut self.by_at, (self.placements[index].at, index))?;
    }
    self.by_at.sort_unstable_by_key(|&(at, _)| at);

    // Decide whether each multi-line span opens in the margin against the exact windowed row that
    // `emit` will produce for its opening line.
    let mut scan_cursor = marks_from;
    for anchor_idx in 0..self.anchors.len() {
      let anchor = self.anchors[anchor_idx];
      let from = scan_cursor;
      while self
        .marks
        .get(scan_cursor)
        .is_some_and(|mark| mark.payload().line == anchor.number)
      {
        scan_cursor += 1;
      }
      let line_marks = &mut self.marks[from..scan_cursor];
      if !line_marks
        .iter()
        .any(|mark| mark.payload().ends == Ends::Opens)
      {
        continue;
      }
      let line = anchor.resolve(source);
      let cells = measure.cells(line);
      let row = cells.place_marks(line_marks, measure.budget);
      let text = line.text();
      let line_start = line.span().start();
      for mark in line_marks.iter() {
        let phrase = *mark.payload();
        if phrase.ends != Ends::Opens {
          continue;
        }
        let Ok(slot_idx) = self.by_at.binary_search_by_key(&phrase.at, |&(key, _)| key) else {
          continue;
        };
        let placement_idx = self.by_at[slot_idx].1;
        let placement = &mut self.placements[placement_idx];
        let covered = placement.opening_covered;
        let before = covered.start() - line_start;
        // An opening goes to the margin only when everything before it is whitespace, it starts at
        // a visible non-blank cluster boundary, and the row draws that opening without a left cut.
        let at_first_nonblank = u64::try_from(before)
          .is_ok_and(|bytes| bytes <= measure.budget.bytes)
          && text[..before].chars().all(char::is_whitespace)
          && cells.starts_visible_cluster(before, measure.budget.bytes)
          && text[before..]
            .chars()
            .next()
            .is_some_and(|first| !first.is_whitespace());
        let drawn = !row.left_elided
          && before >= row.drawn_start
          && before < row.drawn_end
          && mark.starts_in_window();
        placement.compact = style.opens_in_margin(Onset::new(drawn, at_first_nonblank));
      }
    }

    // Propagate settled `compact` flags back onto every multi-line mark.
    for mark in &mut self.marks[marks_from..] {
      let phrase = *mark.payload();
      if matches!(phrase.ends, Ends::Opens | Ends::Closes)
        && let Ok(slot_idx) = self.by_at.binary_search_by_key(&phrase.at, |&(key, _)| key)
      {
        let placement_idx = self.by_at[slot_idx].1;
        mark.payload_mut().compact = self.placements[placement_idx].compact;
      }
    }

    // Whether any bracket opens at a line.
    self.opens.clear();
    for index in 0..self.placements.len() {
      let placement = self.placements[index];
      if placement.closing.is_some() {
        try_push(&mut self.opens, placement.first())?;
      }
    }
    self.opens.sort_unstable();

    let excerpts_from = self.excerpts.len();
    let mut cursor = marks_from;
    let mut above: Option<Line<'_>> = None;
    for anchor_idx in 0..self.anchors.len() {
      let anchor_record = self.anchors[anchor_idx];
      let anchor = anchor_record.resolve(source);
      let mut after = None;
      if let Some(previous) = above {
        let number = anchor.number();
        let opens_here = self.opens.binary_search(&previous.number()).is_ok();
        match elide::between(
          previous.number(),
          number,
          opens_here,
          context_before,
          context_after,
        ) {
          elide::Between::All => {
            let mut line = previous;
            while line.number() + 1 < number {
              let Some(next) = source.line_after(line) else {
                break;
              };
              line = next;
              self.take_line(LineRecord::of(line), &mut cursor, None)?;
            }
          }
          elide::Between::Gap {
            after_previous,
            before_next,
          } => {
            let mut line = previous;
            while line.number() < after_previous {
              let Some(next) = source.line_after(line) else {
                break;
              };
              line = next;
              self.take_line(LineRecord::of(line), &mut cursor, None)?;
            }

            let mut lead = anchor;
            while lead.number() > before_next {
              let Some(before) = source.line_before(lead) else {
                break;
              };
              lead = before;
            }

            let gap = (line.number() + 1 < lead.number()).then_some(line.number());
            if lead.number() < number {
              let mut first_after_gap = gap;
              while lead.number() < number {
                self.take_line(LineRecord::of(lead), &mut cursor, first_after_gap.take())?;
                let Some(next) = source.line_after(lead) else {
                  break;
                };
                lead = next;
              }
            } else {
              after = gap;
            }
          }
        }
      } else if context_before > 0 {
        let from = elide::context_before(anchor.number(), context_before);
        let mut lead = anchor;
        while lead.number() > from {
          let Some(before) = source.line_before(lead) else {
            break;
          };
          lead = before;
        }
        while lead.number() < anchor.number() {
          self.take_line(LineRecord::of(lead), &mut cursor, None)?;
          let Some(next) = source.line_after(lead) else {
            break;
          };
          lead = next;
        }
      }
      self.take_line(anchor_record, &mut cursor, after)?;
      above = Some(anchor);
    }

    if let Some(last) = above
      && context_after > 0
    {
      let until = elide::context_after(last.number(), context_after);
      let mut line = last;
      while line.number() < until {
        let Some(next) = source.line_after(line) else {
          break;
        };
        line = next;
        self.take_line(LineRecord::of(line), &mut cursor, None)?;
      }
    }

    // ── The connectors ──────────────────────────────────────────────────────────────────────
    let connectors_from = self.connectors.len();
    for index in 0..self.placements.len() {
      let placement = self.placements[index];
      let Some(closing) = placement.closing else {
        continue;
      };
      try_push(
        &mut self.connectors,
        Connector {
          first: placement.first(),
          last: closing.line.number,
          depth: placement.depth,
          role: if placement.primary {
            Role::PrimaryLabel
          } else {
            Role::SecondaryLabel
          },
          compact: placement.compact,
        },
      )?;
    }

    // Where the input sits among the others, and what its `-->` line points at: the caller's
    // earliest position in it.
    let earliest = self
      .placements
      .iter()
      .min_by_key(|placement| placement.at)
      .expect("a block is built from at least one drawable position");
    let block = BlockRecord {
      input: input_index,
      line: earliest.first(),
      column: earliest.opening_column,
      at: earliest.at,
      depth: deepest,
      excerpts: excerpts_from..self.excerpts.len(),
      connectors: connectors_from..self.connectors.len(),
    };
    try_push(&mut self.blocks, block)
  }

  /// Adds one drawn line, taking whatever marks belong to it.
  fn take_line(
    &mut self,
    line: LineRecord,
    cursor: &mut usize,
    after: Option<u64>,
  ) -> Result<(), RenderError> {
    let from = *cursor;
    while self
      .marks
      .get(*cursor)
      .is_some_and(|mark| mark.payload().line == line.number)
    {
      *cursor += 1;
    }
    try_push(
      &mut self.excerpts,
      ExcerptRecord {
        line,
        marks: from..*cursor,
        after,
      },
    )
  }
}

/// Resolves where a multi-line span finishes.
fn close(walk: &mut Walk<'_>, placement: &mut PlacementRecord) {
  let closing = walk.close_span(placement.opening_span);
  if closing.line().number() > placement.opening_line.number {
    placement.closing = Some(ClosingRecord {
      line: LineRecord::of(closing.line()),
      covered: closing.covered(),
    });
  }
}

/// A connector column as an index into a row's margin.
///
/// There is one column per multi-line span and the spans came out of a `Vec`, so this cannot lose
/// anything. `try_from` rather than `as` all the same: if that reasoning were ever wrong the answer
/// is a column past the end of the margin, which draws nothing, rather than a column near the
/// gutter, which draws a bar under the wrong span.
pub(super) fn slot(column: u64) -> usize {
  usize::try_from(column).unwrap_or(usize::MAX)
}

/// The margin slot a connector's column occupies.
pub(super) fn column_of(
  margin: &mut [Option<Standing>],
  depth: u64,
) -> Option<&mut Option<Standing>> {
  margin.get_mut(slot(depth).checked_sub(1)?)
}

/// Refills every connector column of one row.
pub(super) fn fill(
  margin: &mut [Option<Standing>],
  connectors: &[Connector],
  mut standing: impl FnMut(&Connector) -> Option<Standing>,
) {
  for column in margin.iter_mut() {
    *column = None;
  }
  for connector in connectors {
    if let Some(shown) = standing(connector)
      && let Some(column) = column_of(margin, connector.depth)
    {
      *column = Some(shown);
    }
  }
}

/// A marker range that a reader can see.
///
/// A zero-width span is a caret, and a caret of no cells is not a caret. Shared by
/// `Terminal::underline` (in tests) and the row that draws it so the two cannot disagree about it.
pub(super) fn never_empty(columns: core::ops::Range<u64>) -> core::ops::Range<u64> {
  if columns.end > columns.start {
    columns
  } else {
    columns.start..columns.start + 1
  }
}

/// How many decimal digits a line number occupies.
pub(super) fn digits(mut number: u64) -> u64 {
  let mut count = 1;
  while number >= 10 {
    number /= 10;
    count += 1;
  }
  count
}
