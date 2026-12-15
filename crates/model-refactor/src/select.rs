//! Choosing steps to apply (design §6.4): the edit lists of a detection
//! [`Report`] or of a `model.refactor/1` document, selected by step id with
//! their dependencies checked, then replayed by [`apply_edits`].

use model_core::Model;
use model_refactor_ops::{Error, Result};
use serde::Deserialize;
use serde_json::Value;

use crate::SCHEMA;
use crate::engine::Report;
use crate::engine::apply::apply_edits;
use crate::ops::{Edit, rewrite_with};

/// What application needs of a step.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct StepEdits {
    pub id: String,
    #[serde(default)]
    pub depends_on: Vec<String>,
    #[serde(default)]
    pub edits: Option<Vec<Edit>>,
}

impl StepEdits {
    /// The steps of a detection report, in report order.
    pub fn of_report(report: &Report) -> Vec<StepEdits> {
        report
            .steps
            .iter()
            .map(|s| StepEdits {
                id: s.id.clone(),
                depends_on: s.depends_on.clone(),
                edits: Some(s.edits.clone()),
            })
            .collect()
    }

    /// The steps of a `model.refactor/1` document. Fails when the schema is
    /// another one, when the document lists only some of its steps (cut by a
    /// limit) or when a step carries no `edits`.
    pub fn of_document(doc: &Value) -> Result<Vec<StepEdits>> {
        let bad = |why: String| Error::Apply(why);
        if doc.get("schema").and_then(Value::as_str) != Some(SCHEMA) {
            return Err(bad(format!("not a {SCHEMA} document")));
        }
        let steps = doc
            .get("steps")
            .ok_or_else(|| bad("the document has no `steps`".into()))?;
        let (shown, total) = (steps.get("shown"), steps.get("total"));
        if shown != total {
            return Err(bad(
                "the document lists only some of its steps: detect with no limit".into(),
            ));
        }
        let items = steps
            .get("items")
            .cloned()
            .ok_or_else(|| bad("the document has no step `items`".into()))?;
        let items: Vec<StepEdits> =
            serde_json::from_value(items).map_err(|e| bad(format!("steps: {e}")))?;
        if let Some(s) = items.iter().find(|s| s.edits.is_none()) {
            return Err(bad(format!("step {} has no `edits`", s.id)));
        }
        Ok(items)
    }
}

/// The steps named by `ids` (all when empty), in document order. An unknown
/// id, or a step whose dependency is not selected, is an error.
pub fn select<'a>(steps: &'a [StepEdits], ids: &[String]) -> Result<Vec<&'a StepEdits>> {
    for id in ids {
        if !steps.iter().any(|s| &s.id == id) {
            let known: Vec<&str> = steps.iter().map(|s| s.id.as_str()).collect();
            return Err(Error::Apply(format!(
                "no step {id:?}: the steps are {known:?}"
            )));
        }
    }
    let selected: Vec<&StepEdits> = steps
        .iter()
        .filter(|s| ids.is_empty() || ids.contains(&s.id))
        .collect();
    for s in &selected {
        if let Some(d) = s
            .depends_on
            .iter()
            .find(|d| !selected.iter().any(|o| &o.id == *d))
        {
            return Err(Error::Apply(format!(
                "step {} depends on {d}: select it too",
                s.id
            )));
        }
    }
    Ok(selected)
}

/// The result of [`apply_selected`].
pub struct Applied {
    /// The model after the edits.
    pub model: Model,
    /// The ids of the steps applied, in document order.
    pub applied: Vec<String>,
    /// Keys (in `model`) of the entities the edits created, renamed, moved or
    /// changed: the seeds of an impact analysis.
    pub touched: Vec<String>,
}

/// `model` with the selected steps applied.
pub fn apply_selected(model: &Model, steps: &[StepEdits], ids: &[String]) -> Result<Applied> {
    let selected = select(steps, ids)?;
    let edits: Vec<Edit> = selected
        .iter()
        .flat_map(|s| s.edits.iter().flatten().cloned())
        .collect();
    let applied = apply_edits(model, &edits)?;
    let rewrites: Vec<(String, String)> = edits
        .iter()
        .filter_map(|e| match e {
            Edit::RekeyPrefix { from, to } => Some((from.clone(), to.clone())),
            _ => None,
        })
        .collect();
    let mut touched: Vec<String> = edits
        .iter()
        .filter_map(|e| match e {
            Edit::RekeyPrefix { to, .. } => Some(to.clone()),
            Edit::Add { key, .. } => Some(key.clone()),
            Edit::Reparent { key, .. }
            | Edit::SetName { key, .. }
            | Edit::SetFileOf { key, .. }
            | Edit::SetProp { key, .. } => Some(rewrite_with(&rewrites, key)),
            _ => None,
        })
        .filter(|k| applied.entities().any(|e| e.key() == k))
        .collect();
    touched.sort();
    touched.dedup();
    Ok(Applied {
        model: applied,
        applied: selected.iter().map(|s| s.id.clone()).collect(),
        touched,
    })
}
