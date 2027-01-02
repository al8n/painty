//! Snapshot and structural comparison tests for ten reports across five terminal renderers.

use std::{
  collections::BTreeSet,
  env, fs,
  path::{Path, PathBuf},
};

use painty::{Source, terminal::LineCells};
use painty_rivals::{RendererId, ReportSpec, render, render_snapshot, reports};

fn snapshots_dir() -> PathBuf {
  Path::new(env!("CARGO_MANIFEST_DIR")).join("snapshots")
}

fn report_by_id(id: &str) -> ReportSpec {
  reports()
    .into_iter()
    .find(|report| report.id == id)
    .unwrap_or_else(|| panic!("unknown report id {id:?}"))
}

fn assert_snapshot(id: &str) {
  let report = report_by_id(id);
  let actual = render_snapshot(&report);
  let path = snapshots_dir().join(format!("{id}.snap"));

  if env::var_os("UPDATE_SNAPSHOTS").is_some() {
    fs::create_dir_all(snapshots_dir()).expect("create snapshots directory");
    fs::write(&path, &actual).expect("write snapshot file");
    return;
  }

  let expected = fs::read_to_string(&path).unwrap_or_else(|err| {
    panic!(
      "missing snapshot {} ({err}); run with UPDATE_SNAPSHOTS=1 to generate",
      path.display()
    )
  });

  assert_eq!(
    actual,
    expected,
    "snapshot mismatch for {} ({})",
    report.id,
    path.display()
  );
}

fn displayed_cells(text: &str) -> u64 {
  let source = Source::new(text);
  let line = source.line(1).expect("single line");
  LineCells::new(line, 1).width()
}

fn cell_offset_of(text: &str, needle: &str) -> u64 {
  let byte = text
    .find(needle)
    .unwrap_or_else(|| panic!("{needle:?} not found in {text:?}"));
  displayed_cells(&text[..byte])
}

/// Checks that `marker_row` places `symbol` across the exact displayed cells of `needle` inside
/// `source_row`.
fn assert_marker_aligned(
  source_row: &str,
  marker_row: &str,
  needle: &str,
  symbol: char,
  context: &str,
) {
  let expected_start = cell_offset_of(source_row, needle);
  let expected_width = displayed_cells(needle);
  let first_byte = marker_row
    .find(symbol)
    .unwrap_or_else(|| panic!("{context}: missing {symbol:?} in {marker_row:?}"));
  let actual_start = displayed_cells(&marker_row[..first_byte]);
  let actual_width = u64::try_from(
    marker_row[first_byte..]
      .chars()
      .take_while(|ch| *ch == symbol)
      .count(),
  )
  .expect("marker width fits in u64");
  assert_eq!(
    (actual_start, actual_width),
    (expected_start, expected_width),
    "{context}: marker misaligned against {needle:?}\nsource: {source_row:?}\nmarker: {marker_row:?}"
  );
}

/// Extracts `(source_text, marker_rows)` for line `line_num` in `painty`'s plain rustc-style
/// output.
fn painty_line_and_markers(rendered: &str, line_num: usize) -> (String, Vec<String>) {
  let prefix = format!("{line_num} | ");
  let lines: Vec<&str> = rendered.lines().collect();
  let idx = lines
    .iter()
    .position(|line| line.starts_with(&prefix))
    .unwrap_or_else(|| panic!("line {line_num} not found in:\n{rendered}"));
  let source = lines[idx][prefix.len()..].to_owned();
  let gutter_len = prefix.len();
  let mut markers = Vec::new();
  for &line in &lines[idx + 1..] {
    if line.len() < gutter_len {
      break;
    }
    let (gutter, rest) = line.split_at(gutter_len);
    if !gutter.trim_end().ends_with('|') {
      break;
    }
    if rest.trim().is_empty() {
      break;
    }
    markers.push(rest.to_owned());
  }
  (source, markers)
}

