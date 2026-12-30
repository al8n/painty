use core::{
  cell::Cell,
  hash::{Hash, Hasher},
};

use super::{LineBreak, LineIndex, LineIndexError, Source};
use crate::Span;

std::thread_local! {
  static BYTES_SCANNED: Cell<usize> = const { Cell::new(0) };
}

pub(super) fn record_scanned(bytes: usize) {
  BYTES_SCANNED.with(|counter| counter.set(counter.get() + bytes));
}

fn reset_scanned() {
  BYTES_SCANNED.with(|counter| counter.set(0));
}

fn scanned_bytes() -> usize {
  BYTES_SCANNED.with(Cell::get)
}

/// The line's number, its text, and what ended it.
fn shape(line: crate::Line<'_>) -> (u64, &str, Option<LineBreak>) {
  (line.number(), line.text(), line.line_break())
}

#[test]
fn empty_source_is_one_empty_line() {
  let source = Source::new("");
  assert!(source.is_empty());
  assert_eq!(source.line_count(), 1);

  let line = source.line(1).unwrap();
  assert_eq!(shape(line), (1, "", None));
  assert_eq!(source.line(2), None);

  let at = source.position(0);
  assert_eq!((at.line(), at.column(), at.offset()), (1, 1, 0));
}

#[test]
fn a_source_without_a_trailing_break_ends_on_its_last_line() {
  let source = Source::new("one\ntwo");
  assert_eq!(source.line_count(), 2);
  assert_eq!(
    shape(source.line(1).unwrap()),
    (1, "one", Some(LineBreak::Lf))
  );
  assert_eq!(shape(source.line(2).unwrap()), (2, "two", None));

  // The offset one past the final byte is still on line 2 — there is no line 3 to put it on.
  let end = source.position(7);
  assert_eq!((end.line(), end.column()), (2, 4));
}

#[test]
fn a_trailing_break_adds_the_empty_line_after_it() {
  let source = Source::new("one\n");
  assert_eq!(source.line_count(), 2);
  assert_eq!(shape(source.line(2).unwrap()), (2, "", None));

  // This is the divergence from `str::lines`, and it is the whole reason for it: an offset at the
  // end of a file that ends in a newline has somewhere to be.
  let end = source.position(4);
  assert_eq!((end.line(), end.column()), (2, 1));
}

#[test]
fn all_three_break_kinds_are_recognised() {
  let source = Source::new("lf\ncrlf\r\ncr\rlast");
  assert_eq!(source.line_count(), 4);
  assert_eq!(
    shape(source.line(1).unwrap()),
    (1, "lf", Some(LineBreak::Lf))
  );
  assert_eq!(
    shape(source.line(2).unwrap()),
    (2, "crlf", Some(LineBreak::CrLf))
  );
  assert_eq!(
    shape(source.line(3).unwrap()),
    (3, "cr", Some(LineBreak::Cr))
  );
  assert_eq!(shape(source.line(4).unwrap()), (4, "last", None));
}

#[test]
fn a_lone_carriage_return_is_a_break_where_str_lines_says_it_is_not() {
  let source = Source::new("first\rsecond");
  assert_eq!(source.line_count(), 2);
  assert_eq!("first\rsecond".lines().count(), 1);

  let at = source.position(6);
  assert_eq!((at.line(), at.column()), (2, 1));
}

#[test]
fn an_offset_between_the_two_bytes_of_a_crlf_is_moved_out_of_it() {
  let source = Source::new("one\r\ntwo");

  // Offset 4 is the `\n`. It is a character boundary, so a producer can name it, but a CRLF is one
  // break and half of one is not a place — so it is treated like half a character and moved to the
  // atom's edge.
  let split = source.position(4);
  assert_eq!(split.offset(), 3);
  assert_eq!((split.line(), split.column()), (1, 4));

  // Which is the same answer the `\r` itself gets: end of line 1, one past its three characters.
  assert_eq!(source.position(3), split);

  let after = source.position(5);
  assert_eq!((after.line(), after.column()), (2, 1));

  // A span reaching into the break widens past the whole of it rather than splitting it.
  assert_eq!(source.resolve(Span::new(0, 4)).span(), Span::new(0, 5));
  assert_eq!(source.resolve(Span::new(4, 8)).span(), Span::new(3, 8));
}

#[test]
fn columns_count_characters_not_bytes() {
  let source = Source::new("日本語x");

  assert_eq!(source.position(0).column(), 1);
  assert_eq!(source.position(3).column(), 2);
  assert_eq!(source.position(9).column(), 4);
  assert_eq!(source.line(1).unwrap().char_count(), 4);
}

#[test]
fn an_offset_inside_a_character_resolves_to_that_character() {
  let source = Source::new("日本");

  // Bytes 1 and 2 are the tail of the first character.
  assert_eq!(source.position(1).offset(), 0);
  assert_eq!(source.position(2).offset(), 0);
  assert_eq!(source.position(3).offset(), 3);
}

#[test]
fn resolution_clamps_a_span_that_the_text_cannot_express() {
  let source = Source::new("héllo");

  // Past the end.
  assert_eq!(source.resolve(Span::new(99, 200)).span(), Span::new(6, 6));
  // Inverted: the end collapses onto the start rather than staying behind it.
  assert_eq!(source.resolve(Span::new(4, 1)).span(), Span::new(4, 4));
  // Both ends inside the two-byte `é`, so both move outwards.
  let region = source.resolve(Span::new(2, 2));
  assert_eq!(region.span(), Span::new(1, 3));
  assert_eq!(region.text(), "é");
}

