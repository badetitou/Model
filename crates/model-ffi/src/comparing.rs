//! Two models → `model.diff/1` / `model.refactor/1` text (feature `diff`).
//!
//! Profiles are the bundled ones of `model-factory`; fingerprint evidence is
//! whatever the two models were built with.

use model_core::Model;
use model_refactor::{Engine, Options, Profiles, StepEdits, apply_selected};
use serde::Deserialize;

/// Items kept per list when the options give no `limit`.
const DEFAULT_LIMIT: usize = 100;

/// `{ "op": [ids], "min_confidence": "exact|likely|low", "limit": n,
/// "before_label": s, "after_label": s }`.
#[derive(Default, Deserialize)]
struct Args {
    op: Option<Vec<String>>,
    min_confidence: Option<String>,
    limit: Option<usize>,
    before_label: Option<String>,
    after_label: Option<String>,
}

/// `{ "limit": n, "before_label": s, "after_label": s }`.
#[derive(Default, Deserialize)]
struct DiffArgs {
    limit: Option<usize>,
    before_label: Option<String>,
    after_label: Option<String>,
}

/// `options_json` is `None`, empty or an object of [`DiffArgs`].
pub(crate) fn diff(
    before: &Model,
    after: &Model,
    options_json: Option<&str>,
) -> Result<String, String> {
    let args: DiffArgs = match options_json.map(str::trim).filter(|s| !s.is_empty()) {
        None => DiffArgs::default(),
        Some(json) => serde_json::from_str(json).map_err(|e| format!("options: {e}"))?,
    };
    Ok(
        model_diff::diff(before, after, &model_diff::DiffOptions::default())
            .with_labels(args.before_label, args.after_label)
            .to_json(args.limit.unwrap_or(DEFAULT_LIMIT))
            .to_string(),
    )
}

/// `options_json` is `None`, empty or an object of [`Args`].
pub(crate) fn refactorings(
    before: &Model,
    after: &Model,
    options_json: Option<&str>,
) -> Result<String, String> {
    let args: Args = match options_json.map(str::trim).filter(|s| !s.is_empty()) {
        None => Args::default(),
        Some(json) => serde_json::from_str(json).map_err(|e| format!("options: {e}"))?,
    };
    let options = Options::from_args(
        args.op.as_deref().unwrap_or_default(),
        args.min_confidence.as_deref(),
    )?;
    let sources: Vec<&str> = model_factory::refactor_profiles()
        .into_iter()
        .map(|(_, json)| json)
        .collect();
    let profiles = Profiles::from_json_strs(&sources).map_err(|e| format!("profiles: {e}"))?;
    let mut report = Engine::new(profiles)
        .with_options(options)
        .run(before, after);
    report.before_label = args.before_label;
    report.after_label = args.after_label;
    Ok(report
        .to_json(args.limit.unwrap_or(DEFAULT_LIMIT))
        .to_string())
}

/// What-if application: `before` with the steps of a `model.refactor/1`
/// document (detected without a limit, so that steps carry their edits)
/// applied. `steps_json` is `None`, empty or a JSON array of step ids (all
/// steps when empty). Returns the model and a JSON summary
/// (`{"applied": [ids], "touched": [keys], "entities", "relations", "sites"}`).
pub(crate) fn apply(
    before: &Model,
    refactor_json: &str,
    steps_json: Option<&str>,
) -> Result<(Model, String), String> {
    let document: serde_json::Value =
        serde_json::from_str(refactor_json).map_err(|e| format!("refactor: {e}"))?;
    let ids: Vec<String> = match steps_json.map(str::trim).filter(|s| !s.is_empty()) {
        None => Vec::new(),
        Some(json) => serde_json::from_str(json).map_err(|e| format!("steps: {e}"))?,
    };
    let steps = StepEdits::of_document(&document).map_err(|e| e.to_string())?;
    let done = apply_selected(before, &steps, &ids).map_err(|e| e.to_string())?;
    let summary = serde_json::json!({
        "applied": done.applied,
        "touched": done.touched,
        "entities": done.model.entity_count(),
        "relations": done.model.relation_count(),
        "sites": done.model.site_count(),
    });
    Ok((done.model, summary.to_string()))
}
