//! Re-matching the descendants of an accepted container step under its key
//! rewrite (design §6.2): the mass rename of a file or directory move becomes
//! matched pairs.

use std::collections::BTreeMap;

use model_diff::Facts;

use crate::ops::MatchState;
use crate::profile::Profiles;

fn declaration(
    facts: &dyn Facts,
    key: &str,
) -> (Option<String>, Option<model_core::Range>, String) {
    match facts.entity(key) {
        Some(e) => (e.file.map(String::from), e.range, key.to_string()),
        None => (None, None, key.to_string()),
    }
}

/// Pairs the unmatched before entities under one of `prefixes` with the
/// unmatched after entities of the same normalised key (exact keys first,
/// then declaration order). Returns the pairs added.
pub fn rematch(
    state: &mut MatchState,
    before: &dyn Facts,
    after: &dyn Facts,
    profiles: &Profiles,
    prefixes: &[String],
) -> usize {
    let affected: Vec<String> = state
        .unmatched_before
        .iter()
        .filter(|k| prefixes.iter().any(|p| k.starts_with(p.as_str())))
        .cloned()
        .collect();
    if affected.is_empty() {
        return 0;
    }
    let group = |facts: &dyn Facts, key: &str, original: &str| -> String {
        let lang = facts
            .entity(original)
            .and_then(|e| e.language.map(String::from));
        let rules = profiles.rules_for(lang.as_deref());
        format!("{}\u{0}{}", lang.unwrap_or_default(), rules.group_key(key))
    };
    let mut left: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for k in &affected {
        let rewritten = state.rewrite(k);
        left.entry(group(before, &rewritten, k))
            .or_default()
            .push(k.clone());
    }
    let mut right: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for a in &state.unmatched_after {
        let g = group(after, a, a);
        if left.contains_key(&g) {
            right.entry(g).or_default().push(a.clone());
        }
    }
    let mut made = Vec::new();
    for (g, bs) in left {
        let Some(mut as_) = right.remove(&g) else {
            continue;
        };
        let mut bs = bs;
        // Exact rewritten keys first.
        let mut rest_b = Vec::new();
        for b in bs.drain(..) {
            let rewritten = state.rewrite(&b);
            if let Some(i) = as_.iter().position(|a| *a == rewritten) {
                made.push((b, as_.remove(i)));
            } else {
                rest_b.push(b);
            }
        }
        rest_b.sort_by_key(|b| declaration(before, b));
        as_.sort_by_key(|a| declaration(after, a));
        for (b, a) in rest_b.into_iter().zip(as_) {
            made.push((b, a));
        }
    }
    let n = made.len();
    for (b, a) in made {
        state.pair(&b, &a);
    }
    n
}
