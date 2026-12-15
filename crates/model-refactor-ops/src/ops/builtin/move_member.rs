//! `move-member`: a callable or variable changes owner, keeping its name, to
//! an owner that is not a super- or subtype of the old one (those are
//! `pull-up-member` and `push-down-member`). Evidence: the body fingerprint,
//! the signature and the references that follow.

use model_core::Provenance;
use model_diff::Facts;

use crate::ops::catalogue::{MOVE_MEMBER, MOVE_MEMBER_ALIASES};
use crate::ops::cx::DetectCx;
use crate::ops::members::{self, Relocation, ambiguous, relocation_candidate, relocation_verdict};
use crate::ops::operator::Operator;
use crate::ops::types::{
    Alias, Binding, Candidate, Check, Confidence, Edit, Explained, Needs, OperatorId, Phase,
    RoleClass, RoleSpec, Tier, Tri,
};

pub struct MoveMember;

static ROLES: [RoleSpec; 4] = members::relocation_roles(RoleClass::Callable);

impl Operator for MoveMember {
    fn id(&self) -> OperatorId {
        MOVE_MEMBER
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
        &MOVE_MEMBER_ALIASES
    }
    fn needs(&self) -> Needs {
        Needs {
            fingerprints: true,
            callers: Some(Provenance::Scip),
            parameters: false,
        }
    }

    fn detect(&self, cx: &DetectCx<'_>) -> Vec<Candidate> {
        let all = members::moves(cx, false);
        let moves: Vec<&members::Move> = all
            .iter()
            .filter(|m| members::hierarchy(cx, m).is_none())
            .collect();
        let tiers: Vec<(String, String, u8)> = moves
            .iter()
            .map(|m| (m.b.key.clone(), m.a.key.clone(), m.body.tier()))
            .collect();
        let amb = ambiguous(&tiers);
        moves
            .iter()
            .zip(amb)
            .filter_map(|(m, amb)| {
                relocation_candidate(cx, MOVE_MEMBER, &[m], amb, Confidence::Low, None)
            })
            .collect()
    }

    fn precondition(&self, state: &dyn Facts, b: &Binding) -> Check {
        Relocation::of(b).precondition(state, b)
    }
    fn postcondition(&self, after: &dyn Facts, b: &Binding) -> Check {
        Relocation::of(b).postcondition(after, b)
    }
    fn explains(&self, cx: &DetectCx<'_>, b: &Binding) -> Explained {
        Relocation::of(b).explained(cx)
    }
    fn edits(&self, cx: &DetectCx<'_>, b: &Binding) -> Vec<Edit> {
        Relocation::of(b).edits(cx)
    }
    fn inverse(&self, b: &Binding) -> Option<(OperatorId, Binding)> {
        members::relocation_inverse(MOVE_MEMBER, b)
    }
    fn preserves_behaviour(&self, cx: &DetectCx<'_>, b: &Binding) -> (Tri, String) {
        relocation_verdict(cx, MOVE_MEMBER.as_str(), &Relocation::of(b), false)
    }
}
