//! The in-memory state behind the MCP tools: a frozen `Model` is loaded once
//! and swapped atomically on rebuild, so queries never pay the JSON reload.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::Instant;

use anyhow::{Context, Result, bail};
use model_analysis::{
    CommunityOptions, Degree, DegreeOptions, Direction, NeighborhoodOptions, PathOptions,
};
use model_cli::api::{self, GraphOptions, Query, ReportOptions};
use model_cli::load;
use model_cli::output::{AnalysisOut, ContextOut, EntityOut, ImpactOut, Side};
use model_core::{Model, RelationKind};
use model_factory::{BuildOptions, Progress};
use serde_json::{Value, json};

/// Caps a serialised list of records without losing the surrounding summary.
/// Accepts both a bare array and an object with a named array field.
fn cap_list(mut value: Value, top: usize, field: &str) -> Value {
    if top == 0 {
        return value;
    }
    let list = match &mut value {
        Value::Array(items) => Some(items),
        Value::Object(map) => map.get_mut(field).and_then(Value::as_array_mut),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => None,
    };
    if let Some(items) = list {
        items.truncate(top);
    }
    value
}

/// Where the server looks for its model and, optionally, the sources it can
/// rebuild from.
pub struct Config {
    pub model_path: PathBuf,
    pub root: Option<PathBuf>,
    pub build: BuildOptions,
}

struct Inner {
    model: Option<Model>,
    origin: String,
    rebuilds: usize,
    last_build: Option<Value>,
}

/// Cheap to clone: all handlers share the same `RwLock<Option<Model>>`.
#[derive(Clone)]
pub struct State {
    inner: Arc<RwLock<Inner>>,
    config: Arc<Config>,
}

/// The `model.json` beside a missing `--model` path: what the server used to
/// write before binary models became the default (`model.bin`).
fn legacy_json(path: &Path) -> Option<PathBuf> {
    let is_json = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("json"));
    let legacy = path.with_extension("json");
    (!path.is_file() && !is_json && legacy.is_file()).then_some(legacy)
}

/// Loads the saved model at `path`, or else its legacy `model.json`, which is
/// then saved again at `path` (best effort) so the next start loads it fast.
fn load_saved(path: &Path) -> Result<Option<(Model, String)>> {
    if path.is_file() {
        return Ok(Some((load::model(path)?, path.display().to_string())));
    }
    let Some(legacy) = legacy_json(path) else {
        return Ok(None);
    };
    let model = load::model(&legacy)?;
    if let Err(e) = load::write_model(path, &model, load::ModelFormat::of_path(path)) {
        eprintln!("model-mcp: could not save {}: {e:#}", path.display());
    }
    Ok(Some((model, legacy.display().to_string())))
}

/// Where the steps of [`State::apply`] come from.
pub enum ApplyFrom<'a> {
    /// A `model.refactor/1` document.
    Document(Value),
    /// A saved model, the state after.
    After(&'a Path),
}

/// Impact of the touched entities, asked of [`State::apply`].
pub struct ApplyImpact {
    pub depth: Option<usize>,
    pub limit: usize,
}

/// Arguments of [`State::apply`].
pub struct ApplyRequest<'a> {
    /// A saved base model; the loaded one when `None`.
    pub base: Option<&'a Path>,
    pub source: ApplyFrom<'a>,
    /// Step ids; all when empty.
    pub steps: &'a [String],
    pub impact: Option<ApplyImpact>,
    /// Replace the loaded model by the rewritten one.
    pub replace_loaded: bool,
}

/// Labels of a base-against-loaded comparison.
fn labels(base: &Path, inner: &Inner) -> (Option<String>, Option<String>) {
    (Some(base.display().to_string()), Some(inner.origin.clone()))
}