#[test]
fn an_inverted_span_resolves_where_its_own_empty_span_would() {
  // The regression. Repairing the inversion after clamping the start to an atom let the repaired
  // end land BEFORE the requested start, so the character the span pointed into vanished. An
  // inverted span asks a weaker question than the empty span at its start, and must never get a
  // narrower answer than that one.
  let emoji = Source::new("🎨");
  let whole = emoji.resolve(Span::empty(3)).span();
  assert_eq!(whole, Span::new(0, 4));
  for inverted in [Span::new(3, 0), Span::new(3, 1), Span::new(3, 2)] {
    assert_eq!(emoji.resolve(inverted).span(), whole, "{inverted:?}");
    assert_eq!(emoji.resolve(inverted).text(), "🎨", "{inverted:?}");
  }

  // The same on the other atom, where the split is a character boundary and only the CRLF rule
  // catches it.
  let crlf = Source::new("a\r\nb");
  assert_eq!(crlf.resolve(Span::empty(2)).span(), Span::new(1, 3));
  assert_eq!(crlf.resolve(Span::new(2, 0)).span(), Span::new(1, 3));
  assert_eq!(crlf.resolve(Span::new(2, 1)).span(), Span::new(1, 3));

  // And the mirror: an inverted span whose END is mid-atom. The end is taken to the start, so the
  // end's own position stops mattering — what is left is the empty span at the start.
  assert_eq!(emoji.resolve(Span::new(4, 1)).span(), Span::empty(4));
  assert_eq!(emoji.resolve(Span::new(0, 2)).span(), Span::new(0, 4));
  assert_eq!(crlf.resolve(Span::new(3, 2)).span(), Span::empty(3));
}

#[test]
fn a_span_covering_the_final_byte_of_a_source_with_no_trailing_break() {
  let source = Source::new("one\ntwo");
  let region = source.resolve(Span::new(6, 7));

  assert_eq!(region.text(), "o");
  assert_eq!(region.line_count(), 1);
  assert!(!region.is_multiline());
  assert_eq!((region.start().line(), region.start().column()), (2, 3));
  assert_eq!((region.end().line(), region.end().column()), (2, 4));
}

#[test]
fn a_multiline_region_covers_the_lines_it_is_drawn_on() {
  let source = Source::new("alpha\nbeta\ngamma\n");
  let region = source.resolve(Span::new(3, 13));

  assert!(region.is_multiline());
  assert_eq!(region.line_count(), 3);

  let mut lines = region.lines();

  let first = lines.next().unwrap();
  assert_eq!(first.line().number(), 1);
  assert_eq!(first.covered_text(), "ha");
  assert_eq!(first.columns(), 4..6);

  let second = lines.next().unwrap();
  assert_eq!(second.line().number(), 2);
  assert_eq!(second.covered_text(), "beta");
  assert_eq!(second.columns(), 1..5);

  let third = lines.next().unwrap();
  assert_eq!(third.line().number(), 3);
  assert_eq!(third.covered_text(), "ga");
  assert_eq!(third.columns(), 1..3);

  assert!(lines.next().is_none());
}

#[test]
fn a_region_that_swallows_its_own_newline_is_not_drawn_on_the_next_line() {
  let source = Source::new("alpha\nbeta\n");
  let region = source.resolve(Span::new(0, 6));

  // The exclusive end really is on line 2 — that is where the offset is.
  assert_eq!((region.end().line(), region.end().column()), (2, 1));
  // But there is nothing of the region to draw there.
  assert_eq!(region.line_count(), 1);
  assert!(!region.is_multiline());

  let drawn = region.lines().next().unwrap();
  assert_eq!(drawn.line().number(), 1);
  assert_eq!(drawn.covered_text(), "alpha");
}

#[test]
fn a_region_that_is_only_a_newline_covers_nothing_visible() {
  let source = Source::new("alpha\nbeta");
  let region = source.resolve(Span::new(5, 6));

  assert_eq!(region.line_count(), 1);
  let drawn = region.lines().next().unwrap();
  assert_eq!(drawn.line().number(), 1);
  assert!(drawn.covered().is_empty());
  assert_eq!(drawn.covered_text(), "");
  assert_eq!(drawn.columns(), 6..6);
}

#[test]
fn an_empty_span_is_a_caret_on_one_line() {
  let source = Source::new("alpha\nbeta\n");
  let region = source.resolve(Span::empty(8));

  assert_eq!(region.line_count(), 1);
  assert_eq!(region.text(), "");
  assert_eq!((region.start().line(), region.start().column()), (2, 3));
  assert_eq!(region.start(), region.end());

  let drawn = region.lines().next().unwrap();
  assert_eq!(drawn.columns(), 3..3);
}

#[test]
fn line_at_and_position_agree_on_every_offset() {
  let source = Source::new("one\r\ntwo\rthree\nfour");

  for offset in 0..=source.len() {
    if !source.text().is_char_boundary(offset) {
      continue;
    }
    let position = source.position(offset);
    let line = source.line_at(offset);
    assert_eq!(line.number(), position.line(), "at offset {offset}");
    assert_eq!(
      line.column_at(offset),
      position.column(),
      "at offset {offset}"
    );
  }
}

#[test]
fn the_first_position_of_every_line_is_column_one() {
  let source = Source::new("one\r\ntwo\rthree\nfour\n");

  for line in source.lines() {
    let at = source.position(line.span().start());
    assert_eq!((at.line(), at.column()), (line.number(), 1));
  }
}

#[test]
fn lines_is_fused_and_terminates() {
  let source = Source::new("one\ntwo\n");
  let mut lines = source.lines();

  assert_eq!(lines.by_ref().count(), 3);
  assert!(lines.next().is_none());
  assert!(lines.next().is_none());
}

/// Texts a carried cursor can be wrong about, each for a reason a single-span walk never meets.
#[cfg(feature = "terminal")]
const WALKED: [(&str, &str); 8] = [
  (
    "",
    "an empty text, where every span resolves to the same place",
  ),
  (
    "one\ntwo\nthree\n",
    "the ordinary case, three lines and a trailing break",
  ),
  (
    "one\r\ntwo\r\n",
    "CRLF — two bytes for one break, and a character boundary in the middle of it",
  ),
  (
    "one\rtwo\rthree",
    "lone CR, which `str::lines` does not break on",
  ),
  (
    "\n\n\na\n",
    "empty lines, where a line's start and end coincide and a cursor can sit on either",
  ),
  (
    "héllo\nwörld\n",
    "multi-byte characters, so `floor` and `ceil` have somewhere to move an end to",
  ),
  (
    "🎨a\n日本語\n",
    "astral and wide characters, whose interior offsets are not character boundaries",
  ),
  (
    "a\u{301}\r\n\u{301}b",
    "a combining mark either side of a CRLF, and a defective one starting a line",
  ),
];

