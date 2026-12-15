//! `rename` of a parameter: another name at the same position and with the
//! same type, under a callable that is the same entity on both sides. Needs
//! parameter entities. The evidence is the callable's body (identical modulo
//! identifier renamings) and the accesses that follow.

use model_core::Provenance;
use model_diff::Facts;

use crate::ops::behaviour;
use crate::ops::catalogue::{RENAME, RENAME_ALIASES};
use crate::ops::cx::DetectCx;
use crate::ops::members::{self, Body, with_references};
use crate::ops::operator::Operator;
use crate::ops::types::{
    Alias, Binding, Candidate, Catalogue, Check, Confidence, Edit, Evidence, Explained, Needs,
    OperatorId, Phase, RoleClass, RoleSpec, Side, Tier, Tri,
};
use crate::profile::{Profile, SignatureSource};

pub struct RenameParameter;

static ROLES: [RoleSpec; 2] = [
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
];

impl Operator for RenameParameter {
    fn id(&self) -> OperatorId {
        RENAME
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
        &RENAME_ALIASES
    }
    fn needs(&self) -> Needs {
        Needs {
            fingerprints: true,
            callers: Some(Provenance::TreeSitter),
            parameters: true,
        }
    }
    fn not_looked_for(&self, p: &Profile) -> Option<&'static str> {
        (p.signature.source != SignatureSource::Parameters)
            .then_some("no parameter entities: a parameter rename is not looked for")
    }

    fn alias_applies(
        &self,
        alias: &Alias,
        _before: &dyn Facts,
        _after: &dyn Facts,
        _binding: &Binding,
    ) -> bool {
        !(matches!(alias.name, "Rename Field" | "Rename Attribute")
            || (alias.catalogue == Catalogue::RefactoringMiner && alias.name == "Rename Variable"))
    }

    fn detect(&self, cx: &DetectCx<'_>) -> Vec<Candidate> {
        let mut out = Vec::new();
        for (bc, ac) in members::callables_with_param_changes(cx) {
            let Some(d) = members::param_diff(cx, &bc, &ac) else {
                continue;
            };
            let (Some(be), Some(ae)) = (cx.before.entity(&bc), cx.after.entity(&ac)) else {
                continue;
            };
            let body = Body::of(&be, &ae);
            for (rb, ra) in d.renamed {
                let stats = behaviour::references(cx, &[(rb.clone(), ra.clone())]);
                let types = members::same_declared_types(cx, &rb, &ra);
                let referenced = stats.weak_total > 0 && stats.weak_retargeted == stats.weak_total;
                let same_body = matches!(body, Body::Equal | Body::Normalised);
                let mut approximate = true;
                let mut confidence = if same_body || referenced || types == Some(true) {
                    Confidence::Likely
                } else {
                    Confidence::Low
                };
                confidence = with_references(
                    confidence,
                    if same_body { Body::Equal } else { Body::Unknown },
                    &stats,
                    false,
                    &mut approximate,
                );
                let mut evidence = vec![Evidence::new("same_position")];
                match body {
                    Body::Equal => evidence.push(Evidence::new("callable_body_equal")),
                    Body::Normalised => {
                        evidence.push(Evidence::new("callable_body_equal_modulo_names"));
                    }
                    _ => {}
                }
                if types == Some(true) {
                    evidence.push(Evidence::new("declared_types_equal"));
                }
                evidence.extend(stats.evidence());
                out.push(
                    Candidate {
                        operator: RENAME,
                        binding: Binding::new()
                            .with("source", Side::Before, rb)
                            .with("target", Side::After, ra),
                        evidence,
                        score: if confidence == Confidence::Low { 0.4 } else { 0.8 },
                        confidence,
                        approximate,
                    }
                    .normalise(),
                );
            }
        }
        out
    }

    fn precondition(&self, state: &dyn Facts, b: &Binding) -> Check {
        let (Some(s), Some(t)) = (b.first("source"), b.first("target")) else {
            return Check::Unchecked("binding has no source and target");
        };
        let mut failed = Vec::new();
        if state.entity(s).is_none() {
            failed.push(format!("parameter `{s}` does not exist"));
        }
        if s != t && state.entity(t).is_some() {
            failed.push(format!("parameter `{t}` already exists"));
        }
        if failed.is_empty() {
            Check::Held
        } else {
            Check::Failed(failed)
        }
    }

    fn postcondition(&self, after: &dyn Facts, b: &Binding) -> Check {
        match b.first("target") {
            Some(t) if after.entity(t).is_some() => Check::Held,
            Some(t) => Check::Failed(vec![format!("parameter `{t}` does not exist")]),
            None => Check::Unchecked("binding has no target"),
        }
    }

    fn explains(&self, cx: &DetectCx<'_>, b: &Binding) -> Explained {
        let mut e = Explained::default();
        let (Some(s), Some(t)) = (b.first("source"), b.first("target")) else {
            return e;
        };
        e.removed(s);
        e.added(t);
        let mut sink = Vec::new();
        if let (Some(pb), Some(pa)) = (
            cx.before.entity(s).and_then(|x| x.parent),
            cx.after.entity(t).and_then(|x| x.parent),
        ) {
            members::owner_fingerprints(cx, pb, pa, &mut e, &mut sink);
        }
        e
    }

    fn edits(&self, cx: &DetectCx<'_>, b: &Binding) -> Vec<Edit> {
        let mut edits = Vec::new();
        let (Some(s), Some(t)) = (b.first("source"), b.first("target")) else {
            return edits;
        };
        edits.push(Edit::RekeyPrefix {
            from: s.to_string(),
            to: t.to_string(),
        });
        if let Some(a) = cx.after.entity(t) {
            edits.push(Edit::SetName {
                key: s.to_string(),
                name: a.name.to_string(),
            });
        }
        if let (Some(pb), Some(pa)) = (
            cx.before.entity(s).and_then(|x| x.parent),
            cx.after.entity(t).and_then(|x| x.parent),
        ) {
            let mut sink = Explained::default();
            members::owner_fingerprints(cx, pb, pa, &mut sink, &mut edits);
        }
        edits
    }

    fn inverse(&self, b: &Binding) -> Option<(OperatorId, Binding)> {
        let (s, t) = (b.first("source")?, b.first("target")?);
        Some((
            RENAME,
            Binding::new()
                .with("source", Side::Before, t)
                .with("target", Side::After, s),
        ))
    }

    fn preserves_behaviour(&self, cx: &DetectCx<'_>, b: &Binding) -> (Tri, String) {
        match (b.first("source"), b.first("target")) {
            (Some(s), Some(t)) => behaviour::verdict(
                cx,
                RENAME.as_str(),
                &[(s.to_string(), t.to_string())],
                true,
            ),
            _ => (Tri::Unknown, "binding has no source and target".to_string()),
        }
    }
}
