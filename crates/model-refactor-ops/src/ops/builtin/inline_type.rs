//! `inline-type`: a removed type whose members moved into one matched type, which referred to it.

use model_core::Provenance;
use model_diff::Facts;

use crate::ops::catalogue::{INLINE_TYPE, INLINE_TYPE_ALIASES, EXTRACT_TYPE};
use crate::ops::cx::DetectCx;
use crate::ops::operator::Operator;
use crate::ops::typesplit::{self as t, Dir};
use crate::ops::types::{
    Alias, Binding, Candidate, Check, Edit, Explained, Needs, OperatorId, Phase, RoleSpec, Tier,
    Tri,
};

pub struct InlineType;

impl Operator for InlineType {
    fn id(&self) -> OperatorId {
        INLINE_TYPE
    }
    fn tier(&self) -> Tier {
        Tier::Two
    }
    fn phase(&self) -> Phase {
        // With the member operators: its members' moves compete with it and
        // it explains more than any one of them.
        Phase::Member
    }
    fn roles(&self) -> &'static [RoleSpec] {
        &t::INLINE_ROLES
    }
    fn aliases(&self) -> &'static [Alias] {
        &INLINE_TYPE_ALIASES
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
        t::detect(cx, INLINE_TYPE, Dir::Inline)
    }
    fn precondition(&self, state: &dyn Facts, b: &Binding) -> Check {
        t::precondition(state, b, Dir::Inline)
    }
    fn postcondition(&self, after: &dyn Facts, b: &Binding) -> Check {
        t::postcondition(after, b, Dir::Inline)
    }
    fn explains(&self, cx: &DetectCx<'_>, b: &Binding) -> Explained {
        t::explains(cx, b, Dir::Inline)
    }
    fn edits(&self, cx: &DetectCx<'_>, b: &Binding) -> Vec<Edit> {
        t::edits(cx, b, Dir::Inline)
    }
    fn inverse(&self, b: &Binding) -> Option<(OperatorId, Binding)> {
        t::inverse(b, Dir::Inline, EXTRACT_TYPE)
    }
    fn preserves_behaviour(&self, _cx: &DetectCx<'_>, _b: &Binding) -> (Tri, String) {
        (Tri::Unknown, t::INLINE_REASON.to_string())
    }
}