#[test]
#[cfg(feature = "terminal")]
fn walking_a_set_of_spans_answers_what_resolving_each_one_does() {
  // The walk carries a cursor and remembers the line it is standing on, and both are state that a
  // one-shot `resolve` does not have — so what has to be checked is not that the walk is plausible
  // but that it is the SAME FUNCTION. Every span of every text, forwards, so a memo that is right
  // for the offset it was taken at and stale one line later has nowhere to hide.
  for (text, why) in WALKED {
    let source = Source::new(text);
    let mut walk = super::Walk::new(source);

    for start in 0..=text.len() {
      for end in start..=text.len() {
        let span = Span::new(start, end);
        let opening = walk.open(span);

        let region = source.resolve(span);
        assert_eq!(
          opening.at(),
          region.start(),
          "{text:?} {start}..{end}: {why}"
        );
        assert_eq!(
          Some(opening.line()),
          region.lines().next(),
          "{text:?} {start}..{end}: {why}"
        );
        assert_eq!(
          opening.reaches_another_line(),
          region.is_multiline(),
          "{text:?} {start}..{end}: {why}"
        );
        // The far end, and the reason it is checked against `lines().last()` rather than against
        // `end()`: a span that swallowed its own trailing newline ENDS on a line it is not drawn
        // on, and the closing bracket of a multi-line span goes on the line it is drawn on.
        if opening.reaches_another_line() {
          assert_eq!(
            walk.close(&opening),
            region.lines().last().expect("a region covers a line"),
            "{text:?} {start}..{end}: {why}"
          );
        }
      }
    }
  }
}

#[test]
#[cfg(feature = "terminal")]
fn a_walk_handed_a_span_behind_it_restarts_rather_than_answering_from_where_it_is() {
  // The one thing a carried cursor must not do. `advance` is forward-only — it walks `while index <
  // target` and then ASSIGNS the target — so a cursor asked to go backwards would keep the line
  // number it had reached and hand back a position on a line the offset is not on. Silently wrong
  // coordinates, which is the failure this crate exists to prevent.
  //
  // Answered by making the walk total rather than by documenting an order for callers to keep: the
  // renderer sorts, and this is what holds when something else does not.
  for (text, why) in WALKED {
    let source = Source::new(text);
    let mut walk = super::Walk::new(source);

    let offsets: std::vec::Vec<usize> = (0..=text.len()).rev().collect();
    for offset in offsets {
      let span = Span::empty(offset);
      let opening = walk.open(span);
      let region = source.resolve(span);
      assert_eq!(
        opening.at(),
        region.start(),
        "{text:?} @ {offset} descending: {why}"
      );
      assert_eq!(
        Some(opening.line()),
        region.lines().next(),
        "{text:?} @ {offset} descending: {why}"
      );
    }
  }
}

#[test]
#[cfg(feature = "terminal")]
fn a_walk_asked_to_close_behind_itself_restarts_too() {
  // The companion to the test above, for the other end. `close` stops ON a break that ends exactly
  // at its target, so it leaves the cursor at an offset BEFORE the one it was sent to — which is
  // the state a naive forward-only guard would then read as "already past it" and answer from.
  //
  // Descending, so every call is behind the one before it, and against `resolve` rather than
  // against a plausible-looking answer.
  for (text, why) in WALKED {
    let source = Source::new(text);
    let mut walk = super::Walk::new(source);

    let starts: std::vec::Vec<usize> = (0..=text.len()).rev().collect();
    for start in starts {
      let span = Span::new(start, text.len());
      let opening = walk.open(span);
      if !opening.reaches_another_line() {
        continue;
      }
      assert_eq!(
        walk.close(&opening),
        source
          .resolve(span)
          .lines()
          .last()
          .expect("a region covers a line"),
        "{text:?} from {start} descending: {why}"
      );
    }
  }
}

#[test]
#[cfg(feature = "terminal")]
fn the_line_after_one_is_the_line_the_walk_would_have_reached() {
  // A renderer showing the lines between a multi-line span's ends steps from one to the next rather
  // than scanning from the top for each, so the step has to answer what the walk would have. Held
  // against `lines`, which is what every other consumer sees — including on the two edges that make
  // this crate part company with `str::lines`: a trailing break leaves an empty last line, and a
  // source with no trailing break ends where its text does.
  for (text, why) in WALKED {
    let source = Source::new(text);
    let walked: std::vec::Vec<crate::Line<'_>> = source.lines().collect();
    for pair in walked.windows(2) {
      assert_eq!(source.line_after(pair[0]), Some(pair[1]), "{text:?}: {why}");
    }
    assert_eq!(
      source.line_after(*walked.last().expect("a source has a line")),
      None,
      "{text:?}: a line after the last one: {why}"
    );
  }
}

/// The harness is a `std` program whatever the crate under it is, so the owned strings this
/// property builds come from there rather than from `alloc`, which this crate does not enable.
#[cfg(feature = "html")]
use std::{borrow::ToOwned, string::String, vec::Vec};

/// The pieces an awkward source is built from.
///
/// The same set `tests/resolution_invariants.rs` generates from, spelled out again because these
/// two predicates are crate-private and that suite is a consumer: all three line breaks, a break
/// pair that could be read as one or two, multi-byte and astral characters, a combining mark, and
/// a tab.
#[cfg(feature = "html")]
const PIECES: [&str; 12] = [
  "a", "bc", "  ", "\t", "\n", "\r\n", "\r", "\n\r", "é", "日本", "🎨", "e\u{301}",
];

/// Every source those pieces make at up to three of them, plus the two degenerate ones.
#[cfg(feature = "html")]
fn awkward() -> impl Iterator<Item = String> {
  let singles = PIECES.into_iter().map(str::to_owned);
  let pairs = PIECES
    .into_iter()
    .flat_map(|left| PIECES.into_iter().map(move |right| alloc(left, right)));
  let triples = PIECES.into_iter().flat_map(|left| {
    PIECES
      .into_iter()
      .map(move |middle| alloc(&alloc(left, middle), "a\nb"))
  });
  ["".to_owned(), "\n".to_owned()]
    .into_iter()
    .chain(singles)
    .chain(pairs)
    .chain(triples)
}

