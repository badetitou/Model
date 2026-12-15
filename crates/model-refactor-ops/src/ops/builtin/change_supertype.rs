//! `change-supertype`: a matched type's `inherits` / `implements` targets
//! change. A new type taking them over is `extract-supertype`, a removed one
//! `collapse-hierarchy`: those explain more and win coverage.

use std::collections::BTreeSet;

use model_core::{Provenance, RelationKind};
use model_diff::Facts;

use crate::ops::catalogue::{CHANGE_SUPERTYPE, CHANGE_SUPERTYPE_ALIASES};
use crate::ops::cx::DetectCx;
use crate::ops::members::{self, gained_relations, lost_relations, relation_change};
use crate::ops::operator::Operator;
use crate::ops::types::{
    Alias, Binding, Candidate, Check, Confidence, Edit, Evidence, Explained, Needs, OperatorId,
    Phase, RoleClass, RoleSpec, Side, Tier, Tri,
};

pub struct ChangeSupertype;

static ROLES: [RoleSpec; 4] = [
    RoleSpec {
        name: "source",
        side: Side::Before,
        accepts: RoleClass::Type,
        many: false,
    },
    RoleSpec {
        name: "target",
        side: Side::After,
        accepts: RoleClass::Type,
        many: false,
    },
    RoleSpec {
        name: "removed",
        side: Side::Before,
        accepts: RoleClass::Type,
        many: true,
    },
    RoleSpec {
        name: "added",
        side: Side::After,
        accepts: RoleClass::Type,
        many: true,
    },
];

const KINDS: [RelationKind; 2] = [RelationKind::Inherits, RelationKind::Implements];

fn changes(
    cx: &DetectCx<'_>,
    t: &str,
    f: &str,
) -> (members::Relations, members::Relations) {
    (lost_relations(cx, t, &KINDS), gained_relations(cx, f, &KINDS))
}

impl Operator for ChangeSupertype {
    fn id(&self) -> OperatorId {
        CHANGE_SUPERTYPE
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
        &CHANGE_SUPERTYPE_ALIASES
    }
    fn needs(&self) -> Needs {
        Needs::default()
    }

    fn detect(&self, cx: &DetectCx<'_>) -> Vec<Candidate> {
        let mut seen: BTreeSet<String> = BTreeSet::new();
        for r in &cx.diff.delta.relations_removed {
            if KINDS.contains(&r.kind) {
                seen.insert(r.from.clone());
            }
        }
        for r in &cx.diff.delta.relations_added {
            if KINDS.contains(&r.kind)
                && let Some(t) = cx.state.reverse.get(&r.from)
            {
                seen.insert(t.clone());
            }
        }
        let mut out = Vec::new();
        for t in seen {
            let Some(f) = cx.state.pairs.get(&t) else {
                continue;
            };
            let Some(te) = cx.before.entity(&t) else {
                continue;
            };
            if cx.role_class(&te) != RoleClass::Type {
                continue;
            }
            let (removed, added) = changes(cx, &t, f);
            if removed.is_empty() && added.is_empty() {
                continue;
            }
            let weakest = removed
                .iter()
                .chain(added.iter())
                .map(|x| x.2)
                .min_by_key(|p| match p {
                    Provenance::Scip => 3,
                    Provenance::Frontend => 2,
                    Provenance::TreeSitter => 1,
                    Provenance::Derived => 0,
                })
                .unwrap_or(Provenance::Derived);
            let strong = !matches!(weakest, Provenance::TreeSitter | Provenance::Derived);
            let mut evidence = Vec::new();
            if !removed.is_empty() {
                evidence.push(
                    Evidence::counted("supertypes_removed", removed.len(), removed.len())
                        .with_provenance(weakest),
                );
            }
            if !added.is_empty() {
                evidence.push(
                    Evidence::counted("supertypes_added", added.len(), added.len())
                        .with_provenance(weakest),
                );
            }
            out.push(
                Candidate {
                    operator: CHANGE_SUPERTYPE,
                    binding: Binding::new()
                        .with_shared("source", Side::Before, t.clone())
                        .with_shared("target", Side::After, f.clone())
                        .with_many_shared(
                            "removed",
                            Side::Before,
                            removed.iter().map(|r| r.1.clone()).collect(),
                        )
                        .with_many_shared(
                            "added",
                            Side::After,
                            added.iter().map(|r| r.1.clone()).collect(),
                        ),
                    evidence,
                    score: 0.8,
                    confidence: if strong {
                        Confidence::Exact
                    } else {
                        Confidence::Likely
                    },
                    approximate: !strong,
                }
                .normalise(),
            );
        }
        out
    }

    fn precondition(&self, state: &dyn Facts, b: &Binding) -> Check {
        match b.first("source") {
            Some(s) if state.entity(s).is_some() => Check::Held,
            Some(s) => Check::Failed(vec![format!("type `{s}` does not exist")]),
            None => Check::Unchecked("binding has no source"),
        }
    }

    fn postcondition(&self, after: &dyn Facts, b: &Binding) -> Check {
        let Some(t) = b.first("target") else {
            return Check::Unchecked("binding has no target");
        };
        let missing: Vec<String> = b
            .get("added")
            .iter()
            .filter(|y| !after.outgoing(t, None).any(|r| r.other == y.as_str()))
            .map(|y| format!("`{t}` does not reach `{y}`"))
            .collect();
        if missing.is_empty() {
            Check::Held
        } else {
            Check::Failed(missing)
        }
    }

    fn explains(&self, cx: &DetectCx<'_>, b: &Binding) -> Explained {
        let mut e = Explained::default();
        let (Some(t), Some(f)) = (b.first("source"), b.first("target")) else {
            return e;
        };
        let (removed, added) = changes(cx, t, f);
        let mut sink = Vec::new();
        relation_change(cx, t, f, &removed, &added, &mut e, &mut sink);
        members::owner_fingerprints(cx, t, f, &mut e, &mut sink);
        e
    }

    fn edits(&self, cx: &DetectCx<'_>, b: &Binding) -> Vec<Edit> {
        let mut edits = Vec::new();
        let (Some(t), Some(f)) = (b.first("source"), b.first("target")) else {
            return edits;
        };
        let (removed, added) = changes(cx, t, f);
        let mut sink = Explained::default();
        relation_change(cx, t, f, &removed, &added, &mut sink, &mut edits);
        members::owner_fingerprints(cx, t, f, &mut sink, &mut edits);
        edits
    }

    fn inverse(&self, b: &Binding) -> Option<(OperatorId, Binding)> {
        let (s, t) = (b.first("source")?, b.first("target")?);
        Some((
            CHANGE_SUPERTYPE,
            Binding::new()
                .with_shared("source", Side::Before, t)
                .with_shared("target", Side::After, s)
                .with_many_shared("removed", Side::Before, b.get("added").to_vec())
                .with_many_shared("added", Side::After, b.get("removed").to_vec()),
        ))
    }

    fn preserves_behaviour(&self, _cx: &DetectCx<'_>, _b: &Binding) -> (Tri, String) {
        (
            Tri::Unknown,
            "a new supertype can change dispatch: not checked".to_string(),
        )
    }
}
