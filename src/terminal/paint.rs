//! What every style writes through: the palette, the capability, and the sanitizer.
//!
//! None of this is presentation. A style chooses glyphs and rows; it never decides whether an
//! escape may be emitted, what a role's colour is, or whether a caller's string reaches the
//! terminal unread. Those are one answer for the whole renderer, and a style that could give a
//! second one would be a style that can defeat [`ColorCapability::None`] — which is the guarantee
//! this crate exists to make.
//!
//! # The medium is [`Surface`] and it is the second thing this file settles
//!
//! Every byte of a render reaches the writer through [`Painter`], and every byte that carries
//! meaning reaches it through [`styled`](Painter::styled) or
//! [`styled_with`](Painter::styled_with) — which know the [`Role`]. A `Presentation` never touches
//! a writer, so the pair "which glyphs, in what arrangement" and "where the bytes go" are already
//! two sides of a seam; this file is that seam's second half.
//!
//! Naming it is what makes an output that is **not** a stream of ANSI possible without a second
//! renderer. The alternative — reading a finished render back — recovers colours rather than
//! roles, and recovers nothing at all at [`ColorCapability::None`], which is what
//! [`Terminal::plain`](super::Terminal::plain) selects. See
//! [`Terminal::render_svg`](super::Terminal::render_svg), whose whole cost is one implementor of
//! this trait.

use core::fmt;

use super::ColorCapability;
use crate::{Color, Palette, Role, Style};

/// Where a render's bytes go, and what it is told about them.
///
/// A [`fmt::Write`] plus the two events a plain writer cannot see: a run of text carrying a
/// [`Role`] beginning and ending. The terminal's own implementor spends them on SGR; another
/// medium spends them on whatever it has.
///
/// # Both the role and the resolved style, because the two media want different halves
///
/// [`Ansi`] needs the [`Style`] — a colour, narrowed to what the terminal can carry — and has no
/// use for the role, having already been given its consequence. A markup surface needs the
/// **role**, because a class is what lets a stylesheet own appearance, and a resolved colour
/// written into the document is the inline style this crate declined for HTML. Handing over the
/// pair costs nothing and means neither surface has to re-derive the other's half.
///
/// What it does cost is that [`Ansi`] converts the same [`Style`] twice per run, where the pair
/// used to be built once. That is a handful of branches against one indirect call per WRITE, and
/// the alternative — a converted value carried between the two calls — is state a surface would
/// have to keep correct across a refused body.
pub(super) trait Surface: fmt::Write {
  /// A run of text in `role` is about to be written.
  ///
  /// Offered for **every** styled run, including one whose style asks for nothing: whether a plain
  /// style is worth marking is the surface's question, not the painter's. Making that decision
  /// here is what would hide the role from a medium that has no escapes to save.
  fn open(&mut self, role: Role, style: Style) -> fmt::Result;

  /// It has ended. Offered whenever [`open`](Self::open) was, including after a refused write —
  /// see [`Painter::styled_with`].
  fn close(&mut self, role: Role, style: Style) -> fmt::Result;

  /// One placement unit and the cells the terminal gives it — see [`Advances`].
  ///
  /// # Why this is an obligation and not a defaulted observer
  ///
  /// A default of `self.write_str(text)` would compile, and every surface that forgot to place
  /// text would then silently place it wrong: the failure would be a caret in the wrong cell in a
  /// medium nobody re-read, not a build error. The direction a default fails in is what decides
  /// whether to have one, so this has none — a third surface has to say what a cell is before it
  /// can exist, which is the same reason the SVG surface's class table is a `match` over [`Role`]
  /// rather than a lookup with a fallback.
  fn advance(&mut self, text: &str, cells: u64) -> fmt::Result;

  /// Opens a hyperlink to `url` on surfaces that emit terminal hyperlinks.
  fn open_link(&mut self, _url: &str) -> fmt::Result {
    Ok(())
  }