#[cfg(feature = "html")]
fn alloc(left: &str, right: &str) -> String {
  let mut out = String::from(left);
  out.push_str(right);
  out
}

/// The predicate the HTML renderer asks of one line and the iterator the terminal takes per region
/// are one rule, and this is what says so.
///
/// [`Region::lines`] walks a region's lines by count from where it starts; [`draws_on`] answers
/// "is this span here" for a line the caller already holds, which is what a renderer visiting an
/// input's lines in one forward pass needs. Two derivations of one rule is the shape that put a
/// walk past its own far end in this file once already, so they are held together over every span
/// of every awkward source rather than by the argument that they ought to agree.
#[cfg(feature = "html")]
#[test]
fn every_line_a_region_draws_is_a_line_it_says_it_draws_on() {
  for text in awkward() {
    let source = Source::new(&text);
    for start in 0..=text.len() {
      for end in 0..=text.len() {
        let region = source.resolve(Span::new(start, end));
        let span = region.span();

        let drawn: Vec<u64> = region.lines().map(|on| on.line().number()).collect();
        let said: Vec<u64> = source
          .lines()
          .filter(|line| super::draws_on(*line, span))
          .map(|line| line.number())
          .collect();
        assert_eq!(
          drawn, said,
          "{text:?} {start}..{end} resolves to {span:?}: `Region::lines` and `draws_on` disagree"
        );

        // And exactly one of them is the line the label is said on: the last.
        let ended: Vec<u64> = source
          .lines()
          .filter(|line| super::ends_on(*line, span))
          .map(|line| line.number())
          .collect();
        let expected: Vec<u64> = drawn.last().copied().into_iter().collect();
        assert_eq!(
          ended, expected,
          "{text:?} {start}..{end} resolves to {span:?}: `ends_on` does not name the last line \
           drawn"
        );

        // The part of the line each one covers is `clip`'s, which is what `RegionLines` yields, so
        // a renderer that walks the lines itself slices the same bytes.
        for on in region.lines() {
          assert_eq!(
            super::clip(on.line(), span),
            on,
            "{text:?} {start}..{end}: clipping line {} by hand differs",
            on.line().number()
          );
        }
      }
    }
  }
}

/// A minimal deterministic `Hasher` available without `std` so `Source`'s `Hash` contract is
/// tested in `--no-default-features` builds too.
#[derive(Default)]
struct Fnv(u64);

impl Hasher for Fnv {
  fn finish(&self) -> u64 {
    self.0
  }