impl State {
    /// Loads the saved model (binary or JSON) at startup, falling back to a
    /// legacy `model.json` beside it. With none but a source root, builds it
    /// in-process instead. An empty state is valid: tools then tell the
    /// caller to run `model_rebuild`.
    pub fn new(config: Config) -> Result<Self> {
        let inner = if let Some((model, origin)) = load_saved(&config.model_path)? {
            Inner {
                origin,
                model: Some(model),
                rebuilds: 0,
                last_build: None,
            }
        } else if let Some(root) = &config.root {
            let built = model_factory::build(root, &config.build, &|p: Progress| {
                eprintln!("[{:>3}%] {}", p.pct, p.step);
            })?;
            let model = built.model;
            let mem = model.memory();
            load::write_model(
                &config.model_path,
                &model,
                load::ModelFormat::of_path(&config.model_path),
            )?;
            Inner {
                origin: format!("built from {}", root.display()),
                model: Some(model),
                rebuilds: 0,
                last_build: Some(json!({
                    "entities": mem.entities,
                    "relations": mem.relations,
                    "sites": mem.sites,
                })),
            }
        } else {
            Inner {
                origin: "none".into(),
                model: None,
                rebuilds: 0,
                last_build: None,
            }
        };
        Ok(Self {
            inner: Arc::new(RwLock::new(inner)),
            config: Arc::new(config),
        })
    }

