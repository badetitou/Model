//! `introduce-parameter-object`: a new type holds fields named like several
//! parameters of a matched callable, which now takes one parameter of that
//! type instead. Only where parameters are entities (the profile's signature
//! source); the callable's body is not compared.

use std::collections::BTreeSet;

use model_core::Provenance;
use model_diff::Facts;

use crate::ops::catalogue::{INTRODUCE_PARAMETER_OBJECT, INTRODUCE_PARAMETER_OBJECT_ALIASES};
use crate::ops::cx::{DetectCx, descendants};
use crate::ops::members::{self, declared_types, new_entity, params, tokens};
use crate::ops::operator::Operator;
use crate::ops::types::{
    Alias, Binding, Candidate, Check, Confidence, Edit, Evidence, Explained, Needs, OperatorId,
    Phase, RoleClass, RoleSpec, Side, Tier, Tri,
};
use crate::profile::{Profile, SignatureSource};

pub struct IntroduceParameterObject;

/// Parameters a new type must absorb.
const MIN_PARAMETERS: usize = 2;

static ROLES: [RoleSpec; 6] = [
    RoleSpec {
        name: "callable",
        side: Side::Before,
        accepts: RoleClass::Callable,
        many: false,
    },
    RoleSpec {
        name: "callable_after",
        side: Side::After,
        accepts: RoleClass::Callable,
        many: false,
    },
    RoleSpec {
        name: "object",
        side: Side::After,
        accepts: RoleClass::Type,
        many: false,
    },
    RoleSpec {
        name: "removed",
        side: Side::Before,
        accepts: RoleClass::Variable,
        many: true,
    },
    RoleSpec {
        name: "added",
        side: Side::After,
        accepts: RoleClass::Variable,
        many: false,
    },
    RoleSpec {
        name: "fields",
        side: Side::After,
        accepts: RoleClass::Variable,
        many: true,
    },
];

struct Found {
    before: String,
    after: String,
    object: String,
    removed: Vec<String>,
    added: String,
    fields: Vec<String>,
    provenance: Provenance,
    measured: bool,
}

fn found(cx: &DetectCx<'_>) -> Vec<Found> {
    let mut out = Vec::new();
    for (b, a) in members::callables_with_param_changes(cx) {
        let (Some(be), Some(ae)) = (cx.before.entity(&b), cx.after.entity(&a)) else {
            continue;
        };
        let profile = cx.profiles.get(be.language);
        if profile.signature.source != SignatureSource::Parameters {
            continue;
        }
        let removed: Vec<members::Param> = params(cx.before, profile, &b)
            .into_iter()
            .filter(|p| cx.state.unmatched_before.contains(&p.key))
            .collect();
        let added: Vec<members::Param> = params(cx.after, profile, &a)
            .into_iter()
            .filter(|p| cx.state.unmatched_after.contains(&p.key))
            .collect();
        if removed.len() < MIN_PARAMETERS {
            continue;
        }
        for q in &added {
            for (p, prov) in declared_types(cx.after, &q.key) {
                if !cx.state.unmatched_after.contains(&p) {
                    continue;
                }
                let Some(pe) = cx.after.entity(&p) else {
                    continue;
                };
                if pe.external || cx.role_class(&pe) != RoleClass::Type {
                    continue;
                }
                // Fields of the new type, by name.
                let fields: Vec<members::Mem> = members::unmatched(cx, Side::After)
                    .into_iter()
                    .filter(|m| m.owner == p && m.class == RoleClass::Variable)
                    .collect();
                let names: BTreeSet<&str> = fields.iter().map(|f| f.name.as_str()).collect();
                let shared: Vec<&members::Param> = removed
                    .iter()
                    .filter(|r| names.contains(r.name.as_str()))
                    .collect();
                if shared.len() < MIN_PARAMETERS {
                    continue;
                }
                let matched_fields: Vec<String> = fields
                    .iter()
                    .filter(|f| shared.iter().any(|r| r.name == f.name))
                    .map(|f| f.key.clone())
                    .collect();
                out.push(Found {
                    before: b.clone(),
                    after: a.clone(),
                    object: p,
                    removed: removed.iter().map(|r| r.key.clone()).collect(),
                    added: q.key.clone(),
                    fields: matched_fields,
                    provenance: prov,
                    measured: tokens(&be).is_some() && tokens(&ae).is_some(),
                });
            }
        }
    }
    out.sort_by(|x, y| (&x.before, &x.object).cmp(&(&y.before, &y.object)));
    out
}

fn new_subtree(cx: &DetectCx<'_>, k: &str) -> Vec<String> {
    std::iter::once(k.to_string())
        .chain(
            descendants(cx.after, k)
                .into_iter()
                .filter(|d| cx.state.unmatched_after.contains(d)),
        )
        .collect()
}