  fn write(&mut self, bytes: &[u8]) {
    let mut hash = self.0 ^ 0xcbf2_9ce4_8422_2325;
    for &byte in bytes {
      hash ^= u64::from(byte);
      hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    self.0 = hash;
  }
}

fn hash_of<T: Hash>(value: &T) -> u64 {
  let mut hasher = Fnv::default();
  value.hash(&mut hasher);
  hasher.finish()
}

#[test]
fn line_index_count_and_build_handle_all_breaks_and_errors() {
  let cases = [
    ("", 1),
    ("single line", 1),
    ("one\ntwo", 2),
    ("one\n", 2),
    ("\n", 2),
    ("\r\n", 2),
    ("\r", 2),
    ("\n\r", 3),
    ("\r\r", 3),
    ("lf\ncrlf\r\ncr\rlast", 4),
    ("lf\ncrlf\r\ncr\rlast\r\n", 5),
    ("héllo\n日本\r\n🎨\r", 4),
  ];

  for (text, expected_count) in cases {
    assert_eq!(LineIndex::count(text), expected_count, "{text:?}");
    assert_eq!(
      LineIndex::build(text, &mut []),
      Err(LineIndexError::BufferTooSmall),
      "{text:?}: empty buffer"
    );

    if expected_count > 1 {
      let mut short = std::vec![0u32; expected_count - 1];
      assert_eq!(
        LineIndex::build(text, &mut short),
        Err(LineIndexError::BufferTooSmall),
        "{text:?}: one slot short"
      );
    }

    let mut exact = std::vec![0u32; expected_count];
    let index = LineIndex::build(text, &mut exact).expect("exact buffer fits");

    // Trailing slots past `count` are ignored and do not inflate `line_count`.
    let mut oversized = std::vec![u32::MAX; expected_count + 5];
    let oversized_index = LineIndex::build(text, &mut oversized).expect("oversized buffer fits");
    assert_eq!(oversized_index, index, "{text:?}: exact vs oversized");

    let unindexed = Source::new(text);
    let indexed = Source::with_index(text, index);
    assert_eq!(indexed, unindexed, "{text:?}: equality ignores index");
    assert_eq!(
      hash_of(&indexed),
      hash_of(&unindexed),
      "{text:?}: hash ignores index"
    );
    assert_eq!(indexed.line_count(), unindexed.line_count(), "{text:?}");
    assert_eq!(indexed.line(0), None, "{text:?}: line 0");
    assert_eq!(
      indexed.line(unindexed.line_count() + 1),
      None,
      "{text:?}: past last line"
    );
    for number in 1..=unindexed.line_count() {
      assert_eq!(
        indexed.line(number),
        unindexed.line(number),
        "{text:?} line {number}"
      );
    }
  }

  // `check_text_len` accepts up to `u32::MAX` and rejects anything above it.
  if let Ok(max_u32) = usize::try_from(u32::MAX) {
    assert_eq!(super::index::check_text_len(max_u32), Ok(u32::MAX));
    if let Some(over) = max_u32.checked_add(1) {
      assert_eq!(
        super::index::check_text_len(over),
        Err(LineIndexError::TextTooLong)
      );
    }
  }

  // Indices built from different-length single-line texts record distinct lengths.
  let mut short_buf = [0u32; 1];
  let mut long_buf = [0u32; 1];
  let short_idx = LineIndex::build("abc", &mut short_buf).expect("builds");
  let long_idx = LineIndex::build("abcdef", &mut long_buf).expect("builds");
  assert_ne!(short_idx, long_idx);

  // `Display` and `core::error::Error` work in both `no_std` and `std` builds.
  let errors: [&dyn core::error::Error; 2] = [
    &LineIndexError::BufferTooSmall,
    &LineIndexError::TextTooLong,
  ];
  for error in errors {
    assert!(!std::format!("{error}").is_empty());
  }
}

#[cfg(any(feature = "std", feature = "alloc"))]
#[test]
fn line_index_buf_matches_borrowed_line_index() {
  for text in [
    "",
    "alpha\nbeta\ngamma\n",
    "one\r\ntwo\rthree\nfour",
    "🎨\n日本語\r\né",
  ] {
    let owned = super::LineIndexBuf::build(text).expect("short text fits in u32");
    let mut storage = std::vec![0u32; LineIndex::count(text)];
    let borrowed = LineIndex::build(text, &mut storage).expect("exact buffer fits");
    assert_eq!(owned.as_index(), borrowed, "{text:?}");
    assert_eq!(
      Source::with_index(text, owned.as_index()),
      Source::new(text),
      "{text:?}"
    );
  }
}

#[cfg(debug_assertions)]
#[test]
#[should_panic]
fn source_with_index_refuses_missing_breaks_in_debug() {
  let mut storage = std::vec![0u32; LineIndex::count("abc")];
  let wrong = LineIndex::build("abc", &mut storage).expect("index builds");
  let _ = Source::with_index("a\nb", wrong);
}

#[cfg(not(debug_assertions))]
#[test]
fn mismatched_length_index_falls_back_to_exact_answers_in_release() {
  let cases: [(&str, &str, &str); 8] = [
    ("0123456789\nabc\ndef", "hi", "many offsets past end"),
    (
      "a\nb\nc",
      "h\u{e9}llo",
      "shorter index over multi-byte UTF-8",
    ),
    ("ab\ncd", "\u{1f3a8}", "longer index over astral emoji"),
    ("a\nb", "a\r\nb", "shorter index over CRLF"),
    ("a\nb", "abcdef", "shorter index over single line"),
    (
      "abcdef",
      "a\nb\nc",
      "longer single-line index over multi-line",
    ),
    ("a\nb\nc\nd", "", "non-empty index on empty text"),
    ("hi", "a\nb\nc", "shorter single-line index over multi-line"),
  ];

  for (other, text, why) in cases {
    assert_ne!(
      other.len(),
      text.len(),
      "{why}: must have different lengths"
    );
    let mut storage = std::vec![0u32; LineIndex::count(other)];
    let wrong = LineIndex::build(other, &mut storage).expect("index builds");
    let indexed = Source::with_index(text, wrong);
    let expected = Source::new(text);

    assert_eq!(
      indexed.line_count(),
      expected.line_count(),
      "{why}: line_count"
    );
    assert_eq!(indexed.line(0), None, "{why}: line 0");
    assert_eq!(
      indexed.line(expected.line_count() + 1),
      None,
      "{why}: past last line"
    );
    for number in 1..=expected.line_count() {
      assert_eq!(
        indexed.line(number),
        expected.line(number),
        "{why}: line {number}"
      );
    }

    for offset in 0..=text.len() + 2 {
      assert_eq!(
        indexed.position(offset),
        expected.position(offset),
        "{why}: position({offset})"
      );
      assert_eq!(
        indexed.line_at(offset),
        expected.line_at(offset),
        "{why}: line_at({offset})"
      );
      let span = Span::new(offset, offset.saturating_add(3));
      let got_region = indexed.resolve(span);
      let exp_region = expected.resolve(span);
      assert_eq!(
        got_region.span(),
        exp_region.span(),
        "{why}: resolve({span:?}).span"
      );
      assert_eq!(
        got_region.start(),
        exp_region.start(),
        "{why}: resolve({span:?}).start"
      );
      assert_eq!(
        got_region.end(),
        exp_region.end(),
        "{why}: resolve({span:?}).end"
      );
      assert_eq!(
        got_region.line_count(),
        exp_region.line_count(),
        "{why}: resolve({span:?}).line_count"
      );
      assert_eq!(
        got_region.text(),
        exp_region.text(),
        "{why}: resolve({span:?}).text"
      );
      let got_lines: std::vec::Vec<_> = got_region.lines().collect();
      let exp_lines: std::vec::Vec<_> = exp_region.lines().collect();
      assert_eq!(got_lines, exp_lines, "{why}: resolve({span:?}).lines");
    }

    #[cfg(any(feature = "terminal", feature = "html"))]
    {
      let lines: std::vec::Vec<_> = expected.lines().collect();
      for line in lines {
        assert_eq!(
          indexed.line_after(line),
          expected.line_after(line),
          "{why}: line_after({})",
          line.number()
        );
      }
    }

    #[cfg(feature = "terminal")]
    {
      let message = "mismatched length";
      let diagnostic = crate::Diagnostic::new(
        "test::mismatched_length",
        crate::Severity::Error,
        &message,
        crate::Location::new(0, Span::new(0, text.len().min(4))),
      )
      .with_primary_label("here");
      let mut got = std::string::String::new();
      let mut exp = std::string::String::new();
      crate::terminal::Terminal::plain()
        .render(&diagnostic, &[crate::Input::new(indexed)], &mut got)
        .expect("a String accepts everything");
      crate::terminal::Terminal::plain()
        .render(&diagnostic, &[crate::Input::new(expected)], &mut exp)
        .expect("a String accepts everything");
      assert_eq!(got, exp, "{why}: terminal render");

      #[cfg(feature = "svg")]
      {
        let mut got_svg = std::string::String::new();
        let mut exp_svg = std::string::String::new();
        crate::terminal::Terminal::plain()
          .render_svg(&diagnostic, &[crate::Input::new(indexed)], &mut got_svg)
          .expect("a String accepts everything");
        crate::terminal::Terminal::plain()
          .render_svg(&diagnostic, &[crate::Input::new(expected)], &mut exp_svg)
          .expect("a String accepts everything");
        assert_eq!(got_svg, exp_svg, "{why}: svg render");
      }
    }

    #[cfg(feature = "html")]
    {
      let message = "mismatched length";
      let diagnostic = crate::Diagnostic::new(
        "test::mismatched_length",
        crate::Severity::Error,
        &message,
        crate::Location::new(0, Span::new(0, text.len().min(4))),
      )
      .with_primary_label("here");
      let mut got = std::string::String::new();
      let mut exp = std::string::String::new();
      crate::html::Html::new()
        .render(&diagnostic, &[crate::Input::new(indexed)], &mut got)
        .expect("a String accepts everything");
      crate::html::Html::new()
        .render(&diagnostic, &[crate::Input::new(expected)], &mut exp)
        .expect("a String accepts everything");
      assert_eq!(got, exp, "{why}: html render");
    }
  }
}

#[cfg(debug_assertions)]
#[test]
fn source_with_index_refuses_mismatched_indices_in_debug() {
  // Covers different-length texts, same-length texts with invalid line-start offsets, and
  // same-length texts with missing line breaks so every debug check is exercised directly.
  let mismatched: [(&str, &str, &str); 7] = [
    (
      "0123456789\nabc",
      "hi",
      "different length with offset past end",
    ),
    ("hi", "hello", "different length with single line start 0"),
    ("abc", "a\nb", "same length with missing line break"),
    (
      "a\nbcd",
      "a\nb\nc",
      "same length with strict subset of breaks",
    ),
    (
      "a\nb\ncd",
      "h\u{e9}llo",
      "same length with offset inside a multi-byte UTF-8 character",
    ),
    (
      "a\nbc",
      "a\r\nb",
      "same length with offset splitting a CRLF",
    ),
    (
      "a\nb",
      "abc",
      "same length with offset on a char boundary inside a line",
    ),
  ];

  for (other, text, why) in mismatched {
    let mut storage = std::vec![0u32; LineIndex::count(other)];
    let wrong = LineIndex::build(other, &mut storage).expect("index builds");
    let result = std::panic::catch_unwind(|| {
      let _ = Source::with_index(text, wrong);
    });
    assert!(
      result.is_err(),
      "{why}: debug build failed to reject index from {other:?} on {text:?}"
    );
  }
}

/// Exercises every indexed lookup and renderer path against a mismatched index, asserting that
/// release-mode behavior never panics and always slices on UTF-8 character boundaries.
fn assert_mismatched_source_is_safe(source: Source<'_>, why: &str) {
  let text = source.text();
  let count = source.line_count();
  assert!(count >= 1, "{why}: line_count must be at least 1");

  let _ = source.line(0);
  let _ = source.line(count + 1);
  for number in 1..=count {
    let line = source.line(number).expect("line in 1..=count exists");
    let span = line.span();
    assert!(
      span.start() <= span.end() && span.end() <= text.len(),
      "{why}"
    );
    assert!(text.is_char_boundary(span.start()), "{why}");
    assert!(text.is_char_boundary(span.end()), "{why}");
    assert_eq!(line.text(), &text[span.start()..span.end()], "{why}");
    let _ = line.column_at(span.start());
    let _ = line.column_at(span.end());
  }

  for offset in 0..=text.len() + 2 {
    let pos = source.position(offset);
    assert!(
      pos.offset() <= text.len() && text.is_char_boundary(pos.offset()),
      "{why}"
    );
    let line = source.line_at(offset);
    assert!(text.is_char_boundary(line.span().start()), "{why}");
    assert!(text.is_char_boundary(line.span().end()), "{why}");
    let region = source.resolve(Span::new(offset, offset.saturating_add(3)));
    let _ = region.text();
    for drawn in region.lines() {
      let _ = drawn.covered_text();
      let _ = drawn.columns();
    }
  }

  #[cfg(feature = "terminal")]
  {
    let message = "mismatched index";
    let diagnostic = crate::Diagnostic::new(
      "test::mismatched",
      crate::Severity::Error,
      &message,
      crate::Location::new(0, Span::new(0, text.len().min(4))),
    )
    .with_primary_label("here");
    let mut out = std::string::String::new();
    crate::terminal::Terminal::plain()
      .render(&diagnostic, &[crate::Input::new(source)], &mut out)
      .expect("a String accepts everything");
    #[cfg(feature = "svg")]
    {
      let mut svg = std::string::String::new();
      crate::terminal::Terminal::plain()
        .render_svg(&diagnostic, &[crate::Input::new(source)], &mut svg)
        .expect("a String accepts everything");
    }
  }

  #[cfg(feature = "html")]
  {
    let message = "mismatched index";
    let diagnostic = crate::Diagnostic::new(
      "test::mismatched",
      crate::Severity::Error,
      &message,
      crate::Location::new(0, Span::new(0, text.len().min(4))),
    )
    .with_primary_label("here");
    let mut html = std::string::String::new();
    crate::html::Html::new()
      .render(&diagnostic, &[crate::Input::new(source)], &mut html)
      .expect("a String accepts everything");
  }
}

#[test]
fn wrong_index_never_panics_or_splits_utf8_on_lookup_or_render() {
  // Same-length mismatched pairs pass `Source::with_index`'s length guard in release builds,
  // exercising the release clamping path across UTF-8 multi-byte characters, astral code points,
  // CRLF breaks, missing breaks, and extra breaks.
  let cases: [(&str, &str, &str); 7] = [
    ("abc", "a\nb", "same length, missing break"),
    ("a\nb", "abc", "same length, extra break inside line"),
    (
      "a\nb\ncd",
      "h\u{e9}llo",
      "same length, offset mid 2-byte UTF-8",
    ),
    (
      "a\nbc",
      "\u{1f3a8}",
      "same length, offset mid 4-byte astral emoji",
    ),
    ("a\nbc", "a\r\nb", "same length, offset splitting CRLF"),
    (
      "\n\n\n\n\n",
      "h\u{e9}ll",
      "same length, every byte a break over multi-byte UTF-8",
    ),
    (
      "a\nb\nc\nd\ne",
      "\u{65e5}\u{672c}\u{8a9e}",
      "same length, offsets inside 3-byte CJK characters",
    ),
  ];

  for (other, text, why) in cases {
    assert_eq!(other.len(), text.len(), "{why}: must be same length");
    let mut storage = std::vec![0u32; LineIndex::count(other)];
    let wrong = LineIndex::build(other, &mut storage).expect("index builds");

    // In release builds, exercise `Source::with_index` directly; in debug builds, bypass only the
    // constructor's `debug_assert!` so release safety is still verified on every `cargo test` run.
    #[cfg(not(debug_assertions))]
    let source = Source::with_index(text, wrong);
    #[cfg(debug_assertions)]
    let source = Source {
      text,
      index: Some(wrong),
    };

    assert_mismatched_source_is_safe(source, why);
  }
}

#[cfg(feature = "terminal")]
#[test]
fn indexed_walk_and_line_after_match_unindexed_resolve() {
  for (text, why) in WALKED {
    let mut storage = std::vec![0u32; LineIndex::count(text)];
    let index = LineIndex::build(text, &mut storage).expect("index builds");
    let unindexed = Source::new(text);
    let indexed = Source::with_index(text, index);

    let mut walk = super::Walk::new(indexed);
    for start in 0..=text.len() {
      for end in start..=text.len() {
        let span = Span::new(start, end);
        let opening = walk.open(span);
        let region = unindexed.resolve(span);
        assert_eq!(
          opening.at(),
          region.start(),
          "{text:?} {start}..{end}: {why}"
        );
        assert_eq!(
          Some(opening.line()),
          region.lines().next(),
          "{text:?} {start}..{end}: {why}"
        );
        assert_eq!(
          opening.reaches_another_line(),
          region.is_multiline(),
          "{text:?} {start}..{end}: {why}"
        );
        if opening.reaches_another_line() {
          assert_eq!(
            walk.close(&opening),
            region.lines().last().expect("a region covers a line"),
            "{text:?} {start}..{end}: {why}"
          );
        }
      }
    }

    // Descending order too.
    for offset in (0..=text.len()).rev() {
      let span = Span::new(offset, text.len());
      let opening = walk.open(span);
      let region = unindexed.resolve(span);
      assert_eq!(
        opening.at(),
        region.start(),
        "{text:?} rev @ {offset}: {why}"
      );
      if opening.reaches_another_line() {
        assert_eq!(
          walk.close(&opening),
          region.lines().last().expect("a region covers a line"),
          "{text:?} rev close @ {offset}: {why}"
        );
      }
    }

    let walked: std::vec::Vec<crate::Line<'_>> = unindexed.lines().collect();
    for pair in walked.windows(2) {
      assert_eq!(
        indexed.line_after(pair[0]),
        Some(pair[1]),
        "{text:?}: {why}"
      );
    }
    assert_eq!(
      indexed.line_after(*walked.last().expect("a source has a line")),
      None,
      "{text:?}: after last: {why}"
    );
  }
}

#[test]
fn a_thousand_diagnostics_read_the_source_in_one_pass() {
  use std::fmt::Write as _;

  // 4,000 lines (~160 KB) with mixed line endings and multi-byte UTF-8.
  let mut text = std::string::String::new();
  let mut spans = std::vec::Vec::new();
  for line_no in 0..4_000usize {
    let start = text.len();
    let ending = match line_no % 3 {
      0 => "\n",
      1 => "\r\n",
      _ => "\r",
    };
    let _ = write!(text, "  field_{line_no:04}: Widget /* \u{e9} */{ending}");
    if line_no % 4 == 3 {
      // 1,000 spans spread across the entire source, including lines near the end.
      spans.push(Span::new(start + 2, start + 12));
    }
  }
  assert_eq!(spans.len(), 1_000);

  // Measure the indexed path: ONE pass to build the index, then 1,000 lookups and resolutions.
  let mut storage = std::vec![0u32; LineIndex::count(&text)];
  reset_scanned();
  let index = LineIndex::build(&text, &mut storage).expect("source fits in u32");
  let indexed = Source::with_index(&text, index);
  let mut indexed_results = std::vec::Vec::with_capacity(spans.len());
  for &span in &spans {
    let pos = indexed.position(span.start());
    let region = indexed.resolve(span);
    indexed_results.push((pos, region.span(), region.start(), region.end()));
  }
  let indexed_bytes = scanned_bytes();

  // The build pass scanned the whole source once (`>= text.len()`), and the 1,000 lookups touched
  // only the few bytes on each line rather than rescanning from the top (`< 2 * text.len()`).
  assert!(
    indexed_bytes >= text.len(),
    "counter did not observe the index build pass: {indexed_bytes} < {}",
    text.len()
  );
  assert!(
    indexed_bytes < text.len() * 2,
    "indexed path scanned {indexed_bytes} bytes for 1,000 diagnostics on a {}-byte source",
    text.len()
  );

  // Compare against the unindexed path on the exact same 1,000 spans: answers match, and unindexed
  // scans orders of magnitude more bytes (proving the counter discriminates).
  reset_scanned();
  let unindexed = Source::new(&text);
  for (&span, expected) in spans.iter().zip(&indexed_results) {
    let pos = unindexed.position(span.start());
    let region = unindexed.resolve(span);
    assert_eq!(
      (pos, region.span(), region.start(), region.end()),
      *expected
    );
  }
  let unindexed_bytes = scanned_bytes();
  assert!(
    unindexed_bytes > text.len() * 100,
    "unindexed baseline scanned only {unindexed_bytes} bytes on a {}-byte source",
    text.len()
  );

  // Render 1,000 full diagnostics through `Terminal` and `Html` using the same single-pass index.
  #[cfg(feature = "terminal")]
  {
    reset_scanned();
    let index = LineIndex::build(&text, &mut storage).expect("source fits in u32");
    let source = Source::with_index(&text, index);
    let inputs = [crate::Input::new(source).with_origin("schema.graphql")];
    let terminal = crate::terminal::Terminal::plain();
    let message = "undefined type";
    let mut out = std::string::String::new();
    for &span in &spans {
      out.clear();
      let diagnostic = crate::Diagnostic::new(
        "test::undefined",
        crate::Severity::Error,
        &message,
        crate::Location::new(0, span),
      )
      .with_primary_label("not found");
      terminal
        .render(&diagnostic, &inputs, &mut out)
        .expect("a String accepts everything");
      assert!(!out.is_empty());
    }
    let terminal_bytes = scanned_bytes();
    assert!(
      terminal_bytes >= text.len() && terminal_bytes < text.len() * 2,
      "1,000 terminal renders scanned {terminal_bytes} bytes on a {}-byte source",
      text.len()
    );
  }

  #[cfg(feature = "html")]
  {
    reset_scanned();
    let index = LineIndex::build(&text, &mut storage).expect("source fits in u32");
    let source = Source::with_index(&text, index);
    let inputs = [crate::Input::new(source).with_origin("schema.graphql")];
    let html = crate::html::Html::new();
    let message = "undefined type";
    let mut out = std::string::String::new();
    for &span in &spans {
      out.clear();
      let diagnostic = crate::Diagnostic::new(
        "test::undefined",
        crate::Severity::Error,
        &message,
        crate::Location::new(0, span),
      )
      .with_primary_label("not found");
      html
        .render(&diagnostic, &inputs, &mut out)
        .expect("a String accepts everything");
      assert!(!out.is_empty());
    }
    let html_bytes = scanned_bytes();
    assert!(
      html_bytes >= text.len() && html_bytes < text.len() * 2,
      "1,000 HTML renders scanned {html_bytes} bytes on a {}-byte source",
      text.len()
    );
  }
}

#[cfg(any(feature = "terminal", feature = "html"))]
#[test]
fn the_line_before_one_is_the_line_the_walk_would_have_reached() {
  for text in [
    "",
    "single",
    "\n",
    "\r\n",
    "\r",
    "\n\r",
    "one\ntwo\nthree\n",
    "one\r\ntwo\rthree\nfour",
    "α\n\r\n日本語\r🎨",
  ] {
    let unindexed = Source::new(text);
    let mut storage = std::vec![0u32; LineIndex::count(text)];
    let index = LineIndex::build(text, &mut storage).expect("short text fits in u32");
    let indexed = Source::with_index(text, index);

    let all: std::vec::Vec<_> = unindexed.lines().collect();
    assert_eq!(
      unindexed.line_before(all[0]),
      None,
      "{text:?}: before line 1"
    );
    assert_eq!(
      indexed.line_before(all[0]),
      None,
      "{text:?}: indexed before line 1"
    );

    for pair in all.windows(2) {
      let prev = pair[0];
      let next = pair[1];
      assert_eq!(
        unindexed.line_before(next),
        Some(prev),
        "{text:?}: unindexed line_before({})",
        next.number()
      );
      assert_eq!(
        indexed.line_before(next),
        Some(prev),
        "{text:?}: indexed line_before({})",
        next.number()
      );
      assert_eq!(
        unindexed.line_after(prev),
        Some(next),
        "{text:?}: round-trip line_after({})",
        prev.number()
      );
    }
  }
}

#[cfg(feature = "terminal")]
#[test]
fn indexed_walk_counts_ascending_columns_on_one_line_in_one_pass_and_matches_unindexed_in_any_order()
 {
  // 1. Ascending marks along one long indexed line must scan the line once (`<= line.len()`), not
  //    once per mark (`k * line.len()`).
  let mut long_line = std::string::String::new();
  for _ in 0..2_000 {
    long_line.push_str("abc\u{e9}\u{65e5}\u{1f3a8}");
  }
  let line_len = long_line.len();
  let mut storage = std::vec![0u32; LineIndex::count(&long_line)];
  let index = LineIndex::build(&long_line, &mut storage).expect("index builds");
  let indexed = Source::with_index(&long_line, index);
  let unindexed = Source::new(&long_line);

  let mut offsets = std::vec::Vec::new();
  for step in 1..=50usize {
    let raw = (line_len / 50) * step;
    let clamped = unindexed.clamped(Span::empty(raw)).start();
    offsets.push(clamped);
  }

  let expected: std::vec::Vec<_> = offsets
    .iter()
    .map(|&off| unindexed.resolve(Span::empty(off)).start())
    .collect();

  reset_scanned();
  let mut walk = super::Walk::new(indexed);
  for (&off, &exp) in offsets.iter().zip(&expected) {
    let got = walk.open(Span::empty(off)).at();
    assert_eq!(got, exp, "ascending indexed walk disagreed at offset {off}");
  }
  let ascending_scanned = scanned_bytes();
  assert!(
    ascending_scanned <= line_len,
    "ascending indexed walk scanned {ascending_scanned} bytes for 50 marks on a {line_len}-byte line"
  );

  // 2. Same line and multi-line inputs with LF, CRLF, CR, and multi-byte UTF-8: marks queried in
  //    ascending, descending, and interleaved orders must match unindexed `Source::resolve`.
  let mixed = "αβγδεζηθικ\r\n日本語🎨é\rone\ntwo\r\nthree";
  let mut mixed_storage = std::vec![0u32; LineIndex::count(mixed)];
  let mixed_idx = LineIndex::build(mixed, &mut mixed_storage).expect("index builds");
  let mixed_indexed = Source::with_index(mixed, mixed_idx);
  let mixed_unindexed = Source::new(mixed);
  let mut mixed_walk = super::Walk::new(mixed_indexed);

  let mut query_order: std::vec::Vec<usize> = (0..=mixed.len()).collect();
  // Interleave ascending, descending, duplicates, and cross-line jumps.
  let mut mixed_queries = std::vec::Vec::new();
  mixed_queries.extend_from_slice(&query_order);
  query_order.reverse();
  mixed_queries.extend_from_slice(&query_order);
  for i in 0..=mixed.len() {
    mixed_queries.push(i);
    mixed_queries.push(mixed.len() - i);
    mixed_queries.push(i);
  }
  for off in mixed_queries {
    let span = Span::new(off, (off + 4).min(mixed.len()));
    let opening = mixed_walk.open(span);
    let region = mixed_unindexed.resolve(span);
    assert_eq!(opening.at(), region.start(), "mixed order @ {off}");
    assert_eq!(
      Some(opening.line()),
      region.lines().next(),
      "mixed line @ {off}"
    );
  }
}
