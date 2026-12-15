//! Builds the model of a codebase in one call:
//!
//! 1. **detect** its languages and project roots (`model-detect`);
//! 2. **index** each project root with its SCIP indexer, reusing an
//!    up-to-date `index.scip` or cached documents (`model-index`);
//! 3. **extract** entities with tree-sitter (`model-treesitter`): relations
//!    too for languages without an index;
//! 4. **extract** language-specific facts (`model-lang-pharo`) for languages
//!    without a grammar, such as Pharo/Tonel;
//! 5. **link** each index (`model-link`): onto tree-sitter entities, or
//!    alone for languages without a grammar.
//!
//! The crates are re-exported for direct use.

mod error;
mod incremental;
pub use error::{Error, Result};
pub use incremental::{FileChanges, IncrementalBuild, Overridden, OverrideReport, Update};
pub use model_diff::keyed::{EntityChanges, ModelChanges, RelationChange};

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::bail;

pub use model_analysis as analysis;
pub use model_core as core;
pub use model_detect as detect;
pub use model_index as index;
pub use model_lang_java as lang_java;
pub use model_lang_pharo as lang_pharo;
pub use model_lang_python as lang_python;
pub use model_lang_rust as lang_rust;
pub use model_lang_typescript as lang_typescript;
pub use model_link as link;
pub use model_scip as scip;
pub use model_treesitter as treesitter;

pub use model_analysis::Analysis;
pub use model_core::{EntityKind, EntityRef, Model, RelationKind, RelationRef};

use std::collections::HashMap;

use model_core::ModelBuilder;
use model_detect::Detection;
use model_index::{
    Coverage, CustomIndex, DocumentCache, FragmentCache, IndexOptions, IndexSource, Indexer,
    Reindex,
};
use model_link::{LinkOptions, LinkStats, Unmapped};
use model_scip::ScipIndex;
use model_treesitter::{
    ExtractOptions, ExtractStats, Extractor, Fragment, FragmentSet, FragmentStore, LoadStats,
};

#[derive(Debug, Clone)]
pub struct BuildOptions {
    /// Use SCIP indexes (run, reuse or compose them). Off: tree-sitter only.
    pub scip: bool,
    pub index: IndexOptions,
    /// Directory name under `<git-common-dir>` for the document cache;
    /// `None` disables it.
    pub cache: Option<String>,
    /// `root` is a clean checkout of `HEAD`: without `index.scip`, compose
    /// the index from cached documents instead of running the indexer.
    pub from_cache: bool,
    /// Directory of the per-file fragment cache; `None` = in the repository
    /// (`<git-common-dir>/<cache>/fragments`) when `cache` is set and `root`
    /// is in git. Without either, every file is parsed.
    pub fragment_cache_dir: Option<PathBuf>,
    /// Only these languages (`model-detect` ids); `None` = all detected.
    pub languages: Option<Vec<String>>,
    /// Only these files or directories (paths relative to `root`, `/`
    /// separated): tree-sitter parses nothing else and SCIP documents
    /// elsewhere are dropped, so symbols defined outside become externals.
    /// `None` = everything; `Some(vec![])` = nothing. The Pharo frontend
    /// still reads the whole root.
    pub scope: Option<Vec<String>>,
    /// Resolve relations by name in tree-sitter for languages without an
    /// index. Off, such languages give entities only.
    pub syntactic_relations: bool,
    /// Tree-sitter's bound on in-progress query matches; `None` (default) =
    /// unbounded. See `ExtractOptions::match_limit`: `Some(1024)` keeps
    /// very deep expressions (the OpenJDK's tests) from going quadratic.
    pub match_limit: Option<u32>,
    /// Opt-in body fingerprints (`src.fp`, `src.fpn`, `src.sim`,
    /// `src.tokens`) on types and callables read by tree-sitter, the
    /// Pharo frontend or the Rust frontend (from the SCIP definitions' ranges). Off by default: models are then unchanged. Fragments
    /// cached with and without fingerprints are kept apart.
    pub fingerprints: bool,
}