#[test]
fn report_set_has_ten_valid_entries() {
  let all = reports();
  assert_eq!(all.len(), 10);

  let mut ids = BTreeSet::new();
  let mut codes = BTreeSet::new();
  for report in &all {
    assert!(ids.insert(report.id), "duplicate report id {}", report.id);
    assert!(codes.insert(report.code), "duplicate code {}", report.code);
    assert!(report.primary.start <= report.primary.end);
    assert!(report.primary.end <= report.source.len());
    assert!(report.source.is_char_boundary(report.primary.start));
    assert!(report.source.is_char_boundary(report.primary.end));
    for (span, _) in &report.secondary {
      assert!(span.start <= span.end);
      assert!(span.end <= report.source.len());
      assert!(report.source.is_char_boundary(span.start));
      assert!(report.source.is_char_boundary(span.end));
    }
    if let Some(suggestion) = &report.suggestion {
      assert!(suggestion.span.start <= suggestion.span.end);
      assert!(suggestion.span.end <= report.source.len());
      assert!(report.source.is_char_boundary(suggestion.span.start));
      assert!(report.source.is_char_boundary(suggestion.span.end));
    }
  }
}

#[test]
fn no_renderer_emits_ansi_escapes() {
  for report in reports() {
    for renderer in RendererId::ALL {
      let out = render(&report, renderer);
      assert!(
        !out.contains('\x1b'),
        "{} emitted ANSI escape in {}:\n{out:?}",
        renderer.name(),
        report.id
      );
    }
  }
}

#[test]
fn snapshot_directory_matches_report_set() {
  let expected: BTreeSet<String> = reports()
    .into_iter()
    .map(|report| format!("{}.snap", report.id))
    .collect();
  let actual: BTreeSet<String> = fs::read_dir(snapshots_dir())
    .expect("read snapshots directory")
    .map(|entry| {
      entry
        .expect("read snapshot dir entry")
        .file_name()
        .into_string()
        .expect("UTF-8 snapshot filename")
    })
    .collect();
  assert_eq!(actual, expected);
}

