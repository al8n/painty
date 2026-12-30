//! Row windowing around marks and caller-configured context lines across renderers and styles.

#![cfg(feature = "terminal")]

use painty::{
  Diagnostic, Input, Label, LineIndex, Location, Severity, Source, Span, Theme,
  terminal::{LineCells, Terminal},
};

#[cfg(feature = "html")]
use painty::html::Html;

const TARGET: &str = "TARGET";

/// Extracts the drawn source text (after the frame's gutter/margin prefix) and marker offset in
/// cells for a single-line diagnostic rendered in `rustc` style.
fn rustc_source_and_caret(rendered: &str) -> (&str, &str) {
  let lines: Vec<&str> = rendered.lines().collect();
  let src_idx = lines
    .iter()
    .position(|line| line.starts_with("1 | "))
    .unwrap_or_else(|| panic!("no line 1 in rustc output:\n{rendered}"));
  let source = &lines[src_idx]["1 | ".len()..];
  let marker_line = lines
    .get(src_idx + 1)
    .unwrap_or_else(|| panic!("no marker line after line 1:\n{rendered}"));
  let marker = marker_line
    .strip_prefix("  | ")
    .unwrap_or_else(|| panic!("unexpected marker prefix {marker_line:?} in:\n{rendered}"));
  (source, marker)
}

/// Measures the exact cell width of already-expanded rendered text (no tabs remain).
fn displayed_cells(text: &str) -> u64 {
  let source = Source::new(text);
  let line = source.line(1).expect("single line");
  LineCells::new(line, 1).width()
}

/// Measures the 0-based cell offset of `needle` inside already-expanded `text`.
fn cell_offset_of(text: &str, needle: &str) -> u64 {
  let byte = text
    .find(needle)
    .unwrap_or_else(|| panic!("{needle:?} not found in {text:?}"));
  displayed_cells(&text[..byte])
}

/// Asserts that `caret_row` places `symbol` across the exact cells occupied by `needle` in
/// `source_row`.
fn assert_aligned(source_row: &str, marker_row: &str, needle: &str, symbol: char, context: &str) {
  let expected_start = cell_offset_of(source_row, needle);
  let expected_width = displayed_cells(needle);
  let first_byte = marker_row
    .find(symbol)
    .unwrap_or_else(|| panic!("{context}: missing {symbol:?} in {marker_row:?}"));
  let actual_start = displayed_cells(&marker_row[..first_byte]);
  let actual_width = u64::try_from(
    marker_row[first_byte..]
      .chars()
      .take_while(|c| *c == symbol)
      .count(),
  )
  .expect("width fits in u64");
  assert_eq!(
    (actual_start, actual_width),
    (expected_start, expected_width),
    "{context}: marker misaligned against {needle:?}\nsource: {source_row:?}\nmarker: {marker_row:?}"
  );
}

#[cfg(feature = "svg")]
/// Reconstructs the visible text of each `<text>` row in an SVG document and asserts every placed
/// `<tspan x="...">` sits on the 8-pixel cell grid.
fn svg_rows(svg: &str) -> Vec<String> {
  const CELL: usize = 8;
  let mut rows = Vec::new();
  let mut rest = svg;
  while let Some(open) = rest.find("<text ") {
    rest = &rest[open..];
    let body_start = rest.find('>').expect("closing > of <text>") + 1;
    let close = rest.find("</text>").expect("closing </text>");
    let body = &rest[body_start..close];
    let mut row = String::new();
    let mut cur = body;
    while let Some(ts) = cur.find("<tspan ") {
      cur = &cur[ts..];
      let tag_end = cur.find('>').expect("closing > of <tspan>");
      let tag = &cur[..tag_end];
      if let Some(x_pos) = tag.find("x=\"") {
        let digits: String = tag[x_pos + 3..]
          .chars()
          .take_while(char::is_ascii_digit)
          .collect();
        let x: usize = digits.parse().expect("numeric tspan x");
        assert_eq!(x % CELL, 0, "tspan x={x} is off the {CELL}-px grid");
      }
      let after = &cur[tag_end + 1..];
      let end_ts = after.find("</tspan>").expect("closing </tspan>");
      row.push_str(&after[..end_ts]);
      cur = &after[end_ts + "</tspan>".len()..];
    }
    rows.push(row);
    rest = &rest[close + "</text>".len()..];
  }
  rows
}

#[test]
fn width_defaults_and_clamping_match_the_contract() {
  assert_eq!(Terminal::<Theme>::default_width(), 140);

  let line = format!("{}\n", "a".repeat(200));
  let message = "long line";
  let diagnostic = Diagnostic::new(
    "test::width",
    Severity::Error,
    &message,
    Location::new(0, Span::new(0, 5)),
  )
  .with_primary_label("here");
  let inputs = [Input::new(Source::new(&line))];

  // Width 0 clamps to 1 cell (`…`).
  let mut clamped_low = String::new();
  Terminal::plain()
    .with_width(0)
    .render(&diagnostic, &inputs, &mut clamped_low)
    .expect("writable");
  let (src_low, _) = rustc_source_and_caret(&clamped_low);
  assert_eq!(src_low, "…");
  assert_eq!(displayed_cells(src_low), 1);

  // Width above `max_rendered_width()` clamps to `max_rendered_width()`.
  let wide = format!("{}\n", "b".repeat(5_000));
  let wide_inputs = [Input::new(Source::new(&wide))];
  let mut clamped_high = String::new();
  let mut exact_max = String::new();
  Terminal::plain()
    .with_width(u64::MAX)
    .render(&diagnostic, &wide_inputs, &mut clamped_high)
    .expect("writable");
  Terminal::plain()
    .with_width(Terminal::<Theme>::max_rendered_width())
    .render(&diagnostic, &wide_inputs, &mut exact_max)
    .expect("writable");
  assert_eq!(clamped_high, exact_max);

  // Exact fit at default width (140 cells) draws with no elision at all.
  let exact_140 = format!("{}\n", "x".repeat(140));
  let mut out_default = String::new();
  let mut out_max = String::new();
  Terminal::plain()
    .render(
      &diagnostic,
      &[Input::new(Source::new(&exact_140))],
      &mut out_default,
    )
    .expect("writable");
  Terminal::plain()
    .with_width(Terminal::<Theme>::max_rendered_width())
    .render(
      &diagnostic,
      &[Input::new(Source::new(&exact_140))],
      &mut out_max,
    )
    .expect("writable");
  assert_eq!(out_default, out_max);
  assert!(!out_default.contains('…'));

  // A configured width of 60 windows a far span around `TARGET` and aligns the caret to it.
  let far = format!("{}{TARGET}{}\n", "a".repeat(5_000), "b".repeat(5_000));
  let source = Source::new(&far);
  let mut rendered = String::new();
  let far_diag = Diagnostic::new(
    "test::width60",
    Severity::Error,
    &message,
    Location::new(0, Span::new(5_000, 5_000 + TARGET.len())),
  );
  Terminal::plain()
    .with_width(60)
    .render(&far_diag, &[Input::new(source)], &mut rendered)
    .expect("writable");
  let (src, mark) = rustc_source_and_caret(&rendered);
  assert!(displayed_cells(src) <= 60, "row exceeded 60 cells: {src:?}");
  assert!(src.starts_with('…') && src.ends_with('…'));
  assert_aligned(src, mark, TARGET, '^', "width 60 aligns mark to TARGET");
}

