//! `encapsulate-field`: a matched field is now reached through new accessors
//! of its own type: callables that did not exist, whose only access to a
//! variable is that field, and (the evidence that raises it) callables that
//! used to access the field and now call an accessor. Needs `accesses`
//! relations, which not every frontend resolves. Getters and setters are told
//! apart by the read/write flags of the accessor's `accesses` sites
//! (`RelFacts::flags`); an accessor whose sites carry none (a frontend that
//! does not capture them) is classified by shape: a callable with parameters
//! assigns (setter), one without returns (getter). The evidence says which.

use std::collections::{BTreeMap, BTreeSet};

use model_core::{Provenance, RelationKind, SiteFlags};
use model_diff::Facts;

use crate::ops::catalogue::{ENCAPSULATE_FIELD, ENCAPSULATE_FIELD_ALIASES};
use crate::ops::cx::{DetectCx, descendants};
use crate::ops::members::{self, new_entity};
use crate::ops::operator::Operator;
use crate::ops::tier2::{tokens_of, weakest};
use crate::ops::types::{
    Alias, Binding, Candidate, Check, Confidence, Edit, Evidence, Explained, Needs, OperatorId,
    Phase, RoleClass, RoleSpec, Side, Tier, Tri,
};

pub struct EncapsulateField;

/// Largest accessor, in body tokens (a setter with a guard is still small).
const ACCESSOR_TOKENS: i64 = 24;

static ROLES: [RoleSpec; 5] = [
    RoleSpec {
        name: "field",
        side: Side::Before,
        accepts: RoleClass::Variable,
        many: false,
    },
    RoleSpec {
        name: "field_after",
        side: Side::After,
        accepts: RoleClass::Variable,
        many: false,
    },
    RoleSpec {
        name: "accessors",
        side: Side::After,
        accepts: RoleClass::Callable,
        many: true,
    },
    RoleSpec {
        name: "redirected",
        side: Side::Before,
        accepts: RoleClass::Callable,
        many: true,
    },
    RoleSpec {
        name: "redirected_after",
        side: Side::After,
        accepts: RoleClass::Callable,
        many: true,
    },
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    Getter,
    Setter,
}

/// Whether the accessor reads or writes the field, and whether the site
/// flags said so (else its parameter count did).
fn role_of(cx: &DetectCx<'_>, accessor: &str, field: &str) -> (Role, bool) {
    let mut flags = SiteFlags::NONE;
    for r in cx.after.outgoing(accessor, Some(&accesses())) {
        if r.other == field {
            for f in r.flags {
                flags |= *f;
            }
        }
    }
    if flags.contains(SiteFlags::WRITE) {
        return (Role::Setter, true);
    }
    if flags.contains(SiteFlags::READ) {
        return (Role::Getter, true);
    }
    let takes = cx.after.entity(accessor).is_some_and(|e| {
        !members::params(cx.after, cx.profiles.get(e.language), accessor).is_empty()
    });
    (if takes { Role::Setter } else { Role::Getter }, false)
}

struct Found {
    field_b: String,
    field_a: String,
    accessors: Vec<String>,
    redirected: Vec<(String, String)>,
    getters: Vec<String>,
    setters: Vec<String>,
    from_flags: bool,
    provenance: Provenance,
    measured: bool,
}

fn accesses() -> RelationKind {
    RelationKind::Accesses
}

