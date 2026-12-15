//! `change-signature`: a matched callable's parameter entities differ: some
//! were added or removed (a parameter that merely changed name at the same
//! position and type is `rename`). Needs parameter entities: a selector that
//! carries its arity changes by renaming, and a language with no signature
//! facts is not looked for. An overloaded callable is matched within its
//! overload group, so a change of one overload is reported on it. Parameters
//! that are all kept but change relative order (read from their ranges) are
//! a change of signature too, with a `parameters_reordered` facet; the
//! parameter facts must exist, so a language without parameter entities is
//! not covered (reported as not looked for). A language that keys parameters by position is compared by name.

use model_diff::{Basis, Facts};

use crate::ops::catalogue::{CHANGE_SIGNATURE, CHANGE_SIGNATURE_ALIASES};
use crate::ops::cx::DetectCx;
use crate::ops::members::{self, new_entity};
use crate::ops::operator::Operator;
use crate::ops::types::{
    Alias, Binding, Candidate, Check, Confidence, Edit, Evidence, Explained, Needs, OperatorId,
    Phase, RoleClass, RoleSpec, Side, Tier, Tri,
};
use crate::profile::{Profile, SignatureSource};

pub struct ChangeSignature;

static ROLES: [RoleSpec; 6] = [
    RoleSpec {
        name: "source",
        side: Side::Before,
        accepts: RoleClass::Callable,
        many: false,
    },
    RoleSpec {
        name: "target",
        side: Side::After,
        accepts: RoleClass::Callable,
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
        many: true,
    },
    RoleSpec {
        name: "reordered",
        side: Side::Before,
        accepts: RoleClass::Variable,
        many: true,
    },
    RoleSpec {
        name: "reordered_after",
        side: Side::After,
        accepts: RoleClass::Variable,
        many: true,
    },
];

/// Members of the same overload group as `key` on its side (itself included).
fn overload_group(cx: &DetectCx<'_>, facts: &dyn Facts, key: &str) -> usize {
    let Some(e) = facts.entity(key) else { return 1 };
    let Some(parent) = e.parent else { return 1 };
    let gk = cx.group_key(&e);
    facts
        .children(parent)
        .filter(|c| {
            facts
                .entity(c)
                .is_some_and(|x| x.kind == e.kind && cx.group_key(&x) == gk)
        })
        .count()
}