#[test]
fn mistakes_at_column_5001_and_1000000_are_visible_and_aligned_across_all_outputs() {
  for offset in [5_000usize, 999_999usize] {
    let mut text = String::with_capacity(offset + TARGET.len() + 256);
    for _ in 0..offset {
      text.push('a');
    }
    text.push_str(TARGET);
    for _ in 0..200 {
      text.push('z');
    }
    text.push('\n');

    let span = Span::new(offset, offset + TARGET.len());
    let message = "far column mistake";
    let diagnostic = Diagnostic::new(
      "test::far",
      Severity::Error,
      &message,
      Location::new(0, span),
    )
    .with_primary_label("here");
    let inputs = [Input::new(Source::new(&text)).with_origin("minified.js")];

    // All 4 terminal styles show `TARGET` inside the 140-cell window with leading & trailing `…`.
    for (name, terminal) in [
      ("rustc", Terminal::plain().like_rustc()),
      ("miette", Terminal::plain().like_miette()),
      ("ariadne", Terminal::plain().like_ariadne()),
      ("codespan", Terminal::plain().like_codespan()),
    ] {
      let mut out = String::new();
      terminal
        .render(&diagnostic, &inputs, &mut out)
        .expect("writable");
      assert!(
        out.contains(TARGET),
        "{name} at offset {offset} did not draw {TARGET:?}:\n{out}"
      );
      assert!(
        out.contains('…'),
        "{name} at offset {offset} missing elision mark:\n{out}"
      );
      if name == "rustc" {
        let (src, mark) = rustc_source_and_caret(&out);
        assert!(src.starts_with('…'), "expected leading `…`: {src:?}");
        assert!(src.ends_with('…'), "expected trailing `…`: {src:?}");
        assert!(
          displayed_cells(src) <= Terminal::<Theme>::default_width(),
          "row width {} exceeded default width",
          displayed_cells(src)
        );
        assert_aligned(src, mark, TARGET, '^', &format!("rustc offset {offset}"));
      } else {
        // Verify `TARGET` and the marker glyph sit at the same display column in every style.
        let lines: Vec<&str> = out.lines().collect();
        let src_idx = lines
          .iter()
          .position(|l| l.contains(TARGET))
          .unwrap_or_else(|| panic!("{name} offset {offset}: no row with {TARGET:?}:\n{out}"));
        let target_col = cell_offset_of(lines[src_idx], TARGET);
        let marker_row = lines
          .get(src_idx + 1)
          .unwrap_or_else(|| panic!("{name} offset {offset}: no marker row:\n{out}"));
        let marker_pos = marker_row
          .find(['^', '─', '┬', '━', '┳', '▲'])
          .unwrap_or_else(|| {
            panic!("{name} offset {offset}: no marker glyph in {marker_row:?}:\n{out}")
          });
        let marker_col = displayed_cells(&marker_row[..marker_pos]);
        assert_eq!(
          marker_col, target_col,
          "{name} offset {offset}: marker col {marker_col} != target col {target_col}\nsrc: {:?}\nmark: {marker_row:?}",
          lines[src_idx]
        );
      }
    }

    // SVG shows `TARGET` on the cell grid and stays bounded in width.
    #[cfg(feature = "svg")]
    {
      let mut svg = String::new();
      Terminal::plain()
        .render_svg(&diagnostic, &inputs, &mut svg)
        .expect("writable");
      let rows = svg_rows(&svg);
      let joined = rows.join("\n");
      assert!(
        joined.contains(TARGET),
        "svg at offset {offset} did not draw {TARGET:?}:\n{joined}"
      );
      assert!(
        joined.contains('…'),
        "svg at offset {offset} missing elision mark:\n{joined}"
      );
    }

    // HTML never cuts rows and shows `TARGET` wrapped in its primary span.
    #[cfg(feature = "html")]
    {
      let mut html = String::new();
      Html::new()
        .render(&diagnostic, &inputs, &mut html)
        .expect("writable");
      assert!(
        html.contains(&format!(
          r#"<span class="painty-covered painty-primary">{TARGET}</span>"#
        )),
        "html at offset {offset} did not mark {TARGET:?}"
      );
    }
  }
}

#[test]
fn two_marks_far_apart_and_two_marks_clustered_far_along_a_line() {
  let mut text = String::new();
  text.push_str(&"x".repeat(9));
  text.push_str("EARLY");
  text.push_str(&"m".repeat(5_000));
  text.push_str("LATE1");
  text.push_str(&"n".repeat(20));
  text.push_str("LATE2");
  text.push_str(&"z".repeat(300));
  text.push('\n');

  let early_start = text.find("EARLY").unwrap();
  let early = Span::new(early_start, early_start + 5);
  let late1_start = text.find("LATE1").unwrap();
  let late1 = Span::new(late1_start, late1_start + 5);
  let late2_start = text.find("LATE2").unwrap();
  let late2 = Span::new(late2_start, late2_start + 5);

  let inputs = [Input::new(Source::new(&text))];
  let message = "two marks";

  // 1. Primary at col 10 (`EARLY`), secondary far away at col 5015 (`LATE1`):
  //    window anchors at col 1 with no leading `…`, trailing `…` marks `LATE1`.
  let sec = [Label::new(Location::new(0, late1), "far")];
  let diag_early = Diagnostic::new("t", Severity::Error, &message, Location::new(0, early))
    .with_primary_label("near")
    .with_labels(&sec);
  let mut out = String::new();
  Terminal::plain()
    .render(&diag_early, &inputs, &mut out)
    .expect("writable");
  let lines: Vec<&str> = out.lines().collect();
  let idx = lines.iter().position(|l| l.starts_with("1 | ")).unwrap();
  let src = &lines[idx]["1 | ".len()..];
  let primary_mark = lines[idx + 1].strip_prefix("  | ").unwrap();
  let secondary_mark = lines[idx + 2].strip_prefix("  | ").unwrap();
  assert!(
    !src.starts_with('…'),
    "start fits so no leading `…`: {src:?}"
  );
  assert!(src.ends_with('…'), "expected trailing `…`: {src:?}");
  assert!(displayed_cells(src) <= 140);
  assert_aligned(src, primary_mark, "EARLY", '^', "primary early");
  assert_aligned(
    src,
    secondary_mark,
    "…",
    '-',
    "secondary far past right cut",
  );

  // 2. Primary far away (`LATE1`), secondary at col 10 (`EARLY`):
  //    window frames `LATE1` with leading `…`, and `EARLY` points at leading `…`.
  let sec_early = [Label::new(Location::new(0, early), "near")];
  let diag_late = Diagnostic::new("t", Severity::Error, &message, Location::new(0, late1))
    .with_primary_label("far")
    .with_labels(&sec_early);
  out.clear();
  Terminal::plain()
    .render(&diag_late, &inputs, &mut out)
    .expect("writable");
  let lines: Vec<&str> = out.lines().collect();
  let idx = lines.iter().position(|l| l.starts_with("1 | ")).unwrap();
  let src = &lines[idx]["1 | ".len()..];
  let primary_mark = lines[idx + 1].strip_prefix("  | ").unwrap();
  let secondary_mark = lines[idx + 2].strip_prefix("  | ").unwrap();
  assert!(src.starts_with('…') && src.ends_with('…'));
  assert!(displayed_cells(src) <= 140);
  assert_aligned(src, primary_mark, "LATE1", '^', "primary late");
  // Leading `…` is at cell 0.
  assert!(
    secondary_mark.starts_with("- "),
    "expected secondary `-` at leading `…`, got {secondary_mark:?}"
  );

  // 3. Two clustered marks far along the line (`LATE1` and `LATE2`): both share one window.
  let sec_late2 = [Label::new(Location::new(0, late2), "mate")];
  let diag_cluster = Diagnostic::new("t", Severity::Error, &message, Location::new(0, late1))
    .with_primary_label("first")
    .with_labels(&sec_late2);
  out.clear();
  Terminal::plain()
    .render(&diag_cluster, &inputs, &mut out)
    .expect("writable");
  let lines: Vec<&str> = out.lines().collect();
  let idx = lines.iter().position(|l| l.starts_with("1 | ")).unwrap();
  let src = &lines[idx]["1 | ".len()..];
  let primary_mark = lines[idx + 1].strip_prefix("  | ").unwrap();
  let secondary_mark = lines[idx + 2].strip_prefix("  | ").unwrap();
  assert!(src.contains("LATE1") && src.contains("LATE2"));
  assert!(displayed_cells(src) <= 140);
  assert_aligned(src, primary_mark, "LATE1", '^', "clustered late1");
  assert_aligned(src, secondary_mark, "LATE2", '-', "clustered late2");
}

