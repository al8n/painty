//! Visible stand-ins for ASCII C0, DEL, and C1 control characters.
//!
//! Shared between the terminal renderer and GitHub workflow command output so neither can leak a
//! live escape or control sequence into a terminal or log viewer.

/// The visible stand-in for a control character, or `None` for anything drawable as it is.
///
/// C0 becomes its Unicode Control Pictures glyph (`U+2400`..=`U+241F`, e.g. ESC -> `␛`, TAB ->
/// `␉`), DEL becomes `␡` (`U+2421`), and C1 (`U+0080`..=`U+009F`) becomes `` (`U+FFFD`).
pub(crate) fn control_picture(character: char) -> Option<char> {
  const C0: [char; 32] = [
    '␀', '␁', '␂', '␃', '␄', '␅', '␆', '␇', '␈', '␉', '␊', '␋', '␌', '␍', '␎', '␏', '␐', '␑', '␒',
    '␓', '␔', '␕', '␖', '␗', '␘', '␙', '␚', '␛', '␜', '␝', '␞', '␟',
  ];
  match character {
    '\0'..='\u{1f}' => C0.get(character as usize).copied(),
    '\u{7f}' => Some('\u{2421}'),
    '\u{80}'..='\u{9f}' => Some('\u{fffd}'),
    _ => None,
  }
}
