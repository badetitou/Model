//! Extract and inline a callable, shared by the four operators that name them
//! (`extract-callable`, `extract-and-move-callable`, `inline-callable`,
//! `move-and-inline-callable`; design §3.4).
//!
//! The evidence is a token budget. A callable `S` that hands code to a new
//! callable `N` it now calls changes by `-(body moved) + (call site)`, and `N`
//! costs `(body moved) + (declaration)`: so `tokens(N) - shrink(S)` is the
//! call site plus the declaration, bounded by the parameters of `N`
//! (`tier2::overhead_bounds`). The caller may even grow (a call costs more
//! than the one-line body it replaces). `inline` is the inverse (a removed `R`
//! whose callers changed). Bodies are never compared token by token, so a
//! step is never `exact`.

use std::collections::{BTreeMap, BTreeSet};

use model_core::{Provenance, RelationKind};
use model_diff::Facts;

use super::cx::{DetectCx, descendants};
use super::members::{self, new_entity, tokens};
use super::tier2::{
    arrived_relations, closest, gap_fits, moved_relations, overhead_bounds, sim_distance,
    similarity_evidence, strong, tokens_of, weakest,
};
use super::types::{
    Binding, Candidate, Check, Confidence, Edit, Evidence, Explained, OperatorId, RoleClass,
    RoleSpec, Side,
};

pub static EXTRACT_ROLES: [RoleSpec; 3] = [
    RoleSpec {
        name: "caller",
        side: Side::Before,
        accepts: RoleClass::Callable,
        many: false,
    },
    RoleSpec {
        name: "caller_after",
        side: Side::After,
        accepts: RoleClass::Callable,
        many: false,
    },
    RoleSpec {
        name: "extracted",
        side: Side::After,
        accepts: RoleClass::Callable,
        many: false,
    },
];

pub static INLINE_ROLES: [RoleSpec; 3] = [
    RoleSpec {
        name: "inlined",
        side: Side::Before,
        accepts: RoleClass::Callable,
        many: false,
    },
    RoleSpec {
        name: "callers",
        side: Side::Before,
        accepts: RoleClass::Callable,
        many: true,
    },
    RoleSpec {
        name: "callers_after",
        side: Side::After,
        accepts: RoleClass::Callable,
        many: true,
    },
];

fn calls() -> RelationKind {
    RelationKind::Calls
}

/// A new callable `n` that a matched callable now calls, and what it took.
#[derive(Debug, Clone)]
struct Extraction {
    s_before: String,
    s_after: String,
    n: String,
    provenance: Provenance,
    gap: i64,
    distance: Option<u32>,
    /// `n` lives in another type than the caller.
    other_owner: bool,
}

fn extractions(cx: &DetectCx<'_>) -> Vec<Extraction> {
    // New callables with a token count, and who now calls them.
    let mut by_caller: BTreeMap<String, Vec<(String, Provenance)>> = BTreeMap::new();
    for m in members::unmatched(cx, Side::After) {
        if m.class != RoleClass::Callable || tokens_of(cx.after, &m.key).is_none() {
            continue;
        }
        for r in cx.after.incoming(&m.key, Some(&calls())) {
            if r.other != m.key {
                by_caller
                    .entry(r.other.to_string())
                    .or_default()
                    .push((m.key.clone(), r.provenance));
            }
        }
    }
    let mut out = Vec::new();
    for (s_after, news) in by_caller {
        let Some(s_before) = cx.state.reverse.get(&s_after) else {
            continue;
        };
        let (Some(sb), Some(sa)) = (cx.before.entity(s_before), cx.after.entity(&s_after)) else {
            continue;
        };
        let (Some(tb), Some(ta)) = (tokens(&sb), tokens(&sa)) else {
            continue;
        };
        if cx.role_class(&sb) != RoleClass::Callable {
            continue;
        }
        let shrink = tb - ta;
        let total: i64 = news
            .iter()
            .filter_map(|(n, _)| tokens_of(cx.after, n))
            .sum();
        let bounds: Vec<(i64, i64)> = news
            .iter()
            .map(|(n, _)| overhead_bounds(cx, cx.after, n))
            .collect();
        let group_fits = gap_fits(total - shrink, &bounds);
        for (n, provenance) in &news {
            let Some(ne) = cx.after.entity(n) else {
                continue;
            };
            let tn = tokens_of(cx.after, n).unwrap_or(0);
            let alone = gap_fits(tn - shrink, &[overhead_bounds(cx, cx.after, n)]);
            if !(alone || group_fits) {
                continue;
            }
            let distance = closest(&[sim_distance(&sb, &sa), sim_distance(&sb, &ne)]);
            out.push(Extraction {
                s_before: s_before.clone(),
                s_after: s_after.clone(),
                n: n.clone(),
                provenance: *provenance,
                gap: if alone { tn - shrink } else { total - shrink },
                distance,
                other_owner: ne.parent != sa.parent,
            });
        }
    }
    out.sort_by(|a, b| (&a.s_before, &a.n).cmp(&(&b.s_before, &b.n)));
    out
}