#[test]
fn mark_wider_than_the_window_covers_through_trailing_ellipsis() {
  let token = format!("BEGIN{}END", "w".repeat(192));
  let message = "huge token";

  for (prefix, expect_left_elided) in [("", false), ("p".repeat(5_000).as_str(), true)] {
    let text = format!("{prefix}{token}tail\n");
    let start = prefix.len();
    let span = Span::new(start, start + token.len());
    let diagnostic = Diagnostic::new("t", Severity::Error, &message, Location::new(0, span));
    let mut out = String::new();
    Terminal::plain()
      .with_width(40)
      .render(&diagnostic, &[Input::new(Source::new(&text))], &mut out)
      .expect("writable");
    let (src, mark) = rustc_source_and_caret(&out);
    assert_eq!(src.starts_with('…'), expect_left_elided, "{src:?}");
    assert!(src.ends_with('…'), "expected trailing `…`: {src:?}");
    assert!(
      src.contains("BEGIN"),
      "expected mark start visible: {src:?}"
    );
    assert!(
      displayed_cells(src) <= 40,
      "width {} exceeded 40: {src:?}",
      displayed_cells(src)
    );
    let begin_col = cell_offset_of(src, "BEGIN");
    let end_col = displayed_cells(src);
    let first_caret = mark.find('^').expect("caret");
    let caret_start = displayed_cells(&mark[..first_caret]);
    let caret_len = u64::try_from(
      mark[first_caret..]
        .chars()
        .take_while(|c| *c == '^')
        .count(),
    )
    .expect("fits");
    assert_eq!(
      (caret_start, caret_start + caret_len),
      (begin_col, end_col),
      "over-wide mark should underline from BEGIN through trailing `…`\nsrc: {src:?}\nmark: {mark:?}"
    );
  }
}

#[test]
fn wide_characters_emoji_and_tabs_stay_aligned_and_within_width_at_both_cuts() {
  // Mixes 2-cell CJK, 2-cell ZWJ emoji, combining marks, and tabs on BOTH sides of `KEY` so
  // sweeping widths forces cuts right across wide clusters and tab stops on both edges.
  let prefix = "漢\t👩‍💻e\u{301}字\t中\t👩‍💻漢\t";
  let suffix = "\t漢👩‍💻\t字e\u{301}\t中👩‍💻\t漢";
  let text = format!("{prefix}KEY{suffix}\n");
  let start = prefix.len();
  let span = Span::new(start, start + 3);
  let message = "wide cut";
  let diagnostic = Diagnostic::new("t", Severity::Error, &message, Location::new(0, span));
  let inputs = [Input::new(Source::new(&text))];

  for tab_width in [4u64, 8u64] {
    for width in 1..=45u64 {
      let mut out = String::new();
      Terminal::plain()
        .with_tab_width(tab_width)
        .with_width(width)
        .render(&diagnostic, &inputs, &mut out)
        .expect("writable");
      let (src, mark) = rustc_source_and_caret(&out);
      let drawn_cells = displayed_cells(src);
      assert!(
        drawn_cells <= width,
        "tab={tab_width} width={width}: drew {drawn_cells} cells > {width}: {src:?}"
      );
      if width >= 5 {
        // `…` + `KEY` + `…` = 5 cells, so `KEY` must fit whole and stay aligned cell-for-cell.
        assert!(
          src.contains("KEY"),
          "tab={tab_width} width={width}: KEY missing from {src:?}"
        );
        assert_aligned(
          src,
          mark,
          "KEY",
          '^',
          &format!("tab={tab_width} width={width}"),
        );
      }
    }
  }

  // Verify near-end windowing (leading `…`, no trailing `…`) with tabs and wide chars at left cut.
  let end_text = format!("{}漢\t👩‍💻\tEND\n", "中\t".repeat(40));
  let end_pos = end_text.find("END").unwrap();
  let end_diag = Diagnostic::new(
    "t",
    Severity::Error,
    &message,
    Location::new(0, Span::new(end_pos, end_pos + 3)),
  );
  for width in 10..=30u64 {
    let mut out = String::new();
    Terminal::plain()
      .with_width(width)
      .render(&end_diag, &[Input::new(Source::new(&end_text))], &mut out)
      .expect("writable");
    let (src, mark) = rustc_source_and_caret(&out);
    assert!(
      src.starts_with('…'),
      "width={width}: expected leading `…`: {src:?}"
    );
    assert!(
      !src.ends_with('…'),
      "width={width}: end fits so no trailing `…`: {src:?}"
    );
    assert!(displayed_cells(src) <= width);
    assert_aligned(src, mark, "END", '^', &format!("end window width={width}"));
  }

  #[cfg(feature = "svg")]
  {
    let mut svg = String::new();
    Terminal::plain()
      .with_width(24)
      .render_svg(&diagnostic, &inputs, &mut svg)
      .expect("writable");
    let joined = svg_rows(&svg).join("\n");
    assert!(joined.contains("KEY"), "svg missing KEY:\n{joined}");
    assert!(joined.contains('…'), "svg missing ellipsis:\n{joined}");
  }
}

#[test]
fn context_lines_work_across_styles_html_svg_and_boundaries() {
  let text: String = (1..=15).map(|n| format!("line_{n:02}\n")).collect();
  let source = Source::new(&text);
  let line9 = source.line(9).unwrap().span();
  let message = "context";
  let diag = Diagnostic::new("t", Severity::Error, &message, Location::new(0, line9))
    .with_primary_label("here");
  let inputs = [Input::new(source).with_origin("ctx.txt")];

  // Anchor on line 9 with before=2, after=2 shows lines 7..=11 and widens gutter to 2 digits.
  for (name, terminal) in [
    ("rustc", Terminal::plain().like_rustc()),
    ("miette", Terminal::plain().like_miette()),
    ("ariadne", Terminal::plain().like_ariadne()),
    ("codespan", Terminal::plain().like_codespan()),
  ] {
    let mut out = String::new();
    terminal
      .with_context_lines(2, 2)
      .render(&diag, &inputs, &mut out)
      .expect("writable");
    for n in 7..=11 {
      assert!(
        out.contains(&format!("line_{n:02}")),
        "{name} missing line_{n:02}:\n{out}"
      );
    }
    assert!(!out.contains("line_06"), "{name} drew line_06:\n{out}");
    assert!(!out.contains("line_12"), "{name} drew line_12:\n{out}");
    if name == "rustc" {
      // Line 9 must be right-aligned to 2-digit gutter width because lines 10 and 11 are drawn.
      assert!(
        out.contains(" 9 | line_09"),
        "gutter did not widen for line 10/11:\n{out}"
      );
      assert!(out.contains("11 | line_11"), "missing line 11:\n{out}");
    }
  }

  #[cfg(feature = "svg")]
  {
    let mut svg = String::new();
    Terminal::plain()
      .with_context_lines(2, 2)
      .render_svg(&diag, &inputs, &mut svg)
      .expect("writable");
    let joined = svg_rows(&svg).join("\n");
    for n in 7..=11 {
      assert!(
        joined.contains(&format!("line_{n:02}")),
        "svg missing line_{n:02}:\n{joined}"
      );
    }
    assert!(!joined.contains("line_06") && !joined.contains("line_12"));
  }

  #[cfg(feature = "html")]
  {
    let mut html = String::new();
    Html::new()
      .with_context_lines(2, 2)
      .render(&diag, &inputs, &mut html)
      .expect("writable");
    for n in 7..=11 {
      assert!(
        html.contains(&format!("line_{n:02}")),
        "html missing line_{n:02}"
      );
    }
    assert!(!html.contains("line_06") && !html.contains("line_12"));
  }

  // Boundary clamping at line 1, EOF, and `u64::MAX`, with both unindexed and indexed sources.
  let mut storage = vec![0u32; LineIndex::count(&text)];
  let index = LineIndex::build(&text, &mut storage).expect("builds");
  for src in [source, Source::with_index(&text, index)] {
    let mut out = String::new();
    Terminal::plain()
      .with_context_lines(u64::MAX, u64::MAX)
      .render(&diag, &[Input::new(src)], &mut out)
      .expect("writable");
    for n in 1..=15 {
      assert!(out.contains(&format!("line_{n:02}")), "missing line_{n:02}");
    }
    assert!(!out.contains("..."), "whole file shown so no gap:\n{out}");
  }

  // 1-line gap collapse: anchors on line 3 and line 7 with (1, 1) -> after=4, before=6,
  // 1-line gap (line 5) collapses so lines 2..=8 are drawn whole with no `...`.
  let line3 = source.line(3).unwrap().span();
  let line7 = source.line(7).unwrap().span();
  let line8 = source.line(8).unwrap().span();
  let collapse_sec = [Label::new(Location::new(0, line7), "b")];
  let collapse_diag = Diagnostic::new("t", Severity::Error, &message, Location::new(0, line3))
    .with_primary_label("a")
    .with_labels(&collapse_sec);
  let mut collapsed = String::new();
  Terminal::plain()
    .with_context_lines(1, 1)
    .render(&collapse_diag, &inputs, &mut collapsed)
    .expect("writable");
  for n in 2..=8 {
    assert!(
      collapsed.contains(&format!("line_{n:02}")),
      "1-line gap should collapse, missing line_{n:02}:\n{collapsed}"
    );
  }
  assert!(!collapsed.contains("..."), "unexpected gap:\n{collapsed}");

  // Anchors on line 3 and line 8 with (1, 1) -> after=4, before=7, 2-line gap (5, 6) elides.
  let gap_sec = [Label::new(Location::new(0, line8), "b")];
  let gap_diag = Diagnostic::new("t", Severity::Error, &message, Location::new(0, line3))
    .with_primary_label("a")
    .with_labels(&gap_sec);
  let mut gapped = String::new();
  Terminal::plain()
    .with_context_lines(1, 1)
    .render(&gap_diag, &inputs, &mut gapped)
    .expect("writable");
  assert!(gapped.contains("line_04") && gapped.contains("line_07"));
  assert!(!gapped.contains("line_05") && !gapped.contains("line_06"));
  assert!(gapped.contains("..."), "expected gap row:\n{gapped}");

  // Multi-line bracket (lines 2..=14) with context (2, 1):
  // opening still keeps 3 lines after it (lines 3, 4, 5), gap elides 6..=11, closing shows 2
  // context lines before it (12, 13) with connector `|` carried across the gap, plus 1 after (15).
  let bracket = Span::new(
    source.line(2).unwrap().span().start(),
    source.line(14).unwrap().span().end(),
  );
  let bracket_diag = Diagnostic::new("t", Severity::Error, &message, Location::new(0, bracket))
    .with_primary_label("span");
  let mut bracket_out = String::new();
  Terminal::plain()
    .with_context_lines(2, 1)
    .render(&bracket_diag, &inputs, &mut bracket_out)
    .expect("writable");
  for expected in [1, 2, 3, 4, 5, 12, 13, 14, 15] {
    assert!(
      bracket_out.contains(&format!("line_{expected:02}")),
      "bracket missing line_{expected:02}:\n{bracket_out}"
    );
  }
  for hidden in [6, 7, 8, 9, 10, 11] {
    assert!(
      !bracket_out.contains(&format!("line_{hidden:02}")),
      "bracket unexpectedly showed line_{hidden:02}:\n{bracket_out}"
    );
  }
  assert!(
    bracket_out.contains("..."),
    "missing bracket gap:\n{bracket_out}"
  );
  assert!(
    bracket_out.contains("12 | | line_12") && bracket_out.contains("13 | | line_13"),
    "connector bar missing on context lines before closing line:\n{bracket_out}"
  );

  // A context line longer than `width` is elided cleanly within `width`.
  let long_ctx = format!("{}\nshort\n", "c".repeat(300));
  let short_start = long_ctx.find("short").unwrap();
  let ctx_diag = Diagnostic::new(
    "t",
    Severity::Error,
    &message,
    Location::new(0, Span::new(short_start, short_start + 5)),
  );
  let mut ctx_out = String::new();
  Terminal::plain()
    .with_width(50)
    .with_context_lines(1, 0)
    .render(
      &ctx_diag,
      &[Input::new(Source::new(&long_ctx))],
      &mut ctx_out,
    )
    .expect("writable");
  let ctx_row = ctx_out
    .lines()
    .find(|line| line.starts_with("1 | "))
    .expect("context line 1");
  let ctx_src = &ctx_row["1 | ".len()..];
  assert!(ctx_src.ends_with('…'));
  assert!(displayed_cells(ctx_src) <= 50);
}

