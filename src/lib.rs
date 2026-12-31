// The examples of the README need these features, and a gate in each of them would show on GitHub.
#![cfg_attr(
  all(
    feature = "std",
    feature = "terminal",
    feature = "html",
    feature = "github",
    feature = "lsp",
    feature = "sarif",
    feature = "tokora"
  ),
  doc = include_str!("../README.md")
)]
#![cfg_attr(
  not(all(
    feature = "std",
    feature = "terminal",
    feature = "html",
    feature = "github",
    feature = "lsp",
    feature = "sarif",
    feature = "tokora"
  )),
  doc = "Draws a diagnostic with the source text that it is about. The README says how."
)]
#![cfg_attr(not(feature = "std"), no_std)]
#![cfg_attr(docsrs, feature(doc_cfg))]
#![cfg_attr(docsrs, allow(unused_attributes))]
#![deny(missing_docs)]

#[cfg(all(not(feature = "std"), not(test), feature = "alloc"))]
extern crate alloc as std;

#[cfg(any(feature = "std", test))]
extern crate std;

mod diagnostic;
mod source;
mod style;

// Every renderer that reads source text takes the caller's inputs the same way, so the type that
// carries one sits below all of them rather than inside the first. The same goes for deciding which
// lines are left out: two copies of that rule produced a diagnostic whose two renderings disagreed
// about which source a reader was shown. And for escaping, once there was a second markup output —
// the SVG surface is XML, which wants the same five characters HTML does.
#[cfg(any(feature = "terminal", feature = "github"))]
mod control;
#[cfg(any(feature = "terminal", feature = "html"))]
mod elide;
#[cfg(any(feature = "html", feature = "svg"))]
mod escape;
#[cfg(any(
  feature = "terminal",
  feature = "html",
  feature = "github",
  feature = "lsp",
  feature = "sarif"
))]
mod highlight;
#[cfg(any(
  feature = "terminal",
  feature = "html",
  feature = "github",
  feature = "lsp",
  feature = "sarif"
))]
mod input;
#[cfg(all(
  feature = "std",
  any(
    feature = "terminal",
    feature = "html",
    feature = "github",
    feature = "lsp",
    feature = "sarif"
  )
))]
mod io;
#[cfg(any(feature = "lsp", feature = "sarif"))]
mod json;
#[cfg(any(feature = "terminal", feature = "html", feature = "lsp"))]
mod link;
#[cfg(any(
  feature = "terminal",
  feature = "html",
  feature = "github",
  feature = "lsp",
  feature = "sarif"
))]
mod related;
#[cfg(any(
  feature = "terminal",
  feature = "html",
  feature = "lsp",
  feature = "sarif"
))]
mod suggest;

#[cfg(feature = "github")]
#[cfg_attr(docsrs, doc(cfg(feature = "github")))]
pub mod github;

#[cfg(feature = "html")]
#[cfg_attr(docsrs, doc(cfg(feature = "html")))]
pub mod html;

#[cfg(feature = "lsp")]
#[cfg_attr(docsrs, doc(cfg(feature = "lsp")))]
pub mod lsp;

#[cfg(feature = "sarif")]
#[cfg_attr(docsrs, doc(cfg(feature = "sarif")))]
pub mod sarif;

#[cfg(feature = "terminal")]
#[cfg_attr(docsrs, doc(cfg(feature = "terminal")))]
pub mod terminal;

#[cfg(feature = "tokora")]
#[cfg_attr(docsrs, doc(cfg(feature = "tokora")))]
pub mod tokora;

pub use diagnostic::{
  Applicability, Diagnostic, Edit, Label, Location, Note, NoteKind, PathSegment, Severity, Span,
  Suggestion,
};
#[cfg(any(
  feature = "terminal",
  feature = "html",
  feature = "github",
  feature = "lsp",
  feature = "sarif"
))]
#[cfg_attr(
  docsrs,
  doc(cfg(any(
    feature = "terminal",
    feature = "html",
    feature = "github",
    feature = "lsp",
    feature = "sarif"
  )))
)]
pub use highlight::{Highlight, SyntaxRun};
#[cfg(any(
  feature = "terminal",
  feature = "html",
  feature = "github",
  feature = "lsp",
  feature = "sarif"
))]
#[cfg_attr(
  docsrs,
  doc(cfg(any(
    feature = "terminal",
    feature = "html",
    feature = "github",
    feature = "lsp",
    feature = "sarif"
  )))
)]
pub use input::Input;
#[cfg(any(feature = "std", feature = "alloc"))]
#[cfg_attr(docsrs, doc(cfg(any(feature = "std", feature = "alloc"))))]
pub use source::LineIndexBuf;
pub use source::{
  Line, LineBreak, LineIndex, LineIndexError, Lines, Position, Region, RegionLine, RegionLines,
  Source,
};
pub use style::{Ansi16, Color, Palette, Role, Style, Syntax, Theme};
