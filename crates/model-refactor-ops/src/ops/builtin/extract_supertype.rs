//! `extract-supertype`: a new type that existing types now inherit or
//! implement, possibly receiving members pulled up from them or declaring the
//! ones they keep. The new type's archetype chooses the catalogue name
//! (interface versus class).

use std::collections::BTreeSet;

use model_core::{EntityKind, Provenance, RelationKind};
use model_diff::Facts;

use crate::ops::catalogue::{COLLAPSE_HIERARCHY, EXTRACT_SUPERTYPE, EXTRACT_SUPERTYPE_ALIASES};
use crate::ops::cx::{DetectCx, descendants};
use crate::ops::members::{self, Body, PairView, Relocation, new_entity, worst_body};
use crate::ops::operator::Operator;
use crate::ops::types::{
    Alias, Binding, Candidate, Catalogue, Check, Confidence, Edit, Evidence, Explained, Needs,
    OperatorId, Phase, RoleClass, RoleSpec, Side, Tier, Tri,
};

pub struct ExtractSupertype;

static ROLES: [RoleSpec; 5] = [
    RoleSpec {
        name: "subtypes",
        side: Side::Before,
        accepts: RoleClass::Type,
        many: true,
    },
    RoleSpec {
        name: "extracted",
        side: Side::After,
        accepts: RoleClass::Type,
        many: false,
    },
    RoleSpec {
        name: "pulled",
        side: Side::Before,
        accepts: RoleClass::Callable,
        many: true,
    },
    RoleSpec {
        name: "pulled_to",
        side: Side::After,
        accepts: RoleClass::Callable,
        many: true,
    },
    RoleSpec {
        name: "mirrored",
        side: Side::After,
        accepts: RoleClass::Callable,
        many: true,
    },
];

const KINDS: [RelationKind; 2] = [RelationKind::Inherits, RelationKind::Implements];

