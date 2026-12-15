//! The result of a detection: steps, residual, coverage and what was not
//! looked for. [`Report::to_json`] renders `model.refactor/1`.

use std::collections::BTreeMap;

use model_core::Range;

use crate::ops::{Check, Confidence, Evidence, OperatorId, Side, Tier, Tri};

/// A bound entity as shown in a step.
#[derive(Debug, Clone, PartialEq)]
pub struct StepRole {
    pub name: String,
    pub side: Side,
    pub key: String,
    pub file: Option<String>,
    pub range: Option<Range>,
}

/// One detected refactoring.
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub id: String,
    /// The operator ids: one for a primitive, several for a composite.
    pub op: Vec<OperatorId>,
    /// The operator that produced the step (the composite's own id).
    pub operator: OperatorId,
    /// Catalogue names: catalogue key -> names.
    pub aliases: BTreeMap<&'static str, Vec<&'static str>>,
    pub tier: Tier,
    pub roles: Vec<StepRole>,
    pub confidence: Confidence,
    pub approximate: bool,
    pub score: f64,
    pub evidence: Vec<Evidence>,
    /// Delta items explained: entities (removed, added, changed) and relations.
    pub explains_entities: usize,
    pub explains_relations: usize,
    pub depends_on: Vec<String>,
    /// The key rewrites and structural edits of the step, in `before` / `after`
    /// keys: what [`crate::apply`] replays.
    pub edits: Vec<crate::ops::Edit>,
    pub preconditions: Check,
    pub postconditions: Check,
    pub preserves_behaviour: Tri,
    pub behaviour_reason: String,
    /// `"builtin"` or the id of the plug-in.
    pub source: String,
}

/// An entity left unexplained.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResidualEntity {
    pub key: String,
    pub kind: String,
    pub file: Option<String>,
    pub range: Option<Range>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResidualChange {
    pub before: String,
    pub after: String,
    pub facets: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResidualRelation {
    pub from: String,
    pub kind: String,
    pub to: String,
}

/// What no step explains: the structural delta between `before` with every
/// step applied and `after`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Residual {
    pub entities_added: Vec<ResidualEntity>,
    pub entities_removed: Vec<ResidualEntity>,
    pub entities_changed: Vec<ResidualChange>,
    pub relations_added: Vec<ResidualRelation>,
    pub relations_removed: Vec<ResidualRelation>,
}

impl Residual {
    pub fn items(&self) -> usize {
        self.entities_added.len()
            + self.entities_removed.len()
            + self.entities_changed.len()
            + self.relations_added.len()
            + self.relations_removed.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items() == 0
    }
}

/// An operator that was not tried, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotLookedFor {
    pub op: OperatorId,
    pub languages: Vec<String>,
    pub reason: String,
}

/// Line ranges (0-based, inclusive) fully explained by exact steps.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Spans {
    pub before: Vec<(u32, u32)>,
    pub after: Vec<(u32, u32)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    pub before_label: Option<String>,
    pub after_label: Option<String>,
    pub engine_version: &'static str,
    pub profiles: BTreeMap<String, u32>,
    pub scope: String,
    pub steps: Vec<Step>,
    pub residual: Residual,
    pub explained: usize,
    pub total: usize,
    pub not_looked_for: Vec<NotLookedFor>,
    pub limits: Vec<String>,
    pub spans: BTreeMap<String, Spans>,
}