#[test]
fn closing_line_of_250_columns_and_short_closing_example_show_the_closing_end() {
  // Exact minimal case: `"x\nabcdefghij"` with `0..11` at width 5 covers `"abcdefghi"` (0..9 on
  // line 2). The closing end is `'i'`, so the window shows `…ghij` (no trailing `…`) and points
  // at `'i'`.
  let short_text = "x\nabcdefghij";
  let short_diag = Diagnostic::new(
    "t",
    Severity::Error,
    &"spans two lines",
    Location::new(0, Span::new(0, 11)),
  )
  .with_primary_label("ends here");
  let mut short_out = String::new();
  Terminal::plain()
    .with_width(5)
    .render(
      &short_diag,
      &[Input::new(Source::new(short_text))],
      &mut short_out,
    )
    .expect("writable");
  let short_lines: Vec<&str> = short_out.lines().collect();
  let line2_idx = short_lines
    .iter()
    .position(|l| l.starts_with("2 | "))
    .unwrap_or_else(|| panic!("no line 2 in:\n{short_out}"));
  let line2_src = short_lines[line2_idx]
    .strip_prefix("2 | | ")
    .unwrap_or_else(|| panic!("unexpected line 2 format: {:?}", short_lines[line2_idx]));
  assert_eq!(line2_src, "…ghij", "full render:\n{short_out}");
  let close_row = short_lines[line2_idx + 1];
  let caret_byte = close_row
    .find('^')
    .unwrap_or_else(|| panic!("no closing `^` in {close_row:?}\n{short_out}"));
  let i_byte = short_lines[line2_idx]
    .find('i')
    .expect("`i` visible on line 2");
  assert_eq!(
    displayed_cells(&close_row[..caret_byte]),
    displayed_cells(&short_lines[line2_idx][..i_byte]),
    "closing `^` does not point at `i`:\n{short_out}"
  );

  // 3-line `{ ... }` span whose closing line is 250 columns wide with the closing `}` near column
  // 220 (well past widths 140, 60, and 5).
  let closing_line = format!("{}END}}{}", "p".repeat(216), "t".repeat(30));
  assert_eq!(closing_line.len(), 250);
  let text = format!("{{\n  middle\n{closing_line}\n");
  let close_brace = text.find('}').expect("closing brace");
  let line3_start = text.find("ppp").expect("line 3 start");
  let multi = Span::new(0, close_brace + 1);
  let start_mark = Span::new(line3_start, line3_start + 5);
  let message = "long closing line";
  let inputs = [Input::new(Source::new(&text))];

  for width in [140u64, 60, 5] {
    let diag = Diagnostic::new("t", Severity::Error, &message, Location::new(0, multi))
      .with_primary_label("closes here");
    for (name, terminal) in [
      ("rustc", Terminal::plain().like_rustc()),
      ("miette", Terminal::plain().like_miette()),
      ("ariadne", Terminal::plain().like_ariadne()),
      ("codespan", Terminal::plain().like_codespan()),
    ] {
      let mut out = String::new();
      terminal
        .with_width(width)
        .render(&diag, &inputs, &mut out)
        .expect("writable");
      let lines: Vec<&str> = out.lines().collect();
      let src_idx = lines
        .iter()
        .position(|l| l.contains("END}") || (width == 5 && l.contains('}')))
        .unwrap_or_else(|| panic!("{name} width={width}: closing `}}` not visible:\n{out}"));
      let src_row = lines[src_idx];
      let brace_col = cell_offset_of(src_row, "}");
      assert!(
        src_row.contains('…'),
        "{name} width={width}: expected elision on 250-col line:\n{out}"
      );
      if name == "rustc" {
        let content = src_row
          .strip_prefix("3 | | ")
          .unwrap_or_else(|| panic!("unexpected rustc row {src_row:?}\n{out}"));
        assert!(
          displayed_cells(content) <= width,
          "rustc width={width}: drew {} cells > {width}: {content:?}",
          displayed_cells(content)
        );
        let mark_row = lines[src_idx + 1];
        let caret_byte = mark_row
          .find('^')
          .unwrap_or_else(|| panic!("rustc width={width}: missing closing `^`:\n{out}"));
        assert_eq!(
          displayed_cells(&mark_row[..caret_byte]),
          brace_col,
          "rustc width={width}: closing `^` misaligned with `}}`:\n{out}"
        );
      } else if name == "codespan" {
        let mark_row = lines[src_idx + 1];
        let caret_byte = mark_row
          .find('^')
          .unwrap_or_else(|| panic!("codespan width={width}: missing closing `^`:\n{out}"));
        assert_eq!(
          displayed_cells(&mark_row[..caret_byte]),
          brace_col,
          "codespan width={width}: closing `^` misaligned with `}}`:\n{out}"
        );
      } else {
        // `miette` and `ariadne` mark multi-line closings in the margin and still show `}` on the
        // closing row (already verified above).
        assert!(
          out.contains("closes here"),
          "{name} width={width}: missing closing label:\n{out}"
        );
      }
    }

    // Same 250-column closing line with a second mark at the line's beginning:
    // (a) closing primary + secondary at line start -> closing `}` visible, secondary at leading `…`.
    let sec_start = [Label::new(Location::new(0, start_mark), "starts line")];
    let diag_close_primary =
      Diagnostic::new("t", Severity::Error, &message, Location::new(0, multi))
        .with_primary_label("closes here")
        .with_labels(&sec_start);
    for (name, terminal) in [
      ("rustc", Terminal::plain().like_rustc()),
      ("miette", Terminal::plain().like_miette()),
      ("ariadne", Terminal::plain().like_ariadne()),
      ("codespan", Terminal::plain().like_codespan()),
    ] {
      let mut out = String::new();
      terminal
        .with_width(width)
        .render(&diag_close_primary, &inputs, &mut out)
        .expect("writable");
      assert!(
        out.contains('}'),
        "{name} width={width} (closing primary + start secondary): missing `}}`:\n{out}"
      );
      if name == "rustc" {
        let lines: Vec<&str> = out.lines().collect();
        let src_idx = lines
          .iter()
          .position(|l| l.starts_with("3 | | "))
          .unwrap_or_else(|| panic!("no rustc line 3:\n{out}"));
        let content = &lines[src_idx]["3 | | ".len()..];
        assert!(
          content.starts_with('…'),
          "expected leading `…`: {content:?}"
        );
        assert!(displayed_cells(content) <= width);
        let brace_col = cell_offset_of(lines[src_idx], "}");
        let primary_row = lines[src_idx + 1];
        let caret_byte = primary_row.find('^').expect("closing `^`");
        assert_eq!(displayed_cells(&primary_row[..caret_byte]), brace_col);
        let sec_row = lines[src_idx + 2];
        let dash_byte = sec_row.find('-').expect("secondary `-`");
        let ellipsis_col = cell_offset_of(lines[src_idx], "…");
        assert_eq!(
          displayed_cells(&sec_row[..dash_byte]),
          ellipsis_col,
          "secondary at line start should mark leading `…`:\n{out}"
        );
      }
    }

    // (b) primary at line start + closing secondary -> line start fits, closing points at trailing `…`.
    let sec_close = [Label::new(Location::new(0, multi), "closes here")];
    let diag_start_primary =
      Diagnostic::new("t", Severity::Error, &message, Location::new(0, start_mark))
        .with_primary_label("starts line")
        .with_labels(&sec_close);
    let mut out = String::new();
    Terminal::plain()
      .with_width(width)
      .render(&diag_start_primary, &inputs, &mut out)
      .expect("writable");
    let lines: Vec<&str> = out.lines().collect();
    let src_idx = lines
      .iter()
      .position(|l| l.starts_with("3 | | "))
      .unwrap_or_else(|| panic!("no rustc line 3:\n{out}"));
    let content = &lines[src_idx]["3 | | ".len()..];
    assert!(
      !content.starts_with('…') && content.ends_with('…'),
      "width={width} (start primary + closing secondary): expected left-anchored row with trailing `…`, got {content:?}\n{out}"
    );
    assert!(displayed_cells(content) <= width);
  }
}