  /// Closes the current hyperlink on surfaces that emit terminal hyperlinks.
  fn close_link(&mut self) -> fmt::Result {
    Ok(())
  }

  /// Returns whether this surface emits clickable hyperlinks for [`open_link`](Self::open_link).
  fn supports_links(&self) -> bool {
    false
  }
}

/// The surface a terminal render is drawn on: text as it is, and a role as an SGR pair.
pub(super) struct Ansi<'a> {
  out: &'a mut dyn fmt::Write,
}

impl<'a> Ansi<'a> {
  pub(super) fn new(out: &'a mut dyn fmt::Write) -> Self {
    Self { out }
  }
}

impl fmt::Write for Ansi<'_> {
  #[inline]
  fn write_str(&mut self, text: &str) -> fmt::Result {
    self.out.write_str(text)
  }
}

impl Surface for Ansi<'_> {
  /// Nothing at all for a style that asks for nothing, which is what keeps
  /// [`ColorCapability::None`] free of escapes and a plain role free of an opener it would
  /// immediately have to undo.
  fn open(&mut self, _role: Role, style: Style) -> fmt::Result {
    if style.is_plain() {
      return Ok(());
    }
    self
      .out
      .write_fmt(format_args!("{}", to_anstyle(style).render()))
  }

  fn close(&mut self, _role: Role, style: Style) -> fmt::Result {
    if style.is_plain() {
      return Ok(());
    }
    self
      .out
      .write_fmt(format_args!("{}", to_anstyle(style).render_reset()))
  }

  /// The cells are dropped, because a terminal moves its own cursor: the device that this surface
  /// writes to is the one thing in the crate that does not have to be told where a cell is.
  #[inline]
  fn advance(&mut self, text: &str, _cells: u64) -> fmt::Result {
    self.out.write_str(text)
  }

  fn open_link(&mut self, url: &str) -> fmt::Result {
    self.out.write_str("\x1b]8;;")?;
    self.out.write_str(url)?;
    self.out.write_str("\x1b\\")
  }

  fn close_link(&mut self) -> fmt::Result {
    self.out.write_str("\x1b]8;;\x1b\\")
  }

  #[inline]
  fn supports_links(&self) -> bool {
    true
  }
}

/// A surface adapter that prepends `indent` unstyled blanks before every non-empty row.
///
/// Deferring `open` while standing at the start of a row ensures both that the indent blanks land
/// before any SGR or OSC 8 opener and that an empty row (such as the blank line in a `miette`
/// header) receives no trailing spaces.
pub(super) struct Indented<'a> {
  inner: &'a mut dyn Surface,
  indent: usize,
  at_line_start: bool,
  pending_open: Option<(Role, Style)>,
  opened: bool,
}

impl<'a> Indented<'a> {
  pub(super) fn new(inner: &'a mut dyn Surface, indent: usize) -> Self {
    Self {
      inner,
      indent,
      at_line_start: true,
      pending_open: None,
      opened: false,
    }
  }

  fn flush_start(&mut self) -> fmt::Result {
    if self.at_line_start && self.indent > 0 {
      const BLANKS: &str = "                  ";
      let mut remaining = self.indent;
      while remaining > 0 {
        let chunk = remaining.min(BLANKS.len());
        self.inner.write_str(&BLANKS[..chunk])?;
        remaining -= chunk;
      }
      self.at_line_start = false;
    }
    if let Some((role, style)) = self.pending_open.take() {
      self.opened = true;
      self.inner.open(role, style)?;
    }
    Ok(())
  }
}

impl fmt::Write for Indented<'_> {
  fn write_str(&mut self, text: &str) -> fmt::Result {
    for (index, segment) in text.split('\n').enumerate() {
      if index > 0 {
        self.inner.write_char('\n')?;
        self.at_line_start = true;
      }
      if !segment.is_empty() {
        self.flush_start()?;
        self.inner.write_str(segment)?;
      }
    }
    Ok(())
  }
}

