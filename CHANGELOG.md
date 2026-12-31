# Changelog

## 0.1.0 - 2026-12-31

- **Breaking (`tokora` feature):** The `tokora` adapter requires `tokora` 0.14 (which requires
  Rust 1.100; `painty` itself remains on Rust 1.95), whose label phrases, primary label, and help
  line are borrowed from the diagnostic: `From<tokora::diagnostic::Label<'a>>` for `Label<'a>`
  replaces `From<tokora::diagnostic::Label>` for `Label<'static>`, and `painty::tokora::adapt`
  takes a fourth `notes` buffer and reports `Adapted::notes_dropped`.
- **Breaking (`Diagnostic` and model enums):** Replaced `Diagnostic::with_help` / `help()` with
  ordered `Diagnostic::with_notes` / `notes()` (`Note`, `NoteKind::{Note, Help}`); marked
  `PathSegment` and `LineBreak` `#[non_exhaustive]`.
- Added an opt-in pre-built line index (`LineIndex`, `LineIndexError`, `LineIndexBuf` under
  `alloc` or `std`, and `Source::with_index`) so repeated lookups and renders against the same
  source scan once and binary-search line starts instead of rescanning from the top.
- Added configurable long-line windowing (`Terminal::with_width`, default 140 cells, with `…`
  elision markers) and surrounding source context (`with_context_lines` on `Terminal` and `Html`).
- Split `alloc` from `std` so `terminal` and `svg` compile on bare-metal `no_std` targets with an
  allocator; added reusable `Scratch` buffers (`Terminal::render_with`, `render_svg_with`) using
  fallible `try_reserve` allocations, `Display` wrappers (`Terminal::display`, `Html::display`),
  and `std::io::Write` adapters (`render_io`, `render_io_with`, `render_svg_io`,
  `render_svg_io_with`, `Html::render_io`).
- Added structured `Suggestion` / `Edit` / `Applicability` rendering across all four terminal
  styles and HTML (capped at `Suggestion::max_edits()` = 1,024 edits), bounded nested `related`
  diagnostics (`Diagnostic::max_related_depth()` = 8, `Diagnostic::max_related()` = 1,024,
  configurable via `with_related_depth`), rule `url` links (OSC 8 hyperlinks and optional `see`
  link line on `Terminal`, `<a>` anchors in HTML, restricted to `http://` and `https://`),
  `unnecessary` / `deprecated` flags, and `Role::{Note, Insertion, Deletion}`.
- Added pull-based source syntax highlighting (`Syntax`, `SyntaxRun`, `Highlight`, `Theme`,
  `Role::Syntax`, `Input::with_highlight`) across terminal, HTML, and SVG outputs, with per-role
  SVG stylesheet emission.
- Added three dependency-free, `no_std`-compatible machine-format writers behind independent
  features: `github` (`Github` workflow commands), `lsp` (`Lsp` and `PositionEncoding` for LSP
  diagnostics and code actions), and `sarif` (`Sarif`, `Rule`, and `Log` for SARIF 2.1.0 logs).
- Added a standalone comparison benchmark suite in `bench/` comparing `painty` against
  `annotate-snippets`, `ariadne`, `codespan-reporting`, and `miette`.
- Updated `unicode-width` to `=0.2.3` and `unicode-segmentation` to `=1.14.0` together on
  Unicode 18.0.0, re-surveying the placement and divergence tables.

## 0.0.0 - 2026-10-30

First release of `painty`.

- Resolves diagnostic locations into source lines, columns, excerpts, and spans.
- Renders diagnostics in four terminal styles: `rustc`, `miette`, `ariadne`, and `codespan`.
- Renders diagnostics as HTML and terminal output as SVG.
- Sanitizes caller-supplied control characters before terminal output.
- Provides an optional adapter for `tokora` diagnostics.