#[test]
fn adjacent_opening_and_closing_marks_on_one_line_stay_visible_together() {
  // Exact minimal case: width 6, `"x\n0123456789abcdef\ny"`, primary opens at `'8'` (10..20),
  // secondary closes at `'7'` (0..10). Focusing an opening mark on its first cluster rather than
  // its whole suffix to EOL centers both `'7'` and `'8'` together (`…6789…`), aligning `^` under
  // `'8'` and `-` under `'7'`.
  let text = "x\n0123456789abcdef\ny";
  let sec = [Label::new(Location::new(0, Span::new(0, 10)), "closes")];
  let diag = Diagnostic::new(
    "t",
    Severity::Error,
    &"adjacent ends",
    Location::new(0, Span::new(10, 20)),
  )
  .with_primary_label("opens")
  .with_labels(&sec);
  let mut out = String::new();
  Terminal::plain()
    .with_width(6)
    .render(&diag, &[Input::new(Source::new(text))], &mut out)
    .expect("writable");
  let lines: Vec<&str> = out.lines().collect();
  let line2_idx = lines
    .iter()
    .position(|l| l.starts_with("2 | "))
    .unwrap_or_else(|| panic!("no line 2 in:\n{out}"));
  let line2_row = lines[line2_idx];
  assert!(
    line2_row.ends_with("…6789…"),
    "expected `…6789…` framing both closing `7` and opening `8`, got {line2_row:?}\n{out}"
  );
  let open_row = lines[line2_idx + 1];
  let close_row = lines[line2_idx + 2];
  let open_col = displayed_cells(&open_row[..open_row.find('^').expect("opening `^`")]);
  let close_col = displayed_cells(&close_row[..close_row.find('-').expect("closing `-`")]);
  assert_eq!(
    open_col,
    cell_offset_of(line2_row, "8"),
    "opening `^` misaligned with `8`:\n{out}"
  );
  assert_eq!(
    close_col,
    cell_offset_of(line2_row, "7"),
    "closing `-` misaligned with `7`:\n{out}"
  );

  // Realistic `} else { ...` line with a long tail after `{`: primary opens at `{`, secondary
  // closes at `}`. Both `}` and `{` remain visible in the same window.
  let long_else = format!("{} }} else {{ {}\n", "a".repeat(200), "b".repeat(200));
  let src_text = format!("if cond {{\n{long_else}  done();\n}}\n");
  let close_pos = src_text.find("} else {").expect("closing brace");
  let open_pos = close_pos + "} else ".len();
  let close_span = Span::new(0, close_pos + 1);
  let open_span = Span::new(open_pos, src_text.len() - 1);
  let sec_close = [Label::new(Location::new(0, close_span), "first branch")];
  let else_diag = Diagnostic::new(
    "t",
    Severity::Error,
    &"branch mismatch",
    Location::new(0, open_span),
  )
  .with_primary_label("else branch")
  .with_labels(&sec_close);

  for width in [60u64, 24] {
    let mut else_out = String::new();
    Terminal::plain()
      .with_width(width)
      .render(
        &else_diag,
        &[Input::new(Source::new(&src_text))],
        &mut else_out,
      )
      .expect("writable");
    let else_lines: Vec<&str> = else_out.lines().collect();
    let row = else_lines
      .iter()
      .find(|l| l.starts_with("2 | "))
      .unwrap_or_else(|| panic!("width={width}: no line 2:\n{else_out}"));
    assert!(
      row.contains("} else {"),
      "width={width}: expected both `}}` and `{{` visible on line 2, got {row:?}\n{else_out}"
    );
  }
}