impl Surface for Indented<'_> {
  fn open(&mut self, role: Role, style: Style) -> fmt::Result {
    if self.at_line_start && self.indent > 0 {
      self.pending_open = Some((role, style));
      self.opened = false;
      return Ok(());
    }
    self.opened = true;
    self.inner.open(role, style)
  }

  fn close(&mut self, role: Role, style: Style) -> fmt::Result {
    self.pending_open = None;
    if self.opened {
      self.opened = false;
      self.inner.close(role, style)
    } else {
      Ok(())
    }
  }

  fn advance(&mut self, text: &str, cells: u64) -> fmt::Result {
    if !text.is_empty() || cells > 0 {
      self.flush_start()?;
      self.inner.advance(text, cells)
    } else {
      Ok(())
    }
  }

  fn open_link(&mut self, url: &str) -> fmt::Result {
    self.flush_start()?;
    self.inner.open_link(url)
  }

  fn close_link(&mut self) -> fmt::Result {
    self.inner.close_link()
  }

  #[inline]
  fn supports_links(&self) -> bool {
    self.inner.supports_links()
  }
}

/// The painter a render is drawn with.
///
/// Holds the surface as `&mut dyn` rather than by generic parameter, so that
/// [`Presentation`](super::present::Presentation) has no type parameter in its methods and stays
/// object-safe. The cost is one indirect call per write and the buy is that a style can be
/// selected at run time, from a flag, without the renderer's type changing.
pub(super) struct Painter<'a> {
  out: &'a mut dyn Surface,
  palette: &'a dyn Palette,
  capability: ColorCapability,
}

impl<'a> Painter<'a> {
  /// A painter over `out`, styled by `palette` down to what `capability` can carry.
  pub(super) fn new(
    out: &'a mut dyn Surface,
    palette: &'a dyn Palette,
    capability: ColorCapability,
  ) -> Self {
    Self {
      out,
      palette,
      capability,
    }
  }

  /// painty's own frame characters, written as they are.
  ///
  /// Not sanitized, and that is safe for exactly one reason: what goes through here is a literal
  /// in this crate. Anything a caller supplied goes through [`shown`](Self::shown) or
  /// [`styled`](Self::styled).
  pub(super) fn frame(&mut self, text: &str) -> fmt::Result {
    self.out.write_str(text)
  }

  /// One of painty's own frame characters.
  pub(super) fn frame_char(&mut self, character: char) -> fmt::Result {
    self.out.write_char(character)
  }

  /// A number painty computed — a line, a column — which no caller can put an escape into.
  pub(super) fn frame_fmt(&mut self, args: fmt::Arguments<'_>) -> fmt::Result {
    self.out.write_fmt(args)
  }

  /// A line break.
  pub(super) fn newline(&mut self) -> fmt::Result {
    self.out.write_char('\n')
  }

  /// Writes caller-supplied text with every control character replaced by a visible stand-in.
  ///
  /// The capability gate decides which escapes painty PRODUCES; it said nothing about the ones a
  /// caller's own strings contain, so a message, a code, an origin or a label holding
  /// `\x1b[38;5;196m` reached the terminal verbatim — at every level,
  /// [`ColorCapability::None`] included. Escape injection through diagnostic text, and it defeated
  /// the per-level guarantee from the one direction that guarantee did not control: its input.
  ///
  /// Source excerpts are handled a layer down, by
  /// [`LineCells::write_expanded`](super::LineCells::write_expanded), because there the walk that
  /// writes a cluster is the walk that counted its cells. The strings here are never measured, so
  /// they are substituted at the point they are written.
  ///
  /// A TAB is the sharp edge of that split. Down there a tab is a device unit spent against a
  /// stop; up here there is no stop — the frame's columns are painty's, not the caller's — and
  /// U+0009 is a C0 control that moves the cursor as surely as ESC sets a colour. So it is shown
  /// as `␉` like the rest, and [`control_picture`](super::width::control_picture) is what says so,
  /// rather than an exception at this call site that the next writer of caller text would not know
  /// to repeat.
  pub(super) fn shown(&mut self, text: impl fmt::Display) -> fmt::Result {
    // Fully qualified rather than `write!` over an imported trait: the numeric census rejects a
    // renamed import outright — `Write as _` is a name it cannot see through — and it offers no
    // allowlist on purpose.
    fmt::Write::write_fmt(&mut Shown(self.out), format_args!("{text}"))
  }

