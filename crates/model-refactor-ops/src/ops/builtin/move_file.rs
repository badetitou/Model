//! `move-file`: a source file or module moves to another directory and/or is
//! renamed. Its entities follow by key prefix (path-keyed languages) or by the
//! `file` fact (others); the directories it leaves and enters are implied.

use model_diff::Facts;

use crate::ops::catalogue::{MOVE_FILE, MOVE_FILE_ALIASES};
use crate::ops::containers;
use crate::ops::cx::DetectCx;
use crate::ops::operator::Operator;
use crate::ops::types::{
    Alias, Binding, Candidate, Check, Edit, Explained, Needs, OperatorId, Phase, RoleClass,
    RoleSpec, Side, Tier, Tri,
};

pub struct MoveFile;

static ROLES: [RoleSpec; 2] = [
    RoleSpec {
        name: "source",
        side: Side::Before,
        accepts: RoleClass::File,
        many: false,
    },
    RoleSpec {
        name: "target",
        side: Side::After,
        accepts: RoleClass::File,
        many: false,
    },
];

impl Operator for MoveFile {
    fn id(&self) -> OperatorId {
        MOVE_FILE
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
        &MOVE_FILE_ALIASES
    }
    fn needs(&self) -> Needs {
        Needs::default()
    }

    fn detect(&self, cx: &DetectCx<'_>) -> Vec<Candidate> {
        containers::candidates(cx, MOVE_FILE, RoleClass::File, |p| {
            if p.name_equal {
                return p.path_changed || p.parent_moved;
            }
            // A file rename needs more than a name change: the same content
            // shape, and something beyond an empty or trivial shape.
            p.score >= 0.6 && (p.shape_union >= 2 || p.fp_total > 0 || p.name_follows)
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
        containers::inverse(MOVE_FILE, b)
    }

    fn preserves_behaviour(&self, cx: &DetectCx<'_>, b: &Binding) -> (Tri, String) {
        let (tri, reason) = containers::verdict(cx, MOVE_FILE.as_str(), b);
        if tri == Tri::Unknown {
            return (
                tri,
                format!("importers not checked: {reason}"),
            );
        }
        (tri, reason)
    }
}
