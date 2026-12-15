//! `rename` of a callable or a variable (field, property, constant): the same
//! owner, another name. The evidence is the body fingerprint, the signature,
//! the declared type and the references that follow; constructors and
//! parameters are not covered here.

use std::collections::BTreeMap;

use model_core::Provenance;
use model_diff::Facts;

use crate::ops::behaviour;
use crate::ops::catalogue::{RENAME, RENAME_ALIASES};
use crate::ops::cx::DetectCx;
use crate::ops::members::{
    self, Body, PairView, Relocation, ambiguous, body_confidence, relocation_verdict,
    with_references,
};
use crate::ops::operator::Operator;
use crate::ops::types::{
    Alias, Binding, Candidate, Catalogue, Check, Confidence, Edit, Evidence, Explained, Needs,
    OperatorId, Phase, RoleClass, RoleSpec, Side, Tier, Tri,
};

pub struct RenameMember;

/// Members compared pairwise per owner before blocking on the body.
const PAIR_LIMIT: usize = 2500;

static ROLES: [RoleSpec; 2] = [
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
];

impl Operator for RenameMember {
    fn id(&self) -> OperatorId {
        RENAME
    }
    fn tier(&self) -> Tier {
        Tier::One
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
            parameters: false,
        }
    }
    fn phase(&self) -> Phase {
        Phase::Member
    }

    fn alias_applies(
        &self,
        alias: &Alias,
        _before: &dyn Facts,
        _after: &dyn Facts,
        _binding: &Binding,
    ) -> bool {
        // Parameters and locals have their own names.
        !(alias.catalogue == Catalogue::RefactoringMiner
            && matches!(alias.name, "Rename Parameter" | "Rename Variable"))
    }

    fn detect(&self, cx: &DetectCx<'_>) -> Vec<Candidate> {
        let before = members::unmatched(cx, Side::Before);
        let after = members::unmatched(cx, Side::After);
        struct Found<'a> {
            b: &'a members::Mem,
            a: &'a members::Mem,
            view: PairView<'a>,
        }
        let mut found: Vec<Found<'_>> = Vec::new();
        let mut after_by_owner: BTreeMap<&str, Vec<&members::Mem>> = BTreeMap::new();
        for a in &after {
            after_by_owner.entry(a.owner.as_str()).or_default().push(a);
        }
        let mut before_per_owner: BTreeMap<&str, usize> = BTreeMap::new();
        for b in &before {
            *before_per_owner.entry(b.owner.as_str()).or_default() += 1;
        }
        let fpn = |facts: &dyn Facts, k: &str| {
            facts
                .entity(k)
                .and_then(|e| members::int(e.props.get(crate::props::FPN)))
        };
        for b in &before {
            let Some(owner) = members::image(cx, &b.owner) else {
                continue;
            };
            let Some(list) = after_by_owner.get(owner.as_str()) else {
                continue;
            };
            // A class that lost and gained thousands of members: only bodies
            // that are the same modulo names are worth comparing.
            let crowded = list.len() * before_per_owner[b.owner.as_str()] > PAIR_LIMIT;
            let b_fpn = fpn(cx.before, &b.key);
            for a in list {
                if a.class != b.class || a.name == b.name {
                    continue;
                }
                if crowded && (b_fpn.is_none() || b_fpn != fpn(cx.after, &a.key)) {
                    continue;
                }
                let Some(view) = PairView::new(cx, &b.key, &a.key) else {
                    continue;
                };
                if view.plausible() {
                    found.push(Found { b, a, view });
                }
            }
        }
        let tiers: Vec<(String, String, u8)> = found
            .iter()
            .map(|f| {
                let bonus = u8::from(f.view.types == Some(true));
                (f.b.key.clone(), f.a.key.clone(), f.view.body.tier() * 2 + bonus)
            })
            .collect();
        let amb = ambiguous(&tiers);
        let mut out = Vec::new();
        for (f, amb) in found.iter().zip(amb) {
            let Some((mut confidence, mut approximate, mut score)) =
                body_confidence(f.view.body, Confidence::Low, amb)
            else {
                continue;
            };
            let pairs = [(f.b.key.clone(), f.a.key.clone())];
            let stats = behaviour::references(cx, &pairs);
            confidence = with_references(confidence, f.view.body, &stats, amb, &mut approximate);
            let referenced = stats.weak_total > 0 && stats.weak_retargeted == stats.weak_total;
            if f.view.body == Body::Unknown
                && !amb
                && confidence == Confidence::Low
                && (f.view.types == Some(true) || referenced)
            {
                confidence = Confidence::Likely;
            }
            if stats.strong_total + stats.weak_total > 0 {
                score += 0.05;
            }
            let mut evidence = vec![Evidence::new("same_owner")];
            evidence.extend(f.view.evidence());
            if amb {
                evidence.push(Evidence::new("ambiguous_candidates"));
            }
            evidence.extend(stats.evidence());
            out.push(
                Candidate {
                    operator: RENAME,
                    binding: Binding::new()
                        .with("source", Side::Before, f.b.key.clone())
                        .with("target", Side::After, f.a.key.clone()),
                    evidence,
                    score: (score.min(1.0) * 1000.0).round() / 1000.0,
                    confidence,
                    approximate,
                }
                .normalise(),
            );
        }
        out
    }

    fn precondition(&self, state: &dyn Facts, b: &Binding) -> Check {
        Relocation::of(b).precondition(state, b)
    }
    fn postcondition(&self, after: &dyn Facts, b: &Binding) -> Check {
        Relocation::of(b).postcondition(after, b)
    }

    fn explains(&self, cx: &DetectCx<'_>, b: &Binding) -> Explained {
        Relocation::of(b).explained(cx)
    }

    fn edits(&self, cx: &DetectCx<'_>, b: &Binding) -> Vec<Edit> {
        Relocation::of(b).edits(cx)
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
        relocation_verdict(cx, RENAME.as_str(), &Relocation::of(b), true)
    }
}