#[test]
fn painty_marks_align_to_displayed_cells() {
  // Report 01: one place.
  let out = render(&report_by_id("01_one_place"), RendererId::Painty);
  let (src, markers) = painty_line_and_markers(&out, 2);
  assert_marker_aligned(&src, &markers[0], "\"three\"", '^', "01_one_place");

  // Report 02: several in one line.
  let out = render(&report_by_id("02_several_in_one_line"), RendererId::Painty);
  let (src, markers) = painty_line_and_markers(&out, 1);
  assert_marker_aligned(&src, &markers[0], "scale", '^', "02 primary");
  assert_marker_aligned(&src, &markers[1], "count", '-', "02 secondary 1");
  assert_marker_aligned(&src, &markers[2], "limit", '-', "02 secondary 2");

  // Report 03: several lines (inner single-line labels and closing caret).
  let out = render(&report_by_id("03_several_lines"), RendererId::Painty);
  let (src3, markers3) = painty_line_and_markers(&out, 3);
  assert_marker_aligned(&src3, &markers3[0], "fetch(primary)", '-', "03 branch 1");
  let (src5, markers5) = painty_line_and_markers(&out, 5);
  assert_marker_aligned(&src5, &markers5[0], "fetch(backup)", '-', "03 branch 2");
  let (src6, markers6) = painty_line_and_markers(&out, 6);
  assert_marker_aligned(&src6, &markers6[0], "}", '^', "03 multi-line close");

  // Report 04: overlapping spans (same-line overlap and closing multi-line caret).
  let out = render(&report_by_id("04_overlapping"), RendererId::Painty);
  let (src1, markers1) = painty_line_and_markers(&out, 1);
  assert_marker_aligned(&src1, &markers1[0], "alpha + beta", '-', "04 left overlap");
  assert_marker_aligned(&src1, &markers1[1], "beta + gamma", '-', "04 right overlap");
  let (src4, markers4) = painty_line_and_markers(&out, 4);
  assert_marker_aligned(&src4, &markers4[0], ")", '^', "04 multi-line close");

  // Report 05: CJK ideographs, combining accent, and ZWJ emoji.
  let out = render(&report_by_id("05_wide_characters"), RendererId::Painty);
  let (src1, markers1) = painty_line_and_markers(&out, 1);
  assert_marker_aligned(
    &src1,
    &markers1[0],
    "\u{65e5}\u{672c}\u{8a9e}",
    '-',
    "05 CJK",
  );
  assert_marker_aligned(&src1, &markers1[1], "\"ok\"", '-', "05 after CJK");
  let (src2, markers2) = painty_line_and_markers(&out, 2);
  assert_marker_aligned(&src2, &markers2[0], "42", '-', "05 after combining");
  let (src3, markers3) = painty_line_and_markers(&out, 3);
  assert_marker_aligned(&src3, &markers3[0], "7", '^', "05 after ZWJ emoji");

  // Report 06: tab stops (leading tab + mid-line tab to multiple of 4).
  let out = render(&report_by_id("06_tabs"), RendererId::Painty);
  let (src1, markers1) = painty_line_and_markers(&out, 1);
  assert_eq!(src1, "    let a   = value;");
  assert_marker_aligned(&src1, &markers1[0], "value", '-', "06 3-space tab stop");
  let (src2, markers2) = painty_line_and_markers(&out, 2);
  assert_eq!(src2, "    key = other;");
  assert_marker_aligned(&src2, &markers2[0], "other", '^', "06 1-space tab stop");

  // Report 07: empty file marks column 0 on line 1.
  let out = render(&report_by_id("07_empty_file"), RendererId::Painty);
  let (src1, markers1) = painty_line_and_markers(&out, 1);
  assert!(src1.is_empty());
  assert!(
    markers1[0].starts_with('^'),
    "07 empty file caret should start at column 0: {:?}",
    markers1[0]
  );

  // Report 08: windowed long line keeps the source excerpt within `TERMINAL_WIDTH` (80) cells and
  // aligns the caret to `oops`.
  let out = render(&report_by_id("08_very_long_line"), RendererId::Painty);
  let (src, markers) = painty_line_and_markers(&out, 1);
  assert!(
    displayed_cells(&src) <= 80,
    "08_very_long_line excerpt exceeded 80 cells ({}): {src:?}",
    displayed_cells(&src)
  );
  assert!(
    src.starts_with('…') && src.ends_with('…'),
    "expected both sides of long line to be windowed: {src:?}"
  );
  assert_marker_aligned(&src, &markers[0], "oops", '^', "08 long line window");

  // Report 09: notes and help.
  let out = render(&report_by_id("09_notes_and_help"), RendererId::Painty);
  let (src, markers) = painty_line_and_markers(&out, 2);
  assert_marker_aligned(&src, &markers[0], "a / b", '^', "09 notes and help");

  // Report 10: suggestion primary underline.
  let out = render(&report_by_id("10_suggestion"), RendererId::Painty);
  let (src, markers) = painty_line_and_markers(&out, 2);
  assert_marker_aligned(&src, &markers[0], "owner", '^', "10 suggestion");
}

#[test]
fn snapshot_01_one_place() {
  assert_snapshot("01_one_place");
}

#[test]
fn snapshot_02_several_in_one_line() {
  assert_snapshot("02_several_in_one_line");
}

#[test]
fn snapshot_03_several_lines() {
  assert_snapshot("03_several_lines");
}

#[test]
fn snapshot_04_overlapping() {
  assert_snapshot("04_overlapping");
}

#[test]
fn snapshot_05_wide_characters() {
  assert_snapshot("05_wide_characters");
}

#[test]
fn snapshot_06_tabs() {
  assert_snapshot("06_tabs");
}

#[test]
fn snapshot_07_empty_file() {
  assert_snapshot("07_empty_file");
}

#[test]
fn snapshot_08_very_long_line() {
  assert_snapshot("08_very_long_line");
}

#[test]
fn snapshot_09_notes_and_help() {
  assert_snapshot("09_notes_and_help");
}

#[test]
fn snapshot_10_suggestion() {
  assert_snapshot("10_suggestion");
}