fn found(cx: &DetectCx<'_>) -> Vec<Found> {
    // New small callables and the one field of their own type they access.
    let mut by_field: BTreeMap<String, Vec<(String, Provenance)>> = BTreeMap::new();
    for m in members::unmatched(cx, Side::After) {
        if m.class != RoleClass::Callable {
            continue;
        }
        let t = tokens_of(cx.after, &m.key);
        if t.is_some_and(|t| t > ACCESSOR_TOKENS) {
            continue;
        }
        let own: Vec<(String, Provenance)> = cx
            .after
            .outgoing(&m.key, Some(&accesses()))
            .filter(|r| !r.other.starts_with(m.key.as_str()))
            .map(|r| (r.other.to_string(), r.provenance))
            .collect();
        let [(field, p)] = own.as_slice() else {
            continue;
        };
        let Some(fe) = cx.after.entity(field) else {
            continue;
        };
        if fe.parent.map(String::from).as_deref() != Some(m.owner.as_str()) {
            continue;
        }
        if members::member(cx, cx.after, field).is_none_or(|f| f.class != RoleClass::Variable) {
            continue;
        }
        by_field
            .entry(field.clone())
            .or_default()
            .push((m.key.clone(), *p));
    }
    let mut out = Vec::new();
    for (field_a, accs) in by_field {
        let Some(field_b) = cx.state.reverse.get(&field_a) else {
            continue;
        };
        let Some(owner) = cx.after.entity(&field_a).and_then(|e| e.parent.map(String::from))
        else {
            continue;
        };
        // Not accessed from outside its owner any more.
        let outside = |k: &str| k != owner && !k.starts_with(owner.as_str());
        if cx
            .after
            .incoming(&field_a, Some(&accesses()))
            .any(|r| outside(r.other))
        {
            continue;
        }
        let accessors: Vec<String> = accs.iter().map(|a| a.0.clone()).collect();
        let mut redirected = Vec::new();
        for r in cx.before.incoming(field_b, Some(&accesses())) {
            let Some(ca) = cx.state.pairs.get(r.other) else {
                continue;
            };
            let calls_accessor = cx
                .after
                .outgoing(ca, Some(&RelationKind::Calls))
                .any(|x| accessors.iter().any(|a| a == x.other));
            let still = cx
                .after
                .outgoing(ca, Some(&accesses()))
                .any(|x| x.other == field_a);
            if calls_accessor && !still {
                redirected.push((r.other.to_string(), ca.clone()));
            }
        }
        redirected.sort();
        redirected.dedup();
        let (mut getters, mut setters, mut from_flags) = (Vec::new(), Vec::new(), true);
        for a in &accessors {
            let (role, flagged) = role_of(cx, a, &field_a);
            from_flags &= flagged;
            match role {
                Role::Getter => getters.push(a.clone()),
                Role::Setter => setters.push(a.clone()),
            }
        }
        let provenance =
            weakest(accs.iter().map(|a| a.1)).unwrap_or(Provenance::Derived);
        out.push(Found {
            field_b: field_b.clone(),
            field_a,
            measured: accessors
                .iter()
                .all(|a| tokens_of(cx.after, a).is_some()),
            accessors,
            redirected,
            getters,
            setters,
            from_flags,
            provenance,
        });
    }
    out
}

fn subtree_after(cx: &DetectCx<'_>, k: &str) -> Vec<String> {
    std::iter::once(k.to_string())
        .chain(
            descendants(cx.after, k)
                .into_iter()
                .filter(|d| cx.state.unmatched_after.contains(d)),
        )
        .collect()
}