/// Candidates of `extract-callable` (`composite == false`) or
/// `extract-and-move-callable`.
pub fn detect_extract(cx: &DetectCx<'_>, op: OperatorId, composite: bool) -> Vec<Candidate> {
    extractions(cx)
        .into_iter()
        .filter(|x| x.other_owner == composite)
        .map(|x| {
            let mut evidence = vec![
                Evidence::counted("callable_extracted_and_called", 1, 1)
                    .with_provenance(x.provenance),
                Evidence::counted("token_budget_fits", 1, 1)
                    .with_detail("overhead_tokens", x.gap.to_string()),
            ];
            let support = similarity_evidence(x.distance);
            let supported = support.is_some();
            evidence.extend(support);
            let (confidence, score) = if strong(x.provenance) {
                (Confidence::Likely, 0.7)
            } else if supported {
                (Confidence::Likely, 0.6)
            } else {
                (Confidence::Low, 0.35)
            };
            Candidate {
                operator: op,
                binding: Binding::new()
                    .with_shared("caller", Side::Before, x.s_before)
                    .with_shared("caller_after", Side::After, x.s_after)
                    .with("extracted", Side::After, x.n),
                evidence,
                score,
                confidence,
                approximate: true,
            }
            .normalise()
        })
        .collect()
}

pub fn extract_precondition(state: &dyn Facts, b: &Binding) -> Check {
    let (Some(s), Some(n)) = (b.first("caller"), b.first("extracted")) else {
        return Check::Unchecked("binding has no caller and extracted callable");
    };
    let mut failed = Vec::new();
    if state.entity(s).is_none() {
        failed.push(format!("callable `{s}` does not exist"));
    }
    if state.entity(n).is_some() {
        failed.push(format!("callable `{n}` already exists"));
    }
    if failed.is_empty() {
        Check::Held
    } else {
        Check::Failed(failed)
    }
}

pub fn extract_postcondition(after: &dyn Facts, b: &Binding) -> Check {
    let (Some(s), Some(n)) = (b.first("caller_after"), b.first("extracted")) else {
        return Check::Unchecked("binding has no caller and extracted callable");
    };
    if after.entity(n).is_none() {
        return Check::Failed(vec![format!("callable `{n}` does not exist")]);
    }
    if !after.outgoing(s, Some(&calls())).any(|r| r.other == n) {
        return Check::Failed(vec![format!("`{s}` does not call `{n}`")]);
    }
    Check::Held
}

/// `(n, its added descendants)`.
fn new_subtree(cx: &DetectCx<'_>, n: &str) -> Vec<String> {
    std::iter::once(n.to_string())
        .chain(
            descendants(cx.after, n)
                .into_iter()
                .filter(|d| cx.state.unmatched_after.contains(d)),
        )
        .collect()
}

pub fn extract_explains(cx: &DetectCx<'_>, b: &Binding) -> Explained {
    let mut e = Explained::default();
    let (Some(sb), Some(sa), Some(n)) = (
        b.first("caller"),
        b.first("caller_after"),
        b.first("extracted"),
    ) else {
        return e;
    };
    for k in new_subtree(cx, n) {
        e.added(&k);
    }
    for (kind, to, _) in moved_relations(cx, sb, n) {
        e.relation_removed(sb, &kind, &to);
    }
    let mut sink = Vec::new();
    members::owner_fingerprints(cx, sb, sa, &mut e, &mut sink);
    other_owner_fingerprints(cx, sa, n, &mut e, &mut sink);
    e
}

/// The type that now holds the extracted callable changed with it.
fn other_owner_fingerprints(
    cx: &DetectCx<'_>,
    s_after: &str,
    n: &str,
    ex: &mut Explained,
    edits: &mut Vec<Edit>,
) {
    let owner = cx.after.entity(n).and_then(|e| e.parent.map(String::from));
    let same = owner.as_deref() == cx.after.entity(s_after).and_then(|e| e.parent);
    if let Some(oa) = owner
        && !same
        && let Some(ob) = cx.state.reverse.get(&oa)
    {
        members::ancestor_fingerprints(cx, ob, &oa, &BTreeSet::new(), ex, edits);
    }
}

