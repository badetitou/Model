//! `move-and-inline-callable`: composite of a move and `inline-callable`: the removed callable is inlined into a caller of another type.

use model_core::Provenance;
use model_diff::Facts;

use crate::ops::catalogue::{MOVE_AND_INLINE_CALLABLE, MOVE_AND_INLINE_CALLABLE_ALIASES, EXTRACT_AND_MOVE_CALLABLE};
use crate::ops::cx::DetectCx;
use crate::ops::extraction as x;
use crate::ops::operator::Operator;
use crate::ops::types::{
    Alias, Binding, Candidate, Check, Edit, Explained, Needs, OperatorId, Phase, RoleSpec, Tier,
    Tri,
};

pub struct MoveAndInlineCallable;

impl Operator for MoveAndInlineCallable {
    fn id(&self) -> OperatorId {
        MOVE_AND_INLINE_CALLABLE
    }
    fn tier(&self) -> Tier {
        Tier::Two
    }
    fn phase(&self) -> Phase {
        Phase::Content
    }
    fn roles(&self) -> &'static [RoleSpec] {
        &x::INLINE_ROLES
    }
    fn aliases(&self) -> &'static [Alias] {
        &MOVE_AND_INLINE_CALLABLE_ALIASES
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
        x::detect_inline(cx, MOVE_AND_INLINE_CALLABLE, true)
    }
    fn precondition(&self, state: &dyn Facts, b: &Binding) -> Check {
        x::inline_precondition(state, b)
    }
    fn postcondition(&self, after: &dyn Facts, b: &Binding) -> Check {
        x::inline_postcondition(after, b)
    }
    fn explains(&self, cx: &DetectCx<'_>, b: &Binding) -> Explained {
        x::inline_explains(cx, b)
    }
    fn edits(&self, cx: &DetectCx<'_>, b: &Binding) -> Vec<Edit> {
        x::inline_edits(cx, b)
    }
    fn inverse(&self, b: &Binding) -> Option<(OperatorId, Binding)> {
        x::inline_inverse(EXTRACT_AND_MOVE_CALLABLE, b)
    }
    fn preserves_behaviour(&self, _cx: &DetectCx<'_>, _b: &Binding) -> (Tri, String) {
        (Tri::Unknown, x::INLINE_REASON.to_string())
    }
}