#[test]
fn zero_width_clusters_do_not_hide_marks_or_cost_an_ellipsis() {
  let message = "zero-width edge";

  // 1. `"abcdefg\u{200b}"`, width 5, primary `3..4` (`d`), secondary `6..7` (`g`):
  //    trailing `\u{200b}` takes 0 cells, so it must not cost a trailing `…` — draws `…defg\u{200b}`
  //    and aligns `^` under `d` and `-` under `g`.
  {
    let text = "abcdefg\u{200b}";
    let sec = [Label::new(Location::new(0, Span::new(6, 7)), "g")];
    let diag = Diagnostic::new(
      "t",
      Severity::Error,
      &message,
      Location::new(0, Span::new(3, 4)),
    )
    .with_primary_label("d")
    .with_labels(&sec);
    let mut out = String::new();
    Terminal::plain()
      .with_width(5)
      .render(&diag, &[Input::new(Source::new(text))], &mut out)
      .expect("writable");
    let lines: Vec<&str> = out.lines().collect();
    let idx = lines
      .iter()
      .position(|l| l.starts_with("1 | "))
      .expect("line 1");
    let src = &lines[idx]["1 | ".len()..];
    assert_eq!(src, "…defg\u{200b}", "full render:\n{out}");
    let p_mark = lines[idx + 1].strip_prefix("  | ").expect("primary row");
    let s_mark = lines[idx + 2].strip_prefix("  | ").expect("secondary row");
    assert_aligned(src, p_mark, "d", '^', "zw trailing primary d");
    assert_aligned(src, s_mark, "g", '-', "zw trailing secondary g");
  }

  // 2. `"   \u{200b}XY\nx"`, width 4, span `3..10`:
  //    opening starts on `\u{200b}` before `X`, so focus is `X`, row draws `… \u{200b}XY`, and
  //    both rustc and codespan draw the opening caret (do not suppress into `/`).
  {
    let text = "   \u{200b}XY\nx";
    let diag = Diagnostic::new(
      "t",
      Severity::Error,
      &message,
      Location::new(0, Span::new(3, 10)),
    )
    .with_primary_label("span");
    let inputs = [Input::new(Source::new(text))];
    for (name, terminal) in [
      ("rustc", Terminal::plain().like_rustc()),
      ("codespan", Terminal::plain().like_codespan()),
    ] {
      let mut out = String::new();
      terminal
        .with_width(4)
        .render(&diag, &inputs, &mut out)
        .expect("writable");
      let lines: Vec<&str> = out.lines().collect();
      let idx = lines
        .iter()
        .position(|l| l.contains("… \u{200b}XY"))
        .unwrap_or_else(|| panic!("{name}: expected row containing `… \\u{{200b}}XY`:\n{out}"));
      let open_row = lines[idx + 1];
      let caret_byte = open_row
        .find('^')
        .unwrap_or_else(|| panic!("{name}: opening caret was suppressed:\n{out}"));
      let x_col = cell_offset_of(lines[idx], "X");
      assert_eq!(
        displayed_cells(&open_row[..caret_byte]),
        x_col,
        "{name}: opening caret not aligned with `X`:\n{out}"
      );
    }
  }

  // 3. `"x\nabcd\u{200b}efg"`, width 4, span `0..9`:
  //    closing covers `abcd\u{200b}`, last cluster with a cell is `d`, so row draws `…d\u{200b}e…`
  //    and both rustc and codespan close on `d` (not on leading `…`).
  {
    let text = "x\nabcd\u{200b}efg";
    let diag = Diagnostic::new(
      "t",
      Severity::Error,
      &message,
      Location::new(0, Span::new(0, 9)),
    )
    .with_primary_label("closes");
    let inputs = [Input::new(Source::new(text))];
    for (name, terminal) in [
      ("rustc", Terminal::plain().like_rustc()),
      ("codespan", Terminal::plain().like_codespan()),
    ] {
      let mut out = String::new();
      terminal
        .with_width(4)
        .render(&diag, &inputs, &mut out)
        .expect("writable");
      let lines: Vec<&str> = out.lines().collect();
      let idx = lines
        .iter()
        .position(|l| l.contains("…d\u{200b}e…"))
        .unwrap_or_else(|| panic!("{name}: expected row containing `…d\\u{{200b}}e…`:\n{out}"));
      let close_row = lines[idx + 1];
      let caret_byte = close_row
        .find('^')
        .unwrap_or_else(|| panic!("{name}: missing closing caret:\n{out}"));
      let d_col = cell_offset_of(lines[idx], "d");
      assert_eq!(
        displayed_cells(&close_row[..caret_byte]),
        d_col,
        "{name}: closing caret not aligned with `d`:\n{out}"
      );
    }
  }

  // 4. Same three shapes at default width 140 on lines longer than 140 cells.
  {
    // (a) trailing `\u{200b}` on 200-cell line, primary 138 chars from end, secondary at last char.
    let text = format!("{}D{}G\u{200b}", "a".repeat(61), "b".repeat(137));
    let d_off = text.find('D').unwrap();
    let g_off = text.find('G').unwrap();
    let sec = [Label::new(
      Location::new(0, Span::new(g_off, g_off + 1)),
      "g",
    )];
    let diag = Diagnostic::new(
      "t",
      Severity::Error,
      &message,
      Location::new(0, Span::new(d_off, d_off + 1)),
    )
    .with_primary_label("d")
    .with_labels(&sec);
    let mut out = String::new();
    Terminal::plain()
      .render(&diag, &[Input::new(Source::new(&text))], &mut out)
      .expect("writable");
    let lines: Vec<&str> = out.lines().collect();
    let idx = lines
      .iter()
      .position(|l| l.starts_with("1 | "))
      .expect("line 1");
    let src = &lines[idx]["1 | ".len()..];
    assert!(
      src.starts_with('…') && src.ends_with("G\u{200b}"),
      "{src:?}"
    );
    assert!(
      !src.ends_with('…'),
      "trailing zw should not add `…`: {src:?}"
    );
    assert_eq!(displayed_cells(src), 140);
    assert_aligned(
      src,
      lines[idx + 1].strip_prefix("  | ").unwrap(),
      "D",
      '^',
      "140 D",
    );
    assert_aligned(
      src,
      lines[idx + 2].strip_prefix("  | ").unwrap(),
      "G",
      '-',
      "140 G",
    );

    // (b) opening on `\u{200b}` after 145 spaces on a long line, followed by `XY`: must draw opening
    // caret under `X` and not compact into `/`.
    let open_text = format!("{}\u{200b}XY\nx", " ".repeat(145));
    let open_diag = Diagnostic::new(
      "t",
      Severity::Error,
      &message,
      Location::new(0, Span::new(145, open_text.len())),
    )
    .with_primary_label("opens");
    let mut open_out = String::new();
    Terminal::plain()
      .render(
        &open_diag,
        &[Input::new(Source::new(&open_text))],
        &mut open_out,
      )
      .expect("writable");
    let open_lines: Vec<&str> = open_out.lines().collect();
    let oidx = open_lines
      .iter()
      .position(|l| l.contains("XY"))
      .expect("line 1 with XY");
    let o_caret = open_lines[oidx + 1]
      .find('^')
      .unwrap_or_else(|| panic!("width 140 opening caret suppressed:\n{open_out}"));
    assert_eq!(
      displayed_cells(&open_lines[oidx + 1][..o_caret]),
      cell_offset_of(open_lines[oidx], "X"),
      "width 140 opening caret misaligned:\n{open_out}"
    );

    // (c) closing on `D\u{200b}` past col 140 on a 250-cell line: closes on `D`, not `…`.
    let close_text = format!("x\n{}D\u{200b}{}", "p".repeat(180), "q".repeat(69));
    let d_pos = close_text.find('D').unwrap();
    let close_diag = Diagnostic::new(
      "t",
      Severity::Error,
      &message,
      Location::new(0, Span::new(0, d_pos + 1 + "\u{200b}".len())),
    )
    .with_primary_label("closes");
    let mut close_out = String::new();
    Terminal::plain()
      .render(
        &close_diag,
        &[Input::new(Source::new(&close_text))],
        &mut close_out,
      )
      .expect("writable");
    let close_lines: Vec<&str> = close_out.lines().collect();
    let cidx = close_lines
      .iter()
      .position(|l| l.contains("D\u{200b}"))
      .expect("line 2 with D");
    let c_caret = close_lines[cidx + 1]
      .find('^')
      .unwrap_or_else(|| panic!("width 140 closing caret missing:\n{close_out}"));
    assert_eq!(
      displayed_cells(&close_lines[cidx + 1][..c_caret]),
      cell_offset_of(close_lines[cidx], "D"),
      "width 140 closing caret misaligned:\n{close_out}"
    );
  }

  // 5. A mark on a `\u{200b}` alone (short line, leading on windowed line, and middle of long
  //    windowed line) still gets its caret.
  for (label, text, span, width) in [
    ("short line", "\u{200b}abc", Span::new(0, 3), 140u64),
    (
      "leading zw windowed",
      "\u{200b}abcdefghij",
      Span::new(0, 3),
      5u64,
    ),
    (
      "mid long line zw",
      &format!("{}\u{200b}{}", "a".repeat(200), "b".repeat(200)),
      Span::new(200, 203),
      20u64,
    ),
  ] {
    let diag = Diagnostic::new("t", Severity::Error, &message, Location::new(0, span))
      .with_primary_label("zw");
    let mut out = String::new();
    Terminal::plain()
      .with_width(width)
      .render(&diag, &[Input::new(Source::new(text))], &mut out)
      .expect("writable");
    let (src, mark) = rustc_source_and_caret(&out);
    assert!(
      displayed_cells(src) <= width,
      "{label}: width exceeded {width}: {src:?}"
    );
    assert!(
      mark.contains('^'),
      "{label}: mark on lone U+200B lost its caret:\n{out}"
    );
  }
}

