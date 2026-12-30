use super::{
  Applicability, Diagnostic, Edit, Label, Location, Note, NoteKind, PathSegment, Severity, Span,
  Suggestion,
};

#[test]
fn a_span_reports_what_it_covers() {
  let span = Span::new(4, 9);
  assert_eq!((span.start(), span.end(), span.len()), (4, 9, 5));
  assert!(!span.is_empty());
  assert!(span.contains(4));
  assert!(span.contains(8));
  assert!(!span.contains(9));

  let caret = Span::empty(4);
  assert!(caret.is_empty());
  assert_eq!(caret.len(), 0);
  // Half-open, so an empty span contains nothing at all — not even its own offset.
  assert!(!caret.contains(4));
}

#[test]
fn a_location_keeps_the_difference_between_a_range_and_a_whole_input() {
  let at = Location::new(3, Span::new(1, 2));
  assert_eq!(at.source(), 3);
  assert_eq!(at.span(), Some(Span::new(1, 2)));
  assert!(!at.is_entire());

  let whole = Location::entire(3);
  assert_eq!(whole.source(), 3);
  assert_eq!(whole.span(), None);
  assert!(whole.is_entire());
  assert_ne!(at, whole);
}

#[test]
fn ordering_puts_an_unpositioned_label_first_within_its_input() {
  let mut labels = [
    Label::new(Location::new(0, Span::new(1, 2)), "positioned"),
    Label::new(Location::entire(0), "whole input"),
  ];
  Label::order(&mut labels);

  assert_eq!(labels[0].text(), "whole input");
  assert_eq!(labels[1].text(), "positioned");
}

#[test]
fn ordering_is_by_input_before_offset() {
  let mut labels = [
    Label::new(
      Location::new(1, Span::new(0, 1)),
      "second input, first byte",
    ),
    Label::new(Location::new(0, Span::new(90, 99)), "first input, late"),
  ];
  Label::order(&mut labels);

  assert_eq!(labels[0].text(), "first input, late");
  assert_eq!(labels[1].text(), "second input, first byte");
}

#[test]
fn ordering_puts_an_enclosing_range_before_the_one_nested_in_it() {
  let mut labels = [
    Label::new(Location::new(0, Span::new(4, 8)), "nested"),
    Label::new(Location::new(0, Span::new(4, 20)), "encloses"),
    Label::new(
      Location::new(0, Span::new(4, 4)),
      "empty, at the same place",
    ),
  ];
  Label::order(&mut labels);

  assert_eq!(labels[0].text(), "encloses");
  assert_eq!(labels[1].text(), "nested");
  assert_eq!(labels[2].text(), "empty, at the same place");
}

#[test]
fn ordering_breaks_a_remaining_tie_on_the_text_so_it_is_deterministic() {
  let location = Location::new(0, Span::new(4, 8));
  let mut labels = [
    Label::new(location, "zebra"),
    Label::new(location, "alpha"),
    Label::new(location, "mango"),
  ];
  Label::order(&mut labels);

  assert_eq!(labels[0].text(), "alpha");
  assert_eq!(labels[1].text(), "mango");
  assert_eq!(labels[2].text(), "zebra");
}

#[test]
fn ordering_keeps_every_label_it_was_given() {
  let original = [
    Label::new(Location::new(0, Span::new(9, 12)), "c"),
    Label::new(Location::new(0, Span::new(1, 4)), "a"),
    Label::new(Location::entire(1), "d"),
    Label::new(Location::new(0, Span::new(5, 6)), "b"),
  ];
  let mut ordered = original;
  Label::order(&mut ordered);

  for label in &original {
    assert!(ordered.contains(label), "{label:?} was lost");
  }
  assert_eq!(ordered.len(), original.len());
}

#[test]
fn a_diagnostic_starts_with_only_what_every_diagnostic_has() {
  let message = "unbalanced braces";
  let diagnostic = Diagnostic::new(
    "mylang::parse::unbalanced",
    Severity::Warning,
    &message,
    Location::new(0, Span::new(2, 3)),
  );

  assert_eq!(diagnostic.code(), "mylang::parse::unbalanced");
  assert_eq!(diagnostic.severity(), Severity::Warning);
  assert_eq!(diagnostic.primary(), Location::new(0, Span::new(2, 3)));
  assert_eq!(diagnostic.primary_label(), None);
  assert!(diagnostic.labels().is_empty());
  assert!(diagnostic.path().is_empty());
  assert!(diagnostic.notes().is_empty());
  assert!(diagnostic.suggestions().is_empty());
  assert!(diagnostic.related().is_empty());
  assert_eq!(diagnostic.url(), None);
  assert!(!diagnostic.is_unnecessary());
  assert!(!diagnostic.is_deprecated());
}

