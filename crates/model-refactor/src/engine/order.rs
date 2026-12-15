//! Dependencies between steps and their deterministic linearisation
//! (design §6.2). The output is a partial order; the linearisation is a
//! convenience, not a claim about the order the developer followed.

use std::collections::BTreeSet;

use crate::ops::{Edit, Side, Tier};

/// What ordering needs to know of a step.
pub struct Node<'a> {
    pub tier: Tier,
    pub op: &'a str,
    /// Bound keys, with their side.
    pub keys: Vec<(Side, String)>,
    pub edits: &'a [Edit],
}

/// `deps[i]` = the steps `i` depends on: the ones whose key rewrite covers a
/// before key bound by `i`.
pub fn dependencies(nodes: &[Node<'_>]) -> Vec<BTreeSet<usize>> {
    let mut deps = vec![BTreeSet::new(); nodes.len()];
    for (i, b) in nodes.iter().enumerate() {
        for (j, a) in nodes.iter().enumerate() {
            if i == j {
                continue;
            }
            let covers = a.edits.iter().any(|e| match e {
                Edit::RekeyPrefix { from, .. } => b
                    .keys
                    .iter()
                    .any(|(s, k)| *s == Side::Before && k.starts_with(from.as_str()) && k != from),
                _ => false,
            });
            if covers {
                deps[i].insert(j);
            }
        }
    }
    deps
}

/// Topological order; among the ready steps, the smallest by
/// (tier, operator id, keys). A cycle (not expected) falls back to the
/// smallest remaining step.
pub fn linearise(nodes: &[Node<'_>], deps: &[BTreeSet<usize>]) -> Vec<usize> {
    let rank = |i: usize| (nodes[i].tier, nodes[i].op, nodes[i].keys.clone());
    let mut done: BTreeSet<usize> = BTreeSet::new();
    let mut out = Vec::with_capacity(nodes.len());
    while out.len() < nodes.len() {
        let remaining = || (0..nodes.len()).filter(|i| !done.contains(i));
        let ready: Vec<usize> = remaining()
            .filter(|i| deps[*i].iter().all(|d| done.contains(d)))
            .collect();
        let pool = if ready.is_empty() {
            remaining().collect()
        } else {
            ready
        };
        let Some(next) = pool.into_iter().min_by_key(|i| rank(*i)) else {
            break;
        };
        done.insert(next);
        out.push(next);
    }
    out
}
