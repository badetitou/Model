//! `extract-type`: a new type that receives at least two members from one matched type, which now refers to it (or is its supertype).

use model_core::{Provenance, RelationKind};
use model_diff::Facts;

use crate::ops::catalogue::{EXTRACT_TYPE, EXTRACT_TYPE_ALIASES, INLINE_TYPE};
use crate::ops::cx::DetectCx;
use crate::ops::operator::Operator;
use crate::ops::typesplit::{self as t, Dir};
use crate::ops::types::{
    Alias, Binding, Candidate, Check, Edit, Explained, Needs, OperatorId, Phase, RoleSpec, Tier,
    Tri,
};

pub struct ExtractType;

impl Operator for ExtractType {
    fn id(&self) -> OperatorId {
        EXTRACT_TYPE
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
        &t::EXTRACT_ROLES
    }
    fn aliases(&self) -> &'static [Alias] {
        &EXTRACT_TYPE_ALIASES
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

    fn alias_applies(
        &self,
        alias: &Alias,
        _before: &dyn Facts,
        after: &dyn Facts,
        b: &Binding,
    ) -> bool {
        // "Extract Subclass" when the new type inherits the old one.
        let subclass = match (b.first("extracted"), b.first("from_after")) {
            (Some(t), Some(o)) => after.outgoing(t, None).any(|r| {
                matches!(r.kind, RelationKind::Inherits | RelationKind::Implements) && r.other == o
            }),
            _ => false,
        };
        match alias.name {
            "Extract Subclass" => subclass,
            "Extract Class" => alias.catalogue == crate::ops::types::Catalogue::Fowler2 || !subclass,
            _ => true,
        }
    }

    fn detect(&self, cx: &DetectCx<'_>) -> Vec<Candidate> {
        t::detect(cx, EXTRACT_TYPE, Dir::Extract)
    }
    fn precondition(&self, state: &dyn Facts, b: &Binding) -> Check {
        t::precondition(state, b, Dir::Extract)
    }
    fn postcondition(&self, after: &dyn Facts, b: &Binding) -> Check {
        t::postcondition(after, b, Dir::Extract)
    }
    fn explains(&self, cx: &DetectCx<'_>, b: &Binding) -> Explained {
        t::explains(cx, b, Dir::Extract)
    }
    fn edits(&self, cx: &DetectCx<'_>, b: &Binding) -> Vec<Edit> {
        t::edits(cx, b, Dir::Extract)
    }
    fn inverse(&self, b: &Binding) -> Option<(OperatorId, Binding)> {
        t::inverse(b, Dir::Extract, INLINE_TYPE)
    }
    fn preserves_behaviour(&self, _cx: &DetectCx<'_>, _b: &Binding) -> (Tri, String) {
        (Tri::Unknown, t::EXTRACT_REASON.to_string())
    }
}