#[test]
fn left_byte_cut_preserves_flag_pairing() {
  let message = "flag cut";

  // 1. 8,192 flags + `"abcd"` (65,540 bytes > 64 KiB cap): the left byte cut lands at byte 4,
  //    halfway through the first `"🇦🇺"`. Skipping that one regional indicator preserves the
  //    `"🇦🇺"` pairing across the window instead of shifting every flag to `"🇺🇦"`.
  {
    let text = format!("{}abcd", "🇦🇺".repeat(8192));
    let diag = Diagnostic::new(
      "t",
      Severity::Error,
      &message,
      Location::new(0, Span::new(32_776, 32_784)),
    )
    .with_primary_label("flag");
    let mut out = String::new();
    Terminal::plain()
      .with_width(4)
      .render(&diag, &[Input::new(Source::new(&text))], &mut out)
      .expect("writable");
    let (src, mark) = rustc_source_and_caret(&out);
    assert_eq!(src, "…🇦🇺…", "wrong flag pairing at left cut:\n{out}");
    assert!(displayed_cells(src) <= 4);
    assert_aligned(src, mark, "🇦🇺", '^', "8192 flags + abcd width 4");
  }

  // 2. 8,193 flags (65,544 bytes > 64 KiB cap) with distinct flags at even and odd indices, plus a
  //    variant with a 4-byte suffix so the left byte cut lands on both even and odd counts of
  //    preceding regional indicators.
  {
    let mut bare = String::with_capacity(8193 * 8);
    for idx in 0..8193 {
      match idx {
        4096 => bare.push_str("🇫🇷"),
        4097 => bare.push_str("🇩🇪"),
        4098 => bare.push_str("🇯🇵"),
        _ => bare.push_str("🇦🇺"),
      }
    }
    let with_tail = format!("{bare}abcd");

    let cases: [(&str, &str, Span, &str, u64); 6] = [
      // Even flag (4098) and odd flag (4097) on bare 8,193 flags (left cut on even RI count).
      (
        "bare 8193 even flag 4098 w=4",
        &bare,
        Span::new(4098 * 8, 4099 * 8),
        "🇯🇵",
        4,
      ),
      (
        "bare 8193 odd flag 4097 w=4",
        &bare,
        Span::new(4097 * 8, 4098 * 8),
        "🇩🇪",
        4,
      ),
      // Mark starting on the second regional indicator of even flag 4096 (left cut at byte 4, odd
      // preceding RI count).
      (
        "bare 8193 even flag 4096 odd-RI cut w=4",
        &bare,
        Span::new(4096 * 8 + 4, 4097 * 8),
        "🇫🇷",
        4,
      ),
      // 8,193 flags + `"abcd"`: odd flag 4097 hits even cut (byte 8); even flag 4098 hits odd cut
      // (byte 12).
      (
        "8193+abcd odd flag 4097 even cut w=4",
        &with_tail,
        Span::new(4097 * 8, 4098 * 8),
        "🇩🇪",
        4,
      ),
      (
        "8193+abcd even flag 4098 odd cut w=4",
        &with_tail,
        Span::new(4098 * 8, 4099 * 8),
        "🇯🇵",
        4,
      ),
      (
        "8193+abcd even flag 4098 odd cut w=140",
        &with_tail,
        Span::new(4098 * 8, 4099 * 8),
        "🇯🇵",
        140,
      ),
    ];

    for (label, text, span, expected_flag, width) in cases {
      let diag = Diagnostic::new("t", Severity::Error, &message, Location::new(0, span))
        .with_primary_label("flag");
      let mut out = String::new();
      Terminal::plain()
        .with_width(width)
        .render(&diag, &[Input::new(Source::new(text))], &mut out)
        .expect("writable");
      let (src, mark) = rustc_source_and_caret(&out);
      assert!(
        displayed_cells(src) <= width,
        "{label}: width exceeded {width}: {src:?}"
      );
      assert!(
        src.contains(expected_flag),
        "{label}: expected {expected_flag} intact in {src:?}\n{out}"
      );
      let body: Vec<char> = src.trim_matches('…').chars().collect();
      let (pairs, remainder) = body.as_chunks::<2>();
      assert!(
        remainder.is_empty(),
        "{label}: unpaired regional indicator in {src:?}\n{out}"
      );
      for pair in pairs {
        let flag: String = pair.iter().collect();
        assert!(
          matches!(flag.as_str(), "🇦🇺" | "🇫🇷" | "🇩🇪" | "🇯🇵"),
          "{label}: mis-paired flag cluster {flag:?} in {src:?}\n{out}"
        );
      }
      assert_aligned(src, mark, expected_flag, '^', label);
    }
  }
}