pub fn extract_edits(cx: &DetectCx<'_>, b: &Binding) -> Vec<Edit> {
    let mut edits = Vec::new();
    let (Some(sb), Some(sa), Some(n)) = (
        b.first("caller"),
        b.first("caller_after"),
        b.first("extracted"),
    ) else {
        return edits;
    };
    for k in new_subtree(cx, n) {
        if let Some(entity) = new_entity(cx.after, &k) {
            edits.push(Edit::Add { key: k, entity });
        }
    }
    edits.push(Edit::AddRelation {
        from: sb.to_string(),
        kind: calls(),
        to: n.to_string(),
    });
    for (kind, to, _) in moved_relations(cx, sb, n) {
        edits.push(Edit::RemoveRelation {
            from: sb.to_string(),
            kind,
            to,
        });
    }
    let mut sink = Explained::default();
    members::owner_fingerprints(cx, sb, sa, &mut sink, &mut edits);
    other_owner_fingerprints(cx, sa, n, &mut sink, &mut edits);
    edits
}

pub fn extract_inverse(inverse: OperatorId, b: &Binding) -> Option<(OperatorId, Binding)> {
    let (s, sa, n) = (
        b.first("caller")?,
        b.first("caller_after")?,
        b.first("extracted")?,
    );
    Some((
        inverse,
        Binding::new()
            .with("inlined", Side::Before, n)
            .with_many_shared("callers", Side::Before, vec![sa.to_string()])
            .with_many_shared("callers_after", Side::After, vec![s.to_string()]),
    ))
}

// ---- inline ----

/// A removed callable `r` and the matched callables that grew by it.
#[derive(Debug, Clone)]
struct Inlining {
    r: String,
    callers: Vec<(String, String)>,
    gaps: Vec<i64>,
    complete: bool,
    provenance: Provenance,
    distance: Option<u32>,
    other_owner: bool,
}

fn inlinings(cx: &DetectCx<'_>) -> Vec<Inlining> {
    let mut out = Vec::new();
    for m in members::unmatched(cx, Side::Before) {
        if m.class != RoleClass::Callable {
            continue;
        }
        let Some(tr) = tokens_of(cx.before, &m.key) else {
            continue;
        };
        let owner_after = cx.state.pairs.get(&m.owner);
        let mut callers = Vec::new();
        let mut gaps = Vec::new();
        let mut provenances = Vec::new();
        let mut distances = Vec::new();
        let mut other_owner = false;
        let mut total = 0usize;
        let mut incoming: Vec<(String, Provenance)> = cx
            .before
            .incoming(&m.key, Some(&calls()))
            .filter(|r| r.other != m.key)
            .map(|r| (r.other.to_string(), r.provenance))
            .collect();
        incoming.sort();
        incoming.dedup();
        for (c, p) in incoming {
            // A caller that disappears with the callable is not a caller.
            let Some(c_after) = cx.state.pairs.get(&c) else {
                continue;
            };
            total += 1;
            let (Some(cb), Some(ca)) = (cx.before.entity(&c), cx.after.entity(c_after)) else {
                continue;
            };
            let (Some(tb), Some(ta)) = (tokens(&cb), tokens(&ca)) else {
                continue;
            };
            if cx.role_class(&cb) != RoleClass::Callable {
                continue;
            }
            // The call must be gone.
            if cx
                .after
                .outgoing(c_after, Some(&calls()))
                .any(|x| x.other == m.key)
            {
                continue;
            }
            let gap = tr - (ta - tb);
            if !gap_fits(gap, &[overhead_bounds(cx, cx.before, &m.key)]) {
                continue;
            }
            callers.push((c.clone(), c_after.clone()));
            gaps.push(gap);
            provenances.push(p);
            distances.push(sim_distance(&cb, &ca));
            distances.push(cx.before.entity(&m.key).and_then(|r| sim_distance(&r, &ca)));
            other_owner |= ca.parent != owner_after.map(String::as_str);
        }
        if callers.is_empty() {
            continue;
        }
        out.push(Inlining {
            r: m.key.clone(),
            complete: callers.len() == total,
            callers,
            gaps,
            provenance: weakest(provenances.into_iter()).unwrap_or(Provenance::Derived),
            distance: closest(&distances),
            other_owner,
        });
    }
    out
}