impl Default for BuildOptions {
    fn default() -> Self {
        BuildOptions {
            scip: true,
            index: IndexOptions::default(),
            cache: Some("model".into()),
            from_cache: false,
            fragment_cache_dir: None,
            languages: None,
            scope: None,
            syntactic_relations: true,
            match_limit: None,
            fingerprints: false,
        }
    }
}

/// `path` is one of `scope`'s files or under one of its directories.
pub fn in_scope(scope: Option<&[String]>, path: &str) -> bool {
    scope.is_none_or(|s| {
        s.iter().any(|e| {
            let e = e.trim_end_matches('/');
            e.is_empty()
                || path == e
                || path
                    .strip_prefix(e)
                    .is_some_and(|rest| rest.starts_with('/'))
        })
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Progress {
    pub step: &'static str,
    /// Overall, 0..=100.
    pub pct: u8,
    pub detail: Option<String>,
}

/// Where a linked index came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IndexOrigin {
    Reused,
    /// Reused although this many source files are newer.
    Stale(usize),
    Indexed,
    Cache(Coverage),
}

#[derive(Debug, Clone)]
pub struct IndexReport {
    /// Project root, relative to the analysed root (`""` = itself).
    pub root: PathBuf,
    pub indexer: &'static str,
    /// Produced by a user-supplied index command instead of `indexer`.
    pub custom: bool,
    pub origin: IndexOrigin,
    /// `Lift` onto tree-sitter entities, or `Create` (no grammar).
    pub unmapped: Unmapped,
    pub link: LinkStats,
}

#[derive(Debug)]
pub struct Build {
    pub model: Model,
    pub detection: Detection,
    /// Languages extracted with tree-sitter: with relations left to SCIP,
    /// and with relations resolved by name.
    pub extracted: Vec<(Vec<String>, bool, ExtractStats)>,
    /// Pharo/Tonel facts extracted directly (no SCIP indexer or grammar).
    pub pharo: Option<lang_pharo::PharoStats>,
    /// Python enricher facts (HTTP endpoints), when Python was detected.
    pub python: Option<lang_python::PythonStats>,
    /// Java enricher facts (HTTP endpoints, GWT RPC), when Java was detected.
    pub java: Option<lang_java::JavaStats>,
    /// TypeScript enricher facts (HTTP calls and endpoints), when detected.
    pub typescript: Option<lang_typescript::TypeScriptStats>,
    /// Rust SCIP facts (impl blocks, overrides, variants), when indexed.
    pub rust: Option<lang_rust::RustStats>,
    /// Tree-sitter fragments taken from the cache vs parsed (all passes).
    pub fragments: LoadStats,
    pub indexes: Vec<IndexReport>,
    pub warnings: Vec<String>,
}

/// One indexer run: an indexer in a project root.
struct Job {
    indexer: &'static Indexer,
    root: PathBuf,
    /// A user-supplied command replacing the indexer.
    custom: Option<CustomIndex>,
}

/// Roots not inside another one (`""` contains everything).
fn outermost(mut roots: Vec<PathBuf>) -> Vec<PathBuf> {
    roots.sort();
    roots.dedup();
    let mut out: Vec<PathBuf> = Vec::new();
    for r in roots {
        if !out.iter().any(|o| r.starts_with(o)) {
            out.push(r);
        }
    }
    out
}

/// File the job's index is in: `index.scip`, unless another indexer of
/// this build also runs in its root, or wrote the `index.scip` there.
fn output_for(abs: &Path, indexer: &Indexer, custom: bool, shared_root: bool) -> String {
    let default = abs.join("index.scip");
    let ours = if custom {
        // The user's command may write any tool's index.
        !shared_root
    } else if default.is_file() {
        match model_scip::tool(&default) {
            Ok(Some(tool)) => tool == indexer.name,
            _ => !shared_root,
        }
    } else {
        !shared_root
    };
    if ours {
        "index.scip".into()
    } else {
        indexer.own_output()
    }
}

/// The index file of a job when indexes go to an output directory: the one
/// there if it exists, else a pre-existing index the user left in the
/// checkout when it is ours and usable as is (read, never rewritten:
/// fresh, or any age when reindexing is off), else the output directory,
/// where the indexer will write.
fn choose_output(
    abs: &Path,
    legacy: &str,
    out: PathBuf,
    indexer: &Indexer,
    custom: bool,
    exts: &[&str],
    opts: &IndexOptions,
) -> String {
    let out_name = out.to_string_lossy().into_owned();
    let in_tree = abs.join(legacy);
    if out.is_file() || !in_tree.is_file() || opts.reindex == Reindex::Always {
        return out_name;
    }
    let ours = custom || matches!(model_scip::tool(&in_tree), Ok(Some(t)) if t == indexer.name);
    let usable = matches!(opts.reindex, Reindex::Never | Reindex::IfMissing)
        || model_index::newer_sources(abs, exts, &in_tree) == 0;
    if ours && usable {
        legacy.to_string()
    } else {
        out_name
    }
}

/// A project root for messages: `.` for the analysed root itself.
fn shown(root: &Path) -> String {
    if root.as_os_str().is_empty() {
        ".".into()
    } else {
        root.display().to_string()
    }
}

fn extensions(indexer: &Indexer) -> Vec<&'static str> {
    indexer
        .languages
        .iter()
        .filter_map(|l| model_detect::spec(l))
        .flat_map(|s| s.extensions.iter().copied())
        .collect()
}

fn has_grammar(language: &str) -> bool {
    model_treesitter::grammars()
        .iter()
        .any(|g| g.language == language)
}

/// An empty model that knows every kind of the bundled language data
/// (`model-treesitter`'s `kinds.json`, the Pharo kinds) with their GraphQL
/// concept names: what a model of any of those languages would carry.
pub fn default_model() -> Model {
    let mut b = model_core::ModelBuilder::new();
    treesitter::declare_kinds(&mut b);
    lang_pharo::declare_kinds(&mut b);
    lang_python::declare_kinds(&mut b);
    lang_java::declare_kinds(&mut b);
    lang_typescript::declare_kinds(&mut b);
    lang_rust::declare_kinds(&mut b);
    b.build()
}

/// Every bundled refactoring-detection profile as `(language id, JSON)`:
/// tree-sitter's languages and Pharo. A convenience only; clients that link
/// fewer languages collect the ones of the crates they use.
pub fn refactor_profiles() -> Vec<(&'static str, &'static str)> {
    let mut all = treesitter::refactor_profiles().to_vec();
    all.push(("pharo", lang_pharo::REFACTOR_PROFILE));
    all
}

pub fn build(root: &Path, opts: &BuildOptions, progress: &dyn Fn(Progress)) -> Result<Build> {
    Ok(build_inner(root, opts, progress, None)?)
}

fn build_inner(
    root: &Path,
    opts: &BuildOptions,
    progress: &dyn Fn(Progress),
    mut memory: Option<&mut incremental::BuildState>,
) -> anyhow::Result<Build> {
    let step = |step: &'static str, pct: u8, detail: Option<String>| {
        progress(Progress { step, pct, detail })
    };
    if !root.is_dir() {
        bail!(Error::NotADirectory(root.to_path_buf()));
    }
    let mut warnings = Vec::new();

    step("detecting", 0, None);
    let mut detection = model_detect::detect(root)?;
    if let Some(only) = &opts.languages {
        detection
            .languages
            .retain(|l| only.iter().any(|o| o == l.language.as_str()));
    }

    // Indexer runs, one per indexer and outermost project root.
    let mut jobs: Vec<Job> = Vec::new();
    if opts.scip {
        for l in &detection.languages {
            let Some(indexer) = model_index::for_language(l.language.as_str()) else {
                continue;
            };
            if jobs.iter().any(|j| j.indexer.name == indexer.name)
                && opts.index.custom_for(indexer).is_some()
            {
                continue;
            }
            // A custom command makes the analysed root itself the project
            // root, marker or not; nested markers do not trigger the
            // built-in indexer. Otherwise: no build marker, no project.
            let roots = match opts.index.custom_for(indexer) {
                Some(_) => vec![PathBuf::new()],
                None => outermost(l.project_roots.clone()),
            };
            for r in roots {
                if !jobs
                    .iter()
                    .any(|j| j.indexer.name == indexer.name && j.root == r)
                {
                    jobs.push(Job {
                        indexer,
                        root: r,
                        custom: opts.index.custom_for(indexer).cloned(),
                    });
                }
            }
        }
    }

    let out_dir = opts.index.output_dir.clone().or_else(|| {
        let app = opts.cache.as_deref()?;
        model_index::default_output_dir(root, app)
    });
    let shared: Vec<bool> = jobs
        .iter()
        .map(|j| jobs.iter().filter(|o| o.root == j.root).count() > 1)
        .collect();
    let mut indexes: Vec<(Job, Arc<ScipIndex>, IndexOrigin)> = Vec::new();
    let n = jobs.len().max(1);
    for (i, job) in jobs.into_iter().enumerate() {
        let base = 5 + (i * 55 / n) as u8;
        let span = (55 / n) as u8;
        let abs = root.join(&job.root);
        let tool = if job.custom.is_some() {
            "custom index command"
        } else {
            job.indexer.name
        };
        let detail = format!("{tool} in {}", shown(&job.root));
        step("indexing", base, Some(detail.clone()));
        let exts = extensions(job.indexer);
        let legacy = output_for(&abs, job.indexer, job.custom.is_some(), shared[i]);
        let output = match &out_dir {
            Some(dir) => {
                let out = model_index::output_path(dir, root, &job.root, job.indexer);
                choose_output(
                    &abs,
                    &legacy,
                    out,
                    job.indexer,
                    job.custom.is_some(),
                    &exts,
                    &opts.index,
                )
            }
            None => legacy,
        };
        let tag = job
            .custom
            .as_ref()
            .map_or_else(|| job.indexer.cache_tag(), CustomIndex::cache_tag);
        let cache = opts
            .cache
            .as_deref()
            .and_then(|app| DocumentCache::for_repo(&abs, app, &tag));

        let prepare_index = |mut idx: ScipIndex| {
            idx.prefix_paths(&job.root.to_string_lossy().replace('\\', "/"));
            if opts.scope.is_some() {
                idx.documents
                    .retain(|d| in_scope(opts.scope.as_deref(), &d.relative_path));
            }
            Arc::new(idx)
        };
        let mut got: Option<(Arc<ScipIndex>, IndexOrigin)> = None;
        let compose = opts.from_cache
            && opts.index.reindex != Reindex::Always
            && !abs.join(&output).is_file();
        if let (true, Some(c)) = (compose, &cache) {
            match c.compose(&abs, &exts) {
                Ok(Some((idx, coverage))) => {
                    warnings.push(format!("{}: {}", shown(&job.root), coverage.warning()));
                    got = Some((prepare_index(idx), IndexOrigin::Cache(coverage)));
                }
                Ok(None) => {}
                Err(e) => warnings.push(format!("cannot reuse cached SCIP documents: {e:#}")),
            }
        }
        if got.is_none() {
            let mut index_opts = opts.index.clone();
            if let Some(state) = memory.as_deref_mut() {
                state.index_options(&abs.join(&output), &mut index_opts)?;
            }
            let ensured = model_index::ensure_index(
                &abs,
                job.indexer,
                &exts,
                &output,
                job.custom.as_ref(),
                &index_opts,
                &mut |w| warnings.push(w),
                &mut |pct, d| {
                    let pct = base + (u32::from(pct) * u32::from(span) / 100) as u8;
                    step("indexing", pct, Some(format!("{detail}: {d}")))
                },
            );
            if let Some((path, source)) = ensured {
                if let (Some(c), IndexSource::Indexed | IndexSource::Reused) = (&cache, source)
                    && let Err(e) = c.store(&abs, &path, &exts)
                {
                    warnings.push(format!("cannot cache SCIP documents: {e:#}"));
                }
                let loaded = match memory.as_deref_mut() {
                    Some(state) => state.load_index(&path, prepare_index),
                    None => model_scip::load(&path)
                        .map(prepare_index)
                        .map_err(anyhow::Error::from),
                };
                match loaded {
                    Ok(idx) => {
                        let origin = match source {
                            IndexSource::Reused => IndexOrigin::Reused,
                            IndexSource::Stale(n) => IndexOrigin::Stale(n),
                            IndexSource::Indexed => IndexOrigin::Indexed,
                        };
                        got = Some((idx, origin));
                    }
                    Err(e) => {
                        if memory.is_some() {
                            return Err(e);
                        }
                        warnings.push(format!("{e:#}; using tree-sitter only"));
                    }
                }
            } else if memory
                .as_ref()
                .is_some_and(|s| s.requires_index(&abs.join(&output)))
            {
                bail!(Error::IndexUnavailable {
                    dir: abs.clone(),
                    details: warnings.join("\n"),
                });
            }
        }
        if let Some((idx, origin)) = got {
            let idx = match memory.as_deref_mut() {
                Some(state) => state.drop_stale_documents(idx),
                None => idx,
            };
            indexes.push((job, idx, origin));
        }
    }

    // Tree-sitter: languages with an index leave relations to SCIP.
    step("extracting", 60, None);
    let indexed: BTreeSet<&str> = indexes
        .iter()
        .flat_map(|(j, _, _)| j.indexer.languages.iter().copied())
        .collect();
    let grammar_langs: Vec<String> = detection
        .languages
        .iter()
        .map(|l| l.language.as_str())
        .filter(|l| has_grammar(l))
        // Rust is modelled by its rust-analyzer index when there is one (the
        // SCIP frontend names `impl` blocks and overrides from symbols);
        // tree-sitter is the frontend without it.
        .filter(|l| !(*l == "rust" && indexed.contains("rust")))
        .map(String::from)
        .collect();
    let fragment_cache = opts
        .fragment_cache_dir
        .clone()
        .map(FragmentCache::at)
        .or_else(|| {
            let app = opts.cache.as_deref()?;
            FragmentCache::for_repo(root, app)
        });
    // One walk for every grammar: both passes and the Java enricher share it.
    // An override of an indexed Rust file falls back to tree-sitter (its
    // index document is stale), so the walk must see `.rs` files then.
    let mut listing_langs = grammar_langs.clone();
    if memory.as_deref().is_some_and(|s| s.has_overrides())
        && indexed.contains("rust")
        && has_grammar("rust")
    {
        listing_langs.push("rust".into());
    }
    let listed = if listing_langs.is_empty() {
        Vec::new()
    } else {
        model_treesitter::source_files(
            root,
            &ExtractOptions {
                relations: false,
                languages: Some(listing_langs.clone()),
                ..ExtractOptions::default()
            },
        )?
    };
    let listed = match memory.as_deref() {
        Some(state) if !listing_langs.is_empty() => state.overlay_listing(listed),
        _ => listed,
    };
    // The Java enricher reads and parses the sources again: that needs no
    // builder, so it runs while extraction, composition and linking (mostly
    // one thread) build the model, and is applied after linking.
    let has_java = detection
        .languages
        .iter()
        .any(|l| l.language.as_str() == "java");
    let java_retained = if has_java {
        memory
            .as_deref_mut()
            .map(|state| state.prepare_java(root, &listed))
            .transpose()?
    } else {
        None
    };
    let java_prep = (has_java && memory.is_none()).then(|| {
        let (root, listed) = (root.to_path_buf(), listed.clone());
        std::thread::spawn(move || lang_java::prepare_files(&root, &listed))
    });
    let supplied: BTreeSet<String> = memory
        .as_deref()
        .map(|s| s.supplied_paths())
        .unwrap_or_default();
    let mut fragments = LoadStats::default();
    let mut b = ModelBuilder::new();
    let mut extracted = Vec::new();
    for with_index in [true, false] {
        let langs: Vec<String> = grammar_langs
            .iter()
            .filter(|l| indexed.contains(l.as_str()) == with_index)
            .cloned()
            .collect();
        if langs.is_empty() {
            continue;
        }
        let eo = ExtractOptions {
            relations: !with_index && opts.syntactic_relations,
            languages: Some(langs.clone()),
            match_limit: opts.match_limit,
            fingerprints: opts.fingerprints,
        };
        // Overridden files of an indexed language: their SCIP facts are stale,
        // tree-sitter reads them below with relations.
        let files = || {
            listed.iter().filter(|f| {
                in_scope(opts.scope.as_deref(), f) && !(with_index && supplied.contains(f.as_str()))
            })
        };
        let (mut st, load) = match memory.as_deref_mut() {
            Some(state) => state.extract(&mut b, root, &eo, files())?,
            None => {
                let (set, load, warning) =
                    extract_listed(root, &eo, fragment_cache.as_ref(), files())?;
                warnings.extend(warning);
                (set.compose(&mut b, eo.relations), load)
            }
        };
        fragments.reused += load.reused;
        fragments.extracted += load.extracted;
        fragments.unreadable += load.unreadable;
        st.unreadable = load.unreadable;
        extracted.push((langs, !with_index, st));
    }
    if memory.as_deref().is_some_and(|s| s.has_overrides()) {
        let langs: Vec<String> = grammar_langs
            .iter()
            .cloned()
            .chain(
                detection
                    .languages
                    .iter()
                    .map(|l| l.language.as_str())
                    .filter(|l| has_grammar(l) && indexed.contains(l))
                    .map(String::from),
            )
            .filter(|l| indexed.contains(l.as_str()))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        if let (false, Some(state)) = (langs.is_empty(), memory.as_deref_mut()) {
            let eo = ExtractOptions {
                relations: opts.syntactic_relations,
                languages: Some(langs.clone()),
                match_limit: opts.match_limit,
                fingerprints: opts.fingerprints,
            };
            let own: Vec<String> = listed
                .iter()
                .filter(|f| in_scope(opts.scope.as_deref(), f) && state.overrides(f))
                .cloned()
                .collect();
            let (mut st, load) = state.extract(&mut b, root, &eo, own.iter())?;
            fragments.reused += load.reused;
            fragments.extracted += load.extracted;
            fragments.unreadable += load.unreadable;
            st.unreadable = load.unreadable;
            extracted.push((langs, true, st));
        }
    }

    // Pharo has neither a grammar nor an indexer: its frontend feeds the same
    // builder directly, before SCIP linking freezes the entity set.
    let pharo = if detection
        .languages
        .iter()
        .any(|l| l.language.as_str() == "pharo")
    {
        Some(lang_pharo::extract_with(
            &mut b,
            root,
            &lang_pharo::PharoOptions {
                fingerprints: opts.fingerprints,
            },
            &mut warnings,
        )?)
    } else {
        None
    };

    // Python enricher: endpoints on top of the extracted entities.
    let python = if detection
        .languages
        .iter()
        .any(|l| l.language.as_str() == "python")
    {
        Some(match memory.as_deref_mut() {
            Some(state) => state.enrich_python(&mut b, root, opts.scope.as_deref())?,
            None => lang_python::enrich(
                &mut b,
                root,
                &|p| in_scope(opts.scope.as_deref(), p),
                &mut warnings,
            )?,
        })
    } else {
        None
    };

    step("linking", 80, None);
    let mut reports = Vec::new();
    let mut rust: Option<lang_rust::RustStats> = None;
    for (job, idx, origin) in indexes {
        let is_rust = job.indexer.languages.contains(&"rust");
        let unmapped = if !is_rust && job.indexer.languages.iter().any(|l| has_grammar(l)) {
            Unmapped::Lift
        } else {
            Unmapped::Create
        };
        let lo = LinkOptions {
            unmapped,
            language: None,
        };
        let link = model_link::link(&mut b, &idx, &lo);
        if is_rust {
            // With an index, Rust is not read by tree-sitter: the index is
            // linked with `Create`, then the SCIP frontend rebuilds what rust-analyzer only encodes in symbol
            // names (`impl` blocks, trait implementations and overrides).
            rust.get_or_insert_with(lang_rust::RustStats::default)
                .merge(lang_rust::enrich(&mut b, &idx));
            if opts.fingerprints {
                match memory.as_deref_mut() {
                    Some(state) => {
                        state.fingerprint_rust(&mut b, &idx, root)?;
                    }
                    None => {
                        lang_rust::fingerprint(&mut b, &idx, root);
                    }
                }
            }
        }
        reports.push(IndexReport {
            root: job.root,
            indexer: job.indexer.name,
            custom: job.custom.is_some(),
            origin,
            unmapped,
            link,
        });
    }

    // Enrichers read the sources again and add to entities that exist: after
    // linking, so they hang off the final keys.
    let typescript = if detection
        .languages
        .iter()
        .any(|l| l.language.as_str() == "typescript")
    {
        Some(match memory {
            Some(state) => state.enrich_typescript(&mut b, root)?,
            None => lang_typescript::enrich(&mut b, root, &mut warnings),
        })
    } else {
        None
    };
    let java = match java_prep {
        Some(prep) => {
            let prepared = prep
                .join()
                .map_err(|_| anyhow::anyhow!("the Java enricher panicked"))??;
            Some(prepared.apply(&mut b))
        }
        None => java_retained.map(|prepared| prepared.apply(&mut b)),
    };

    step("building", 95, None);
    let model = b.build();
    step("done", 100, None);
    Ok(Build {
        model,
        detection,
        extracted,
        pharo,
        python,
        java,
        typescript,
        rust,
        fragments,
        indexes: reports,
        warnings,
    })
}

