//! Body fingerprints (`src.fp`, `src.fpn`, `src.sim`, `src.tokens`) of the
//! types and callables of an index, from the source text of each definition's
//! enclosing range. The same function as the tree-sitter path: the leaf
//! tokens of the definition, comments and the definition's own name excluded.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use model_core::{FINGERPRINT_PROP, Fingerprinter, ModelBuilder, Range};
use model_scip::{PositionEncoding, ScipIndex};

use crate::lex::{self, Token};
use crate::symbol;

/// Fingerprint of the tokens inside `range`, leaving out the token starting
/// at `name` (the definition's own identifier).
fn print(tokens: &[Token], range: Range, name: Option<(u32, u32)>) -> model_core::Fingerprint {
    let from = tokens.partition_point(|t| (t.line, t.col) < (range.start_line, range.start_col));
    let mut f = Fingerprinter::new();
    for t in &tokens[from..] {
        if (t.end_line, t.end_col) > (range.end_line, range.end_col) {
            break;
        }
        if name == Some((t.line, t.col)) {
            continue;
        }
        f.push(&t.text, t.ident);
    }
    f.finish()
}

/// A source file lexed once: what [`fingerprint_prepared`] reads. Cheap to
/// keep between incremental builds, keyed by the file's content.
#[derive(Debug, Clone)]
pub struct Prepared {
    tokens: Vec<Token>,
    text: String,
    /// Byte offset of each line start in `text`.
    starts: Vec<usize>,
}

/// Lexes `source` for [`fingerprint_prepared`].
pub fn prepare_source(source: &str) -> Prepared {
    let mut starts = vec![0usize];
    starts.extend(source.match_indices('\n').map(|(i, _)| i + 1));
    Prepared {
        tokens: lex::tokens(source),
        text: source.to_string(),
        starts,
    }
}

impl Prepared {
    /// The byte column of `col` on `line`, counted as `encoding` says. Token
    /// positions are byte columns, as tree-sitter's and rust-analyzer's.
    fn byte_col(&self, encoding: PositionEncoding, line: u32, col: u32) -> u32 {
        if matches!(
            encoding,
            PositionEncoding::Utf8 | PositionEncoding::Unspecified
        ) {
            return col;
        }
        let Some(&start) = self.starts.get(line as usize) else {
            return col;
        };
        let end = self
            .starts
            .get(line as usize + 1)
            .map_or(self.text.len(), |e| e - 1);
        encoding.byte_col(self.text.get(start..end).unwrap_or(""), col)
    }

    fn range(&self, encoding: PositionEncoding, r: Range) -> Range {
        Range::new(
            r.start_line,
            self.byte_col(encoding, r.start_line, r.start_col),
            r.end_line,
            self.byte_col(encoding, r.end_line, r.end_col),
        )
    }
}

/// Fingerprints of the definitions of `index` whose entity is a type or a
/// callable, reading each document through `read` (path as in the index).
/// Entities already fingerprinted are left alone. Returns how many were set.
pub fn fingerprint_with(
    b: &mut ModelBuilder,
    index: &ScipIndex,
    read: &dyn Fn(&str) -> Option<String>,
) -> usize {
    fingerprint_prepared(b, index, &|p| read(p).map(|s| Arc::new(prepare_source(&s))))
}

/// [`fingerprint_with`] over files already lexed by [`prepare_source`]:
/// `prepared` returns the lexed document at a path of the index. Columns are
/// read as the document's `position_encoding` says (UTF-16 and UTF-32 columns
/// are converted to the lexer's byte columns; unspecified means bytes).
pub fn fingerprint_prepared(
    b: &mut ModelBuilder,
    index: &ScipIndex,
    prepared: &dyn Fn(&str) -> Option<Arc<Prepared>>,
) -> usize {
    let mut set = 0;
    let facts = symbol::facts(index);
    // `(document, enclosing in byte columns)` of every definition, to span
    // impl blocks.
    let mut enclosing: HashMap<&str, (usize, Range)> = HashMap::new();
    let lexed: Vec<Option<Arc<Prepared>>> = index
        .documents
        .iter()
        .map(|doc| prepared(&doc.relative_path))
        .collect();
    for (di, doc) in index.documents.iter().enumerate() {
        let Some(file) = &lexed[di] else { continue };
        for def in &doc.definitions {
            let name = index.name(def.symbol);
            let Some(range) = def.enclosing else { continue };
            let range = file.range(doc.encoding, range);
            enclosing.entry(name).or_insert((di, range));
            let Some(id) = b.get(name) else { continue };
            let kind = b.kind(id);
            if !(kind.is_type() || kind.is_callable()) || b.external(id) {
                continue;
            }
            if b.props_mut(id).contains_key(FINGERPRINT_PROP) {
                continue;
            }
            let start = file.range(doc.encoding, def.range);
            let p = print(
                &file.tokens,
                range,
                Some((start.start_line, start.start_col)),
            );
            p.set_props(b.props_mut(id));
            set += 1;
        }
    }
    // An `impl` block has no definition of its own: its extent is the span of
    // its methods.
    for (imp, methods) in facts.impls.iter().zip(&facts.methods) {
        let Some(id) = b.get(&imp.key) else { continue };
        if b.props_mut(id).contains_key(FINGERPRINT_PROP) {
            continue;
        }
        let mut span: Option<(usize, Range)> = None;
        for (symbol, _) in methods {
            let Some(&(di, r)) = enclosing.get(symbol.as_str()) else {
                continue;
            };
            span = Some(match span {
                Some((d, s)) if d == di => (
                    d,
                    Range::new(
                        s.start_line.min(r.start_line),
                        if s.start_line < r.start_line {
                            s.start_col
                        } else if r.start_line < s.start_line {
                            r.start_col
                        } else {
                            s.start_col.min(r.start_col)
                        },
                        s.end_line.max(r.end_line),
                        if s.end_line > r.end_line {
                            s.end_col
                        } else if r.end_line > s.end_line {
                            r.end_col
                        } else {
                            s.end_col.max(r.end_col)
                        },
                    ),
                ),
                Some(other) => other,
                None => (di, r),
            });
        }
        let Some((di, range)) = span else { continue };
        let Some(file) = &lexed[di] else { continue };
        print(&file.tokens, range, None).set_props(b.props_mut(id));
        set += 1;
    }
    set
}

