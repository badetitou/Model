//! Model in the browser: files in, GraphQL out, no filesystem, no threads, no server.
//!
//! [`Engine`] is the pure Rust core (tested natively): it extracts the entities of in-memory
//! sources with tree-sitter (and Pharo's Tonel frontend), runs the language enrichers, freezes the
//! model and answers GraphQL requests with the same schema as `model-graphql`. `ModelSession`
//! (`wasm.rs`) is its `wasm-bindgen` face, used by fluid's `/analyse/owner/repo` page.
//! [`Engine::diff`] and [`Engine::refactorings`] compare two file sets (`model.diff/1`,
//! `model.refactor/1`), building both models in memory with body fingerprints on.

use std::sync::Arc;

use anyhow::Context;
use async_graphql::{Request, Variables};
use model_core::{Model, ModelBuilder};
use model_graphql::ModelSchema;
use model_refactor::{Engine as RefactorEngine, Options as RefactorOptions, Profiles};
use model_treesitter::{ExtractOptions, Extractor, FragmentSet};

#[cfg(target_arch = "wasm32")]
mod wasm;

/// Files of a repository (`(path relative to its root, text)`) and the model built from them.
#[derive(Default)]
pub struct Engine {
    files: Vec<(String, String)>,
    schema: Option<ModelSchema>,
    warnings: Vec<String>,
}

#[derive(Default, serde::Deserialize)]
struct RefactorArgs {
    op: Option<Vec<String>>,
    min_confidence: Option<String>,
    limit: Option<usize>,
    before_label: Option<String>,
    after_label: Option<String>,
}

#[derive(Default, serde::Deserialize)]
struct DiffArgs {
    limit: Option<usize>,
    before_label: Option<String>,
    after_label: Option<String>,
}

impl Engine {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_file(&mut self, path: impl Into<String>, content: impl Into<String>) {
        self.files.push((path.into(), content.into()));
    }

    /// Warnings of the last [`build`](Self::build) (unreadable or unparsable files).
    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    /// Extracts the model of the files added so far and prepares its GraphQL schema.
    pub fn build(&mut self) -> anyhow::Result<()> {
        let (model, warnings) = build_model(&self.files, false)?;
        self.schema =
            Some(model_graphql::schema(Arc::new(model)).context("building the GraphQL schema")?);
        self.warnings = warnings;
        self.files = Vec::new();
        Ok(())
    }

