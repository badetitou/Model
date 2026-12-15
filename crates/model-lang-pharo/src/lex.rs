//! A small Smalltalk lexer for body fingerprints: comments are dropped,
//! everything else is a token. Identifiers and keyword parts (`at:`) are
//! marked as identifiers; strings, symbols, characters, numbers and
//! punctuation are not.

/// `(text, is_identifier)` of every token of `src`, in order.
pub(crate) fn tokens(src: &str) -> Vec<(String, bool)> {
    let b = src.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c.is_ascii_whitespace() {
            i += 1;
        } else if c == b'"' {
            i = b[i + 1..]
                .iter()
                .position(|&x| x == b'"')
                .map_or(b.len(), |p| i + p + 2);
        } else if c == b'\'' {
            i = push(&mut out, src, i, string_end(b, i), false);
        } else if c == b'$' {
            let mut e = (i + 2).min(b.len());
            while !src.is_char_boundary(e) {
                e += 1;
            }
            i = push(&mut out, src, i, e, false);
        } else if c == b'#' {
            let e = match b.get(i + 1) {
                Some(b'\'') => string_end(b, i + 1),
                Some(b'(' | b'[' | b'{') => i + 2,
                Some(x) if x.is_ascii_alphabetic() || *x == b'_' => {
                    let mut e = i + 1;
                    while e < b.len()
                        && (b[e].is_ascii_alphanumeric() || matches!(b[e], b'_' | b':' | b'.'))
                    {
                        e += 1;
                    }
                    // A trailing statement period is not part of the symbol.
                    while b[e - 1] == b'.' {
                        e -= 1;
                    }
                    e
                }
                _ => i + 1,
            };
            i = push(&mut out, src, i, e, false);
        } else if c.is_ascii_alphabetic() || c == b'_' {
            let mut e = i;
            while e < b.len() && (b[e].is_ascii_alphanumeric() || b[e] == b'_') {
                e += 1;
            }
            if b.get(e) == Some(&b':') && b.get(e + 1) != Some(&b'=') {
                e += 1;
            }
            i = push(&mut out, src, i, e, true);
        } else if c.is_ascii_digit() {
            let mut e = i;
            while e < b.len()
                && (b[e].is_ascii_alphanumeric()
                    || b[e] == b'_'
                    || (b[e] == b'.' && b.get(e + 1).is_some_and(u8::is_ascii_digit)))
            {
                e += 1;
            }
            i = push(&mut out, src, i, e, false);
        } else if c == b':' && b.get(i + 1) == Some(&b'=') {
            i = push(&mut out, src, i, i + 2, false);
        } else if b"+-*/\\<>=~@%&?,!".contains(&c) {
            let mut e = i + 1;
            while e < b.len() && b"+-*/\\<>=~@%&?,!".contains(&b[e]) {
                e += 1;
            }
            i = push(&mut out, src, i, e, false);
        } else {
            let mut e = i + 1;
            while !src.is_char_boundary(e) {
                e += 1;
            }
            i = push(&mut out, src, i, e, false);
        }
    }
    out
}

fn push(out: &mut Vec<(String, bool)>, src: &str, s: usize, e: usize, id: bool) -> usize {
    out.push((src[s..e].to_string(), id));
    e
}

/// End of the string literal starting at `i` (`''` escapes a quote).
fn string_end(b: &[u8], i: usize) -> usize {
    let mut j = i + 1;
    while j < b.len() {
        if b[j] == b'\'' {
            if b.get(j + 1) == Some(&b'\'') {
                j += 2;
                continue;
            }
            return j + 1;
        }
        j += 1;
    }
    b.len()
}