  /// Writes `text` in the style the palette gives `role`, and nothing at all when it asks for
  /// nothing.
  pub(super) fn styled(&mut self, role: Role, text: &str) -> fmt::Result {
    self.styled_with(role, |shown| fmt::Write::write_str(shown, text))
  }

  /// Writes `text` styled in `role`, optionally wrapped in an OSC 8 hyperlink to `link`.
  ///
  /// When `link` is `Some`, the closing hyperlink sequence is always offered even if opening or
  /// writing `text` failed, matching the balance discipline of [`styled_with`](Self::styled_with).
  pub(super) fn styled_linked(
    &mut self,
    role: Role,
    text: &str,
    link: Option<&str>,
  ) -> fmt::Result {
    let Some(url) = link else {
      return self.styled(role, text);
    };
    let opened = self.out.open_link(url);
    let written = opened.and_then(|()| self.styled(role, text));
    let closed = self.out.close_link();
    written.and(closed)
  }

  /// Writes `number` in the style the palette gives `role` without heap allocation.
  pub(super) fn styled_number(&mut self, role: Role, number: u64) -> fmt::Result {
    self.styled_with(role, |shown| {
      fmt::Write::write_fmt(shown, format_args!("{number}"))
    })
  }

  /// The same, for a row that is written rather than held.
  ///
  /// `body` receives the sanitizer, so what it writes is substituted exactly as a `&str` would be,
  /// and it goes through to the writer as it is written. That is what lets a row whose length is
  /// decided by the input be produced without ever existing as one value.
  ///
  /// # The reset is not conditional on the body succeeding
  ///
  /// The opener and the reset have to be balanced, and a closure alone does not balance them. It
  /// stops a caller *forgetting* the reset; it does nothing about the body *not reaching* it, and a
  /// `?` on a failing write is exactly that — which is how this shipped leaving an SGR open whenever
  /// a bounded writer refused mid-row. Two different failure modes, and only the first is a
  /// consequence of the shape.
  ///
  /// So the body's result is held rather than propagated, the reset is attempted either way, and the
  /// body's error is the one returned — it says what actually went wrong, where the reset's would
  /// only say that the writer is still refusing.
  ///
  /// **Panics are deliberately not covered.** Restoring the terminal while unwinding means writing
  /// to the writer from a `Drop`, and a panic there during an unwind aborts the process: it would
  /// trade a caller's recoverable bug for a dead one, using the very writer that just misbehaved,
  /// and buy nothing at all under `panic = "abort"`. The reset is best-effort on the error path,
  /// which is the path a caller can actually reach by design.
  ///
  /// # The plain case reaches the surface too
  ///
  /// The "is it worth an escape" test used to sit here and return early, which was right while the
  /// only surface was a terminal and wrong the moment a second one existed: a markup surface wants
  /// the ROLE, and at [`ColorCapability::None`] — what [`Terminal::plain`](super::Terminal::plain)
  /// selects — [`narrow`](Self::narrow) makes every style plain, so the early return would have
  /// hidden every role in the render. It is [`Ansi::open`]'s now, where it emits the same bytes and
  /// costs the other surface nothing.
  pub(super) fn styled_with(
    &mut self,
    role: Role,
    body: impl FnOnce(&mut Shown<'_>) -> fmt::Result,
  ) -> fmt::Result {
    let style = self.narrow(self.palette.style(role));
    // Once an opener has been offered a reset is offered too, including when the opener was itself
    // refused. That keeps the rule total — an opener is never the last thing this writes — instead
    // of leaving a case where it depends on how far the writer got. `and_then` is what holds the
    // other half: a refused opener must not run the body, which is the expensive part.
    let opened = self.out.open(role, style);
    let written = opened.and_then(|()| body(&mut Shown(self.out)));
    let reset = self.out.close(role, style);
    written.and(reset)
  }

  /// Streams a sequence of role-tagged units onto the surface in one pass, coalescing adjacent
  /// units of the same role and guaranteeing that any opened role is offered a matching close even
  /// if a write refuses.
  pub(super) fn styled_runs(
    &mut self,
    body: impl FnOnce(&mut Runs<'_, 'a>) -> fmt::Result,
  ) -> fmt::Result {
    let mut runs = Runs {
      painter: self,
      active: None,
    };
    let written = body(&mut runs);
    let closed = runs.close_active();
    written.and(closed)
  }

  /// Writes `count` spaces — see [`pad`].
  pub(super) fn pad(&mut self, count: u64) -> fmt::Result {
    pad(self.out, count)
  }

  /// The connector columns of one row, in whatever glyphs the style put in them.
  ///
  /// Shared, and it is worth saying why when everything around it diverges: the SLOTS are the
  /// plan's — one per multi-line span, assigned so a later span runs to the right of an earlier
  /// one — and only what stands in them is a style's. A style that could write its own margin
  /// could put a bracket in another span's column.
  pub(super) fn margin(&mut self, columns: &[Option<super::present::Standing>]) -> fmt::Result {
    for column in columns {
      match column {
        Some(standing) => {
          self.styled(standing.role(), standing.glyph().encode_utf8(&mut [0; 4]))?
        }
        None => self.frame_char(' ')?,
      }
    }
    Ok(())
  }

  /// Brings a style down to what the output can carry.
  ///
  /// [`ColorCapability::None`] means **no escape sequences at all**, not "no colour but keep the
  /// bold". A capability of none is a file or a pipe, and a bold escape written into a file is as
  /// wrong as a red one. A caller who wants attributes without colour — the honest fallback for a
  /// two-colour terminal — asks for [`Theme::monochrome`](crate::Theme::monochrome) at a
  /// capability that can carry escapes, which is a different request and gets a different answer.
  fn narrow(&self, style: Style) -> Style {
    match self.capability {
      ColorCapability::None => Style::plain(),
      ColorCapability::Ansi16 => style.to_ansi16(),
      ColorCapability::Ansi256 => style.to_ansi256(),
      ColorCapability::TrueColor => style,
    }
  }
}

/// Active multi-role writer passed to [`Painter::styled_runs`].
pub(super) struct Runs<'p, 'a> {
  painter: &'p mut Painter<'a>,
  active: Option<(Role, Style)>,
}

impl Runs<'_, '_> {
  /// Ensures `role` is the active styled run on the surface, then calls `write`.
  pub(super) fn write_in(
    &mut self,
    role: Role,
    write: impl FnOnce(&mut Shown<'_>) -> fmt::Result,
  ) -> fmt::Result {
    match self.active {
      Some((active_role, _)) if active_role == role => {}
      Some((active_role, active_style)) => {
        self.active = None;
        self.painter.out.close(active_role, active_style)?;
        let style = self.painter.narrow(self.painter.palette.style(role));
        let opened = self.painter.out.open(role, style);
        self.active = Some((role, style));
        opened?;
      }
      None => {
        let style = self.painter.narrow(self.painter.palette.style(role));
        let opened = self.painter.out.open(role, style);
        self.active = Some((role, style));
        opened?;
      }
    }
    write(&mut Shown(self.painter.out))
  }

  fn close_active(&mut self) -> fmt::Result {
    if let Some((role, style)) = self.active.take() {
      return self.painter.out.close(role, style);
    }
    Ok(())
  }
}

/// A writer that substitutes as it goes.
///
/// An adapter rather than a function over `&str`, so that a message's own [`fmt::Display`] is
/// covered: the text a caller's type writes is as caller-supplied as the text it hands over
/// directly, and a `Display` that emits an escape would otherwise walk straight past this.
///
/// Wraps a [`Surface`] rather than a bare writer so that the substitution happens on the way IN to
/// every medium. It is not the terminal's guarantee alone: a C0 character other than tab, newline
/// and carriage return is unrepresentable in XML, so the same substitution is what keeps an SVG
/// document well-formed.
///
/// # It hands over clusters, and that is a placement decision rather than a taste
///
/// This forwarded one **scalar** at a time, which is the shape a substitution table suggests and
/// the wrong unit for everything downstream of it. `👩‍💻` is one grapheme cluster, two cells and
/// one glyph; as three scalars it is 2 + 0 + 2, so a medium that measures what it is handed made a
/// source row four cells wide while the marker row under it was placed by
/// [`LineCells`](super::LineCells) at two — a caret two cells away from the glyph it names, which
/// is the one failure this crate exists to prevent.
///
/// So the walk is [`measured`](super::width::measured) — [`LineCells`](super::LineCells)' own —
/// and each cluster crosses the seam whole, with the cells it was measured at. A control character
/// is the exception in both directions: it is spent per SCALAR, because each stand-in is a glyph of
/// its own, and it is measured as the stand-in rather than as the cluster, which is the answer for
/// `CR LF` and the same answer for everything else.
pub(super) struct Shown<'a>(&'a mut dyn Surface);

impl fmt::Write for Shown<'_> {
  fn write_str(&mut self, text: &str) -> fmt::Result {
    let mut picture = [0; 4];
    for (cluster, cells) in super::width::measured(text) {
      if super::width::holds_a_control(cluster) {
        for character in cluster.chars() {
          let stand_in = super::width::control_picture(character).unwrap_or(character);
          self.0.advance(stand_in.encode_utf8(&mut picture), 1)?;
        }
      } else {
        self.0.advance(cluster, cells)?;
      }
    }
    Ok(())
  }
}

