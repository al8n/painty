# Changelog

## Unreleased

- **Breaking (`tokora` feature):** The `tokora` adapter requires `tokora` 0.14 (which requires
  Rust 1.100; `painty` itself remains on Rust 1.95), whose label phrases, primary label, and help
  line are borrowed from the diagnostic: `From<tokora::diagnostic::Label<'a>>` for `Label<'a>`
  replaces `From<tokora::diagnostic::Label>` for `Label<'static>`, and a phrase a diagnostic
  composed, such as "expected `HashSet<String>`", reaches the view like a literal one. Callers
  with the `tokora` feature enabled must implement `tokora` 0.14's `Diagnose`.
- Added an opt-in pre-built line index (`LineIndex`, `LineIndexError`, `LineIndexBuf` under
  `std` or `alloc`, and `Source::with_index`) so repeated diagnostic lookups and renders against
  the same source text scan once and binary-search line starts instead of rescanning from the top.
- Extended `Diagnostic` with ordered `Note`s (`NoteKind::{Note, Help}`), `Suggestion` / `Edit` /
  `Applicability`, nested `related` diagnostics (bounded to depth 8 and 1,024 drawn), a rule `url`
  (OSC 8 hyperlinks and optional `see` link line on `Terminal`, `<a>` anchors in HTML), and
  `unnecessary` / `deprecated` flags; replaced `with_help` / `help()` with `with_notes` /
  `notes()`; added `Role::{Note, Insertion, Deletion}` and `#[non_exhaustive]` on `PathSegment`
  and `LineBreak`.
- Added a fourth `notes` buffer parameter and `Adapted::notes_dropped` to `painty::tokora::adapt`.
- Updated SVG stylesheet emission to include CSS rules only for roles used in the rendered image,
  and captured messages across the entire drawn related-diagnostic tree in one pass.
- Updated `unicode-width` to `=0.2.3` and `unicode-segmentation` to `=1.14.0` together on
  Unicode 18.0.0, re-surveying the placement and divergence tables.

## 0.0.0 - 2026-10-30

First release of `painty`.

- Resolves diagnostic locations into source lines, columns, excerpts, and spans.
- Renders diagnostics in four terminal styles: `rustc`, `miette`, `ariadne`, and `codespan`.
- Renders diagnostics as HTML and terminal output as SVG.
- Sanitizes caller-supplied control characters before terminal output.
- Provides an optional adapter for `tokora` diagnostics.
