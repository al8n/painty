//! Shared URI allow-list for clickable links in terminal OSC 8 sequences, HTML anchors, and
//! machine formats.

/// Maximum byte length of an allowed link address (OSC 8 limit in VTE and iTerm2).
const MAX_URL_BYTES: usize = 2_083;

/// Returns whether `url` is safe to emit as a clickable link.
///
/// An address is allowed when all four conditions hold:
/// 1. at most 2,083 bytes;
/// 2. every byte is an ASCII letter, ASCII digit, or one of `-._~:/?#[]@!$&'()*+,;=%`;
/// 3. it begins with `http://` or `https://`, ASCII case-insensitively;
/// 4. at least one byte follows the scheme prefix and that byte is none of `/`, `?`, `#`.
#[inline]
pub(crate) fn is_allowed(url: &str) -> bool {
  let bytes = url.as_bytes();
  if bytes.len() > MAX_URL_BYTES {
    return false;
  }
  let rest = if bytes.len() >= 7 && bytes[..7].eq_ignore_ascii_case(b"http://") {
    &bytes[7..]
  } else if bytes.len() >= 8 && bytes[..8].eq_ignore_ascii_case(b"https://") {
    &bytes[8..]
  } else {
    return false;
  };
  let Some(&first) = rest.first() else {
    return false;
  };
  if matches!(first, b'/' | b'?' | b'#') {
    return false;
  }
  bytes.iter().copied().all(is_uri_byte)
}

#[inline]
const fn is_uri_byte(byte: u8) -> bool {
  byte.is_ascii_alphanumeric()
    || matches!(
      byte,
      b'-'
        | b'.'
        | b'_'
        | b'~'
        | b':'
        | b'/'
        | b'?'
        | b'#'
        | b'['
        | b']'
        | b'@'
        | b'!'
        | b'$'
        | b'&'
        | b'\''
        | b'('
        | b')'
        | b'*'
        | b'+'
        | b','
        | b';'
        | b'='
        | b'%'
    )
}