    /// `model.diff/1` between two file sets, each built in memory (no schema, no state).
    /// `limit` caps every list (`0` = all).
    pub fn diff(
        before: &[(String, String)],
        after: &[(String, String)],
        limit: usize,
    ) -> anyhow::Result<String> {
        Self::diff_with(before, after, &format!(r#"{{"limit":{limit}}}"#))
    }

    /// [`diff`](Self::diff) with options: empty or an object
    /// `{ "limit": n, "before_label": s, "after_label": s }` (limit defaults to 100).
    pub fn diff_with(
        before: &[(String, String)],
        after: &[(String, String)],
        options_json: &str,
    ) -> anyhow::Result<String> {
        let options: DiffArgs = if options_json.trim().is_empty() {
            DiffArgs::default()
        } else {
            serde_json::from_str(options_json).context("expected a JSON options object")?
        };
        let (old, _) = build_model(before, true).context("building the before model")?;
        let (new, _) = build_model(after, true).context("building the after model")?;
        let report = model_diff::diff(&old, &new, &model_diff::DiffOptions::default())
            .with_labels(options.before_label, options.after_label);
        Ok(report.to_json(options.limit.unwrap_or(100)).to_string())
    }

    /// `model.refactor/1` between two file sets, with the bundled profiles and body
    /// fingerprints on. `options_json` is empty or an object
    /// `{ "op": [ids], "min_confidence": "exact|likely|low", "limit": n,
    /// "before_label": s, "after_label": s }`.
    pub fn refactorings(
        before: &[(String, String)],
        after: &[(String, String)],
        options_json: &str,
    ) -> anyhow::Result<String> {
        let options: RefactorArgs = if options_json.trim().is_empty() {
            RefactorArgs::default()
        } else {
            serde_json::from_str(options_json).context("expected a JSON options object")?
        };
        let refactor_options = RefactorOptions::from_args(
            options.op.as_deref().unwrap_or_default(),
            options.min_confidence.as_deref(),
        )
        .map_err(|e| anyhow::anyhow!(e))?;
        let mut sources: Vec<&str> = model_treesitter::refactor_profiles()
            .iter()
            .map(|(_, json)| *json)
            .collect();
        sources.push(model_lang_pharo::REFACTOR_PROFILE);
        let profiles = Profiles::from_json_strs(&sources).context("loading the profiles")?;
        let (old, _) = build_model(before, true).context("building the before model")?;
        let (new, _) = build_model(after, true).context("building the after model")?;
        let mut report = RefactorEngine::new(profiles)
            .with_options(refactor_options)
            .run(&old, &new);
        report.before_label = options.before_label;
        report.after_label = options.after_label;
        Ok(report.to_json(options.limit.unwrap_or(100)).to_string())
    }

    /// Runs a GraphQL request (`{ query, variables?, operationName? }` as JSON) and returns the
    /// response as JSON (`{ data, errors }`). Errors of the query itself are in the response.
    pub fn execute(&self, request_json: &str) -> anyhow::Result<String> {
        let schema = self.schema.as_ref().context("the model is not built yet")?;
        let body: serde_json::Value =
            serde_json::from_str(request_json).context("expected a JSON GraphQL request")?;
        let query = body
            .get("query")
            .and_then(|q| q.as_str())
            .context("the request has no `query`")?;
        let mut request = Request::new(query);
        if let Some(vars) = body.get("variables").filter(|v| !v.is_null()) {
            request = request.variables(Variables::from_json(vars.clone()));
        }
        if let Some(name) = body.get("operationName").and_then(|n| n.as_str()) {
            request = request.operation_name(name);
        }
        // The schema does no I/O: the future resolves without a runtime.
        let response = futures_executor::block_on(schema.execute(request));
        Ok(serde_json::to_string(&response)?)
    }
}

fn has_extension(files: &[(String, String)], extensions: &[&str]) -> bool {
    files.iter().any(|(p, _)| {
        p.rsplit_once('.')
            .is_some_and(|(_, ext)| extensions.contains(&ext))
    })
}

/// The model of `files` and the warnings of the build. `fingerprints` adds the body fingerprints
/// refactoring detection reads (tree-sitter languages and Pharo).
fn build_model(
    files: &[(String, String)],
    fingerprints: bool,
) -> anyhow::Result<(Model, Vec<String>)> {
    let mut warnings = Vec::new();
    let mut b = ModelBuilder::new();

    let opts = ExtractOptions {
        fingerprints,
        ..ExtractOptions::default()
    };
    let extractor = Extractor::new(&opts)?;
    let mut set = FragmentSet::new();
    for (path, content) in files {
        match extractor.fragment(path, content.as_bytes()) {
            Ok(Some(fragment)) => {
                set.insert(fragment);
            }
            Ok(None) => {}
            Err(e) => warnings.push(format!("{path}: {e:#}")),
        }
    }
    set.compose(&mut b, opts.relations);

    if files
        .iter()
        .any(|(p, _)| model_lang_pharo::is_tonel_source(p))
    {
        let pharo = model_lang_pharo::PharoOptions { fingerprints };
        model_lang_pharo::extract_sources_with(&mut b, files, &pharo, &mut warnings);
    }
    if has_extension(files, &["py"]) {
        model_lang_python::enrich_sources(&mut b, files);
    }
    let texts: Vec<(&str, &str)> = files
        .iter()
        .map(|(p, c)| (p.as_str(), c.as_str()))
        .collect();
    if has_extension(files, &["ts", "tsx"]) {
        model_lang_typescript::enrich_sources(&mut b, &texts, &mut warnings);
    }
    if has_extension(files, &["java"]) {
        model_lang_java::enrich_sources(&mut b, &texts, &[]).context("Java enrichment")?;
    }
    Ok((b.build(), warnings))
}

#[cfg(test)]
mod tests;