/// The existing types that gain a supertype link to `n`: `(before key, after
/// key, kind, provenance)`.
fn subtypes(cx: &DetectCx<'_>, n: &str) -> Vec<(String, String, RelationKind, Provenance)> {
    let mut out: Vec<_> = cx
        .diff
        .delta
        .relations_added
        .iter()
        .filter(|r| r.to == n && KINDS.contains(&r.kind))
        .filter_map(|r| {
            let t = cx.state.reverse.get(&r.from)?;
            let e = cx.before.entity(t)?;
            (cx.role_class(&e) == RoleClass::Type)
                .then(|| (t.clone(), r.from.clone(), r.kind.clone(), r.provenance))
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out.dedup_by(|a, b| a.0 == b.0);
    out
}

/// What the new type's members are: pulled from the subtypes (after member,
/// its sources) or mirrored (a member the subtypes keep).
struct Shape {
    pulled: Vec<(String, Vec<String>)>,
    mirrored: Vec<String>,
    bodies: Vec<Body>,
}

fn shape(cx: &DetectCx<'_>, n: &str, subs: &[(String, String, RelationKind, Provenance)]) -> Shape {
    let before = members::unmatched(cx, Side::Before);
    let mut s = Shape {
        pulled: Vec::new(),
        mirrored: Vec::new(),
        bodies: Vec::new(),
    };
    let mut children: Vec<String> = cx.after.children(n).map(String::from).collect();
    children.sort();
    for c in children {
        if !cx.state.unmatched_after.contains(&c) {
            continue;
        }
        let Some(m) = members::member(cx, cx.after, &c) else {
            continue;
        };
        let mut sources = Vec::new();
        for (t, _, _, _) in subs {
            for b in before
                .iter()
                .filter(|b| &b.owner == t && b.name == m.name && b.class == m.class)
            {
                if let Some(v) = PairView::new(cx, &b.key, &c)
                    && v.plausible()
                {
                    sources.push(b.key.clone());
                    s.bodies.push(v.body);
                }
            }
        }
        if !sources.is_empty() {
            s.pulled.push((c, sources));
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
            s.mirrored.push(c);
        }
    }
    s
}

/// `(T, X)` pairs: the subtype's former supertype `X` that the new type took
/// over (`rel-` and the matching `rel+` from `n`).
fn taken_over(
    cx: &DetectCx<'_>,
    n: &str,
    subs: &[(String, String, RelationKind, Provenance)],
) -> Vec<(String, RelationKind, String, Provenance)> {
    let mut out = Vec::new();
    for (t, _, _, _) in subs {
        for (kind, x, p) in members::lost_relations(cx, t, &KINDS) {
            let image = cx.state.pairs.get(&x).cloned();
            let transferred = cx.diff.delta.relations_added.iter().any(|r| {
                r.from == n && r.kind == kind && Some(&r.to) == image.as_ref()
            });
            if transferred {
                out.push((t.clone(), kind, x, p));
            }
        }
    }
    out
}

impl Operator for ExtractSupertype {
    fn id(&self) -> OperatorId {
        EXTRACT_SUPERTYPE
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
        &EXTRACT_SUPERTYPE_ALIASES
    }
    fn needs(&self) -> Needs {
        Needs {
            fingerprints: true,
            callers: None,
            parameters: false,
        }
    }

    fn alias_applies(
        &self,
        alias: &Alias,
        _before: &dyn Facts,
        after: &dyn Facts,
        b: &Binding,
    ) -> bool {
        let interface = b
            .first("extracted")
            .and_then(|k| after.entity(k))
            .is_some_and(|e| matches!(e.kind, EntityKind::Interface | EntityKind::Trait));
        let name = alias.name;
        if interface {
            name != "Extract Superclass" || alias.catalogue == Catalogue::RefDiff
        } else {
            name != "Extract Interface"
        }
    }

    fn detect(&self, cx: &DetectCx<'_>) -> Vec<Candidate> {
        let mut out = Vec::new();
        // Only types that an existing type now inherits or implements.
        let targets: BTreeSet<&str> = cx
            .diff
            .delta
            .relations_added
            .iter()
            .filter(|r| KINDS.contains(&r.kind))
            .map(|r| r.to.as_str())
            .collect();
        for n in cx
            .state
            .unmatched_after
            .iter()
            .filter(|n| targets.contains(n.as_str()))
        {
            let Some(ne) = cx.after.entity(n) else {
                continue;
            };
            if ne.external || cx.role_class(&ne) != RoleClass::Type {
                continue;
            }
            let subs = subtypes(cx, n);
            if subs.is_empty() {
                continue;
            }
            let shape = shape(cx, n, &subs);
            let evidence_members = shape.pulled.len() + shape.mirrored.len();
            let body = worst_body(shape.bodies.iter().copied());
            let weakest = subs
                .iter()
                .map(|s| s.3)
                .min_by_key(|p| match p {
                    Provenance::Scip => 3,
                    Provenance::Frontend => 2,
                    Provenance::TreeSitter => 1,
                    Provenance::Derived => 0,
                })
                .unwrap_or(Provenance::Derived);
            let mut evidence = vec![
                Evidence::counted("subtypes_gained", subs.len(), subs.len())
                    .with_provenance(weakest),
            ];
            if !shape.pulled.is_empty() {
                evidence.push(Evidence::counted(
                    "members_pulled_up",
                    shape.pulled.len(),
                    shape.pulled.len() + shape.mirrored.len(),
                ));
            }
            if !shape.mirrored.is_empty() {
                evidence.push(Evidence::counted(
                    "members_declared",
                    shape.mirrored.len(),
                    shape.pulled.len() + shape.mirrored.len(),
                ));
            }
            let strong = !matches!(weakest, Provenance::TreeSitter | Provenance::Derived);
            let handed = taken_over(cx, n, &subs);
            if !handed.is_empty() {
                evidence.push(Evidence::counted(
                    "supertype_taken_over",
                    handed.len(),
                    handed.len(),
                ));
            }
            let (confidence, approximate, score) = if evidence_members == 0 && handed.is_empty() {
                (Confidence::Low, true, 0.35)
            } else if evidence_members == 0 {
                (Confidence::Likely, !strong, 0.6)
            } else if strong && body == Some(Body::Equal) && shape.mirrored.is_empty() {
                (Confidence::Exact, false, 0.95)
            } else {
                (Confidence::Likely, !strong, 0.7)
            };
            if let Some(b) = body
                && !shape.bodies.is_empty()
                && let Some(e) = b.evidence()
            {
                evidence.push(e);
            }
            let mut binding = Binding::new()
                .with_many_shared(
                    "subtypes",
                    Side::Before,
                    subs.iter().map(|s| s.0.clone()).collect(),
                )
                .with("extracted", Side::After, n.clone());
            let pulled_from: Vec<String> = shape
                .pulled
                .iter()
                .flat_map(|(_, s)| s.iter().cloned())
                .collect();
            if !pulled_from.is_empty() {
                binding = binding
                    .with_many("pulled", Side::Before, pulled_from)
                    .with_many(
                        "pulled_to",
                        Side::After,
                        shape.pulled.iter().map(|(c, _)| c.clone()).collect(),
                    );
            }
            if !shape.mirrored.is_empty() {
                binding = binding.with_many("mirrored", Side::After, shape.mirrored.clone());
            }
            out.push(
                Candidate {
                    operator: EXTRACT_SUPERTYPE,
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
        let mut failed = Vec::new();
        for t in b.get("subtypes") {
            if state.entity(t).is_none() {
                failed.push(format!("subtype `{t}` does not exist"));
            }
        }
        for s in b.get("pulled") {
            if state.entity(s).is_none() {
                failed.push(format!("member `{s}` does not exist"));
            }
        }
        match b.first("extracted") {
            Some(n) if state.entity(n).is_some() => {
                failed.push(format!("type `{n}` already exists"));
            }
            Some(_) => {}
            None => return Check::Unchecked("binding has no extracted type"),
        }
        if failed.is_empty() {
            Check::Held
        } else {
            Check::Failed(failed)
        }
    }

    fn postcondition(&self, after: &dyn Facts, b: &Binding) -> Check {
        let Some(n) = b.first("extracted") else {
            return Check::Unchecked("binding has no extracted type");
        };
        if after.entity(n).is_none() {
            return Check::Failed(vec![format!("type `{n}` does not exist")]);
        }
        Check::Held
    }

    fn explains(&self, cx: &DetectCx<'_>, b: &Binding) -> Explained {
        let mut e = Explained::default();
        let Some(n) = b.first("extracted") else {
            return e;
        };
        e.added(n);
        let subs = subtypes(cx, n);
        for g in groups(cx, b) {
            let r = Relocation {
                sources: g.0,
                targets: vec![g.1],
            };
            let ex = r.explained(cx);
            e.items.extend(ex.items);
            e.shared.extend(ex.shared);
        }
        for c in b.get("mirrored") {
            e.added(c);
            for d in descendants(cx.after, c) {
                e.added(&d);
            }
        }
        for (t, f, kind, _) in &subs {
            e.relation_added(f, kind, n);
            let mut sink = Vec::new();
            members::owner_fingerprints(cx, t, f, &mut e, &mut sink);
        }
        for (t, kind, x, _) in taken_over(cx, n, &subs) {
            e.relation_removed(&t, &kind, &x);
        }
        e
    }

    fn edits(&self, cx: &DetectCx<'_>, b: &Binding) -> Vec<Edit> {
        let mut edits = Vec::new();
        let Some(n) = b.first("extracted") else {
            return edits;
        };
        if let Some(entity) = new_entity(cx.after, n) {
            edits.push(Edit::Add {
                key: n.to_string(),
                entity,
            });
        }
        let subs = subtypes(cx, n);
        for (t, _, kind, _) in &subs {
            edits.push(Edit::AddRelation {
                from: t.clone(),
                kind: kind.clone(),
                to: n.to_string(),
            });
        }
        for g in groups(cx, b) {
            edits.extend(
                Relocation {
                    sources: g.0,
                    targets: vec![g.1],
                }
                .edits(cx),
            );
        }
        for c in b.get("mirrored") {
            for k in std::iter::once(c.clone()).chain(descendants(cx.after, c)) {
                if let Some(entity) = new_entity(cx.after, &k) {
                    edits.push(Edit::Add { key: k, entity });
                }
            }
        }
        let mut sink = Explained::default();
        for (t, f, _, _) in &subs {
            members::owner_fingerprints(cx, t, f, &mut sink, &mut edits);
        }
        for (t, kind, x, _) in taken_over(cx, n, &subs) {
            edits.push(Edit::RemoveRelation {
                from: t,
                kind,
                to: x,
            });
        }
        edits
    }

    fn inverse(&self, b: &Binding) -> Option<(OperatorId, Binding)> {
        let n = b.first("extracted")?;
        Some((
            COLLAPSE_HIERARCHY,
            Binding::new()
                .with("removed", Side::Before, n)
                .with_many_shared("subtypes", Side::After, b.get("subtypes").to_vec()),
        ))
    }

    fn preserves_behaviour(&self, _cx: &DetectCx<'_>, _b: &Binding) -> (Tri, String) {
        (
            Tri::Unknown,
            "supertype extraction: no resolved-reference check of the callers".to_string(),
        )
    }
}

/// `(sources, target)` of each member the new type received, by name.
fn groups(cx: &DetectCx<'_>, b: &Binding) -> Vec<(Vec<String>, String)> {
    let pulled: BTreeSet<&String> = b.get("pulled").iter().collect();
    b.get("pulled_to")
        .iter()
        .filter_map(|c| {
            let ce = cx.after.entity(c)?;
            let sources: Vec<String> = pulled
                .iter()
                .filter(|s| {
                    cx.before
                        .entity(s)
                        .is_some_and(|e| e.name == ce.name && e.kind_name == ce.kind_name)
                })
                .map(|s| (*s).clone())
                .collect();
            (!sources.is_empty()).then(|| (sources, c.clone()))
        })
        .collect()
}
