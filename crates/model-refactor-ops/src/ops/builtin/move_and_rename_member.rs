//! `move-and-rename` (composite) of a callable or variable: the member
//! changes owner and name at once. Needs a body that did not change (callable)
//! or an equal declared type (variable, `low`): nothing else ties the two.

use model_core::Provenance;
use model_diff::Facts;

use crate::ops::catalogue::{MOVE_AND_RENAME, MOVE_AND_RENAME_ALIASES, MOVE_MEMBER, RENAME};
use crate::ops::cx::DetectCx;
use crate::ops::members::{self, Relocation, ambiguous, relocation_candidate, relocation_verdict};
use crate::ops::operator::Operator;
use crate::ops::types::{
    Alias, Binding, Candidate, Check, Confidence, Edit, Explained, Needs, OperatorId, Phase,
    RoleClass, RoleSpec, Tier, Tri,
};

pub struct MoveAndRenameMember;

static ROLES: [RoleSpec; 4] = members::relocation_roles(RoleClass::Callable);

impl Operator for MoveAndRenameMember {
    fn id(&self) -> OperatorId {
        MOVE_AND_RENAME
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
        &MOVE_AND_RENAME_ALIASES
    }
    fn needs(&self) -> Needs {
        Needs {
            fingerprints: true,
            callers: Some(Provenance::Scip),
            parameters: false,
        }
    }
    fn components(&self, _cx: &DetectCx<'_>, _b: &Binding) -> Vec<OperatorId> {
        vec![MOVE_MEMBER, RENAME]
    }

    fn detect(&self, cx: &DetectCx<'_>) -> Vec<Candidate> {
        let moves = members::moves(cx, true);
        let tiers: Vec<(String, String, u8)> = moves
            .iter()
            .map(|m| {
                let bonus = u8::from(m.evidence.iter().any(|e| e.kind == "declared_types_equal"));
                (m.b.key.clone(), m.a.key.clone(), m.body.tier() * 2 + bonus)
            })
            .collect();
        let amb = ambiguous(&tiers);
        moves
            .iter()
            .zip(amb)
            .filter_map(|(m, amb)| {
                let mut c =
                    relocation_candidate(cx, MOVE_AND_RENAME, &[m], amb, Confidence::Low, None)?;
                if m.b.class == RoleClass::Variable {
                    c.confidence = c.confidence.min(Confidence::Low);
                }
                Some(c)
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
        members::relocation_inverse(MOVE_AND_RENAME, b)
    }
    fn preserves_behaviour(&self, cx: &DetectCx<'_>, b: &Binding) -> (Tri, String) {
        relocation_verdict(cx, RENAME.as_str(), &Relocation::of(b), true)
    }
}
