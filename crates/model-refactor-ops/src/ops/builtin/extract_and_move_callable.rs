//! `extract-and-move-callable`: composite of `extract-callable` and a move: the new callable lives in another type than the callable it was cut from.

use model_core::Provenance;
use model_diff::Facts;

use crate::ops::catalogue::{EXTRACT_AND_MOVE_CALLABLE, EXTRACT_AND_MOVE_CALLABLE_ALIASES, MOVE_AND_INLINE_CALLABLE};
use crate::ops::cx::DetectCx;
use crate::ops::extraction as x;
use crate::ops::operator::Operator;
use crate::ops::types::{
    Alias, Binding, Candidate, Check, Edit, Explained, Needs, OperatorId, Phase, RoleSpec, Tier,
    Tri,
};

pub struct ExtractAndMoveCallable;

impl Operator for ExtractAndMoveCallable {
    fn id(&self) -> OperatorId {
        EXTRACT_AND_MOVE_CALLABLE
    }
    fn tier(&self) -> Tier {
        Tier::Two
    }
    fn phase(&self) -> Phase {
        Phase::Content
    }
    fn roles(&self) -> &'static [RoleSpec] {
        &x::EXTRACT_ROLES
    }
    fn aliases(&self) -> &'static [Alias] {
        &EXTRACT_AND_MOVE_CALLABLE_ALIASES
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
        x::detect_extract(cx, EXTRACT_AND_MOVE_CALLABLE, true)
    }
    fn precondition(&self, state: &dyn Facts, b: &Binding) -> Check {
        x::extract_precondition(state, b)
    }
    fn postcondition(&self, after: &dyn Facts, b: &Binding) -> Check {
        x::extract_postcondition(after, b)
    }
    fn explains(&self, cx: &DetectCx<'_>, b: &Binding) -> Explained {
        x::extract_explains(cx, b)
    }
    fn edits(&self, cx: &DetectCx<'_>, b: &Binding) -> Vec<Edit> {
        x::extract_edits(cx, b)
    }
    fn inverse(&self, b: &Binding) -> Option<(OperatorId, Binding)> {
        x::extract_inverse(MOVE_AND_INLINE_CALLABLE, b)
    }
    fn preserves_behaviour(&self, _cx: &DetectCx<'_>, _b: &Binding) -> (Tri, String) {
        (Tri::Unknown, x::EXTRACT_REASON.to_string())
    }
}
