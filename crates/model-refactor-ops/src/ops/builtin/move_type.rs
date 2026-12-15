//! `move-type`: a type keeps its name and changes its container (namespace,
//! file or outer type). Where keys do not change (the language records the
//! container as a prop), a change of one of the profile's `move_props` is the
//! move.

use std::collections::BTreeSet;

use model_diff::{Facet, Facts};

use crate::ops::catalogue::{MOVE_TYPE, MOVE_TYPE_ALIASES};
use crate::ops::containers;
use crate::ops::cx::DetectCx;
use crate::ops::operator::Operator;
use crate::ops::types::{
    Alias, Binding, Candidate, Check, Confidence, Edit, Evidence, Explained, Needs, OperatorId,
    Phase, RoleClass, RoleSpec, Side, Tier, Tri,
};

pub struct MoveType;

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

/// One matched entity whose move prop changed with its type.
struct PropChange {
    before: String,
    after: String,
    props: Vec<String>,
    file_facet: bool,
}

/// The type `src` and its members whose `move_props` changed (the type must
/// be one of them), when `src` is a matched pair changed that way.
fn prop_move(cx: &DetectCx<'_>, src: &str, dst: &str) -> Option<Vec<PropChange>> {
    if cx.state.pairs.get(src).map(String::as_str) != Some(dst) {
        return None;
    }
    let a = cx.after.entity(dst)?;
    let moves = &cx.profiles.get(a.language).props.move_props;
    if moves.is_empty() || cx.role_class(&a) != RoleClass::Type {
        return None;
    }
    let mut keys = vec![src.to_string()];
    keys.extend(cx.descendants(Side::Before, src));
    let mut out = Vec::new();
    for k in keys {
        let (Some(after), Some(ch)) = (cx.state.pairs.get(&k), containers::changed_entry(cx, &k))
        else {
            continue;
        };
        let props: Vec<String> = ch
            .props
            .iter()
            .filter(|p| moves.contains(p))
            .cloned()
            .collect();
        if props.is_empty() {
            if k == src {
                return None;
            }
            continue;
        }
        out.push(PropChange {
            before: k,
            after: after.clone(),
            props,
            file_facet: ch.facets.contains(&Facet::File),
        });
    }
    Some(out)
}

impl Operator for MoveType {
    fn id(&self) -> OperatorId {
        MOVE_TYPE
    }
    fn tier(&self) -> Tier {
        Tier::One
    }
    fn phase(&self) -> Phase {
        Phase::Container
    }
    fn roles(&self) -> &'static [RoleSpec] {
        &ROLES
    }
    fn aliases(&self) -> &'static [Alias] {
        &MOVE_TYPE_ALIASES
    }
    fn needs(&self) -> Needs {
        Needs::default()
    }

    fn detect(&self, cx: &DetectCx<'_>) -> Vec<Candidate> {
        let mut out = containers::candidates(cx, MOVE_TYPE, RoleClass::Type, |p| {
            p.name_equal && p.parent_moved
        });
        // Moves recorded as a prop of a matched type.
        let mut seen = BTreeSet::new();
        for c in &cx.diff.delta.changed {
            if !c.facets.contains(&Facet::Props) || !seen.insert(c.before.as_str()) {
                continue;
            }
            let Some(changes) = prop_move(cx, &c.before, &c.after) else {
                continue;
            };
            let members = changes.len().saturating_sub(1);
            let total = cx.descendants(Side::Before, &c.before).len();
            let follows = members == total;
            let mut evidence = vec![
                Evidence::counted("move_prop_changed", changes.len(), changes.len())
                    .with_detail("props", changes[0].props.join(",")),
            ];
            if total > 0 {
                evidence.push(Evidence::counted("members_followed", members, total));
            }
            out.push(
                Candidate {
                    operator: MOVE_TYPE,
                    binding: Binding::new()
                        .with("source", Side::Before, c.before.clone())
                        .with("target", Side::After, c.after.clone()),
                    evidence,
                    score: if follows { 1.0 } else { 0.7 },
                    confidence: if follows && total > 0 {
                        Confidence::Exact
                    } else {
                        Confidence::Likely
                    },
                    approximate: !follows,
                }
                .normalise(),
            );
        }
        out
    }

    fn precondition(&self, state: &dyn Facts, b: &Binding) -> Check {
        containers::precondition(state, b)
    }
    fn postcondition(&self, after: &dyn Facts, b: &Binding) -> Check {
        containers::postcondition(after, b)
    }

    fn explains(&self, cx: &DetectCx<'_>, b: &Binding) -> Explained {
        if let (Some(s), Some(t)) = (b.first("source"), b.first("target"))
            && let Some(changes) = prop_move(cx, s, t)
        {
            let mut e = Explained::default();
            for c in &changes {
                e.changed(&c.before, Facet::Props.as_str());
                if c.file_facet {
                    e.changed(&c.before, Facet::File.as_str());
                }
            }
            return e;
        }
        containers::find(cx, b).map_or_else(Explained::default, |p| p.explained(cx))
    }

    fn edits(&self, cx: &DetectCx<'_>, b: &Binding) -> Vec<Edit> {
        if let (Some(s), Some(t)) = (b.first("source"), b.first("target"))
            && let Some(changes) = prop_move(cx, s, t)
        {
            let mut edits = Vec::new();
            let mut files = BTreeSet::new();
            for c in &changes {
                let (Some(be), Some(ae)) = (cx.before.entity(&c.before), cx.after.entity(&c.after))
                else {
                    continue;
                };
                for p in &c.props {
                    edits.push(Edit::SetProp {
                        key: c.before.clone(),
                        prop: p.clone(),
                        value: ae.props.get(p).cloned(),
                    });
                }
                if let (Some(f), Some(g)) = (be.file, ae.file)
                    && f != g
                {
                    files.insert((f.to_string(), g.to_string()));
                }
            }
            edits.extend(
                files
                    .into_iter()
                    .map(|(from, to)| Edit::SetFile { from, to }),
            );
            return edits;
        }
        containers::find(cx, b).map_or_else(Vec::new, |p| p.edits(cx))
    }

    fn inverse(&self, b: &Binding) -> Option<(OperatorId, Binding)> {
        containers::inverse(MOVE_TYPE, b)
    }

    fn preserves_behaviour(&self, cx: &DetectCx<'_>, b: &Binding) -> (Tri, String) {
        containers::verdict(cx, MOVE_TYPE.as_str(), b)
    }
}