#[test]
fn margin_openings_require_plain_whitespace_prefix_and_visible_cluster_boundary() {
  let message = "margin opening";

  for (name, terminal, margin_open, sec_open) in [
    ("rustc", Terminal::plain().like_rustc(), '/', '-'),
    ("codespan", Terminal::plain().like_codespan(), '╭', '\''),
  ] {
    // 1. `"\u{0301}\u{0301}x\ny"`: `2..7` starts inside the leading zero-width cluster `0..4`,
    //    and `4..7` follows non-whitespace combining marks. Both keep explicit opening markers.
    {
      let text = "\u{0301}\u{0301}x\ny";
      let inputs = [Input::new(Source::new(text))];
      for (tag, span) in [("2..7", Span::new(2, 7)), ("4..7", Span::new(4, 7))] {
        let diag = Diagnostic::new("t", Severity::Error, &message, Location::new(0, span))
          .with_primary_label(tag);
        let mut out = String::new();
        terminal.render(&diag, &inputs, &mut out).expect("writable");
        let lines: Vec<&str> = out.lines().collect();
        let idx = lines
          .iter()
          .position(|l| l.contains("\u{0301}\u{0301}x"))
          .unwrap_or_else(|| panic!("{name} {tag}: missing line 1:\n{out}"));
        let prefix = &lines[idx][..lines[idx].find("\u{0301}\u{0301}x").unwrap()];
        assert!(
          !prefix.contains(margin_open),
          "{name} {tag}: must not compact into `{margin_open}`:\n{out}"
        );
        let open_row = lines[idx + 1];
        let caret_byte = open_row
          .find('^')
          .unwrap_or_else(|| panic!("{name} {tag}: missing opening caret:\n{out}"));
        assert_eq!(
          displayed_cells(&open_row[..caret_byte]),
          cell_offset_of(lines[idx], "x"),
          "{name} {tag}: opening caret misaligned:\n{out}"
        );
      }
    }

    // 2. `"\u{0605} x\ny"` with primary `5..6` and secondary either `0..6` or `3..6`:
    //    `0..6` begins at the line's first visible non-blank cluster `"\u{0605} "` (col 1) and
    //    compacts into the margin, while `3..6` follows non-whitespace `\u{0605}` and keeps its
    //    opening marker on `'x'` (col 2). The two outputs must differ.
    {
      let text = "\u{0605} x\ny";
      let inputs = [Input::new(Source::new(text))];

      let sec_first = [Label::new(Location::new(0, Span::new(0, 6)), "open")];
      let diag_first = Diagnostic::new(
        "t",
        Severity::Error,
        &message,
        Location::new(0, Span::new(5, 6)),
      )
      .with_primary_label("y")
      .with_labels(&sec_first);
      let mut out_first = String::new();
      terminal
        .render(&diag_first, &inputs, &mut out_first)
        .expect("writable");
      let lines_first: Vec<&str> = out_first.lines().collect();
      let idx_first = lines_first
        .iter()
        .position(|l| l.contains("\u{0605} x"))
        .unwrap_or_else(|| panic!("{name} 0..6: missing line 1:\n{out_first}"));
      let prefix_first =
        &lines_first[idx_first][..lines_first[idx_first].find("\u{0605} x").unwrap()];
      assert!(
        prefix_first.contains(margin_open),
        "{name} 0..6: expected compact `{margin_open}` in margin:\n{out_first}"
      );
      assert!(
        lines_first[idx_first + 1].contains('y'),
        "{name} 0..6: expected no opening marker row before line 2:\n{out_first}"
      );

      let sec_second = [Label::new(Location::new(0, Span::new(3, 6)), "open")];
      let diag_second = Diagnostic::new(
        "t",
        Severity::Error,
        &message,
        Location::new(0, Span::new(5, 6)),
      )
      .with_primary_label("y")
      .with_labels(&sec_second);
      let mut out_second = String::new();
      terminal
        .render(&diag_second, &inputs, &mut out_second)
        .expect("writable");
      let lines_second: Vec<&str> = out_second.lines().collect();
      let idx_second = lines_second
        .iter()
        .position(|l| l.contains("\u{0605} x"))
        .unwrap_or_else(|| panic!("{name} 3..6: missing line 1:\n{out_second}"));
      let prefix_second =
        &lines_second[idx_second][..lines_second[idx_second].find("\u{0605} x").unwrap()];
      assert!(
        !prefix_second.contains(margin_open),
        "{name} 3..6: must not compact into `{margin_open}`:\n{out_second}"
      );
      let open_row = lines_second[idx_second + 1];
      let mark_byte = open_row
        .find(sec_open)
        .unwrap_or_else(|| panic!("{name} 3..6: missing secondary opening marker:\n{out_second}"));
      assert_eq!(
        displayed_cells(&open_row[..mark_byte]),
        cell_offset_of(lines_second[idx_second], "x"),
        "{name} 3..6: opening marker misaligned with `x`:\n{out_second}"
      );
      assert_ne!(
        out_first, out_second,
        "{name}: distinct opening columns `0..6` and `3..6` must render differently"
      );
    }

    // 3. `" \u{0301}x\ny"`: `1..6` starts inside `" \u{0301}"` (col 1) and `3..6` follows
    //    non-whitespace `\u{0301}` (col 2). Neither compacts, both keep their opening markers at
    //    their respective columns, and standalone renders differ.
    {
      let text = " \u{0301}x\ny";
      let inputs = [Input::new(Source::new(text))];

      let sec = [Label::new(Location::new(0, Span::new(3, 6)), "second")];
      let combined = Diagnostic::new(
        "t",
        Severity::Error,
        &message,
        Location::new(0, Span::new(1, 6)),
      )
      .with_primary_label("first")
      .with_labels(&sec);
      let mut out = String::new();
      terminal
        .render(&combined, &inputs, &mut out)
        .expect("writable");
      let lines: Vec<&str> = out.lines().collect();
      let idx = lines
        .iter()
        .position(|l| l.contains(" \u{0301}x"))
        .unwrap_or_else(|| panic!("{name} combined: missing line 1:\n{out}"));
      let line1 = lines[idx];
      let prefix = &line1[..line1.find(" \u{0301}x").unwrap()];
      assert!(
        !prefix.contains(margin_open),
        "{name} combined: neither opening should compact into `{margin_open}`:\n{out}"
      );
      let open1 = lines[idx + 1];
      let c1 = open1
        .find('^')
        .unwrap_or_else(|| panic!("{name} combined: opening `1..6` missing caret:\n{out}"));
      assert_eq!(
        displayed_cells(&open1[..c1]),
        cell_offset_of(line1, " \u{0301}"),
        "{name} combined: `1..6` caret misaligned with col 1:\n{out}"
      );
      let open2 = lines[idx + 2];
      let c2 = open2
        .find(sec_open)
        .unwrap_or_else(|| panic!("{name} combined: opening `3..6` missing marker:\n{out}"));
      assert_eq!(
        displayed_cells(&open2[..c2]),
        cell_offset_of(line1, "x"),
        "{name} combined: `3..6` marker misaligned with `x`:\n{out}"
      );

      let mut out_1 = String::new();
      terminal
        .render(
          &Diagnostic::new(
            "t",
            Severity::Error,
            &message,
            Location::new(0, Span::new(1, 6)),
          )
          .with_primary_label("open"),
          &inputs,
          &mut out_1,
        )
        .expect("writable");
      let mut out_3 = String::new();
      terminal
        .render(
          &Diagnostic::new(
            "t",
            Severity::Error,
            &message,
            Location::new(0, Span::new(3, 6)),
          )
          .with_primary_label("open"),
          &inputs,
          &mut out_3,
        )
        .expect("writable");
      assert_ne!(
        out_1, out_3,
        "{name}: `1..6` and `3..6` on `\" \\u{{0301}}x\\ny\"` must render differently"
      );
    }

    // 4. `"   \u{200b}XY\nx"` at default width: `3..10` opens on zero-width `\u{200b}` and
    //    `6..10` follows non-whitespace `\u{200b}`. Both keep explicit opening markers at `X`.
    {
      let text = "   \u{200b}XY\nx";
      let inputs = [Input::new(Source::new(text))];
      for (tag, span) in [("3..10", Span::new(3, 10)), ("6..10", Span::new(6, 10))] {
        let diag = Diagnostic::new("t", Severity::Error, &message, Location::new(0, span))
          .with_primary_label(tag);
        let mut out = String::new();
        terminal.render(&diag, &inputs, &mut out).expect("writable");
        let lines: Vec<&str> = out.lines().collect();
        let idx = lines
          .iter()
          .position(|l| l.contains("   \u{200b}XY"))
          .unwrap_or_else(|| panic!("{name} zw {tag}: missing line 1:\n{out}"));
        let prefix = &lines[idx][..lines[idx].find("   \u{200b}XY").unwrap()];
        assert!(
          !prefix.contains(margin_open),
          "{name} zw {tag}: must not compact into `{margin_open}`:\n{out}"
        );
        let caret = lines[idx + 1]
          .find('^')
          .unwrap_or_else(|| panic!("{name} zw {tag}: missing opening caret:\n{out}"));
        assert_eq!(
          displayed_cells(&lines[idx + 1][..caret]),
          cell_offset_of(lines[idx], "X"),
          "{name} zw {tag}: opening caret misaligned with `X`:\n{out}"
        );
      }
    }

    // 5. `"a\u{0301}bc\ndef\n"`: `0..8` begins at the visible cluster start and compacts into the
    //    margin, while `1..8` begins inside `"a\u{0301}"` and keeps its opening marker at col 1.
    {
      let accent_text = "a\u{0301}bc\ndef\n";
      let accent_inputs = [Input::new(Source::new(accent_text))];

      let whole_cluster = Diagnostic::new(
        "t",
        Severity::Error,
        &message,
        Location::new(0, Span::new(0, 8)),
      )
      .with_primary_label("whole");
      let mut whole_out = String::new();
      terminal
        .render(&whole_cluster, &accent_inputs, &mut whole_out)
        .expect("writable");
      let whole_lines: Vec<&str> = whole_out.lines().collect();
      let w_idx = whole_lines
        .iter()
        .position(|l| l.contains("a\u{0301}bc"))
        .unwrap_or_else(|| panic!("{name} accent 0..8: missing line 1:\n{whole_out}"));
      let w_prefix = &whole_lines[w_idx][..whole_lines[w_idx].find("a\u{0301}bc").unwrap()];
      assert!(
        w_prefix.contains(margin_open),
        "{name} accent 0..8: expected compact `{margin_open}` in margin:\n{whole_out}"
      );
      assert!(
        whole_lines[w_idx + 1].contains("def"),
        "{name} accent 0..8: expected no opening marker row before line 2:\n{whole_out}"
      );

      let mid_cluster = Diagnostic::new(
        "t",
        Severity::Error,
        &message,
        Location::new(0, Span::new(1, 8)),
      )
      .with_primary_label("mid");
      let mut mid_out = String::new();
      terminal
        .render(&mid_cluster, &accent_inputs, &mut mid_out)
        .expect("writable");
      let mid_lines: Vec<&str> = mid_out.lines().collect();
      let m_idx = mid_lines
        .iter()
        .position(|l| l.contains("a\u{0301}bc"))
        .unwrap_or_else(|| panic!("{name} accent 1..8: missing line 1:\n{mid_out}"));
      let m_prefix = &mid_lines[m_idx][..mid_lines[m_idx].find("a\u{0301}bc").unwrap()];
      assert!(
        !m_prefix.contains(margin_open),
        "{name} accent 1..8: intra-cluster start must not compact into `{margin_open}`:\n{mid_out}"
      );
      let m_caret = mid_lines[m_idx + 1]
        .find('^')
        .unwrap_or_else(|| panic!("{name} accent 1..8: missing opening caret:\n{mid_out}"));
      assert_eq!(
        displayed_cells(&mid_lines[m_idx + 1][..m_caret]),
        cell_offset_of(mid_lines[m_idx], "a\u{0301}"),
        "{name} accent 1..8: opening caret misaligned with column 1:\n{mid_out}"
      );
      assert_ne!(
        whole_out, mid_out,
        "{name}: `0..8` and `1..8` on `\"a\\u{{0301}}bc\\ndef\\n\"` must render differently"
      );
    }
  }
}
