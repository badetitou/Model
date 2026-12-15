//! `change-modifier`: the modifiers of a matched entity changed (the profile
//! names the prop that lists them; a language that keeps none is not looked
//! for).

use model_diff::Facts;

use crate::ops::catalogue::{CHANGE_MODIFIER, CHANGE_MODIFIER_ALIASES};
use crate::ops::cx::DetectCx;
use crate::ops::members;
use crate::ops::operator::Operator;
use crate::ops::types::{
    Alias, Binding, Candidate, Check, Confidence, Edit, Evidence, Explained, Needs, OperatorId,
    Phase, RoleClass, RoleSpec, Side, Tier, Tri,
};
use crate::profile::Profile;

pub struct ChangeModifier;

static ROLES: [RoleSpec; 2] = [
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
];

fn selector(p: &Profile) -> Option<&str> {
    p.props.modifiers.as_deref()
}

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

impl Operator for ChangeModifier {
    fn id(&self) -> OperatorId {
        CHANGE_MODIFIER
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
        &CHANGE_MODIFIER_ALIASES
    }
    fn needs(&self) -> Needs {
        Needs::default()
    }
    fn not_looked_for(&self, p: &Profile) -> Option<&'static str> {
        p.props.modifiers.is_none().then_some("the profile names no modifiers prop")
    }

    fn detect(&self, cx: &DetectCx<'_>) -> Vec<Candidate> {
        members::prop_changed_pairs(cx, selector)
            .into_iter()
            .map(|(b, a)| {
                let (added, removed) = change(cx, &b, &a).map_or_else(
                    || (Vec::new(), Vec::new()),
                    |(_, ad, rm)| (ad, rm),
                );
                let mut evidence = Vec::new();
                if !added.is_empty() {
                    evidence.push(
                        Evidence::counted("modifiers_added", added.len(), added.len())
                            .with_items(added),
                    );
                }
                if !removed.is_empty() {
                    evidence.push(
                        Evidence::counted("modifiers_removed", removed.len(), removed.len())
                            .with_items(removed),
                    );
                }
                Candidate {
                    operator: CHANGE_MODIFIER,
                    binding: Binding::new()
                        .with_shared("source", Side::Before, b)
                        .with_shared("target", Side::After, a),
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
        let mut sink = Explained::default();
        members::owner_fingerprints(cx, s, t, &mut sink, &mut edits);
        edits
    }

    fn inverse(&self, b: &Binding) -> Option<(OperatorId, Binding)> {
        let (s, t) = (b.first("source")?, b.first("target")?);
        Some((
            CHANGE_MODIFIER,
            Binding::new()
                .with_shared("source", Side::Before, t)
                .with_shared("target", Side::After, s),
        ))
    }

    fn preserves_behaviour(&self, _cx: &DetectCx<'_>, _b: &Binding) -> (Tri, String) {
        (
            Tri::Unknown,
            "a modifier can change behaviour (async, visibility): not checked".to_string(),
        )
    }
}
