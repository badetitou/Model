//! `rename` of a type or of a logical namespace: same parent, another name,
//! the same members under the same relative descriptors. Members, fields and
//! parameters are not covered yet.

use model_diff::Facts;

use crate::ops::catalogue::{RENAME, RENAME_ALIASES};
use crate::ops::containers;
use crate::ops::cx::DetectCx;
use crate::ops::operator::Operator;
use crate::ops::types::{
    Alias, Binding, Candidate, Check, Edit, Explained, Needs, OperatorId, Phase, RoleClass,
    RoleSpec, Side, Tier, Tri,
};

pub struct Rename;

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

impl Operator for Rename {
    fn id(&self) -> OperatorId {
        RENAME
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
        &RENAME_ALIASES
    }
    fn needs(&self) -> Needs {
        Needs::default()
    }

    fn detect(&self, cx: &DetectCx<'_>) -> Vec<Candidate> {
        let mut out = containers::candidates(cx, RENAME, RoleClass::Type, |p| {
            !p.name_equal && !p.parent_moved && p.score >= 0.6
        });
        out.extend(containers::candidates(
            cx,
            RENAME,
            RoleClass::Namespace,
            |p| !p.name_equal && !p.parent_moved && !p.dir_backed && p.score >= 0.6,
        ));
        out
    }

    fn precondition(&self, state: &dyn Facts, b: &Binding) -> Check {
        containers::precondition(state, b)
    }
    fn postcondition(&self, after: &dyn Facts, b: &Binding) -> Check {
        match (containers::postcondition(after, b), b.first("target")) {
            (Check::Held, Some(t)) => {
                let name_known = after.entity(t).is_some_and(|e| !e.name.is_empty());
                if name_known {
                    Check::Held
                } else {
                    Check::Failed(vec![format!("target `{t}` has no name")])
                }
            }
            (other, _) => other,
        }
    }

    fn explains(&self, cx: &DetectCx<'_>, b: &Binding) -> Explained {
        containers::find(cx, b).map_or_else(Explained::default, |p| p.explained(cx))
    }

    fn edits(&self, cx: &DetectCx<'_>, b: &Binding) -> Vec<Edit> {
        containers::find(cx, b).map_or_else(Vec::new, |p| p.edits(cx))
    }

    fn inverse(&self, b: &Binding) -> Option<(OperatorId, Binding)> {
        containers::inverse(RENAME, b)
    }

    fn preserves_behaviour(&self, cx: &DetectCx<'_>, b: &Binding) -> (Tri, String) {
        containers::verdict(cx, RENAME.as_str(), b)
    }
}
