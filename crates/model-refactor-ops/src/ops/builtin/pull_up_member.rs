//! `pull-up-member`: a callable or variable leaves one or several subtypes and
//! reappears, under the same name, in a supertype that already existed. The
//! hierarchy is declared (`inherits` / `implements`, before or after), so no
//! body evidence is needed for `likely`; equal bodies and resolved references
//! raise it.

use std::collections::BTreeMap;

use model_core::Provenance;
use model_diff::Facts;

use crate::ops::catalogue::{PULL_UP_MEMBER, PULL_UP_MEMBER_ALIASES, PUSH_DOWN_MEMBER};
use crate::ops::cx::DetectCx;
use crate::ops::members::{
    self, Direction, Move, Relocation, relocation_candidate, relocation_verdict,
};
use crate::ops::operator::Operator;
use crate::ops::types::{
    Alias, Binding, Candidate, Check, Confidence, Edit, Explained, Needs, OperatorId, Phase,
    RoleClass, RoleSpec, Tier, Tri,
};

pub struct PullUpMember;

static ROLES: [RoleSpec; 4] = members::relocation_roles(RoleClass::Callable);

impl Operator for PullUpMember {
    fn id(&self) -> OperatorId {
        PULL_UP_MEMBER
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
        &PULL_UP_MEMBER_ALIASES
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
        let ups: Vec<(&Move, Provenance)> = all
            .iter()
            .filter_map(|m| match members::hierarchy(cx, m) {
                Some((Direction::Up, p)) => Some((m, p)),
                _ => None,
            })
            .collect();
        // A source that could go to several supertypes is ambiguous.
        let mut targets_of: BTreeMap<&str, usize> = BTreeMap::new();
        for (m, _) in &ups {
            *targets_of.entry(m.b.key.as_str()).or_default() += 1;
        }
        let mut by_target: BTreeMap<&str, Vec<(&Move, Provenance)>> = BTreeMap::new();
        for (m, p) in &ups {
            by_target.entry(m.a.key.as_str()).or_default().push((m, *p));
        }
        by_target
            .values()
            .filter_map(|group| {
                let moves: Vec<&Move> = group.iter().map(|(m, _)| *m).collect();
                let ambiguous = moves
                    .iter()
                    .any(|m| targets_of.get(m.b.key.as_str()).copied().unwrap_or(0) > 1);
                let provenance = group.iter().map(|(_, p)| *p).min_by_key(|p| match p {
                    Provenance::Scip => 3,
                    Provenance::Frontend => 2,
                    Provenance::TreeSitter => 1,
                    Provenance::Derived => 0,
                });
                relocation_candidate(
                    cx,
                    PULL_UP_MEMBER,
                    &moves,
                    ambiguous,
                    Confidence::Likely,
                    provenance,
                )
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
        members::relocation_inverse(PUSH_DOWN_MEMBER, b)
    }
    fn preserves_behaviour(&self, cx: &DetectCx<'_>, b: &Binding) -> (Tri, String) {
        relocation_verdict(cx, "move-member", &Relocation::of(b), false)
    }
}