impl Operator for IntroduceParameterObject {
    fn id(&self) -> OperatorId {
        INTRODUCE_PARAMETER_OBJECT
    }
    fn tier(&self) -> Tier {
        Tier::Two
    }
    fn phase(&self) -> Phase {
        // With the member operators: it explains the parameters
        // `change-signature` also claims, and more.
        Phase::Member
    }
    fn roles(&self) -> &'static [RoleSpec] {
        &ROLES
    }
    fn aliases(&self) -> &'static [Alias] {
        &INTRODUCE_PARAMETER_OBJECT_ALIASES
    }
    fn needs(&self) -> Needs {
        Needs {
            fingerprints: true,
            callers: None,
            parameters: true,
        }
    }
    fn requires_fingerprints(&self) -> bool {
        true
    }
    fn not_looked_for(&self, p: &Profile) -> Option<&'static str> {
        match p.signature.source {
            SignatureSource::Parameters => None,
            _ => Some("no parameter entities: replaced parameters cannot be seen"),
        }
    }

    fn detect(&self, cx: &DetectCx<'_>) -> Vec<Candidate> {
        found(cx)
            .into_iter()
            .map(|f| {
                let evidence = vec![
                    Evidence::counted("parameters_replaced", f.removed.len(), f.removed.len())
                        .with_items(f.removed.clone()),
                    Evidence::counted("fields_named_like_parameters", f.fields.len(), f.removed.len())
                        .with_provenance(f.provenance),
                ];
                let (confidence, score) = if f.measured {
                    (Confidence::Likely, 0.7)
                } else {
                    (Confidence::Low, 0.4)
                };
                Candidate {
                    operator: INTRODUCE_PARAMETER_OBJECT,
                    binding: Binding::new()
                        .with_shared("callable", Side::Before, f.before)
                        .with_shared("callable_after", Side::After, f.after)
                        .with("object", Side::After, f.object)
                        .with_many("removed", Side::Before, f.removed)
                        .with("added", Side::After, f.added)
                        .with_many("fields", Side::After, f.fields),
                    evidence,
                    score,
                    confidence,
                    approximate: true,
                }
                .normalise()
            })
            .collect()
    }

    fn precondition(&self, state: &dyn Facts, b: &Binding) -> Check {
        let mut failed = Vec::new();
        if let Some(c) = b.first("callable")
            && state.entity(c).is_none()
        {
            failed.push(format!("callable `{c}` does not exist"));
        }
        for p in b.get("removed") {
            if state.entity(p).is_none() {
                failed.push(format!("parameter `{p}` does not exist"));
            }
        }
        if let Some(o) = b.first("object")
            && state.entity(o).is_some()
        {
            failed.push(format!("type `{o}` already exists"));
        }
        if failed.is_empty() {
            Check::Held
        } else {
            Check::Failed(failed)
        }
    }

    fn postcondition(&self, after: &dyn Facts, b: &Binding) -> Check {
        let (Some(o), Some(q)) = (b.first("object"), b.first("added")) else {
            return Check::Unchecked("binding has no object and parameter");
        };
        let typed = after
            .outgoing(q, Some(&model_core::RelationKind::DeclaredType))
            .any(|r| r.other == o);
        if after.entity(o).is_some() && typed {
            Check::Held
        } else {
            Check::Failed(vec![format!("parameter `{q}` is not of type `{o}`")])
        }
    }

    fn explains(&self, cx: &DetectCx<'_>, b: &Binding) -> Explained {
        let mut e = Explained::default();
        let Some(o) = b.first("object") else {
            return e;
        };
        for k in new_subtree(cx, o) {
            e.added(&k);
        }
        for p in b.get("removed") {
            e.removed(p);
        }
        if let Some(q) = b.first("added") {
            for k in new_subtree(cx, q) {
                e.added(&k);
            }
        }
        let mut sink = Vec::new();
        callable_fingerprints(cx, b, &mut e, &mut sink);
        e
    }

    fn edits(&self, cx: &DetectCx<'_>, b: &Binding) -> Vec<Edit> {
        let mut edits = Vec::new();
        let Some(o) = b.first("object") else {
            return edits;
        };
        let mut added = new_subtree(cx, o);
        if let Some(q) = b.first("added") {
            added.extend(new_subtree(cx, q));
        }
        for k in added {
            if let Some(entity) = new_entity(cx.after, &k) {
                edits.push(Edit::Add { key: k, entity });
            }
        }
        for p in b.get("removed") {
            edits.push(Edit::Remove { key: p.clone() });
        }
        let mut sink = Explained::default();
        callable_fingerprints(cx, b, &mut sink, &mut edits);
        edits
    }

    fn preserves_behaviour(&self, _cx: &DetectCx<'_>, _b: &Binding) -> (Tri, String) {
        (
            Tri::Unknown,
            "callers must pass the new object: not checked".to_string(),
        )
    }
}

/// The callable's own tokens changed with its signature and its uses of the
/// parameters.
fn callable_fingerprints(
    cx: &DetectCx<'_>,
    b: &Binding,
    ex: &mut Explained,
    edits: &mut Vec<Edit>,
) {
    if let (Some(c), Some(ca)) = (b.first("callable"), b.first("callable_after")) {
        members::owner_fingerprints(cx, c, ca, ex, edits);
    }
}