/// A [`FragmentCache`] seen by the extractor: fragments are stored as JSON
/// under the git blob their file has on disk.
struct BlobStore<'a> {
    cache: &'a FragmentCache,
    /// Blob id of each source file, by path.
    blobs: HashMap<String, String>,
}

impl FragmentStore for BlobStore<'_> {
    fn load(&self, path: &str, tag: &str) -> Option<Fragment> {
        let bytes = self.cache.get(tag, path, self.blobs.get(path)?)?;
        serde_json::from_slice(&bytes).ok()
    }

    fn save(&self, f: &Fragment, tag: &str) {
        if let (Some(blob), Ok(bytes)) = (self.blobs.get(&f.path), serde_json::to_vec(f)) {
            let _ = self.cache.put(tag, &f.path, blob, &bytes);
        }
    }
}

/// The tree-sitter fragments of `root`, reusing those `cache` holds for the
/// files' current content and parsing (then storing) the others. The warning
/// says why the cache was not used, if it was not.
pub fn extract_fragments(
    root: &Path,
    opts: &ExtractOptions,
    cache: Option<&FragmentCache>,
) -> anyhow::Result<(FragmentSet, LoadStats, Option<String>)> {
    extract_fragments_in(root, opts, cache, None)
}

/// [`extract_fragments`] restricted to the files in `scope` (see
/// [`in_scope`]); only those are hashed, loaded or parsed.
pub fn extract_fragments_in(
    root: &Path,
    opts: &ExtractOptions,
    cache: Option<&FragmentCache>,
    scope: Option<&[String]>,
) -> anyhow::Result<(FragmentSet, LoadStats, Option<String>)> {
    let files = model_treesitter::source_files(root, opts)?;
    extract_listed(
        root,
        opts,
        cache,
        files.iter().filter(|f| in_scope(scope, f)),
    )
}

/// [`extract_fragments`] over already listed source files (as
/// `model_treesitter::source_files` gives them); those no grammar of `opts`
/// reads are skipped.
fn extract_listed<'a>(
    root: &Path,
    opts: &ExtractOptions,
    cache: Option<&FragmentCache>,
    files: impl Iterator<Item = &'a String>,
) -> anyhow::Result<(FragmentSet, LoadStats, Option<String>)> {
    let extractor = Extractor::new(opts)?;
    let files: Vec<String> = files
        .filter(|f| extractor.language_of(f).is_some())
        .cloned()
        .collect();
    let mut warning = None;
    let store = cache.and_then(|cache| match model_index::blob_ids(root, &files) {
        Ok(ids) => Some(BlobStore {
            cache,
            blobs: files.iter().cloned().zip(ids).collect(),
        }),
        Err(e) => {
            warning = Some(format!("cannot use the fragment cache: {e:#}"));
            None
        }
    });
    let (set, stats) = model_treesitter::load_fragments(
        &extractor,
        root,
        &files,
        store.as_ref().map(|s| s as &dyn FragmentStore),
    )?;
    Ok((set, stats, warning))
}

#[cfg(test)]
mod tests;
