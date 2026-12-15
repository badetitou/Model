//! A small Rust lexer for body fingerprints: comments are dropped, everything
//! else is a token. Non-keyword identifiers are marked as identifiers;
//! keywords, literals, lifetimes and punctuation are not.

/// One token with its position (0-based line, byte column).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Token {
    pub(crate) text: String,
    pub(crate) ident: bool,
    pub(crate) line: u32,
    pub(crate) col: u32,
    pub(crate) end_line: u32,
    pub(crate) end_col: u32,
}

const KEYWORDS: &[&str] = &[
    "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern",
    "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub",
    "ref", "return", "self", "Self", "static", "struct", "super", "trait", "true", "type",
    "unsafe", "use", "where", "while",
];

/// Operators lexed as one token, longest first.
const OPS: &[&str] = &[
    "<<=", ">>=", "...", "..=", "::", "->", "=>", "==", "!=", "<=", ">=", "&&", "||", "+=", "-=",
    "*=", "/=", "%=", "^=", "&=", "|=", "<<", ">>", "..",
];

fn is_start(c: u8) -> bool {
    c.is_ascii_alphabetic() || c == b'_' || c >= 0x80
}

fn is_cont(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c >= 0x80
}

/// End of a `"` string starting at `i` (after any prefix), escapes honoured.
fn string_end(b: &[u8], mut i: usize) -> usize {
    i += 1;
    while i < b.len() {
        match b[i] {
            b'\\' => i += 2,
            b'"' => return i + 1,
            _ => i += 1,
        }
    }
    b.len()
}

/// End of a raw string whose `r` is at `i`, if one starts there.
fn raw_end(b: &[u8], i: usize) -> Option<usize> {
    let mut j = i + 1;
    while b.get(j) == Some(&b'#') {
        j += 1;
    }
    if b.get(j) != Some(&b'"') {
        return None;
    }
    let hashes = j - i - 1;
    j += 1;
    while j < b.len() {
        if b[j] == b'"' && (1..=hashes).all(|k| b.get(j + k) == Some(&b'#')) {
            return Some(j + 1 + hashes);
        }
        j += 1;
    }
    Some(b.len())
}

/// Tokens of `src`, in order.
pub(crate) fn tokens(src: &str) -> Vec<Token> {
    let b = src.as_bytes();
    let mut starts = vec![0usize];
    starts.extend(
        b.iter()
            .enumerate()
            .filter(|(_, c)| **c == b'\n')
            .map(|(i, _)| i + 1),
    );
    let pos = |o: usize| {
        let line = starts.partition_point(|&s| s <= o) - 1;
        (line as u32, (o - starts[line]) as u32)
    };
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        let next = b.get(i + 1).copied();
        let end = if c.is_ascii_whitespace() {
            i += 1;
            continue;
        } else if c == b'/' && next == Some(b'/') {
            i = b[i..]
                .iter()
                .position(|&x| x == b'\n')
                .map_or(b.len(), |p| i + p);
            continue;
        } else if c == b'/' && next == Some(b'*') {
            let mut depth = 1;
            let mut j = i + 2;
            while j < b.len() && depth > 0 {
                if b[j] == b'/' && b.get(j + 1) == Some(&b'*') {
                    depth += 1;
                    j += 2;
                } else if b[j] == b'*' && b.get(j + 1) == Some(&b'/') {
                    depth -= 1;
                    j += 2;
                } else {
                    j += 1;
                }
            }
            i = j;
            continue;
        } else if c == b'"' {
            (string_end(b, i), false, false)
        } else if (c == b'b' && next == Some(b'"')) || (c == b'c' && next == Some(b'"')) {
            (string_end(b, i + 1), false, false)
        } else if c == b'r' && raw_end(b, i).is_some() {
            (raw_end(b, i).unwrap_or(b.len()), false, false)
        } else if (c == b'b' || c == b'c') && next == Some(b'r') && raw_end(b, i + 1).is_some() {
            (raw_end(b, i + 1).unwrap_or(b.len()), false, false)
        } else if c == b'b' && next == Some(b'\'') {
            (char_end(b, i + 1), false, false)
        } else if c == b'\'' {
            // A lifetime (`'a`) or a char literal (`'a'`, `'\n'`).
            let width = src[i + 1..].chars().next().map_or(1, char::len_utf8);
            let lifetime = next.is_some_and(is_start) && b.get(i + 1 + width) != Some(&b'\'');
            if lifetime {
                let mut e = i + 2;
                while e < b.len() && is_cont(b[e]) {
                    e += 1;
                }
                (e, false, false)
            } else {
                (char_end(b, i), false, false)
            }
        } else if c.is_ascii_digit() {
            let mut e = i;
            while e < b.len()
                && (b[e].is_ascii_alphanumeric()
                    || b[e] == b'_'
                    || (b[e] == b'.'
                        && b.get(e + 1).is_some_and(u8::is_ascii_digit)
                        && !b[i..e].contains(&b'.')))
            {
                e += 1;
            }
            (e, false, false)
        } else if is_start(c) {
            let mut e = i;
            // `r#ident` raw identifier.
            if c == b'r' && next == Some(b'#') && b.get(i + 2).copied().is_some_and(is_start) {
                e = i + 2;
            }
            while e < b.len() && is_cont(b[e]) {
                e += 1;
            }
            let word = &src[i..e];
            (e, !KEYWORDS.contains(&word), true)
        } else if let Some(op) = OPS.iter().find(|op| src[i..].starts_with(**op)) {
            (i + op.len(), false, false)
        } else {
            let mut e = i + 1;
            while !src.is_char_boundary(e) {
                e += 1;
            }
            (e, false, false)
        };
        let (e, ident, _) = end;
        let e = e.min(b.len());
        let mut e2 = e;
        while !src.is_char_boundary(e2) {
            e2 += 1;
        }
        let (line, col) = pos(i);
        let (end_line, end_col) = pos(e2);
        out.push(Token {
            text: src[i..e2].to_string(),
            ident,
            line,
            col,
            end_line,
            end_col,
        });
        i = e2;
    }
    out
}

fn char_end(b: &[u8], mut i: usize) -> usize {
    i += 1;
    while i < b.len() {
        match b[i] {
            b'\\' => i += 2,
            b'\'' => return i + 1,
            b'\n' => return i,
            _ => i += 1,
        }
    }
    b.len()
}

#[cfg(test)]
mod tests {
    use super::tokens;

    #[test]
    fn non_ascii_char_literals_are_single_tokens() {
        for lit in ["'a'", "'é'", "'😀'", "'\\n'"] {
            let t = tokens(&format!("let c = {lit}; foo(1);\nnext();"));
            assert_eq!(t[3].text, lit);
            assert_eq!(t[4].text, ";");
        }
        let t = tokens("fn f<'a>(x: &'a str) {}");
        assert!(t.iter().any(|t| t.text == "'a"));
    }
}