/// [`fingerprint_with`] reading the documents under `root` from disk.
pub fn fingerprint(b: &mut ModelBuilder, index: &ScipIndex, root: &Path) -> usize {
    fingerprint_with(b, index, &|p| std::fs::read_to_string(root.join(p)).ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(src: &str) -> Vec<(String, bool)> {
        lex::tokens(src)
            .into_iter()
            .map(|t| (t.text, t.ident))
            .collect()
    }

    #[test]
    fn lexer_drops_comments_and_marks_identifiers() {
        let t = texts("fn f<'a>(x: &'a str) -> u8 { /* c /* n */ */ x.len() as u8 } // end\n");
        let words: Vec<&str> = t.iter().map(|(s, _)| s.as_str()).collect();
        assert_eq!(
            words,
            [
                "fn", "f", "<", "'a", ">", "(", "x", ":", "&", "'a", "str", ")", "->", "u8", "{",
                "x", ".", "len", "(", ")", "as", "u8", "}"
            ]
        );
        assert!(t.iter().find(|(s, _)| s == "fn").is_some_and(|(_, i)| !i));
        assert!(t.iter().find(|(s, _)| s == "len").is_some_and(|(_, i)| *i));
    }

    #[test]
    fn lexer_handles_literals() {
        let t = texts(
            r###"let a = r#"x"y"#; let c = '\''; let d = b'a'; let s = "a\"b"; 1.5e3 0xff"###,
        );
        let words: Vec<&str> = t.iter().map(|(s, _)| s.as_str()).collect();
        assert!(words.contains(&r###"r#"x"y"#"###));
        assert!(words.contains(&r"'\''"));
        assert!(words.contains(&"b'a'"));
        assert!(words.contains(&r#""a\"b""#));
        assert!(words.contains(&"1.5e3") && words.contains(&"0xff"));
    }

    fn fp(src: &str, name_col: u32) -> model_core::Fingerprint {
        let t = lex::tokens(src);
        let last = src.lines().count() as u32;
        print(&t, Range::new(0, 0, last, 0), Some((0, name_col)))
    }

    #[test]
    fn equal_bodies_equal_and_renames_equal_normalised() {
        let a = fp("fn add(a: i32, b: i32) -> i32 { a + b } // x\n", 3);
        let same = fp("fn add(a: i32, b: i32) -> i32 {\n    a + b /* y */\n}\n", 3);
        let renamed = fp("fn plus(x: i32, y: i32) -> i32 { x + y }\n", 3);
        let other = fp("fn add(a: i32, b: i32) -> i32 { a - b }\n", 3);
        assert_eq!((a.fp, a.tokens), (same.fp, same.tokens));
        // The own name is excluded: a pure rename of the function is equal.
        assert_eq!(a.fpn, renamed.fpn);
        assert_ne!(a.fp, renamed.fp);
        assert_ne!(a.fpn, other.fpn);
    }

    #[test]
    fn index_definitions_get_fingerprints() {
        use model_core::{EntityKind as K, Value};
        use model_scip::{Definition, ScipDocument, ScipSymbol};
        let src = "fn add(a: i32, b: i32) -> i32 { a + b }\n\
                   fn same(a: i32, b: i32) -> i32 { a + b }\n\
                   fn ren(x: i32, y: i32) -> i32 { x + y }\n\
                   struct P { x: i32 }\n";
        let mut ix = ScipIndex::default();
        let mut doc = ScipDocument {
            relative_path: "src/lib.rs".into(),
            language: "rust".into(),
            ..ScipDocument::default()
        };
        for (s, kind, name, line) in [
            ("add().", K::Function, "add", 0),
            ("same().", K::Function, "same", 1),
            ("ren().", K::Function, "ren", 2),
            ("P#", K::Struct, "P", 3),
        ] {
            let id = ix
                .intern(&format!("rust-analyzer cargo probe 0.1.0 {s}"))
                .unwrap();
            let len = src.lines().nth(line as usize).map_or(0, str::len) as u32;
            let col = if kind == K::Struct { 7 } else { 3 };
            doc.definitions.push(Definition {
                symbol: id,
                range: Range::new(line, col, line, col + name.len() as u32),
                enclosing: Some(Range::new(line, 0, line, len)),
            });
            ix.symbols.insert(
                id,
                ScipSymbol {
                    display_name: Some(name.into()),
                    kind: Some(kind),
                    ..ScipSymbol::default()
                },
            );
        }
        ix.documents.push(std::sync::Arc::new(doc));
        let (mut b, _) = crate::build(&ix);
        let n = fingerprint_with(&mut b, &ix, &|_| Some(src.to_string()));
        assert_eq!(n, 4);
        assert_eq!(fingerprint_with(&mut b, &ix, &|_| Some(src.to_string())), 0);
        let m = b.build();
        let get = |s: &str, p: &str| {
            m.by_key(&format!("rust-analyzer cargo probe 0.1.0 {s}"))
                .unwrap()
                .props()[p]
                .clone()
        };
        assert_ne!(get("add().", "src.fp"), Value::Int(0));
        assert_eq!(get("add().", "src.fp"), get("same().", "src.fp"));
        assert_ne!(get("add().", "src.fp"), get("ren().", "src.fp"));
        assert_eq!(get("add().", "src.fpn"), get("ren().", "src.fpn"));
        assert!(
            m.by_key("rust-analyzer cargo probe 0.1.0 P#")
                .unwrap()
                .props()
                .contains_key("src.sim")
        );
    }

    /// `b`'s fingerprint in an index whose document says `encoding` and whose
    /// columns count in that encoding, after a line with non-ASCII text.
    fn fp_of_b(encoding: PositionEncoding, units: fn(&str) -> u32) -> model_core::Value {
        use model_core::EntityKind as K;
        use model_scip::{Definition, ScipDocument, ScipSymbol};
        let src = "fn a() -> &'static str { \"é😀\" } fn b() { 1 }\n";
        let at = src.find("fn b").unwrap();
        let col = |byte: usize| units(&src[..byte]);
        let mut ix = ScipIndex::default();
        let id = ix.intern("rust-analyzer cargo probe 0.1.0 b().").unwrap();
        let name = at + 3;
        ix.documents.push(std::sync::Arc::new(ScipDocument {
            relative_path: "src/lib.rs".into(),
            language: "rust".into(),
            encoding,
            definitions: vec![Definition {
                symbol: id,
                range: Range::new(0, col(name), 0, col(name + 1)),
                enclosing: Some(Range::new(0, col(at), 0, col(src.trim_end().len()))),
            }],
            ..ScipDocument::default()
        }));
        ix.symbols.insert(
            id,
            ScipSymbol {
                display_name: Some("b".into()),
                kind: Some(K::Function),
                ..ScipSymbol::default()
            },
        );
        let (mut b, _) = crate::build(&ix);
        assert_eq!(fingerprint_with(&mut b, &ix, &|_| Some(src.to_string())), 1);
        let m = b.build();
        m.by_key("rust-analyzer cargo probe 0.1.0 b().")
            .unwrap()
            .props()["src.fp"]
            .clone()
    }

    #[test]
    fn utf16_columns_after_non_ascii_text_are_converted_to_bytes() {
        let bytes = |s: &str| s.len() as u32;
        let utf16 = |s: &str| s.encode_utf16().count() as u32;
        let scalars = |s: &str| s.chars().count() as u32;
        // The window is `fn b() { 1 }` whatever the encoding of the columns.
        let want = fp("fn b() { 1 }\n", 3).fp;
        let want = model_core::Value::Int(want as i64);
        assert_eq!(fp_of_b(PositionEncoding::Utf8, bytes), want);
        assert_eq!(fp_of_b(PositionEncoding::Unspecified, bytes), want);
        assert_eq!(fp_of_b(PositionEncoding::Utf16, utf16), want);
        assert_eq!(fp_of_b(PositionEncoding::Utf32, scalars), want);
        // UTF-16 columns read as bytes would shift the window.
        assert_ne!(fp_of_b(PositionEncoding::Unspecified, utf16), want);
    }
}
