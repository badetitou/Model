//! Content evidence shared by the tier-2 operators (design §3.4, §6.3): token
//! budgets between a callable and what was cut from it or pasted into it,
//! SimHash support, and the relations a body takes along when code moves.
//! Everything reads the context; nothing is language specific.

use model_core::{Fingerprint, Provenance, RelationKind};
use model_diff::{EntityFacts, Facts};

use super::cx::DetectCx;
use super::members::{self, Relations, int, tokens};
use super::types::Evidence;
use crate::props;

/// What the call and the declaration cost around moved code, in tokens: the
/// difference between the callee's tokens and the change of the caller is
/// the call site plus the declaration (callee = declaration + moved body,
/// caller after = caller before - moved body + call site). It is at least a
/// name, parentheses and a terminator for the call and a pair of parentheses
/// and braces for the declaration, and at most a base cost (receiver, wrapper
/// statement, modifiers, return type) plus a cost per parameter (name, type,
/// separator at the declaration; argument expression and separator at the
/// call site). The gap may exceed the caller's change in either direction: a
/// call that costs more than the code it replaces makes the caller grow.
pub const MIN_GAP: i64 = 3;
pub const BASE_GAP: i64 = 18;
pub const PARAM_GAP: i64 = 7;
/// The upper bound when the language has no signature fact (parameters are
/// not known): room for a few typed parameters.
pub const UNKNOWN_ARITY_GAP: i64 = 40;

/// Hamming distance up to which two SimHashes count as supporting a
/// containment claim (random 64-bit hashes sit at 32 on average).
pub const SIM_SUPPORT: u32 = 26;

/// The relation kinds a body carries along when part of it is moved.
pub const FLOW: [RelationKind; 4] = [
    RelationKind::Calls,
    RelationKind::Accesses,
    RelationKind::References,
    RelationKind::Throws,
];

/// The overhead bounds of one moved callable, from its parameter count.
pub fn overhead_bounds(cx: &DetectCx<'_>, facts: &dyn Facts, callable: &str) -> (i64, i64) {
    let params = facts
        .entity(callable)
        .and_then(|e| members::arity(facts, cx.profiles.get(e.language), &e));
    match params {
        Some(p) => (MIN_GAP, BASE_GAP + PARAM_GAP * p as i64),
        None => (MIN_GAP, UNKNOWN_ARITY_GAP),
    }
}

/// Whether `gap` tokens of overhead is plausible for the moved pieces whose
/// bounds are given.
pub fn gap_fits(gap: i64, bounds: &[(i64, i64)]) -> bool {
    let (lo, hi) = bounds
        .iter()
        .fold((0, 0), |(l, h), (lo, hi)| (l + lo, h + hi));
    gap >= lo.max(MIN_GAP) && gap <= hi
}

/// Hamming distance between the SimHashes of two entities.
pub fn sim_distance(a: &EntityFacts<'_>, b: &EntityFacts<'_>) -> Option<u32> {
    let x = int(a.props.get(props::SIM))?;
    let y = int(b.props.get(props::SIM))?;
    Some(Fingerprint::distance(x as u64, y as u64))
}

/// The closest of several SimHash distances.
pub fn closest(distances: &[Option<u32>]) -> Option<u32> {
    distances.iter().flatten().copied().min()
}

/// Evidence for a SimHash distance: only a close one is reported.
pub fn similarity_evidence(distance: Option<u32>) -> Option<Evidence> {
    let d = distance.filter(|d| *d <= SIM_SUPPORT)?;
    Some(Evidence::valued(
        "fingerprint_similar",
        ((1.0 - f64::from(d) / 64.0) * 1000.0).round() / 1000.0,
    ))
}

/// Whether provenance is a resolved one (a scip index or a frontend).
pub fn strong(p: Provenance) -> bool {
    matches!(p, Provenance::Scip | Provenance::Frontend)
}

/// The weakest of several provenances.
pub fn weakest(ps: impl Iterator<Item = Provenance>) -> Option<Provenance> {
    fn rank(p: Provenance) -> u8 {
        match p {
            Provenance::Scip => 3,
            Provenance::Frontend => 2,
            Provenance::TreeSitter => 1,
            Provenance::Derived => 0,
        }
    }
    ps.min_by_key(|p| rank(*p))
}

/// Tokens of the entity `key` on a side's facts.
pub fn tokens_of(facts: &dyn Facts, key: &str) -> Option<i64> {
    facts.entity(key).as_ref().and_then(tokens)
}

/// The key a before entity has after: its match, or the rewritten key.
pub fn image_of(cx: &DetectCx<'_>, key: &str) -> String {
    cx.state
        .pairs
        .get(key)
        .cloned()
        .unwrap_or_else(|| cx.state.rewrite(key))
}

/// Relations of the before entity `from` that no longer start there and now
/// start at the after entity `to`: they moved with the code.
pub fn moved_relations(cx: &DetectCx<'_>, from: &str, to: &str) -> Relations {
    members::lost_relations(cx, from, &FLOW)
        .into_iter()
        .filter(|(kind, target, _)| {
            let image = image_of(cx, target);
            cx.after.outgoing(to, Some(kind)).any(|x| x.other == image)
        })
        .collect()
}

/// Relations of the after entity `to` that are new and that the before entity
/// `from` (a callable now inlined) had: they arrived with the code.
pub fn arrived_relations(cx: &DetectCx<'_>, from: &str, to: &str) -> Relations {
    members::gained_relations(cx, to, &FLOW)
        .into_iter()
        .filter(|(kind, target, _)| {
            cx.before.outgoing(from, Some(kind)).any(|x| {
                let image = image_of(cx, x.other);
                image == *target
            })
        })
        .collect()
}