/// Candidates of `inline-callable` (`composite == false`) or
/// `move-and-inline-callable`.
pub fn detect_inline(cx: &DetectCx<'_>, op: OperatorId, composite: bool) -> Vec<Candidate> {
    inlinings(cx)
        .into_iter()
        .filter(|x| x.other_owner == composite)
        .map(|x| {
            let mut evidence = vec![
                Evidence::counted("callers_grew_by_callable", x.callers.len(), x.callers.len())
                    .with_provenance(x.provenance),
                Evidence::counted("token_budget_fits", x.callers.len(), x.callers.len())
                    .with_detail(
                        "overhead_tokens",
                        x.gaps
                            .iter()
                            .map(i64::to_string)
                            .collect::<Vec<_>>()
                            .join(","),
                    ),
            ];
            let support = similarity_evidence(x.distance);
            let supported = support.is_some();
            evidence.extend(support);
            let (mut confidence, score) = if strong(x.provenance) {
                (Confidence::Likely, 0.7)
            } else if supported {
                (Confidence::Likely, 0.6)
            } else {
                (Confidence::Low, 0.35)
            };
            if !x.complete {
                confidence = confidence.min(Confidence::Low);
                evidence.push(Evidence::new("some_callers_unaccounted"));
            }
            Candidate {
                operator: op,
                binding: Binding::new()
                    .with("inlined", Side::Before, x.r)
                    .with_many_shared(
                        "callers",
                        Side::Before,
                        x.callers.iter().map(|c| c.0.clone()).collect(),
                    )
                    .with_many_shared(
                        "callers_after",
                        Side::After,
                        x.callers.iter().map(|c| c.1.clone()).collect(),
                    ),
                evidence,
                score,
                confidence,
                approximate: true,
            }
            .normalise()
        })
        .collect()
}

pub fn inline_precondition(state: &dyn Facts, b: &Binding) -> Check {
    let Some(r) = b.first("inlined") else {
        return Check::Unchecked("binding has no inlined callable");
    };
    if state.entity(r).is_none() {
        return Check::Failed(vec![format!("callable `{r}` does not exist")]);
    }
    Check::Held
}

pub fn inline_postcondition(after: &dyn Facts, b: &Binding) -> Check {
    let Some(r) = b.first("inlined") else {
        return Check::Unchecked("binding has no inlined callable");
    };
    if after.entity(r).is_some() {
        return Check::Failed(vec![format!("callable `{r}` still exists")]);
    }
    Check::Held
}

fn subtree_before(cx: &DetectCx<'_>, r: &str) -> Vec<String> {
    std::iter::once(r.to_string())
        .chain(
            descendants(cx.before, r)
                .into_iter()
                .filter(|d| cx.state.unmatched_before.contains(d)),
        )
        .collect()
}

pub fn inline_explains(cx: &DetectCx<'_>, b: &Binding) -> Explained {
    let mut e = Explained::default();
    let Some(r) = b.first("inlined") else {
        return e;
    };
    for k in subtree_before(cx, r) {
        e.removed(&k);
    }
    let mut sink = Vec::new();
    inline_callers(cx, b, &mut e, &mut sink);
    e
}

fn inline_callers(cx: &DetectCx<'_>, b: &Binding, ex: &mut Explained, edits: &mut Vec<Edit>) {
    let Some(r) = b.first("inlined") else {
        return;
    };
    for (cb, ca) in b.get("callers").iter().zip(b.get("callers_after")) {
        let arrived = arrived_relations(cx, r, ca);
        members::relation_change(cx, cb, ca, &[], &arrived, ex, edits);
        members::owner_fingerprints(cx, cb, ca, ex, edits);
    }
    // The type that held the callable lost its tokens.
    if let Some(ob) = cx.before.entity(r).and_then(|e| e.parent.map(String::from))
        && let Some(oa) = cx.state.pairs.get(&ob)
    {
        members::ancestor_fingerprints(cx, &ob, oa, &BTreeSet::new(), ex, edits);
    }
}

pub fn inline_edits(cx: &DetectCx<'_>, b: &Binding) -> Vec<Edit> {
    let mut edits = Vec::new();
    let Some(r) = b.first("inlined") else {
        return edits;
    };
    for k in subtree_before(cx, r) {
        edits.push(Edit::Remove { key: k });
    }
    let mut sink = Explained::default();
    inline_callers(cx, b, &mut sink, &mut edits);
    edits
}

pub fn inline_inverse(inverse: OperatorId, b: &Binding) -> Option<(OperatorId, Binding)> {
    let r = b.first("inlined")?;
    let (cb, ca) = (b.get("callers").first()?, b.get("callers_after").first()?);
    Some((
        inverse,
        Binding::new()
            .with_shared("caller", Side::Before, ca.clone())
            .with_shared("caller_after", Side::After, cb.clone())
            .with("extracted", Side::After, r),
    ))
}

pub const EXTRACT_REASON: &str =
    "extraction: the extracted code is judged by token counts, not compared to what was cut";
pub const INLINE_REASON: &str =
    "inlining: the inlined code is judged by token counts, not compared to what was pasted";