    pub fn status(&self) -> Result<Value> {
        let inner = self
            .inner
            .read()
            .map_err(|e| anyhow::anyhow!(e.to_string()))?;
        let (entities, relations, sites) = inner
            .model
            .as_ref()
            .map(|m| {
                let mem = m.memory();
                (Some(mem.entities), Some(mem.relations), Some(mem.sites))
            })
            .unwrap_or((None, None, None));
        Ok(json!({
            "loaded": inner.model.is_some(),
            "origin": inner.origin,
            "model_path": self.config.model_path.display().to_string(),
            "root": self.config.root.as_ref().map(|r| r.display().to_string()),
            "entities": entities,
            "relations": relations,
            "sites": sites,
            "rebuilds": inner.rebuilds,
            "last_build": inner.last_build,
        }))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn query(
        &self,
        key: Option<&str>,
        kind: Option<&str>,
        name: Option<&str>,
        file: Option<&str>,
        relations: Vec<RelationKind>,
        side: Option<Side>,
        limit: usize,
    ) -> Result<Vec<EntityOut>> {
        let inner = self
            .inner
            .read()
            .map_err(|e| anyhow::anyhow!(e.to_string()))?;
        let model = inner
            .model
            .as_ref()
            .context("no model loaded: run model_rebuild (or start with --model/--root)")?;
        api::query(
            model,
            Query {
                key,
                kind,
                name,
                file,
                relations,
                side,
                limit,
            },
        )
    }

    pub fn context(
        &self,
        key: &str,
        relations: Vec<RelationKind>,
        limit: usize,
    ) -> Result<ContextOut> {
        let inner = self
            .inner
            .read()
            .map_err(|e| anyhow::anyhow!(e.to_string()))?;
        let model = inner
            .model
            .as_ref()
            .context("no model loaded: run model_rebuild (or start with --model/--root)")?;
        api::context(model, key, &relations, limit)
    }

    pub fn impact(
        &self,
        seeds: &[String],
        direction: Direction,
        depth: Option<usize>,
        kinds: Vec<RelationKind>,
        limit: usize,
    ) -> Result<ImpactOut> {
        let inner = self
            .inner
            .read()
            .map_err(|e| anyhow::anyhow!(e.to_string()))?;
        let model = inner
            .model
            .as_ref()
            .context("no model loaded: run model_rebuild (or start with --model/--root)")?;
        api::impact(model, seeds, direction, depth, kinds, limit)
    }

    pub fn analysis<'a>(
        &'a self,
        name: &'a str,
        kinds: Vec<RelationKind>,
        limit: usize,
    ) -> Result<AnalysisOut<'a>> {
        let inner = self
            .inner
            .read()
            .map_err(|e| anyhow::anyhow!(e.to_string()))?;
        let model = inner
            .model
            .as_ref()
            .context("no model loaded: run model_rebuild (or start with --model/--root)")?;
        Ok(AnalysisOut {
            analysis: name,
            result: api::analysis(model, name, kinds, limit)?,
        })
    }

    /// `model.diff/1` of the saved model at `base` against the loaded one.
    pub fn diff(&self, base: &Path, limit: usize) -> Result<Value> {
        let before = load::model(base)?;
        let inner = self
            .inner
            .read()
            .map_err(|e| anyhow::anyhow!(e.to_string()))?;
        let after = inner
            .model
            .as_ref()
            .context("no model loaded: run model_rebuild (or start with --model/--root)")?;
        Ok(api::diff_json(&before, after, labels(base, &inner), limit))
    }

    /// `model.refactor/1` of the saved model at `base` against the loaded one.
    pub fn refactorings(
        &self,
        base: &Path,
        options: &api::RefactoringOptions<'_>,
    ) -> Result<Value> {
        let before = load::model(base)?;
        let inner = self
            .inner
            .read()
            .map_err(|e| anyhow::anyhow!(e.to_string()))?;
        let after = inner
            .model
            .as_ref()
            .context("no model loaded: run model_rebuild (or start with --model/--root)")?;
        api::refactorings_json(&before, after, labels(base, &inner), options)
    }

    /// What-if: the model `base` (a saved one, or the loaded one when `None`)
    /// with refactoring steps applied. The steps come from `source`: a
    /// `model.refactor/1` document (with edits, not cut by a limit) or the
    /// path of an after model, refactorings being detected against `base`.
    /// `steps` selects step ids (all when empty). Returns the summary of the
    /// rewritten model and, with `impact`, the impact of the touched entities.
    /// The loaded model is replaced only when `replace_loaded` is set.
    pub fn apply(&self, request: &ApplyRequest<'_>) -> Result<Value> {
        let after_model = match &request.source {
            ApplyFrom::After(path) => Some(load::model(path)?),
            ApplyFrom::Document(_) => None,
        };
        let source = match (&request.source, &after_model) {
            (ApplyFrom::Document(doc), _) => api::ApplySource::Document(doc),
            (ApplyFrom::After(_), Some(m)) => api::ApplySource::After(m),
            (ApplyFrom::After(_), None) => bail!("after model not loaded"),
        };
        let saved = request.base.map(load::model).transpose()?;
        let (applied, origin) = {
            let inner = self
                .inner
                .read()
                .map_err(|e| anyhow::anyhow!(e.to_string()))?;
            let base = match &saved {
                Some(m) => m,
                None => inner
                    .model
                    .as_ref()
                    .context("no model loaded: run model_rebuild (or start with --model/--root)")?,
            };
            let origin = match request.base {
                Some(p) => p.display().to_string(),
                None => inner.origin.clone(),
            };
            (api::apply(base, source, request.steps)?, origin)
        };
        let mut out = api::apply_summary(&applied);
        if let Some(opts) = &request.impact {
            out["impact"] = if applied.touched.is_empty() {
                Value::Null
            } else {
                serde_json::to_value(api::impact(
                    &applied.model,
                    &applied.touched,
                    Direction::Both,
                    opts.depth,
                    Vec::new(),
                    opts.limit,
                )?)?
            };
        }
        out["base"] = json!(origin);
        out["replaced_loaded"] = json!(request.replace_loaded);
        if request.replace_loaded {
            let mut inner = self
                .inner
                .write()
                .map_err(|e| anyhow::anyhow!(e.to_string()))?;
            inner.model = Some(applied.model);
            inner.origin = format!("{origin} with {} step(s) applied", applied.applied.len());
        }
        Ok(out)
    }

    /// Shortest dependency path between two entities, with explicit keys.
    pub fn path(&self, from: &str, to: &str, options: &PathOptions) -> Result<Value> {
        let inner = self
            .inner
            .read()
            .map_err(|e| anyhow::anyhow!(e.to_string()))?;
        let model = inner
            .model
            .as_ref()
            .context("no model loaded: run model_rebuild (or start with --model/--root)")?;
        Ok(serde_json::to_value(api::path_between(
            model, from, to, options,
        )?)?)
    }

    /// One entity's incoming/outgoing relations, with occurrence sites.
    pub fn explain(&self, key: &str, options: &NeighborhoodOptions) -> Result<Value> {
        let inner = self
            .inner
            .read()
            .map_err(|e| anyhow::anyhow!(e.to_string()))?;
        let model = inner
            .model
            .as_ref()
            .context("no model loaded: run model_rebuild (or start with --model/--root)")?;
        Ok(serde_json::to_value(api::explain_entity(
            model, key, options,
        )?)?)
    }

    /// Detected communities; `top` caps the returned list (0 = no cap).
    pub fn communities(&self, options: &CommunityOptions, top: usize) -> Result<Value> {
        let inner = self
            .inner
            .read()
            .map_err(|e| anyhow::anyhow!(e.to_string()))?;
        let model = inner
            .model
            .as_ref()
            .context("no model loaded: run model_rebuild (or start with --model/--root)")?;
        let value = serde_json::to_value(api::community_list(model, options))?;
        Ok(cap_list(value, top, "communities"))
    }

    /// Entities with the highest total degree ("god nodes"), with evidence.
    pub fn god_nodes(&self, kinds: Vec<RelationKind>, limit: usize) -> Result<Value> {
        let inner = self
            .inner
            .read()
            .map_err(|e| anyhow::anyhow!(e.to_string()))?;
        let model = inner
            .model
            .as_ref()
            .context("no model loaded: run model_rebuild (or start with --model/--root)")?;
        let options = DegreeOptions {
            kinds: (!kinds.is_empty()).then_some(kinds),
            ..DegreeOptions::default()
        };
        let degrees = model_analysis::run(&Degree { options }, model)?;
        let ranked: Vec<Value> = degrees
            .ranked()
            .into_iter()
            .take(if limit == 0 { usize::MAX } else { limit })
            .map(|(id, total)| {
                let entity = model.entity(id);
                json!({
                    "key": entity.map(|e| e.key()).unwrap_or_default(),
                    "name": entity.map(|e| e.name()).unwrap_or_default(),
                    "kind": entity.map(|e| e.kind_name()).unwrap_or_default(),
                    "in": degrees.in_degree(id),
                    "out": degrees.out_degree(id),
                    "total": total,
                    "file": entity.and_then(|e| e.file()),
                    "line": entity
                        .and_then(|e| e.range())
                        .map(|r| r.start_line.saturating_add(1)),
                })
            })
            .collect();
        Ok(json!({ "count": ranked.len(), "ranked": ranked }))
    }

    /// Writes the graph projection and its Markdown report under `directory`.
    /// No layout or rendering is produced here: both files are data for the
    /// caller to visualise (or not) as it sees fit.
    pub fn export_graph(&self, directory: &Path, top: usize) -> Result<Value> {
        let inner = self
            .inner
            .read()
            .map_err(|e| anyhow::anyhow!(e.to_string()))?;
        let model = inner
            .model
            .as_ref()
            .context("no model loaded: run model_rebuild (or start with --model/--root)")?;
        fs::create_dir_all(directory)
            .with_context(|| format!("creating {}", directory.display()))?;
        let projection = api::projection(model, &GraphOptions::default());
        let summary = &projection.summary;
        let projection_path = directory.join("projection.json");
        let report_path = directory.join("REPORT.md");
        fs::write(&projection_path, serde_json::to_vec_pretty(&projection)?)
            .with_context(|| format!("writing {}", projection_path.display()))?;
        let report = api::report(model, &ReportOptions { top });
        fs::write(&report_path, report)
            .with_context(|| format!("writing {}", report_path.display()))?;
        Ok(json!({
            "projection": projection_path.display().to_string(),
            "report": report_path.display().to_string(),
            "schema": projection.schema,
            "entities": summary.entities,
            "relations": summary.relations,
            "sites": summary.sites,
            "communities": summary.communities,
        }))
    }

    /// Reloads the saved model, or rebuilds from `--root` when one was given,
    /// then swaps the frozen model in one write.
    pub fn rebuild(&self) -> Result<Value> {
        let start = Instant::now();
        let (model, origin, report) = if let Some(root) = &self.config.root {
            let built = model_factory::build(root, &self.config.build, &|p: Progress| {
                eprintln!("[{:>3}%] {}", p.pct, p.step);
            })?;
            let model = built.model;
            let mem = model.memory();
            load::write_model(
                &self.config.model_path,
                &model,
                load::ModelFormat::of_path(&self.config.model_path),
            )?;
            (
                model,
                format!("built from {}", root.display()),
                json!({
                    "entities": mem.entities,
                    "relations": mem.relations,
                    "sites": mem.sites,
                    "fragments_reused": built.fragments.reused,
                    "fragments_extracted": built.fragments.extracted,
                    "warnings": built.warnings,
                }),
            )
        } else if let Some((model, origin)) = load_saved(&self.config.model_path)? {
            (model, origin, Value::Null)
        } else {
            bail!(
                "no source root and no {} to reload: start the server with --root or --model",
                self.config.model_path.display()
            );
        };
        let mem = model.memory();
        let mut inner = self
            .inner
            .write()
            .map_err(|e| anyhow::anyhow!(e.to_string()))?;
        inner.model = Some(model);
        inner.origin = origin;
        inner.rebuilds += 1;
        inner.last_build = Some(report);
        Ok(json!({
            "loaded": true,
            "entities": mem.entities,
            "relations": mem.relations,
            "sites": mem.sites,
            "rebuilds": inner.rebuilds,
            "elapsed_ms": start.elapsed().as_millis() as u64,
        }))
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use model_analysis::{CommunityOptions, NeighborhoodOptions, PathOptions};
    use model_core::{EntityKind, ModelBuilder, Provenance, Range, RelationKind};
    use model_factory::BuildOptions;

    use super::{ApplyFrom, ApplyImpact, ApplyRequest, Config, State};

    const A: &str = "model java . . p/A#a().";
    const B: &str = "model java . . p/B#b().";

    static NEXT_FIXTURE: AtomicUsize = AtomicUsize::new(0);

    struct Fixture {
        dir: PathBuf,
    }

    impl Fixture {
        fn new() -> Self {
            let seq = NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!("model-mcp-{}-{seq}", std::process::id()));
            fs::create_dir_all(&dir).expect("create temp dir");
            let mut builder = ModelBuilder::new();
            let a = builder.entity(A, EntityKind::Method, "a");
            let b = builder.entity(B, EntityKind::Method, "b");
            for (id, file, line) in [(a, "A.java", 2), (b, "B.java", 4)] {
                builder.set_source(
                    id,
                    file,
                    Range::new(line, 0, line, 2),
                    Some(Range::new(line, 1, line, 2)),
                );
            }
            builder.occurrence(
                &RelationKind::Calls,
                a,
                b,
                Provenance::Scip,
                Range::new(5, 4, 5, 10),
            );
            let model = builder.build();
            fs::write(
                dir.join("model.json"),
                serde_json::to_vec(&model).expect("serialise fixture"),
            )
            .expect("write fixture");
            Fixture { dir }
        }

        fn state(&self) -> State {
            State::new(Config {
                model_path: self.dir.join("model.json"),
                root: None,
                build: BuildOptions::default(),
            })
            .expect("load fixture")
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn falls_back_to_a_legacy_json_and_saves_it_as_binary() {
        let fx = Fixture::new();
        let bin = fx.dir.join("model.bin");
        let state = State::new(Config {
            model_path: bin.clone(),
            root: None,
            build: BuildOptions::default(),
        })
        .expect("load legacy");
        assert!(
            state.status().expect("status")["origin"]
                .as_str()
                .expect("origin")
                .ends_with("model.json")
        );
        let saved = fs::read(&bin).expect("binary saved");
        assert!(model_core::binary::is_binary(&saved));
        let again = State::new(Config {
            model_path: bin,
            root: None,
            build: BuildOptions::default(),
        })
        .expect("load binary");
        assert!(
            again.status().expect("status")["origin"]
                .as_str()
                .expect("origin")
                .ends_with("model.bin")
        );
    }

    #[test]
    fn graph_queries_return_json() {
        let fx = Fixture::new();
        let state = fx.state();
        let kinds = vec![RelationKind::Calls];

        let path = state
            .path(
                A,
                B,
                &PathOptions {
                    kinds: Some(kinds.clone()),
                    ..PathOptions::default()
                },
            )
            .expect("path");
        assert!(path.is_object(), "path: {path}");

        let explain = state
            .explain(
                A,
                &NeighborhoodOptions {
                    kinds: Some(kinds.clone()),
                    ..NeighborhoodOptions::default()
                },
            )
            .expect("explain");
        assert!(explain.is_object(), "explain: {explain}");
        assert!(explain.to_string().contains(B), "explain: {explain}");

        let communities = state
            .communities(&CommunityOptions::default(), 5)
            .expect("communities");
        assert!(!communities.is_null(), "communities: {communities}");

        let gods = state.god_nodes(kinds, 1).expect("god nodes");
        assert_eq!(gods["ranked"].as_array().map(Vec::len), Some(1), "{gods}");
    }

    #[test]
    fn export_graph_writes_projection_and_report() {
        let fx = Fixture::new();
        let state = fx.state();
        let target = fx.dir.join("export").join("nested");

        let out = state.export_graph(&target, 5).expect("export graph");
        let projection_path = target.join("projection.json");
        let report_path = target.join("REPORT.md");
        assert_eq!(
            out["projection"],
            serde_json::json!(projection_path.display().to_string())
        );
        assert_eq!(
            out["report"],
            serde_json::json!(report_path.display().to_string())
        );
        assert_eq!(out["entities"], serde_json::json!(2));
        assert_eq!(out["relations"], serde_json::json!(1));

        let projection: serde_json::Value =
            serde_json::from_slice(&fs::read(&projection_path).expect("projection file"))
                .expect("projection JSON");
        assert_eq!(projection["schema"], serde_json::json!("model.graph/1"));
        let report = fs::read_to_string(&report_path).expect("report file");
        assert!(report.contains("# Model graph report"), "{report}");
    }

    #[test]
    fn diff_and_refactorings_compare_a_saved_base_with_the_loaded_model() {
        let fx = Fixture::new();
        // Base: the fixture itself; loaded: a model where `b` lost its caller.
        let mut builder = ModelBuilder::new();
        builder.entity(A, EntityKind::Method, "a");
        let current = fx.dir.join("current.json");
        fs::write(
            &current,
            serde_json::to_vec(&builder.build()).expect("serialise"),
        )
        .expect("write");
        let state = State::new(Config {
            model_path: current,
            root: None,
            build: BuildOptions::default(),
        })
        .expect("load");
        let base = fx.dir.join("model.json");

        let diff = state.diff(&base, 100).expect("diff");
        assert_eq!(diff["schema"], serde_json::json!("model.diff/1"), "{diff}");
        let report = state
            .refactorings(&base, &model_cli::api::RefactoringOptions::default())
            .expect("refactorings");
        assert_eq!(
            report["schema"],
            serde_json::json!("model.refactor/1"),
            "{report}"
        );

        let bad = model_cli::api::RefactoringOptions {
            ops: &["nope".to_string()],
            ..Default::default()
        };
        assert!(state.refactorings(&base, &bad).is_err());
        assert!(state.diff(&fx.dir.join("missing.json"), 10).is_err());
    }

    #[test]
    fn apply_a_rename_what_if_without_touching_the_loaded_model() {
        use model_treesitter::{ExtractOptions, extract_sources};
        let ts = |class: &str| {
            let body = format!(
                "export class {class} {{\n  load() {{ return 1; }}\n  get() {{ return 2; }}\n}}\n"
            );
            let mut b = ModelBuilder::new();
            extract_sources(
                &mut b,
                &[("src/s.ts", body.as_str())],
                &ExtractOptions::default(),
            )
            .expect("extract");
            b.build()
        };
        let fx = Fixture::new();
        let write = |name: &str, model: &model_core::Model| {
            let path = fx.dir.join(name);
            fs::write(&path, serde_json::to_vec(model).expect("ser")).expect("write");
            path
        };
        let before = write("before.json", &ts("Alpha"));
        let after = write("after.json", &ts("Omega"));
        let state = State::new(Config {
            model_path: before,
            root: None,
            build: BuildOptions::default(),
        })
        .expect("load");
        let has = |name: &str| {
            state
                .query(None, None, Some(name), None, Vec::new(), None, 10)
                .map(|v| !v.is_empty())
                .unwrap_or(false)
        };

        let request = |replace_loaded, impact: bool| ApplyRequest {
            base: None,
            source: ApplyFrom::After(&after),
            steps: &[],
            impact: impact.then_some(ApplyImpact {
                depth: None,
                limit: 10,
            }),
            replace_loaded,
        };
        let out = state.apply(&request(false, true)).expect("apply");
        assert_eq!(out["applied"].as_array().map(Vec::len), Some(1), "{out}");
        assert!(
            out["touched"].as_array().is_some_and(|t| !t.is_empty()),
            "{out}"
        );
        assert!(out.get("impact").is_some(), "{out}");
        assert_eq!(out["replaced_loaded"], false);
        assert!(
            has("Alpha") && !has("Omega"),
            "loaded model must be unchanged"
        );

        // The same steps from a report document (no limit, so edits are there).
        let doc = model_cli::api::refactorings_json(
            &model_cli::load::model(&fx.dir.join("before.json")).expect("before"),
            &model_cli::load::model(&after).expect("after"),
            (None, None),
            &model_cli::api::RefactoringOptions::default(),
        )
        .expect("report");
        let from_doc = ApplyRequest {
            source: ApplyFrom::Document(doc.clone()),
            ..request(false, false)
        };
        let out = state.apply(&from_doc).expect("apply document");
        assert_eq!(out["applied"].as_array().map(Vec::len), Some(1), "{out}");
        // Replacing the loaded model.
        let out = state.apply(&request(true, false)).expect("apply");
        assert_eq!(out["replaced_loaded"], true, "{out}");
        assert!(
            has("Omega") && !has("Alpha"),
            "loaded model must be replaced"
        );

        // A step id that does not exist is an error.
        let ids = ["nope".to_string()];
        let mut bad = request(false, false);
        bad.steps = &ids;
        assert!(state.apply(&bad).is_err());
        // A document of another schema is an error.
        let doc = ApplyRequest {
            source: ApplyFrom::Document(serde_json::json!({"schema": "x"})),
            ..request(false, false)
        };
        assert!(state.apply(&doc).is_err());
    }

    #[test]
    fn graph_queries_require_a_loaded_model() {
        let fx = Fixture::new();
        let state = State::new(Config {
            model_path: fx.dir.join("missing.json"),
            root: None,
            build: BuildOptions::default(),
        })
        .expect("empty state");
        let err = state
            .path(A, B, &PathOptions::default())
            .expect_err("no model");
        assert!(err.to_string().contains("no model loaded"), "{err}");
    }
}