impl Operator for ChangeSignature {
    fn id(&self) -> OperatorId {
        CHANGE_SIGNATURE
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
        &CHANGE_SIGNATURE_ALIASES
    }
    fn needs(&self) -> Needs {
        Needs {
            fingerprints: false,
            callers: None,
            parameters: true,
        }
    }
    fn not_looked_for(&self, p: &Profile) -> Option<&'static str> {
        match p.signature.source {
            SignatureSource::Parameters => None,
            SignatureSource::ArityFromName(_) => {
                Some("the arity is part of the name: a selector change is a rename")
            }
            SignatureSource::None => Some("no parameter facts"),
        }
    }

    fn detect(&self, cx: &DetectCx<'_>) -> Vec<Candidate> {
        let mut out = Vec::new();
        let mut pairs: std::collections::BTreeSet<(String, String)> =
            members::callables_with_param_changes(cx).into_iter().collect();
        for (b, a) in &cx.state.pairs {
            if members::member(cx, cx.before, b).is_some_and(|m| m.class == RoleClass::Callable) {
                pairs.insert((b.clone(), a.clone()));
            }
        }
        for (b, a) in pairs {
            let Some(d) = members::param_diff(cx, &b, &a) else {
                continue;
            };
            let reorder = members::param_reorder(cx, &b, &a);
            if d.removed.is_empty() && d.added.is_empty() && reorder.is_none() {
                continue;
            }
            let basis = cx
                .diff
                .matching
                .pairs
                .binary_search_by(|p| p.before.as_str().cmp(&b))
                .ok()
                .map(|i| cx.diff.matching.pairs[i].basis);
            let (confidence, approximate) = match basis {
                Some(Basis::ExactKey | Basis::SameDescriptors | Basis::NormalisedKey) => {
                    (Confidence::Exact, false)
                }
                Some(Basis::GroupAssigned) | None => (Confidence::Likely, true),
            };
            let mut evidence = Vec::new();
            if !d.added.is_empty() {
                evidence.push(
                    Evidence::counted("parameters_added", d.added.len(), d.added.len())
                        .with_items(d.added.clone()),
                );
            }
            if !d.removed.is_empty() {
                evidence.push(
                    Evidence::counted("parameters_removed", d.removed.len(), d.removed.len())
                        .with_items(d.removed.clone()),
                );
            }
            if let Some((rb, ra)) = &reorder {
                let names = |facts: &dyn Facts, keys: &[String]| {
                    keys.iter()
                        .filter_map(|k| facts.entity(k).map(|e| e.name.to_string()))
                        .collect::<Vec<_>>()
                        .join(", ")
                };
                evidence.push(
                    Evidence::counted("parameters_reordered", rb.len(), rb.len())
                        .with_items(ra.clone())
                        .with_detail("order_before", names(cx.before, rb))
                        .with_detail("order_after", names(cx.after, ra)),
                );
            }
            let group = overload_group(cx, cx.before, &b).max(overload_group(cx, cx.after, &a));
            if group > 1 {
                evidence.push(Evidence::counted("overload_group", group, group));
            }
            let mut binding = Binding::new()
                .with_shared("source", Side::Before, b)
                .with_shared("target", Side::After, a);
            if !d.removed.is_empty() {
                binding = binding.with_many("removed", Side::Before, d.removed);
            }
            if !d.added.is_empty() {
                binding = binding.with_many("added", Side::After, d.added);
            }
            if let Some((rb, ra)) = reorder {
                binding = binding
                    .with_many_shared("reordered", Side::Before, rb)
                    .with_many_shared("reordered_after", Side::After, ra);
            }
            out.push(
                Candidate {
                    operator: CHANGE_SIGNATURE,
                    binding,
                    evidence,
                    score: if approximate { 0.75 } else { 1.0 },
                    confidence,
                    approximate,
                }
                .normalise(),
            );
        }
        out
    }

    fn precondition(&self, state: &dyn Facts, b: &Binding) -> Check {
        let Some(s) = b.first("source") else {
            return Check::Unchecked("binding has no source");
        };
        let mut failed = Vec::new();
        if state.entity(s).is_none() {
            failed.push(format!("callable `{s}` does not exist"));
        }
        for p in b.get("removed") {
            if state.entity(p).is_none() {
                failed.push(format!("parameter `{p}` does not exist"));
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
            .get("added")
            .iter()
            .filter(|p| after.entity(p).is_none())
            .map(|p| format!("parameter `{p}` does not exist"))
            .collect();
        if missing.is_empty() {
            Check::Held
        } else {
            Check::Failed(missing)
        }
    }

    fn explains(&self, cx: &DetectCx<'_>, b: &Binding) -> Explained {
        let mut e = Explained::default();
        for p in b.get("removed") {
            e.removed(p);
        }
        for p in b.get("added") {
            e.added(p);
        }
        // Parameters kept in another order: their position is the change.
        for p in b.get("reordered") {
            e.changed(p, "order");
        }
        if let (Some(s), Some(t)) = (b.first("source"), b.first("target")) {
            let mut sink = Vec::new();
            members::owner_fingerprints(cx, s, t, &mut e, &mut sink);
        }
        e
    }

    fn edits(&self, cx: &DetectCx<'_>, b: &Binding) -> Vec<Edit> {
        let mut edits = Vec::new();
        for p in b.get("removed") {
            edits.push(Edit::Remove { key: p.clone() });
        }
        for p in b.get("added") {
            if let Some(entity) = new_entity(cx.after, p) {
                edits.push(Edit::Add {
                    key: p.clone(),
                    entity,
                });
            }
        }
        if let (Some(s), Some(t)) = (b.first("source"), b.first("target")) {
            let mut sink = Explained::default();
            members::owner_fingerprints(cx, s, t, &mut sink, &mut edits);
        }
        edits
    }

    fn inverse(&self, b: &Binding) -> Option<(OperatorId, Binding)> {
        let (s, t) = (b.first("source")?, b.first("target")?);
        let mut inv = Binding::new()
            .with_shared("source", Side::Before, t)
            .with_shared("target", Side::After, s);
        if !b.get("added").is_empty() {
            inv = inv.with_many("removed", Side::Before, b.get("added").to_vec());
        }
        if !b.get("removed").is_empty() {
            inv = inv.with_many("added", Side::After, b.get("removed").to_vec());
        }
        if !b.get("reordered").is_empty() {
            inv = inv
                .with_many_shared("reordered", Side::Before, b.get("reordered_after").to_vec())
                .with_many_shared("reordered_after", Side::After, b.get("reordered").to_vec());
        }
        Some((CHANGE_SIGNATURE, inv))
    }

    fn preserves_behaviour(&self, _cx: &DetectCx<'_>, _b: &Binding) -> (Tri, String) {
        (
            Tri::Unknown,
            "callers must follow the new signature: not checked".to_string(),
        )
    }
}
