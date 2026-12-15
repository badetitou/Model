//! `collapse-hierarchy`: a type disappears into the subtypes that inherited
//! or implemented it: its members moved down to them or were already declared
//! there. The inverse of `extract-supertype`.

use std::collections::BTreeSet;

use model_core::{Provenance, RelationKind};
use model_diff::Facts;

use crate::ops::catalogue::{COLLAPSE_HIERARCHY, COLLAPSE_HIERARCHY_ALIASES, EXTRACT_SUPERTYPE};
use crate::ops::cx::{DetectCx, descendants};
use crate::ops::members::{self, Body, PairView, Relocation, worst_body};
use crate::ops::operator::Operator;
use crate::ops::types::{
    Alias, Binding, Candidate, Check, Confidence, Edit, Evidence, Explained, Needs, OperatorId,
    Phase, RoleClass, RoleSpec, Side, Tier, Tri,
};

pub struct CollapseHierarchy;

static ROLES: [RoleSpec; 5] = [
    RoleSpec {
        name: "removed",
        side: Side::Before,
        accepts: RoleClass::Type,
        many: false,
    },
    RoleSpec {
        name: "subtypes",
        side: Side::After,
        accepts: RoleClass::Type,
        many: true,
    },
    RoleSpec {
        name: "pushed",
        side: Side::Before,
        accepts: RoleClass::Callable,
        many: true,
    },
    RoleSpec {
        name: "pushed_to",
        side: Side::After,
        accepts: RoleClass::Callable,
        many: true,
    },
    RoleSpec {
        name: "mirrored",
        side: Side::Before,
        accepts: RoleClass::Callable,
        many: true,
    },
];

const KINDS: [RelationKind; 2] = [RelationKind::Inherits, RelationKind::Implements];

