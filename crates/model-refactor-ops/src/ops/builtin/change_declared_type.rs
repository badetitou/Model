//! `change-declared-type`: the `declared_type` relations of a matched
//! variable, parameter or callable (its return) point somewhere else. Resolved
//! relations make the step `exact`; name-matched ones cap it at `likely`.

use std::collections::BTreeSet;

use model_core::{Provenance, RelationKind};
use model_diff::Facts;

use crate::ops::catalogue::{CHANGE_DECLARED_TYPE, CHANGE_DECLARED_TYPE_ALIASES};
use crate::ops::cx::DetectCx;
use crate::ops::members::{self, gained_relations, lost_relations, relation_change};
use crate::ops::operator::Operator;
use crate::ops::types::{
    Alias, Binding, Candidate, Check, Confidence, Edit, Evidence, Explained, Needs, OperatorId,
    Phase, RoleClass, RoleSpec, Side, Tier, Tri,
};

pub struct ChangeDeclaredType;

static ROLES: [RoleSpec; 4] = [
    RoleSpec {
        name: "source",
        side: Side::Before,
        accepts: RoleClass::Variable,
        many: false,
    },
    RoleSpec {
        name: "target",
        side: Side::After,
        accepts: RoleClass::Variable,
        many: false,
    },
    RoleSpec {
        name: "old_types",
        side: Side::Before,
        accepts: RoleClass::Type,
        many: true,
    },
    RoleSpec {
        name: "new_types",
        side: Side::After,
        accepts: RoleClass::Type,
        many: true,
    },
];

const KINDS: [RelationKind; 1] = [RelationKind::DeclaredType];

fn rank(p: Provenance) -> u8 {
    match p {
        Provenance::Scip => 3,
        Provenance::Frontend => 2,
        Provenance::TreeSitter => 1,
        Provenance::Derived => 0,
    }
}

impl Operator for ChangeDeclaredType {
    fn id(&self) -> OperatorId {
        CHANGE_DECLARED_TYPE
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
        &CHANGE_DECLARED_TYPE_ALIASES
    }
    fn needs(&self) -> Needs {
        Needs {
            fingerprints: false,
            callers: Some(Provenance::TreeSitter),
            parameters: false,
        }
    }

    fn detect(&self, cx: &DetectCx<'_>) -> Vec<Candidate> {
        let mut seen: BTreeSet<String> = BTreeSet::new();
        for r in &cx.diff.delta.relations_removed {
            if r.kind == RelationKind::DeclaredType {
                seen.insert(r.from.clone());
            }
        }
        for r in &cx.diff.delta.relations_added {
            if r.kind == RelationKind::DeclaredType
                && let Some(b) = cx.state.reverse.get(&r.from)
            {
                seen.insert(b.clone());
            }
        }
        let mut out = Vec::new();
        for b in seen {
            let Some(a) = cx.state.pairs.get(&b) else {
                continue;
            };
            let removed = lost_relations(cx, &b, &KINDS);
            let added = gained_relations(cx, a, &KINDS);
            if removed.is_empty() && added.is_empty() {
                continue;
            }
            let weakest = removed
                .iter()
                .chain(added.iter())
                .map(|x| x.2)
                .min_by_key(|p| rank(*p))
                .unwrap_or(Provenance::Derived);
            let strong = rank(weakest) >= 2;
            let mut evidence = Vec::new();
            if !removed.is_empty() {
                evidence.push(
                    Evidence::counted("declared_types_removed", removed.len(), removed.len())
                        .with_provenance(weakest),
                );
            }
            if !added.is_empty() {
                evidence.push(
                    Evidence::counted("declared_types_added", added.len(), added.len())
                        .with_provenance(weakest),
                );
            }
            out.push(
                Candidate {
                    operator: CHANGE_DECLARED_TYPE,
                    binding: Binding::new()
                        .with_shared("source", Side::Before, b.clone())
                        .with_shared("target", Side::After, a.clone())
                        .with_many_shared(
                            "old_types",
                            Side::Before,
                            removed.iter().map(|r| r.1.clone()).collect(),
                        )
                        .with_many_shared(
                            "new_types",
                            Side::After,
                            added.iter().map(|r| r.1.clone()).collect(),
                        ),
                    evidence,
                    score: 0.9,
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
            Some(s) => Check::Failed(vec![format!("entity `{s}` does not exist")]),
            None => Check::Unchecked("binding has no source"),
        }
    }

    fn postcondition(&self, after: &dyn Facts, b: &Binding) -> Check {
        let Some(t) = b.first("target") else {
            return Check::Unchecked("binding has no target");
        };
        let missing: Vec<String> = b
            .get("new_types")
            .iter()
            .filter(|y| {
                !after
                    .outgoing(t, Some(&RelationKind::DeclaredType))
                    .any(|r| r.other == y.as_str())
            })
            .map(|y| format!("`{t}` is not declared as `{y}`"))
            .collect();
        if missing.is_empty() {
            Check::Held
        } else {
            Check::Failed(missing)
        }
    }

    fn explains(&self, cx: &DetectCx<'_>, b: &Binding) -> Explained {
        let mut e = Explained::default();
        let (Some(s), Some(t)) = (b.first("source"), b.first("target")) else {
            return e;
        };
        let (removed, added) = (lost_relations(cx, s, &KINDS), gained_relations(cx, t, &KINDS));
        let mut sink = Vec::new();
        relation_change(cx, s, t, &removed, &added, &mut e, &mut sink);
        members::owner_fingerprints(cx, s, t, &mut e, &mut sink);
        e
    }

    fn edits(&self, cx: &DetectCx<'_>, b: &Binding) -> Vec<Edit> {
        let mut edits = Vec::new();
        let (Some(s), Some(t)) = (b.first("source"), b.first("target")) else {
            return edits;
        };
        let (removed, added) = (lost_relations(cx, s, &KINDS), gained_relations(cx, t, &KINDS));
        let mut sink = Explained::default();
        relation_change(cx, s, t, &removed, &added, &mut sink, &mut edits);
        members::owner_fingerprints(cx, s, t, &mut sink, &mut edits);
        edits
    }

    fn inverse(&self, b: &Binding) -> Option<(OperatorId, Binding)> {
        let (s, t) = (b.first("source")?, b.first("target")?);
        Some((
            CHANGE_DECLARED_TYPE,
            Binding::new()
                .with_shared("source", Side::Before, t)
                .with_shared("target", Side::After, s)
                .with_many_shared("old_types", Side::Before, b.get("new_types").to_vec())
                .with_many_shared("new_types", Side::After, b.get("old_types").to_vec()),
        ))
    }

    fn preserves_behaviour(&self, _cx: &DetectCx<'_>, _b: &Binding) -> (Tri, String) {
        (
            Tri::Unknown,
            "a type change can change overload resolution and conversions: not checked".to_string(),
        )
    }
}
