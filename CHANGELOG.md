# Changelog

## 0.1.0 - 2026-12-30

- **Breaking (`tokora` feature):** The `tokora` adapter requires `tokora` 0.14 (which requires
  Rust 1.100; `painty` itself remains on Rust 1.95), whose label phrases, primary label, and help
  line are borrowed from the diagnostic: `From<tokora::diagnostic::Label<'a>>` for `Label<'a>`
  replaces `From<tokora::diagnostic::Label>` for `Label<'static>`, and a phrase a diagnostic
  composed, such as "expected `HashSet<String>`", reaches the view like a literal one. Callers
  with the `tokora` feature enabled must implement `tokora` 0.14's `Diagnose`.
- Added an opt-in pre-built line index (`LineIndex`, `LineIndexError`, `LineIndexBuf` under
  `std`, and `Source::with_index`) so repeated diagnostic lookups and renders against the same
  source text scan once and binary-search line starts instead of rescanning from the top.
- Updated `unicode-width` to `=0.2.3` and `unicode-segmentation` to `=1.14.0` together on
  Unicode 18.0.0, re-surveying the placement and divergence tables.

## 0.0.0 - 2026-10-30

First release of `painty`.

- Resolves diagnostic locations into source lines, columns, excerpts, and spans.
- Renders diagnostics in four terminal styles: `rustc`, `miette`, `ariadne`, and `codespan`.
- Renders diagnostics as HTML and terminal output as SVG.
- Sanitizes caller-supplied control characters before terminal output.
- Provides an optional adapter for `tokora` diagnostics.