/// The path for text whose producer has already expanded and substituted it, and already knows what
/// it measured — [`LineCells::write_expanded_upto`](super::LineCells::write_expanded_upto), which
/// is the only caller.
///
/// Not a hole in the sanitizer: that walk replaces every control character itself, because it is
/// the only one that can tell a tab it must spend against a stop from a tab it must draw. Passing
/// its output back through the substitution above would be a second application of an idempotent
/// rule at the price of re-segmenting the clusters it just measured.
impl super::width::Advances for Shown<'_> {
  #[inline]
  fn advance(&mut self, text: &str, cells: u64) -> fmt::Result {
    self.0.advance(text, cells)
  }
}

/// Writes `count` spaces.
///
/// # Why this is not `{:width$}`
///
/// The formatter's width is a `usize`, and a display column is a `u64` — rule 1 of
/// [the numeric widths](crate#numeric-widths), because it is painty's own rendered geometry and not
/// anything about the machine. Passing one to the other needs an `as usize`, which is exact on a
/// 64-bit target and **narrows on a 32-bit one**: a line of tabs a few tens of MiB long reaches a
/// column past `u32::MAX`, the cast wraps it to a small number, and the marker is drawn near the
/// gutter under nothing at all. The tab bound does not save this. Clamping the tab width bounds the
/// multiplier; the line length is the caller's and still owns the product.
///
/// So the count stays `u64` and is spent in chunks a `usize` certainly holds. Streamed rather than
/// refused, because totality is the rule here — a diagnostic that declines to draw is a diagnostic
/// lost — and chunked rather than one space at a time so an ordinary gutter costs one `write_str`.
/// The writer is consulted once per chunk, so a bounded one still stops early.
pub(super) fn pad(out: &mut (impl fmt::Write + ?Sized), count: u64) -> fmt::Result {
  const SPACES: &str = "                                                                ";
  let mut left = count;
  while left >= SPACES.len() as u64 {
    out.write_str(SPACES)?;
    left -= SPACES.len() as u64;
  }
  // Below the chunk length now, so this is the one narrowing in the crate that cannot lose
  // anything, and it is the one site `cast_possible_truncation` is silenced at.
  //
  // Silenced on this statement rather than on `pad`, so that it covers this cast and not whatever
  // a later edit adds to the function. `expect` rather than `allow`: if the cast goes away — the
  // chunk loop rewritten, the remainder spent some other way — the attribute becomes a lie, and
  // this is the spelling that says so instead of sitting there.
  #[expect(
    clippy::cast_possible_truncation,
    reason = "the loop above runs until `left < SPACES.len()`, which is 64, so the value converts \
              exactly on a pointer of any width"
  )]
  let remainder = left as usize;
  out.write_str(&SPACES[..remainder])
}

