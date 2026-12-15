//! `change-annotation`: the annotations (decorators) of a matched entity
//! changed: the profile names the prop that lists them, and, where
//! annotations are entities of their own, the added and removed ones count too.

use model_diff::Facts;

use crate::ops::catalogue::{CHANGE_ANNOTATION, CHANGE_ANNOTATION_ALIASES};
use crate::ops::cx::DetectCx;
use crate::ops::members;
use crate::ops::operator::Operator;
use crate::ops::types::{
    Alias, Binding, Candidate, Check, Confidence, Edit, Evidence, Explained, Needs, OperatorId,
    Phase, RoleClass, RoleSpec, Side, Tier, Tri,
};
use crate::profile::Profile;

pub struct ChangeAnnotation;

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
        name: "removed_entities",
        side: Side::Before,
        accepts: RoleClass::Variable,
        many: true,
    },
    RoleSpec {
        name: "added_entities",
        side: Side::After,
        accepts: RoleClass::Variable,
        many: true,
    },
];

fn selector(p: &Profile) -> Option<&str> {
    p.props.annotations.as_deref()
}

/// The prop and its change for the pair.
fn change(
    cx: &DetectCx<'_>,
    before: &str,
    after: &str,
) -> Option<(String, Vec<String>, Vec<String>)> {
    let (b, a) = (cx.before.entity(before)?, cx.after.entity(after)?);
    let prop = selector(cx.profiles.get(b.language))?;
    let (added, removed) = members::list_change(&b, &a, prop);
    Some((prop.to_string(), added, removed))
}

/// Annotation entities that came or went under matched owners: `(owner
/// before, owner after, removed keys, added keys)`.
fn entity_changes(cx: &DetectCx<'_>) -> Vec<(String, String, Vec<String>, Vec<String>)> {
    use std::collections::BTreeMap;
    let mut by: BTreeMap<(String, String), (Vec<String>, Vec<String>)> = BTreeMap::new();
    let is_annotation = |facts: &dyn Facts, k: &str| {
        facts.entity(k).is_some_and(|e| {
            cx.profiles
                .get(e.language)
                .roles
                .annotation
                .iter()
                .any(|n| n == e.kind_name)
        })
    };
    for k in &cx.state.unmatched_before {
        if !is_annotation(cx.before, k) {
            continue;
        }
        if let Some(p) = cx.before.entity(k).and_then(|e| e.parent)
            && let Some(pa) = cx.state.pairs.get(p)
        {
            by.entry((p.to_string(), pa.clone())).or_default().0.push(k.clone());
        }
    }
    for k in &cx.state.unmatched_after {
        if !is_annotation(cx.after, k) {
            continue;
        }
        if let Some(p) = cx.after.entity(k).and_then(|e| e.parent)
            && let Some(pb) = cx.state.reverse.get(p)
        {
            by.entry((pb.clone(), p.to_string())).or_default().1.push(k.clone());
        }
    }
    by.into_iter()
        .map(|((b, a), (r, ad))| (b, a, r, ad))
        .collect()
}