#[test]
fn a_diagnostic_carries_what_it_was_given() {
  let message = "unbalanced braces";
  let child_message = "opened here";
  let labels = [Label::new(Location::new(0, Span::new(0, 1)), "opened here")];
  let path = [PathSegment::Field("hero"), PathSegment::Index(0)];
  let notes = [
    Note::note("a block starts with `{`"),
    Note::help("close the block"),
  ];
  let edits = [Edit::new(0, Span::empty(3), "}")];
  let suggestions = [Suggestion::new("insert a closing brace", &edits)
    .with_applicability(Applicability::MachineApplicable)];
  let related = [Diagnostic::new(
    "mylang::parse::opener",
    Severity::Advice,
    &child_message,
    Location::new(0, Span::new(0, 1)),
  )];

  let diagnostic = Diagnostic::new(
    "mylang::parse::unbalanced",
    Severity::Error,
    &message,
    Location::new(0, Span::new(2, 3)),
  )
  .with_primary_label("expected `}`")
  .with_labels(&labels)
  .with_path(&path)
  .with_notes(&notes)
  .with_suggestions(&suggestions)
  .with_related(&related)
  .with_url("https://example.com/mylang/parse/unbalanced")
  .with_unnecessary()
  .with_deprecated();

  assert_eq!(diagnostic.primary_label(), Some("expected `}`"));
  assert_eq!(diagnostic.labels(), &labels);
  assert_eq!(diagnostic.path(), &path);
  assert_eq!(diagnostic.notes(), &notes);
  assert_eq!(diagnostic.notes()[0].kind(), NoteKind::Note);
  assert_eq!(diagnostic.notes()[0].kind().as_str(), "note");
  assert_eq!(diagnostic.notes()[1].kind(), NoteKind::Help);
  assert_eq!(diagnostic.notes()[1].kind().as_str(), "help");
  assert_eq!(diagnostic.suggestions(), &suggestions);
  assert_eq!(
    diagnostic.suggestions()[0].message(),
    "insert a closing brace"
  );
  assert_eq!(diagnostic.suggestions()[0].edits(), &edits);
  assert_eq!(diagnostic.suggestions()[0].edits()[0].source(), 0);
  assert_eq!(
    diagnostic.suggestions()[0].edits()[0].span(),
    Span::empty(3)
  );
  assert_eq!(diagnostic.suggestions()[0].edits()[0].replacement(), "}");
  assert_eq!(
    diagnostic.suggestions()[0].applicability(),
    Applicability::MachineApplicable
  );
  assert_eq!(diagnostic.related().len(), 1);
  assert_eq!(diagnostic.related()[0].code(), "mylang::parse::opener");
  assert_eq!(
    diagnostic.url(),
    Some("https://example.com/mylang/parse/unbalanced")
  );
  assert!(diagnostic.is_unnecessary());
  assert!(diagnostic.is_deprecated());
  assert_eq!(Diagnostic::max_related_depth(), 8);
  assert_eq!(Diagnostic::max_related(), 1_024);
}

#[test]
fn a_tree_is_built_in_a_const() {
  const LEAF_MSG: &str = "inferred here";
  const MID_MSG: &str = "declared here";
  const ROOT_MSG: &str = "type mismatch";
  const LEAF: [Diagnostic<'static>; 1] = [Diagnostic::new(
    "mylang::types::inferred",
    Severity::Advice,
    &LEAF_MSG,
    Location::new(0, Span::new(0, 1)),
  )];
  const MID: [Diagnostic<'static>; 1] = [Diagnostic::new(
    "mylang::types::declared",
    Severity::Advice,
    &MID_MSG,
    Location::new(0, Span::new(1, 2)),
  )
  .with_related(&LEAF)];
  const ROOT: Diagnostic<'static> = Diagnostic::new(
    "mylang::types::mismatch",
    Severity::Error,
    &ROOT_MSG,
    Location::new(0, Span::new(2, 3)),
  )
  .with_related(&MID);

  assert_eq!(ROOT.code(), "mylang::types::mismatch");
  assert_eq!(ROOT.related()[0].code(), "mylang::types::declared");
  assert_eq!(
    ROOT.related()[0].related()[0].code(),
    "mylang::types::inferred"
  );
}

#[test]
fn debug_does_not_walk_the_related() {
  let child_msg = "child message";
  let parent_msg = "parent message";
  let children = [
    Diagnostic::new(
      "secret::child::one",
      Severity::Advice,
      &child_msg,
      Location::entire(0),
    ),
    Diagnostic::new(
      "secret::child::two",
      Severity::Advice,
      &child_msg,
      Location::entire(0),
    ),
    Diagnostic::new(
      "secret::child::three",
      Severity::Advice,
      &child_msg,
      Location::entire(0),
    ),
  ];
  let parent = Diagnostic::new(
    "mylang::parent",
    Severity::Error,
    &parent_msg,
    Location::entire(0),
  )
  .with_related(&children);

  let rendered = std::format!("{parent:?}");
  assert!(
    rendered.contains("related: [3 diagnostics]"),
    "expected summary count in Debug output: {rendered}"
  );
  assert!(
    !rendered.contains("secret::child::one"),
    "Debug walked into related diagnostics: {rendered}"
  );
}

#[test]
#[cfg(target_pointer_width = "64")]
fn the_sizes_are_the_ones_written_down() {
  assert_eq!(core::mem::size_of::<Diagnostic<'_>>(), 184);
  assert_eq!(core::mem::size_of::<Note<'_>>(), 24);
  assert_eq!(core::mem::size_of::<Edit<'_>>(), 40);
  assert_eq!(core::mem::size_of::<Suggestion<'_>>(), 40);
}
