//! `move-and-rename` (composite): a type or logical namespace changes parent
//! and name at once. One step listing both primitives; it explains the same
//! items as its parts, so coverage prefers it.

use model_diff::Facts;

use crate::ops::catalogue::{
    MOVE_AND_RENAME, MOVE_AND_RENAME_ALIASES, MOVE_NAMESPACE, MOVE_TYPE, RENAME,
};
use crate::ops::containers;
use crate::ops::cx::DetectCx;
use crate::ops::operator::Operator;
use crate::ops::types::{
    Alias, Binding, Candidate, Check, Edit, Explained, Needs, OperatorId, Phase, RoleClass,
    RoleSpec, Side, Tier, Tri,
};

pub struct MoveAndRename;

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

impl Operator for MoveAndRename {
    fn id(&self) -> OperatorId {
        MOVE_AND_RENAME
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
        &MOVE_AND_RENAME_ALIASES
    }
    fn needs(&self) -> Needs {
        Needs::default()
    }

    fn components(&self, cx: &DetectCx<'_>, b: &Binding) -> Vec<OperatorId> {
        let is_namespace = b
            .first("source")
            .and_then(|k| cx.before.entity(k))
            .is_some_and(|e| cx.role_class(&e) == RoleClass::Namespace);
        vec![if is_namespace { MOVE_NAMESPACE } else { MOVE_TYPE }, RENAME]
    }

    fn detect(&self, cx: &DetectCx<'_>) -> Vec<Candidate> {
        let mut out = containers::candidates(cx, MOVE_AND_RENAME, RoleClass::Type, |p| {
            !p.name_equal && p.parent_moved && p.score >= 0.6
        });
        out.extend(containers::candidates(
            cx,
            MOVE_AND_RENAME,
            RoleClass::Namespace,
            |p| !p.name_equal && p.parent_moved && !p.dir_backed && p.score >= 0.6,
        ));
        out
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
        containers::inverse(MOVE_AND_RENAME, b)
    }

    fn preserves_behaviour(&self, cx: &DetectCx<'_>, b: &Binding) -> (Tri, String) {
        containers::verdict(cx, RENAME.as_str(), b)
    }
}