/// The matched types that lose their supertype link to `s`: `(before key,
/// after key, kind, provenance)`.
fn subtypes(cx: &DetectCx<'_>, s: &str) -> Vec<(String, String, RelationKind, Provenance)> {
    let mut out: Vec<_> = cx
        .diff
        .delta
        .relations_removed
        .iter()
        .filter(|r| r.to == s && KINDS.contains(&r.kind))
        .filter_map(|r| {
            let f = cx.state.pairs.get(&r.from)?;
            let e = cx.before.entity(&r.from)?;
            (cx.role_class(&e) == RoleClass::Type)
                .then(|| (r.from.clone(), f.clone(), r.kind.clone(), r.provenance))
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out.dedup_by(|a, b| a.0 == b.0);
    out
}

struct Shape {
    /// `(source member of the removed type, its new homes)`.
    pushed: Vec<(String, Vec<String>)>,
    mirrored: Vec<String>,
    bodies: Vec<Body>,
}

fn shape(cx: &DetectCx<'_>, s: &str, subs: &[(String, String, RelationKind, Provenance)]) -> Shape {
    let after = members::unmatched(cx, Side::After);
    let mut out = Shape {
        pushed: Vec::new(),
        mirrored: Vec::new(),
        bodies: Vec::new(),
    };
    let mut children: Vec<String> = cx.before.children(s).map(String::from).collect();
    children.sort();
    for c in children {
        if !cx.state.unmatched_before.contains(&c) {
            continue;
        }
        let Some(m) = members::member(cx, cx.before, &c) else {
            continue;
        };
        let mut homes = Vec::new();
        for (_, f, _, _) in subs {
            for a in after
                .iter()
                .filter(|a| &a.owner == f && a.name == m.name && a.class == m.class)
            {
                if let Some(v) = PairView::new(cx, &c, &a.key)
                    && v.plausible()
                {
                    homes.push(a.key.clone());
                    out.bodies.push(v.body);
                }
            }
        }
        if !homes.is_empty() {
            out.pushed.push((c, homes));
            continue;
        }
        let kept = subs.iter().any(|(_, f, _, _)| {
            cx.after.children(f).any(|k| {
                !cx.state.unmatched_after.contains(k)
                    && cx
                        .after
                        .entity(k)
                        .is_some_and(|e| e.name == m.name && cx.role_class(&e) == m.class)
            })
        });
        if kept {
            out.mirrored.push(c);
        }
    }
    out
}

/// The supertype the removed type had, now the subtypes' own: `(subtype
/// after key, kind, target after key)`.
fn handed_over(
    cx: &DetectCx<'_>,
    s: &str,
    subs: &[(String, String, RelationKind, Provenance)],
) -> Vec<(String, String, RelationKind, String, Provenance)> {
    let mut out = Vec::new();
    for (t, f, _, _) in subs {
        for (kind, x, p) in cx
            .diff
            .delta
            .relations_removed
            .iter()
            .filter(|r| r.from == s && KINDS.contains(&r.kind))
            .map(|r| (r.kind.clone(), r.to.clone(), r.provenance))
        {
            let Some(image) = cx.state.pairs.get(&x) else {
                continue;
            };
            let gained = members::gained_relations(cx, f, std::slice::from_ref(&kind))
                .into_iter()
                .any(|(_, to, _)| &to == image);
            if gained {
                out.push((t.clone(), f.clone(), kind, image.clone(), p));
            }
        }
    }
    out
}

impl Operator for CollapseHierarchy {
    fn id(&self) -> OperatorId {
        COLLAPSE_HIERARCHY
    }
    fn tier(&self) -> Tier {
        Tier::One
    }
    fn phase(&self) -> Phase {
        Phase::Member
    }
    fn roles(&self) -> &'static [RoleSpec] {
        &ROLES
    }
    fn aliases(&self) -> &'static [Alias] {
        &COLLAPSE_HIERARCHY_ALIASES
    }
    fn needs(&self) -> Needs {
        Needs {
            fingerprints: true,
            callers: None,
            parameters: false,
        }
    }

    fn detect(&self, cx: &DetectCx<'_>) -> Vec<Candidate> {
        let mut out = Vec::new();
        let targets: BTreeSet<&str> = cx
            .diff
            .delta
            .relations_removed
            .iter()
            .filter(|r| KINDS.contains(&r.kind))
            .map(|r| r.to.as_str())
            .collect();
        for s in cx
            .state
            .unmatched_before
            .iter()
            .filter(|s| targets.contains(s.as_str()))
        {
            let Some(se) = cx.before.entity(s) else {
                continue;
            };
            if se.external || cx.role_class(&se) != RoleClass::Type {
                continue;
            }
            let subs = subtypes(cx, s);
            if subs.is_empty() {
                continue;
            }
            let shape = shape(cx, s, &subs);
            let members_seen = shape.pushed.len() + shape.mirrored.len();
            let body = worst_body(shape.bodies.iter().copied());
            let weakest = subs
                .iter()
                .map(|x| x.3)
                .min_by_key(|p| match p {
                    Provenance::Scip => 3,
                    Provenance::Frontend => 2,
                    Provenance::TreeSitter => 1,
                    Provenance::Derived => 0,
                })
                .unwrap_or(Provenance::Derived);
            let mut evidence = vec![
                Evidence::counted("subtypes_lost", subs.len(), subs.len())
                    .with_provenance(weakest),
            ];
            if !shape.pushed.is_empty() {
                evidence.push(Evidence::counted(
                    "members_pushed_down",
                    shape.pushed.len(),
                    members_seen,
                ));
            }
            if !shape.mirrored.is_empty() {
                evidence.push(Evidence::counted(
                    "members_already_declared",
                    shape.mirrored.len(),
                    members_seen,
                ));
            }
            if let Some(b) = body
                && !shape.bodies.is_empty()
                && let Some(e) = b.evidence()
            {
                evidence.push(e);
            }
            let strong = !matches!(weakest, Provenance::TreeSitter | Provenance::Derived);
            let (confidence, approximate, score) = if members_seen == 0 {
                (Confidence::Low, true, 0.35)
            } else if strong && body == Some(Body::Equal) && shape.mirrored.is_empty() {
                (Confidence::Exact, false, 0.95)
            } else {
                (Confidence::Likely, !strong, 0.7)
            };
            let mut binding = Binding::new()
                .with("removed", Side::Before, s.clone())
                .with_many_shared(
                    "subtypes",
                    Side::After,
                    subs.iter().map(|x| x.1.clone()).collect(),
                );
            if !shape.pushed.is_empty() {
                let mut to: Vec<String> = shape
                    .pushed
                    .iter()
                    .flat_map(|(_, h)| h.iter().cloned())
                    .collect();
                to.sort();
                to.dedup();
                binding = binding
                    .with_many(
                        "pushed",
                        Side::Before,
                        shape.pushed.iter().map(|(c, _)| c.clone()).collect(),
                    )
                    .with_many("pushed_to", Side::After, to);
            }
            if !shape.mirrored.is_empty() {
                binding = binding.with_many("mirrored", Side::Before, shape.mirrored.clone());
            }
            out.push(
                Candidate {
                    operator: COLLAPSE_HIERARCHY,
                    binding,
                    evidence,
                    score,
                    confidence,
                    approximate,
                }
                .normalise(),
            );
        }
        out
    }

    fn precondition(&self, state: &dyn Facts, b: &Binding) -> Check {
        let Some(s) = b.first("removed") else {
            return Check::Unchecked("binding has no removed type");
        };
        let mut failed = Vec::new();
        if state.entity(s).is_none() {
            failed.push(format!("type `{s}` does not exist"));
        }
        for m in b.get("pushed").iter().chain(b.get("mirrored")) {
            if state.entity(m).is_none() {
                failed.push(format!("member `{m}` does not exist"));
            }
        }
        if failed.is_empty() {
            Check::Held
        } else {
            Check::Failed(failed)
        }
    }

    fn postcondition(&self, after: &dyn Facts, b: &Binding) -> Check {
        let missing: Vec<String> = b
            .get("pushed_to")
            .iter()
            .filter(|k| after.entity(k).is_none())
            .map(|k| format!("member `{k}` does not exist"))
            .collect();
        if missing.is_empty() {
            Check::Held
        } else {
            Check::Failed(missing)
        }
    }

    fn explains(&self, cx: &DetectCx<'_>, b: &Binding) -> Explained {
        let mut e = Explained::default();
        let Some(s) = b.first("removed") else {
            return e;
        };
        e.removed(s);
        let subs = subtypes(cx, s);
        for g in groups(cx, b) {
            let ex = Relocation {
                sources: vec![g.0],
                targets: g.1,
            }
            .explained(cx);
            e.items.extend(ex.items);
            e.shared.extend(ex.shared);
        }
        for c in b.get("mirrored") {
            e.removed(c);
            for d in descendants(cx.before, c) {
                e.removed(&d);
            }
        }
        for (t, f, kind, _) in &subs {
            e.relation_removed(t, kind, s);
            let mut sink = Vec::new();
            members::owner_fingerprints(cx, t, f, &mut e, &mut sink);
        }
        for (_, f, kind, y, _) in handed_over(cx, s, &subs) {
            e.relation_added(&f, &kind, &y);
        }
        e
    }

    fn edits(&self, cx: &DetectCx<'_>, b: &Binding) -> Vec<Edit> {
        let mut edits = Vec::new();
        let Some(s) = b.first("removed") else {
            return edits;
        };
        let subs = subtypes(cx, s);
        for g in groups(cx, b) {
            edits.extend(
                Relocation {
                    sources: vec![g.0],
                    targets: g.1,
                }
                .edits(cx),
            );
        }
        edits.push(Edit::Remove { key: s.to_string() });
        for d in descendants(cx.before, s) {
            if b.get("mirrored").iter().any(|m| d.starts_with(m.as_str())) {
                edits.push(Edit::Remove { key: d });
            }
        }
        for (t, _, kind, _) in &subs {
            edits.push(Edit::RemoveRelation {
                from: t.clone(),
                kind: kind.clone(),
                to: s.to_string(),
            });
        }
        for (t, _, kind, y, _) in handed_over(cx, s, &subs) {
            edits.push(Edit::AddRelation {
                from: t,
                kind,
                to: members::overlay_key(cx, &y),
            });
        }
        let mut sink = Explained::default();
        for (t, f, _, _) in &subs {
            members::owner_fingerprints(cx, t, f, &mut sink, &mut edits);
        }
        edits
    }

    fn inverse(&self, b: &Binding) -> Option<(OperatorId, Binding)> {
        let s = b.first("removed")?;
        Some((
            EXTRACT_SUPERTYPE,
            Binding::new()
                .with_many_shared("subtypes", Side::Before, b.get("subtypes").to_vec())
                .with("extracted", Side::After, s),
        ))
    }

    fn preserves_behaviour(&self, _cx: &DetectCx<'_>, _b: &Binding) -> (Tri, String) {
        (
            Tri::Unknown,
            "hierarchy collapse: no resolved-reference check of the callers".to_string(),
        )
    }
}

/// `(source, targets)` of each member of the removed type that moved down.
fn groups(cx: &DetectCx<'_>, b: &Binding) -> Vec<(String, Vec<String>)> {
    b.get("pushed")
        .iter()
        .filter_map(|c| {
            let ce = cx.before.entity(c)?;
            let targets: Vec<String> = b
                .get("pushed_to")
                .iter()
                .filter(|t| {
                    cx.after
                        .entity(t)
                        .is_some_and(|e| e.name == ce.name && e.kind_name == ce.kind_name)
                })
                .cloned()
                .collect();
            (!targets.is_empty()).then(|| (c.clone(), targets))
        })
        .collect()
}