impl Operator for EncapsulateField {
    fn id(&self) -> OperatorId {
        ENCAPSULATE_FIELD
    }
    fn tier(&self) -> Tier {
        Tier::Two
    }
    fn phase(&self) -> Phase {
        Phase::Content
    }
    fn roles(&self) -> &'static [RoleSpec] {
        &ROLES
    }
    fn aliases(&self) -> &'static [Alias] {
        &ENCAPSULATE_FIELD_ALIASES
    }
    fn needs(&self) -> Needs {
        Needs {
            fingerprints: true,
            callers: Some(Provenance::Scip),
            parameters: false,
        }
    }
    fn requires_fingerprints(&self) -> bool {
        true
    }

    fn detect(&self, cx: &DetectCx<'_>) -> Vec<Candidate> {
        found(cx)
            .into_iter()
            .map(|f| {
                let mut evidence = vec![
                    Evidence::counted("accessors_added", f.accessors.len(), f.accessors.len())
                        .with_provenance(f.provenance),
                ];
                let basis = if f.from_flags { "site_flags" } else { "shape" };
                if !f.getters.is_empty() {
                    evidence.push(
                        Evidence::counted("accessor_getters", f.getters.len(), f.getters.len())
                            .with_items(f.getters.clone())
                            .with_detail("basis", basis),
                    );
                }
                if !f.setters.is_empty() {
                    evidence.push(
                        Evidence::counted("accessor_setters", f.setters.len(), f.setters.len())
                            .with_items(f.setters.clone())
                            .with_detail("basis", basis),
                    );
                }
                if !f.redirected.is_empty() {
                    evidence.push(Evidence::counted(
                        "accesses_moved_into_accessors",
                        f.redirected.len(),
                        f.redirected.len(),
                    ));
                }
                // A getter and a setter pair is what an encapsulation adds;
                // two getters (or two setters) do not make one.
                let pair = !f.getters.is_empty() && !f.setters.is_empty();
                let (confidence, score) =
                    if f.measured && (!f.redirected.is_empty() || pair) {
                        (Confidence::Likely, 0.65)
                    } else {
                        (Confidence::Low, 0.35)
                    };
                let mut binding = Binding::new()
                    .with_shared("field", Side::Before, f.field_b.clone())
                    .with_shared("field_after", Side::After, f.field_a.clone())
                    .with_many("accessors", Side::After, f.accessors.clone());
                if !f.redirected.is_empty() {
                    binding = binding
                        .with_many_shared(
                            "redirected",
                            Side::Before,
                            f.redirected.iter().map(|r| r.0.clone()).collect(),
                        )
                        .with_many_shared(
                            "redirected_after",
                            Side::After,
                            f.redirected.iter().map(|r| r.1.clone()).collect(),
                        );
                }
                Candidate {
                    operator: ENCAPSULATE_FIELD,
                    binding,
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
        let Some(f) = b.first("field") else {
            return Check::Unchecked("binding has no field");
        };
        let mut failed = Vec::new();
        if state.entity(f).is_none() {
            failed.push(format!("field `{f}` does not exist"));
        }
        for a in b.get("accessors") {
            if state.entity(a).is_some() {
                failed.push(format!("accessor `{a}` already exists"));
            }
        }
        if failed.is_empty() {
            Check::Held
        } else {
            Check::Failed(failed)
        }
    }

    fn postcondition(&self, after: &dyn Facts, b: &Binding) -> Check {
        let Some(f) = b.first("field_after") else {
            return Check::Unchecked("binding has no field");
        };
        let missing: Vec<String> = b
            .get("accessors")
            .iter()
            .filter(|a| !after.outgoing(a, Some(&accesses())).any(|r| r.other == f))
            .map(|a| format!("accessor `{a}` does not access `{f}`"))
            .collect();
        if missing.is_empty() {
            Check::Held
        } else {
            Check::Failed(missing)
        }
    }

    fn explains(&self, cx: &DetectCx<'_>, b: &Binding) -> Explained {
        let mut e = Explained::default();
        for a in b.get("accessors") {
            for k in subtree_after(cx, a) {
                e.added(&k);
            }
        }
        let mut sink = Vec::new();
        redirects(cx, b, &mut e, &mut sink);
        e
    }

    fn edits(&self, cx: &DetectCx<'_>, b: &Binding) -> Vec<Edit> {
        let mut edits = Vec::new();
        for a in b.get("accessors") {
            for k in subtree_after(cx, a) {
                if let Some(entity) = new_entity(cx.after, &k) {
                    edits.push(Edit::Add { key: k, entity });
                }
            }
        }
        let mut sink = Explained::default();
        redirects(cx, b, &mut sink, &mut edits);
        edits
    }

    fn preserves_behaviour(&self, _cx: &DetectCx<'_>, _b: &Binding) -> (Tri, String) {
        (
            Tri::Unknown,
            "encapsulation: accessors are not compared to what they replace".to_string(),
        )
    }
}

/// The callers that used the field now call accessors, and the owner holds
/// the accessors.
fn redirects(cx: &DetectCx<'_>, b: &Binding, ex: &mut Explained, edits: &mut Vec<Edit>) {
    let Some(fb) = b.first("field") else {
        return;
    };
    for (cb, ca) in b.get("redirected").iter().zip(b.get("redirected_after")) {
        ex.relation_removed(cb, &accesses(), fb);
        edits.push(Edit::RemoveRelation {
            from: cb.clone(),
            kind: accesses(),
            to: fb.to_string(),
        });
        members::owner_fingerprints(cx, cb, ca, ex, edits);
    }
    if let Some(oa) = b
        .first("field_after")
        .and_then(|f| cx.after.entity(f))
        .and_then(|e| e.parent.map(String::from))
        && let Some(ob) = cx.state.reverse.get(&oa)
    {
        members::ancestor_fingerprints(cx, ob, &oa, &BTreeSet::new(), ex, edits);
    }
}
