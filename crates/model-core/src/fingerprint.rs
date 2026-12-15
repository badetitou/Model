//! Language-neutral body fingerprints (opt-in frontend facts).
//!
//! A frontend feeds the leaf tokens of a definition's body (comments and the
//! definition's own name excluded) to a [`Fingerprinter`], which yields:
//! `fp` (FNV-1a over the token texts: equal = token-identical), `fpn` (the
//! same with identifiers replaced by one placeholder: equal = identical
//! modulo renamings), `sim` (64-bit SimHash of token 3-grams: the Hamming
//! distance measures similarity) and the token count. All hashes are stable
//! across runs, builds and platforms.

use crate::value::{
    FINGERPRINT_NORM_PROP, FINGERPRINT_PROP, Props, SIMHASH_PROP, TOKENS_PROP, Value,
};

const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const PRIME: u64 = 0x0100_0000_01b3;
/// Byte between tokens (never valid in UTF-8 text).
const SEP: u8 = 0xff;
/// Stands for every identifier in the normalised hash.
const PLACEHOLDER: &str = "\u{1}id";

fn fnv_bytes(mut h: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        h = (h ^ u64::from(b)).wrapping_mul(PRIME);
    }
    h
}

/// splitmix64 finaliser: spreads FNV's weak high bits before SimHash voting.
fn mix(mut x: u64) -> u64 {
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

/// The four fingerprint values of a token sequence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fingerprint {
    pub fp: u64,
    pub fpn: u64,
    pub sim: u64,
    pub tokens: u64,
}

impl Fingerprint {
    /// Stores the four values as `Value::Int` props (`src.*`).
    pub fn set_props(&self, props: &mut Props) {
        for (key, v) in [
            (FINGERPRINT_PROP, self.fp),
            (FINGERPRINT_NORM_PROP, self.fpn),
            (SIMHASH_PROP, self.sim),
            (TOKENS_PROP, self.tokens),
        ] {
            props.insert(key.to_string(), Value::Int(v as i64));
        }
    }

    /// Hamming distance between two SimHashes (0..=64).
    pub fn distance(a: u64, b: u64) -> u32 {
        (a ^ b).count_ones()
    }
}

/// Accumulates tokens `(text, is_identifier)` in order.
#[derive(Debug, Clone)]
pub struct Fingerprinter {
    fp: u64,
    fpn: u64,
    tokens: u64,
    /// Hashes of the last two tokens, for 3-grams.
    prev: [u64; 2],
    votes: [i32; 64],
    grams: u64,
}

impl Default for Fingerprinter {
    fn default() -> Self {
        Fingerprinter {
            fp: OFFSET,
            fpn: OFFSET,
            tokens: 0,
            prev: [0; 2],
            votes: [0; 64],
            grams: 0,
        }
    }
}

impl Fingerprinter {
    pub fn new() -> Fingerprinter {
        Fingerprinter::default()
    }

    pub fn push(&mut self, text: &str, is_identifier: bool) {
        self.fp = fnv_bytes(fnv_bytes(self.fp, text.as_bytes()), &[SEP]);
        let norm = if is_identifier { PLACEHOLDER } else { text };
        self.fpn = fnv_bytes(fnv_bytes(self.fpn, norm.as_bytes()), &[SEP]);
        // SimHash works on the texts (names count: it measures textual
        // similarity), whatever the token kind.
        let h = mix(fnv_bytes(OFFSET, text.as_bytes()));
        if self.tokens >= 2 {
            let mut g = OFFSET;
            for t in [self.prev[0], self.prev[1], h] {
                g = fnv_bytes(g, &t.to_le_bytes());
            }
            let g = mix(g);
            for (bit, v) in self.votes.iter_mut().enumerate() {
                *v += if g >> bit & 1 == 1 { 1 } else { -1 };
            }
            self.grams += 1;
        }
        self.prev = [self.prev[1], h];
        self.tokens += 1;
    }

    pub fn tokens(&self) -> u64 {
        self.tokens
    }

    pub fn finish(&self) -> Fingerprint {
        let sim = if self.tokens == 0 {
            0
        } else if self.grams == 0 {
            // Fewer than 3 tokens: the hash of all of them.
            mix(self.fp)
        } else {
            self.votes
                .iter()
                .enumerate()
                .fold(0u64, |acc, (bit, &v)| acc | u64::from(v > 0) << bit)
        };
        Fingerprint {
            fp: self.fp,
            fpn: self.fpn,
            sim,
            tokens: self.tokens,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(tokens: &[(&str, bool)]) -> Fingerprint {
        let mut f = Fingerprinter::new();
        for (t, id) in tokens {
            f.push(t, *id);
        }
        f.finish()
    }

    #[test]
    fn stable_values() {
        let f = run(&[("return", false), ("x", true), (";", false)]);
        assert_eq!(f.tokens, 3);
        // Hard-coded: a change here invalidates every stored fingerprint.
        assert_eq!(f.fp, 0x6e44_c2e2_aa86_bc4f);
        assert_eq!(f.fpn, 0x0f1d_a3c1_fa6b_d525);
        assert_eq!(f.sim, 0x3d79_832e_9c2e_4d65);
    }

    #[test]
    fn renamed_identifiers() {
        let a = run(&[("return", false), ("x", true), ("+", false), ("1", false)]);
        let b = run(&[("return", false), ("y", true), ("+", false), ("1", false)]);
        assert_ne!(a.fp, b.fp);
        assert_eq!(a.fpn, b.fpn);
        assert_ne!(a.fpn, a.fp);
    }

    #[test]
    fn similar_sequences_are_close() {
        let base: Vec<String> = (0..60).map(|i| format!("t{}", i % 17)).collect();
        let mut edited = base.clone();
        edited[30] = "other".into();
        let toks = |v: &[String]| {
            let mut f = Fingerprinter::new();
            v.iter().for_each(|t| f.push(t, false));
            f.finish()
        };
        let (a, b) = (toks(&base), toks(&edited));
        let unrelated: Vec<String> = (0..60).map(|i| format!("u{}", i * 7 % 23)).collect();
        let c = toks(&unrelated);
        let near = Fingerprint::distance(a.sim, b.sim);
        let far = Fingerprint::distance(a.sim, c.sim);
        assert!(near < 16, "near = {near}");
        assert!(near < far, "near = {near}, far = {far}");
    }

    #[test]
    fn short_and_empty() {
        assert_eq!(run(&[]).sim, 0);
        assert_eq!(run(&[]).tokens, 0);
        let one = run(&[("a", false)]);
        assert_eq!(one.tokens, 1);
        assert_ne!(one.sim, 0);
    }

    #[test]
    fn props_are_ints() {
        let mut p = Props::new();
        run(&[("a", true)]).set_props(&mut p);
        assert_eq!(p.len(), 4);
        assert_eq!(p.get(TOKENS_PROP), Some(&Value::Int(1)));
    }
}
