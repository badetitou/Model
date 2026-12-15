//! `move-namespace`: a namespace (package, directory) moves under another
//! parent, or a directory-backed namespace is renamed (its files change path).
//! A logical namespace that only changes its name is a `rename`.

use model_diff::Facts;

use crate::ops::catalogue::{MOVE_NAMESPACE, MOVE_NAMESPACE_ALIASES};
use crate::ops::containers;
use crate::ops::cx::DetectCx;
use crate::ops::operator::Operator;
use crate::ops::types::{
    Alias, Binding, Candidate, Check, Edit, Explained, Needs, OperatorId, Phase, RoleClass,
    RoleSpec, Side, Tier, Tri,
};

pub struct MoveNamespace;

static ROLES: [RoleSpec; 2] = [
    RoleSpec {
        name: "source",
        side: Side::Before,
        accepts: RoleClass::Namespace,
        many: false,
    },
    RoleSpec {
        name: "target",
        side: Side::After,
        accepts: RoleClass::Namespace,
        many: false,
    },
];

impl Operator for MoveNamespace {
    fn id(&self) -> OperatorId {
        MOVE_NAMESPACE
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
        &MOVE_NAMESPACE_ALIASES
    }
    fn needs(&self) -> Needs {
        Needs::default()
    }

    fn detect(&self, cx: &DetectCx<'_>) -> Vec<Candidate> {
        containers::candidates(cx, MOVE_NAMESPACE, RoleClass::Namespace, |p| {
            (p.name_equal && p.parent_moved) || p.dir_backed
        })
    }

    fn precondition(&self, state: &dyn Facts, b: &Binding) -> Check {
        containers::precondition(state, b)
    }
    fn postcondition(&self, after: &dyn Facts, b: &Binding) -> Check {
        containers::postcondition(after, b)
    }

    fn explains(&self, cx: &DetectCx<'_>, b: &Binding) -> Explained {
        containers::find(cx, b).map_or_else(Explained::default, |p| p.explained(cx))
    }

    fn edits(&self, cx: &DetectCx<'_>, b: &Binding) -> Vec<Edit> {
        containers::find(cx, b).map_or_else(Vec::new, |p| p.edits(cx))
    }

    fn inverse(&self, b: &Binding) -> Option<(OperatorId, Binding)> {
        containers::inverse(MOVE_NAMESPACE, b)
    }

    fn preserves_behaviour(&self, cx: &DetectCx<'_>, b: &Binding) -> (Tri, String) {
        containers::verdict(cx, MOVE_NAMESPACE.as_str(), b)
    }
}
