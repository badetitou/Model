//! Coverage: which candidates to keep (design §6.2). Greedy over a total
//! order, deterministic and explainable: a candidate is dropped because a
//! kept one explains the same items or binds the same entity, and the kept
//! one says so as `alternative` evidence.

use std::collections::BTreeMap;

use crate::ops::{Candidate, Explained, OperatorId, Side, Tier};

/// A candidate with what the engine computed for it.
pub struct Scored {
    pub op: usize,
    pub source: String,
    pub candidate: Candidate,
    pub explained: Explained,
    pub components: Vec<OperatorId>,
    pub tier: Tier,
}

impl Scored {
    fn keys(&self) -> Vec<(Side, String)> {
        self.candidate
            .binding
            .keys()
            .map(|(s, k)| (s, k.to_string()))
            .collect()
    }

    /// The keys the candidate consumes (shared roles do not compete).
    fn exclusive_keys(&self) -> Vec<(Side, String)> {
        self.candidate
            .binding
            .exclusive_keys()
            .map(|(s, k)| (s, k.to_string()))
            .collect()
    }
}

/// Larger explained weight first, then composite before primitives, higher
/// confidence, lower tier, operator id, and the order of the bound keys.
pub fn sort(scored: &mut [Scored]) {
    scored.sort_by(|a, b| {
        b.explained
            .len()
            .cmp(&a.explained.len())
            .then_with(|| (b.components.len() > 1).cmp(&(a.components.len() > 1)))
            .then_with(|| b.candidate.confidence.cmp(&a.candidate.confidence))
            .then_with(|| a.tier.cmp(&b.tier))
            .then_with(|| a.candidate.operator.cmp(&b.candidate.operator))
            .then_with(|| a.keys().cmp(&b.keys()))
    });
}

/// What the kept steps have taken: delta items and bound entities.
#[derive(Default, Clone)]
pub struct Claims {
    items: BTreeMap<String, usize>,
    keys: BTreeMap<(Side, String), usize>,
}

impl Claims {
    /// The kept step (lowest index) that conflicts with `s`, if any.
    pub fn conflict(&self, s: &Scored) -> Option<usize> {
        let by_item = s.explained.items.iter().filter_map(|i| self.items.get(i));
        let by_key = s
            .exclusive_keys()
            .into_iter()
            .filter_map(|k| self.keys.get(&k).copied())
            .collect::<Vec<_>>();
        by_item.copied().chain(by_key).min()
    }

    pub fn take(&mut self, s: &Scored, index: usize) {
        for i in &s.explained.items {
            self.items.insert(i.clone(), index);
        }
        for k in s.exclusive_keys() {
            self.keys.insert(k, index);
        }
    }
}