impl Operator for ChangeAnnotation {
    fn id(&self) -> OperatorId {
        CHANGE_ANNOTATION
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
        &CHANGE_ANNOTATION_ALIASES
    }
    fn needs(&self) -> Needs {
        Needs::default()
    }
    fn not_looked_for(&self, p: &Profile) -> Option<&'static str> {
        (p.props.annotations.is_none() && p.roles.annotation.is_empty())
            .then_some("the profile names no annotation prop")
    }

    fn detect(&self, cx: &DetectCx<'_>) -> Vec<Candidate> {
        let mut pairs: Vec<(String, String, Vec<String>, Vec<String>)> =
            members::prop_changed_pairs(cx, selector)
                .into_iter()
                .map(|(b, a)| (b, a, Vec::new(), Vec::new()))
                .collect();
        for (b, a, r, ad) in entity_changes(cx) {
            match pairs.iter_mut().find(|p| p.0 == b) {
                Some(p) => {
                    p.2 = r;
                    p.3 = ad;
                }
                None => pairs.push((b, a, r, ad)),
            }
        }
        pairs.sort();
        pairs
            .into_iter()
            .map(|(b, a, removed_entities, added_entities)| {
                let (added, removed) = change(cx, &b, &a).map_or_else(
                    || (Vec::new(), Vec::new()),
                    |(_, ad, rm)| (ad, rm),
                );
                let mut evidence = Vec::new();
                if !added.is_empty() {
                    evidence.push(
                        Evidence::counted("annotations_added", added.len(), added.len())
                            .with_items(added),
                    );
                }
                if !removed.is_empty() {
                    evidence.push(
                        Evidence::counted("annotations_removed", removed.len(), removed.len())
                            .with_items(removed),
                    );
                }
                let mut binding = Binding::new()
                    .with_shared("source", Side::Before, b)
                    .with_shared("target", Side::After, a);
                if !removed_entities.is_empty() {
                    binding = binding.with_many("removed_entities", Side::Before, removed_entities);
                }
                if !added_entities.is_empty() {
                    binding = binding.with_many("added_entities", Side::After, added_entities);
                }
                Candidate {
                    operator: CHANGE_ANNOTATION,
                    binding,
                    evidence,
                    score: 1.0,
                    confidence: Confidence::Exact,
                    approximate: false,
                }
            })
            .collect()
    }

    fn precondition(&self, state: &dyn Facts, b: &Binding) -> Check {
        match b.first("source") {
            Some(s) if state.entity(s).is_some() => Check::Held,
            Some(s) => Check::Failed(vec![format!("entity `{s}` does not exist")]),
            None => Check::Unchecked("binding has no source"),
        }
    }

    fn postcondition(&self, after: &dyn Facts, b: &Binding) -> Check {
        match b.first("target") {
            Some(t) if after.entity(t).is_some() => Check::Held,
            Some(t) => Check::Failed(vec![format!("entity `{t}` does not exist")]),
            None => Check::Unchecked("binding has no target"),
        }
    }

    fn explains(&self, cx: &DetectCx<'_>, b: &Binding) -> Explained {
        let mut e = Explained::default();
        let (Some(s), Some(t)) = (b.first("source"), b.first("target")) else {
            return e;
        };
        if let Some((prop, ..)) = change(cx, s, t) {
            e.changed(s, &format!("props.{prop}"));
        }
        for k in b.get("removed_entities") {
            e.removed(k);
        }
        for k in b.get("added_entities") {
            e.added(k);
        }
        let mut sink = Vec::new();
        members::owner_fingerprints(cx, s, t, &mut e, &mut sink);
        e
    }

    fn edits(&self, cx: &DetectCx<'_>, b: &Binding) -> Vec<Edit> {
        let mut edits = Vec::new();
        let (Some(s), Some(t)) = (b.first("source"), b.first("target")) else {
            return edits;
        };
        if let (Some((prop, ..)), Some(a)) = (change(cx, s, t), cx.after.entity(t)) {
            edits.push(Edit::SetProp {
                key: s.to_string(),
                value: a.props.get(&prop).cloned(),
                prop,
            });
        }
        for k in b.get("removed_entities") {
            edits.push(Edit::Remove { key: k.clone() });
        }
        for k in b.get("added_entities") {
            if let Some(entity) = members::new_entity(cx.after, k) {
                edits.push(Edit::Add {
                    key: k.clone(),
                    entity,
                });
            }
        }
        let mut sink = Explained::default();
        members::owner_fingerprints(cx, s, t, &mut sink, &mut edits);
        edits
    }

    fn inverse(&self, b: &Binding) -> Option<(OperatorId, Binding)> {
        let (s, t) = (b.first("source")?, b.first("target")?);
        Some((
            CHANGE_ANNOTATION,
            Binding::new()
                .with_shared("source", Side::Before, t)
                .with_shared("target", Side::After, s),
        ))
    }

    fn preserves_behaviour(&self, _cx: &DetectCx<'_>, _b: &Binding) -> (Tri, String) {
        (
            Tri::Unknown,
            "an annotation can change behaviour through frameworks: not checked".to_string(),
        )
    }
}
