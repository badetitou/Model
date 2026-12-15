//! Matching and primitive delta between two code models.
//!
//! - [`keyed`]: the exact-key delta an incremental build reports.
//! - [`facts`]: [`Facts`], a read-only view by key implemented by a whole
//!   `Model` and by an owned, serialisable [`Neighbourhood`].
//! - [`rules`]: [`KeyRules`] and [`DiffOptions`], the data that says how keys
//!   are normalised before matching (no language is named in this crate).
//! - [`matching`] and [`delta`]: [`diff`] matches the entities of two models
//!   on normalised keys, resolves overloaded groups deterministically and
//!   reports what changed over the matching.
//! - [`json`]: [`Diff::to_json`], the `model.diff/1` document.
//!
//! Every output is sorted by key: identical inputs give identical results
//! whatever the order entities were built in.

mod delta;
mod error;
pub mod facts;
mod json;
pub mod keyed;
mod matching;
pub mod rules;

pub use delta::{Changed, Delta, EntityInfo, Facet, RelationDelta};
pub use error::{Error, Result};
pub use facts::{Coverage, EntityFacts, Facts, Neighbourhood, RelFacts};
pub use json::SCHEMA;
pub use matching::{AliasBroken, Basis, Matching, Pair};
pub use rules::{DiffOptions, KeyRules};

use model_core::{Model, Provenance};

/// What a side of the diff is, for reports.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SideInfo {
    /// Free-form label chosen by the caller (a commit id...).
    pub label: Option<String>,
    pub languages: Vec<String>,
    pub provenance: Vec<Provenance>,
}

impl SideInfo {
    fn of(model: &Model) -> SideInfo {
        let mut provenance: Vec<Provenance> = model.relations().map(|r| r.provenance()).collect();
        provenance.sort();
        provenance.dedup();
        let mut languages: Vec<String> = model
            .languages()
            .iter()
            .map(|l| l.as_str().to_string())
            .collect();
        languages.sort();
        SideInfo {
            label: None,
            languages,
            provenance,
        }
    }
}

/// The matching of two models and the delta over it.
#[derive(Debug, Clone, PartialEq)]
pub struct Diff {
    pub matching: Matching,
    pub delta: Delta,
    pub before: SideInfo,
    pub after: SideInfo,
    /// Normalisation steps in effect (`package`, `ordinal_disambiguators`...).
    pub normalisation: Vec<String>,
}

impl Diff {
    /// Sets the labels shown in the JSON report.
    pub fn with_labels(mut self, before: Option<String>, after: Option<String>) -> Diff {
        self.before.label = before;
        self.after.label = after;
        self
    }
}

/// Matches `before` and `after` and computes the delta (design §6.1).
pub fn diff(before: &Model, after: &Model, opts: &DiffOptions) -> Diff {
    let matching = matching::match_models(before, after, opts);
    let delta = delta::compute(before, after, &matching);
    Diff {
        matching,
        delta,
        before: SideInfo::of(before),
        after: SideInfo::of(after),
        normalisation: opts.normalisation(),
    }
}