fn to_anstyle(style: Style) -> anstyle::Style {
  let mut effects = anstyle::Effects::new();
  if style.bold() {
    effects |= anstyle::Effects::BOLD;
  }
  if style.italic() {
    effects |= anstyle::Effects::ITALIC;
  }
  if style.underline() {
    effects |= anstyle::Effects::UNDERLINE;
  }
  anstyle::Style::new()
    .fg_color(style.foreground().map(to_anstyle_color))
    .bg_color(style.background().map(to_anstyle_color))
    .effects(effects)
}

fn to_ansi_color(colour: crate::Ansi16) -> anstyle::AnsiColor {
  use crate::Ansi16;
  match colour {
    Ansi16::Black => anstyle::AnsiColor::Black,
    Ansi16::Red => anstyle::AnsiColor::Red,
    Ansi16::Green => anstyle::AnsiColor::Green,
    Ansi16::Yellow => anstyle::AnsiColor::Yellow,
    Ansi16::Blue => anstyle::AnsiColor::Blue,
    Ansi16::Magenta => anstyle::AnsiColor::Magenta,
    Ansi16::Cyan => anstyle::AnsiColor::Cyan,
    Ansi16::White => anstyle::AnsiColor::White,
    Ansi16::BrightBlack => anstyle::AnsiColor::BrightBlack,
    Ansi16::BrightRed => anstyle::AnsiColor::BrightRed,
    Ansi16::BrightGreen => anstyle::AnsiColor::BrightGreen,
    Ansi16::BrightYellow => anstyle::AnsiColor::BrightYellow,
    Ansi16::BrightBlue => anstyle::AnsiColor::BrightBlue,
    Ansi16::BrightMagenta => anstyle::AnsiColor::BrightMagenta,
    Ansi16::BrightCyan => anstyle::AnsiColor::BrightCyan,
    Ansi16::BrightWhite => anstyle::AnsiColor::BrightWhite,
  }
}

fn to_anstyle_color(colour: Color) -> anstyle::Color {
  match colour {
    // The SIXTEEN, not their indices in the 256 palette. Emitting `Ansi256(1)` where `Ansi(Red)` is
    // meant produces an escape a sixteen-colour terminal was never promised — the same defect as a
    // capability of none emitting a bold sequence, one level along: output exceeding the capability
    // it was narrowed to. `tests/terminal_appearance.rs` now enumerates, per level, which escape
    // families may appear.
    Color::Ansi16(sixteen) => anstyle::Color::Ansi(to_ansi_color(sixteen)),
    Color::Ansi256(index) => anstyle::Color::Ansi256(anstyle::Ansi256Color(index)),
    Color::Rgb(red, green, blue) => anstyle::Color::Rgb(anstyle::RgbColor(red, green, blue)),
  }
}
