//! The [`Operator`] and [`Plugin`] traits (design §3.2 and §5.1).

use model_diff::Facts;

use super::cx::DetectCx;
use super::types::{
    Alias, Binding, Candidate, Check, Edit, Explained, Needs, OperatorId, Phase, RoleSpec, Tier,
    Tri,
};
use crate::profile::Profile;

/// One primitive (or composite) refactoring: how to find it, check it and
/// apply it. Operators are language-neutral: they read roles through the
/// profile, never a language name.
pub trait Operator: Send + Sync {
    fn id(&self) -> OperatorId;
    fn tier(&self) -> Tier;
    fn roles(&self) -> &'static [RoleSpec];
    fn aliases(&self) -> &'static [Alias];
    fn needs(&self) -> Needs;

    /// When the operator runs; containers rewrite keys and so go first.
    fn phase(&self) -> Phase {
        Phase::Member
    }

    /// The operator ids a step of this binding lists: the primitives of a
    /// composite, otherwise just `id`.
    fn components(&self, _cx: &DetectCx<'_>, _b: &Binding) -> Vec<OperatorId> {
        vec![self.id()]
    }

    /// Candidates over the unexplained delta. Pure and deterministic.
    fn detect(&self, cx: &DetectCx<'_>) -> Vec<Candidate>;

    /// Checked on the intermediate state: `before` plus the steps ordered
    /// before this one.
    fn precondition(&self, state: &dyn Facts, b: &Binding) -> Check;

    /// Checked on `after`.
    fn postcondition(&self, after: &dyn Facts, b: &Binding) -> Check;

    /// The primitive delta items this binding accounts for.
    fn explains(&self, cx: &DetectCx<'_>, b: &Binding) -> Explained;

    /// Virtual application: the edits replay and the overlay understand.
    fn edits(&self, cx: &DetectCx<'_>, b: &Binding) -> Vec<Edit>;

    /// The inverse step, when one exists.
    fn inverse(&self, _b: &Binding) -> Option<(OperatorId, Binding)> {
        None
    }

    /// Whether a catalogue name applies to this binding (an alias of one role
    /// class may still depend on the entity, e.g. interface versus class).
    fn alias_applies(
        &self,
        _alias: &Alias,
        _before: &dyn Facts,
        _after: &dyn Facts,
        _b: &Binding,
    ) -> bool {
        true
    }

    /// Whether the operator finds nothing without body fingerprints (a
    /// content operator, tier 2), as opposed to using them as a tie-breaker.
    fn requires_fingerprints(&self) -> bool {
        false
    }

    /// Why the operator cannot look for anything in a language, when its
    /// profile lacks the facts it needs; `None` when it can.
    fn not_looked_for(&self, _profile: &Profile) -> Option<&'static str> {
        None
    }

    /// Behaviour preservation of this instance and the reason (design §4.4).
    /// Never `True` without resolved reference evidence.
    fn preserves_behaviour(&self, cx: &DetectCx<'_>, b: &Binding) -> (Tri, String);
}

/// Adds detection the generic operators cannot do (design §5.1).
pub trait Plugin: Send + Sync {
    /// Stable id, reported as the `source` of the steps and evidence it adds.
    fn id(&self) -> &'static str;
    /// Languages it applies to; empty means all.
    fn languages(&self) -> &[&'static str];
    /// Extra operators, detected like the built-in ones.
    fn operators(&self) -> Vec<Box<dyn Operator>> {
        Vec::new()
    }
    /// Extra evidence on candidates of any operator; may raise or lower the
    /// confidence, never above what provenance allows.
    fn review(&self, _cx: &DetectCx<'_>, _candidate: &mut Candidate) {}
}
