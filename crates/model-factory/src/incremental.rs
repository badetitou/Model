//! Retained, file-granular builds. Parsing is incremental; composition and
//! cross-file resolution run globally whenever an input changes.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, bail};
use model_core::{EntityRef, ModelBuilder, Provenance, Range, SiteFlags};

use model_index::FragmentCache;

use crate::{
    Build, BuildOptions, Model, Progress, RelationKind, RelationRef, build_inner, index, lang_java,
    lang_python, lang_typescript, scip, treesitter,
};

/// Paths relative to the build root, sorted. Renames are a removal and addition.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileChanges {
    pub added: Vec<String>,
    pub removed: Vec<String>,
    pub modified: Vec<String>,
}

impl FileChanges {
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.removed.is_empty() && self.modified.is_empty()
    }
}

/// Stable symbol keys, not model-local numeric IDs. Modified means an entity's
/// own facts changed; changes to its edges are reported separately.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EntityChanges {
    pub added: Vec<String>,
    pub removed: Vec<String>,
    pub modified: Vec<String>,
}

/// A relation identified independently of model-local IDs, with its sites.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelationChange {
    pub from: String,
    pub to: String,
    pub kind: RelationKind,
    pub provenance: Provenance,
    pub sites: Vec<Range>,
    pub site_flags: Vec<SiteFlags>,
}

impl From<RelationRef<'_>> for RelationChange {
    fn from(r: RelationRef<'_>) -> Self {
        Self {
            from: r.from().key().into(),
            to: r.to().key().into(),
            kind: r.kind().clone(),
            provenance: r.provenance(),
            sites: r.sites().to_vec(),
            site_flags: r.site_flags().to_vec(),
        }
    }
}

/// Facts changed since the preceding successful update. Removed relations
/// carry their old sites; added/modified relations carry their new sites.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModelChanges {
    pub entities: EntityChanges,
    pub relations_added: Vec<RelationChange>,
    pub relations_removed: Vec<RelationChange>,
    pub relations_modified: Vec<RelationChange>,
}

impl ModelChanges {
    pub fn is_empty(&self) -> bool {
        self.entities.added.is_empty()
            && self.entities.removed.is_empty()
            && self.entities.modified.is_empty()
            && self.relations_added.is_empty()
            && self.relations_removed.is_empty()
            && self.relations_modified.is_empty()
    }
}

/// An owned, in-memory report; neither this nor the retained state is persisted.
#[derive(Debug, Clone)]
pub struct Update {
    /// Includes configuration files and SCIP indexes, not just source files.
    pub files: FileChanges,
    pub changes: ModelChanges,
    pub fragments: treesitter::LoadStats,
    /// Per-file language-enricher preparations reused versus read again.
    pub enrichments: treesitter::LoadStats,
    /// False on the no-op fast path: the existing model was kept untouched.
    pub rebuilt: bool,
    pub elapsed: Duration,
}

type Snapshot = BTreeMap<String, String>;

/// A model and its retained inputs. Call [`Self::update`] after a checkout or
/// working-tree edit, then query [`Self::model`] and the returned delta.
///
/// Unchanged tree-sitter fragments and compiled queries stay in memory.
/// Changed builds recompose the compact model, relink SCIP, and reapply retained
/// language-enricher facts; numeric IDs are local to each resulting model.
/// No-op updates skip the entire build. Do not edit the root during an update.
///
/// The SCIP document cache is disabled, but `opts.fragment_cache_dir` is
/// honoured: parsed tree-sitter fragments are persisted there, keyed by
/// content, so a new process starts from them instead of re-parsing (any
/// directory, git repository or not; a corrupt entry is just re-parsed).
/// Language-enricher preparations are rebuilt from the sources each run.
/// Indexers may still write their normal outputs, according to
/// `opts.index.reindex`. With `Never`/`IfMissing`, changed inputs require a
/// refreshed SCIP index: stale semantics are an error.
///
/// A no-change [`Self::update`] still walks the tree but re-hashes only files
/// whose size or modification time moved; [`Self::update_paths`] skips the
/// walk when the caller already knows what changed.
///
/// ```no_run
/// use std::path::Path;
/// use model_factory::{BuildOptions, IncrementalBuild};
///
/// let mut live = IncrementalBuild::new(
///     Path::new("path/to/repo"), BuildOptions::default(), &|_| {},
/// )?;
/// // The caller checks out another commit or edits files here.
/// let update = live.update(&|_| {})?;
/// for key in &update.changes.entities.modified {
///     println!("changed: {key}");
/// }
/// println!("{} entities", live.model().entity_count());
/// # anyhow::Ok(())
/// ```
pub struct IncrementalBuild {
    root: PathBuf,
    opts: BuildOptions,
    build: Build,
    scan: Scan,
    state: BuildState,
}

impl IncrementalBuild {
    /// Builds the initial model and retains the inputs needed for updates.
    pub fn new(
        root: &Path,
        mut opts: BuildOptions,
        progress: &dyn Fn(Progress),
    ) -> crate::Result<Self> {
        let root = root.canonicalize().map_err(|source| crate::Error::Io {
            context: format!("resolving incremental build root {}", root.display()),
            source,
        })?;
        // The document cache is off, but the indexers must still stay out of
        // the checkout: resolve the default output directory before it goes.
        if opts.index.output_dir.is_none()
            && let Some(app) = opts.cache.as_deref()
        {
            opts.index.output_dir = index::default_output_dir(&root, app);
        }
        opts.cache = None;
        opts.from_cache = false;
        let scan = scan(&root, &opts, None)?;
        let mut state = BuildState {
            inputs: scan.ids.clone(),
            disk: opts.fragment_cache_dir.clone().map(FragmentCache::at),
            ..BuildState::default()
        };
        let build = build_inner(&root, &opts, progress, Some(&mut state))?;
        let scan = snapshot_inputs(&root, &opts, &mut state, &scan)?;
        Ok(Self {
            root,
            opts,
            build,
            scan,
            state,
        })
    }

    pub fn model(&self) -> &Model {
        &self.build.model
    }

    /// The latest build's statistics and warnings. On a no-op, these remain the
    /// preceding build's; use [`Update::fragments`] for work done by an update.
    pub fn build(&self) -> &Build {
        &self.build
    }

    /// Atomically replaces the retained model on success. On error, the old
    /// model and baseline remain available, so the update can be retried.
    pub fn update(&mut self, progress: &dyn Fn(Progress)) -> crate::Result<Update> {
        let started = Instant::now();
        let current = scan(&self.root, &self.opts, Some(&self.scan))?;
        self.apply(current, started, progress)
    }

    /// Like [`Self::update`], for a caller that already knows which files
    /// changed (from `git status`, a file watcher, …): only those are
    /// examined, with no directory walk. The paths are relative to the root
    /// or absolute under it; a missing file is a removal, a directory means
    /// everything under it. The caller promises the list is complete: a
    /// change it leaves out is not seen until the next [`Self::update`].
    /// Paths a full update would skip (`.git`, `node_modules`, `.idea`) are
    /// ignored; pass paths git does not ignore.
    pub fn update_paths<P: AsRef<Path>>(
        &mut self,
        paths: &[P],
        progress: &dyn Fn(Progress),
    ) -> crate::Result<Update> {
        let started = Instant::now();
        let current = scan_paths(&self.root, &self.opts, &self.scan, paths)?;
        self.apply(current, started, progress)
    }

    fn apply(
        &mut self,
        current: Scan,
        started: Instant,
        progress: &dyn Fn(Progress),
    ) -> crate::Result<Update> {
        let files = file_changes(&self.scan.ids, &current.ids);
        if files.is_empty() {
            self.scan = current;
            return Ok(Update {
                files,
                changes: ModelChanges::default(),
                fragments: treesitter::LoadStats::default(),
                enrichments: treesitter::LoadStats::default(),
                rebuilt: false,
                elapsed: started.elapsed(),
            });
        }

        let mut state = self.state.clone();
        state.inputs = current.ids.clone();
        state.used.clear();
        state.enrichments = treesitter::LoadStats::default();
        state.used_indexes.clear();
        // Configuration/dependency edits can affect every SCIP document, even
        // when no file carrying that document's definitions changed.
        state.refresh_indexes = files
            .added
            .iter()
            .chain(&files.removed)
            .chain(&files.modified)
            .any(|p| !p.ends_with(".scip"));
        let next = build_inner(&self.root, &self.opts, progress, Some(&mut state))?;
        let changes = model_changes(self.model(), &next.model);
        let scan = snapshot_inputs(&self.root, &self.opts, &mut state, &current)?;
        state.fragments.retain(|p, _| state.used.contains(p));
        state.indexes.retain(|p, _| state.used_indexes.contains(p));
        state.java.retain(|p, _| state.inputs.contains_key(p));
        state.python.retain(|p, _| state.inputs.contains_key(p));
        state.typescript.retain(|p, _| state.inputs.contains_key(p));
        let update = Update {
            files,
            changes,
            fragments: next.fragments,
            enrichments: state.enrichments,
            rebuilt: true,
            elapsed: started.elapsed(),
        };
        self.build = next;
        self.scan = scan;
        self.state = state;
        Ok(update)
    }
}

#[derive(Clone, Default)]
pub(crate) struct BuildState {
    inputs: Snapshot,
    fragments: BTreeMap<String, (String, Arc<treesitter::Fragment>)>,
    extractors: HashMap<Vec<String>, Arc<treesitter::Extractor>>,
    indexes: HashMap<PathBuf, (String, Arc<scip::ScipIndex>)>,
    java: BTreeMap<String, (String, Arc<lang_java::Prepared>)>,
    python: BTreeMap<String, (String, Arc<lang_python::Prepared>)>,
    typescript: BTreeMap<String, (String, Arc<lang_typescript::Prepared>)>,
    used: BTreeSet<String>,
    used_indexes: BTreeSet<PathBuf>,
    enrichments: treesitter::LoadStats,
    pub(crate) refresh_indexes: bool,
    disk: Option<FragmentCache>,
}

impl BuildState {
    pub(crate) fn requires_index(&self, path: &Path) -> bool {
        self.indexes.contains_key(path)
    }

    pub(crate) fn prepare_java(
        &mut self,
        root: &Path,
        listed: &[String],
    ) -> anyhow::Result<lang_java::Prepared> {
        let generated: BTreeSet<String> = lang_java::generated_files(root).into_iter().collect();
        let files: BTreeSet<&String> = listed
            .iter()
            .filter(|p| p.ends_with(".java"))
            .chain(&generated)
            .collect();
        let mut prepared = Vec::new();
        for path in files {
            prepared.push(prepare(
                &mut self.java,
                &self.inputs,
                &mut self.enrichments,
                root,
                path,
                |path, src| {
                    if generated.contains(path) {
                        lang_java::prepare_sources(&[], &[(path, src)])
                    } else {
                        lang_java::prepare_sources(&[(path, src)], &[])
                    }
                },
            )?);
        }
        Ok(lang_java::Prepared::combine(
            prepared.iter().map(Arc::as_ref),
        ))
    }

    pub(crate) fn enrich_python(
        &mut self,
        b: &mut ModelBuilder,
        root: &Path,
        scope: Option<&[String]>,
    ) -> anyhow::Result<lang_python::PythonStats> {
        let mut prepared = Vec::new();
        for path in lang_python::source_files(root)?
            .iter()
            .filter(|p| crate::in_scope(scope, p))
        {
            prepared.push(prepare(
                &mut self.python,
                &self.inputs,
                &mut self.enrichments,
                root,
                path,
                |p, src| Ok(lang_python::prepare_source(p, src)),
            )?);
        }
        Ok(lang_python::enrich_prepared(
            b,
            prepared.iter().map(Arc::as_ref),
        ))
    }

    pub(crate) fn enrich_typescript(
        &mut self,
        b: &mut ModelBuilder,
        root: &Path,
    ) -> anyhow::Result<lang_typescript::TypeScriptStats> {
        let mut prepared = Vec::new();
        for path in lang_typescript::source_files(b) {
            prepared.push(prepare(
                &mut self.typescript,
                &self.inputs,
                &mut self.enrichments,
                root,
                &path,
                |p, src| lang_typescript::prepare_source(p, src).map_err(anyhow::Error::msg),
            )?);
        }
        Ok(lang_typescript::enrich_prepared(
            b,
            prepared.iter().map(Arc::as_ref),
        ))
    }

    pub(crate) fn extract<'a>(
        &mut self,
        b: &mut ModelBuilder,
        root: &Path,
        opts: &treesitter::ExtractOptions,
        files: impl Iterator<Item = &'a String>,
    ) -> anyhow::Result<(treesitter::ExtractStats, treesitter::LoadStats)> {
        let key = opts.languages.clone().unwrap_or_default();
        let extractor = match self.extractors.get(&key) {
            Some(e) => e.clone(),
            None => {
                let e = Arc::new(treesitter::Extractor::new(opts)?);
                self.extractors.insert(key, e.clone());
                e
            }
        };
        let mut stats = treesitter::LoadStats::default();
        let mut selected = Vec::new();
        for path in files.filter(|p| extractor.language_of(p).is_some()) {
            let blob = self
                .inputs
                .get(path)
                .ok_or_else(|| crate::Error::InputChanged {
                    what: format!("source {path} was added during the build"),
                })?;
            let fragment = match self.fragments.get(path) {
                Some((old, f)) if old == blob => {
                    stats.reused += 1;
                    f.clone()
                }
                _ => {
                    let tag = extractor.tag(path);
                    let cached = self
                        .disk
                        .as_ref()
                        .zip(tag.as_deref())
                        .and_then(|(d, t)| d.get(t, path, blob))
                        .and_then(|b| serde_json::from_slice::<treesitter::Fragment>(&b).ok())
                        .filter(|f| f.path == *path);
                    let f = if let Some(f) = cached {
                        stats.reused += 1;
                        Arc::new(f)
                    } else {
                        let src = std::fs::read(root.join(path))
                            .with_context(|| format!("reading {path}"))?;
                        let f = extractor
                            .fragment(path, &src)?
                            .with_context(|| format!("no grammar for {path}"))?;
                        if let (Some(d), Some(t), Ok(bytes)) =
                            (&self.disk, &tag, serde_json::to_vec(&f))
                        {
                            // A failed write only costs a re-parse later.
                            let _ = d.put(t, path, blob, &bytes);
                        }
                        stats.extracted += 1;
                        Arc::new(f)
                    };
                    self.fragments
                        .insert(path.clone(), (blob.clone(), f.clone()));
                    f
                }
            };
            self.used.insert(path.clone());
            selected.push(fragment);
        }
        Ok((
            treesitter::compose_fragments(b, selected.iter().map(Arc::as_ref), opts.relations),
            stats,
        ))
    }

    pub(crate) fn index_options(
        &self,
        path: &Path,
        opts: &mut index::IndexOptions,
    ) -> anyhow::Result<()> {
        if !self.indexes.contains_key(path) {
            return Ok(());
        }
        let changed = match self.indexes.get(path) {
            Some((old, _)) if path.is_file() => index_id(path)? != *old,
            _ => false,
        };
        if changed {
            // A caller supplied a refreshed index; timestamps after a checkout
            // are not evidence that it is stale.
            opts.reindex = index::Reindex::Never;
        } else if self.refresh_indexes {
            match opts.reindex {
                index::Reindex::Never | index::Reindex::IfMissing => {
                    bail!(crate::Error::IndexStale {
                        path: path.to_path_buf()
                    });
                }
                index::Reindex::IfStale | index::Reindex::Always => {
                    opts.reindex = index::Reindex::Always;
                }
            }
        }
        Ok(())
    }

    pub(crate) fn load_index(
        &mut self,
        path: &Path,
        prepare: impl FnOnce(scip::ScipIndex) -> Arc<scip::ScipIndex>,
    ) -> anyhow::Result<Arc<scip::ScipIndex>> {
        self.used_indexes.insert(path.to_path_buf());
        let id = index_id(path)?;
        if let Some((old, idx)) = self.indexes.get(path)
            && *old == id
        {
            return Ok(idx.clone());
        }
        let idx = prepare(scip::load(path)?);
        self.indexes.insert(path.to_path_buf(), (id, idx.clone()));
        Ok(idx)
    }
}

fn prepare<T>(
    cache: &mut BTreeMap<String, (String, Arc<T>)>,
    inputs: &Snapshot,
    stats: &mut treesitter::LoadStats,
    root: &Path,
    path: &str,
    parse: impl FnOnce(&str, &str) -> anyhow::Result<T>,
) -> anyhow::Result<Arc<T>> {
    let id = inputs.get(path).ok_or_else(|| crate::Error::InputChanged {
        what: format!("source {path} appeared during the build"),
    })?;
    if let Some((old, facts)) = cache.get(path)
        && old == id
    {
        stats.reused += 1;
        return Ok(facts.clone());
    }
    let bytes = std::fs::read(root.join(path)).with_context(|| format!("reading {path}"))?;
    let source = String::from_utf8_lossy(&bytes);
    let facts = Arc::new(parse(path, &source)?);
    cache.insert(path.into(), (id.clone(), facts.clone()));
    stats.extracted += 1;
    Ok(facts)
}

fn index_id(path: &Path) -> anyhow::Result<String> {
    let parent = path.parent().context("SCIP index has no parent")?;
    let name = path.file_name().context("SCIP index has no filename")?;
    let ids = index::blob_ids(parent, &[name.to_string_lossy().into_owned()])?;
    ids.into_iter().next().context("missing SCIP index blob id")
}

fn snapshot_inputs(
    root: &Path,
    opts: &BuildOptions,
    state: &mut BuildState,
    prev: &Scan,
) -> anyhow::Result<Scan> {
    let current = scan(root, opts, Some(prev))?;
    let current = &current;
    for (path, (id, _)) in &state.indexes {
        if !state.used_indexes.contains(path) {
            continue;
        }
        let moved = match path.strip_prefix(root) {
            Ok(relative) => {
                let relative = relative.to_string_lossy().replace('\\', "/");
                current.ids.get(&relative) != Some(id)
            }
            // An index in the output directory is not among the inputs.
            Err(_) => index_id(path)? != *id,
        };
        if moved {
            bail!(crate::Error::InputChanged {
                what: format!("SCIP index {} changed during the build", path.display())
            });
        }
    }
    let changes = file_changes(&state.inputs, &current.ids);
    if changes
        .added
        .iter()
        .chain(&changes.removed)
        .chain(&changes.modified)
        .any(|p| !p.ends_with(".scip"))
    {
        bail!(crate::Error::InputChanged {
            what: "repository inputs changed during the build".into()
        });
    }
    state.inputs = current.ids.clone();
    Ok(current.clone())
}

/// Size and modification time of a file when it was hashed; `settled` says
/// the file was already older than the filesystem's timestamp granularity
/// then, so equal metadata later really means equal content.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Meta {
    mtime_ns: u128,
    size: u64,
    settled: bool,
}

/// Blob id and metadata of every input.
#[derive(Debug, Clone, Default)]
struct Scan {
    ids: Snapshot,
    meta: BTreeMap<String, Meta>,
}

/// Coarsest timestamp granularity we guard against (FAT, HFS+: 1-2 s).
const RACY_NS: u128 = 2_000_000_000;

fn meta_of(path: &Path) -> Option<Meta> {
    let m = std::fs::metadata(path).ok()?;
    let mtime = m.modified().ok()?;
    let mtime_ns = mtime.duration_since(UNIX_EPOCH).ok()?.as_nanos();
    let now_ns = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_nanos();
    Some(Meta {
        mtime_ns,
        size: m.len(),
        settled: mtime_ns + RACY_NS <= now_ns,
    })
}

/// Blob ids for `paths`, taking the previous id when the metadata still
/// matches a settled previous scan, and hashing only the others.
fn hash_with(root: &Path, paths: Vec<String>, prev: Option<&Scan>) -> anyhow::Result<Scan> {
    let mut out = Scan::default();
    let mut to_hash: Vec<(String, Option<Meta>)> = Vec::new();
    for p in paths {
        let now = meta_of(&root.join(&p));
        let reuse = prev.and_then(|prev| {
            let old = prev.meta.get(&p)?;
            (old.settled && Some(*old) == now.map(|n| Meta { settled: true, ..n }))
                .then(|| prev.ids.get(&p).cloned())
                .flatten()
        });
        match (reuse, now) {
            (Some(id), Some(m)) => {
                out.ids.insert(p.clone(), id);
                out.meta.insert(p, m);
            }
            (_, m) => to_hash.push((p, m)),
        }
    }
    let names: Vec<String> = to_hash.iter().map(|(p, _)| p.clone()).collect();
    let ids = index::blob_ids(root, &names)?;
    for ((p, m), id) in to_hash.into_iter().zip(ids) {
        out.ids.insert(p.clone(), id);
        if let Some(m) = m {
            out.meta.insert(p, m);
        }
    }
    Ok(out)
}

const SKIPPED: [&str; 3] = [".git", "node_modules", ".idea"];

/// The changed `paths` applied to `prev` without walking the tree.
fn scan_paths<P: AsRef<Path>>(
    root: &Path,
    opts: &BuildOptions,
    prev: &Scan,
    paths: &[P],
) -> crate::Result<Scan> {
    let own = own_dirs(root, opts);
    let mut rels: BTreeSet<String> = BTreeSet::new();
    let mut dirs: Vec<String> = Vec::new();
    for p in paths {
        let p = p.as_ref();
        let rel = if p.is_absolute() {
            p.strip_prefix(root).ok().map(Path::to_path_buf)
        } else {
            Some(p.to_path_buf())
        };
        let invalid = || crate::Error::InvalidPath { path: p.into() };
        let rel = rel.ok_or_else(invalid)?;
        let mut parts = Vec::new();
        for c in rel.components() {
            match c {
                std::path::Component::Normal(n) => parts.push(n.to_string_lossy().into_owned()),
                std::path::Component::CurDir => {}
                _ => return Err(invalid()),
            }
        }
        if parts.is_empty() || parts.iter().any(|n| SKIPPED.contains(&n.as_str())) {
            continue;
        }
        if own
            .iter()
            .any(|d| root.join(parts.join("/")).starts_with(d))
        {
            continue;
        }
        let rel = parts.join("/");
        if root.join(&rel).is_dir() {
            dirs.push(rel);
        } else {
            rels.insert(rel);
        }
    }
    // A directory stands for everything under it, now and before.
    for d in &dirs {
        let prefix = format!("{d}/");
        rels.extend(prev.ids.keys().filter(|k| k.starts_with(&prefix)).cloned());
        let mut walker = ignore::WalkBuilder::new(root.join(d));
        let own = own.clone();
        walker
            .hidden(false)
            .require_git(false)
            .filter_entry(move |e| {
                !e.file_type().is_some_and(|t| t.is_dir())
                    || (!SKIPPED.iter().any(|n| e.file_name() == *n)
                        && !own.iter().any(|d| e.path() == d))
            });
        for e in walker.build().flatten() {
            if e.path().is_file()
                && let Ok(r) = e.path().strip_prefix(root)
            {
                rels.insert(r.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    let mut next = prev.clone();
    let mut present = Vec::new();
    for rel in rels {
        if root.join(&rel).is_file() {
            present.push(rel);
        } else {
            next.ids.remove(&rel);
            next.meta.remove(&rel);
        }
    }
    // Never trust the old metadata of a path the caller reported changed.
    let hashed = hash_with(root, present, None)?;
    next.ids.extend(hashed.ids);
    next.meta.extend(hashed.meta);
    Ok(next)
}

/// Directories this crate writes into while it builds (the fragment cache,
/// the index output) that sit under `root`, as absolute paths. They are not
/// inputs: writing a fragment must not read as "the repository changed", and
/// the user should not have to git-ignore them. Resolved through the nearest
/// existing ancestor, since the directory is created lazily.
fn own_dirs(root: &Path, opts: &BuildOptions) -> Vec<PathBuf> {
    let candidates = [
        opts.fragment_cache_dir.as_ref(),
        opts.index.output_dir.as_ref(),
    ];
    candidates
        .into_iter()
        .flatten()
        .filter_map(|dir| {
            let abs = std::path::absolute(dir).ok()?;
            let mut tail = Vec::new();
            let mut base = abs.as_path();
            let resolved = loop {
                if let Ok(c) = base.canonicalize() {
                    break c;
                }
                tail.push(base.file_name()?.to_owned());
                base = base.parent()?;
            };
            let full = tail.iter().rev().fold(resolved, |p, n| p.join(n));
            (full.starts_with(root) && full != root).then_some(full)
        })
        .collect()
}

fn scan(root: &Path, opts: &BuildOptions, prev: Option<&Scan>) -> anyhow::Result<Scan> {
    let own = own_dirs(root, opts);
    let mut walker = ignore::WalkBuilder::new(root);
    walker
        .hidden(false)
        .require_git(false)
        .filter_entry(move |e| {
            !e.file_type().is_some_and(|t| t.is_dir())
                || (!SKIPPED.iter().any(|n| e.file_name() == *n)
                    && !own.iter().any(|d| e.path() == d))
        });
    let mut paths = crate::detect::par_walk(&walker, true, |e| {
        (e.file_type().is_some_and(|t| t.is_file())
            || (e.file_type().is_some_and(|t| t.is_symlink()) && e.path().is_file()))
        .then(|| e.path().strip_prefix(root).ok().map(Path::to_path_buf))
        .flatten()
    })?;
    let detection = crate::detect::detect(root)?;
    if detection.get("java").is_some() {
        paths.extend(
            lang_java::generated_files(root)
                .into_iter()
                .map(PathBuf::from),
        );
    }
    if opts.scip {
        // Index outputs are commonly ignored by git. Watch both possible names
        // at all marker roots, including indexes appearing after the first build.
        for language in &detection.languages {
            let Some(indexer) = index::for_language(language.language.as_str()) else {
                continue;
            };
            for base in std::iter::once(PathBuf::new()).chain(language.project_roots.clone()) {
                for name in ["index.scip".to_string(), indexer.own_output()] {
                    let path = base.join(name);
                    if root.join(&path).is_file() {
                        paths.push(path);
                    }
                }
            }
        }
    }
    let mut paths: Vec<String> = paths
        .into_iter()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .collect();
    paths.sort();
    paths.dedup();
    hash_with(root, paths, prev)
}

fn file_changes(old: &Snapshot, new: &Snapshot) -> FileChanges {
    FileChanges {
        added: new
            .keys()
            .filter(|p| !old.contains_key(*p))
            .cloned()
            .collect(),
        removed: old
            .keys()
            .filter(|p| !new.contains_key(*p))
            .cloned()
            .collect(),
        modified: new
            .iter()
            .filter(|(p, id)| old.get(*p).is_some_and(|old| old != *id))
            .map(|(p, _)| p.clone())
            .collect(),
    }
}

fn same_entity(a: EntityRef<'_>, b: EntityRef<'_>) -> bool {
    a.kind() == b.kind()
        && a.kind_info() == b.kind_info()
        && a.name() == b.name()
        && a.language() == b.language()
        && a.external() == b.external()
        && a.file() == b.file()
        && a.range() == b.range()
        && a.name_range() == b.name_range()
        && a.props() == b.props()
        && a.parent().map(|e| e.key()) == b.parent().map(|e| e.key())
}

fn model_changes(old: &Model, new: &Model) -> ModelChanges {
    let mut changes = ModelChanges::default();
    let mut before: HashMap<_, _> = old.entities().map(|e| (e.key(), e)).collect();
    for e in new.entities() {
        match before.remove(e.key()) {
            None => changes.entities.added.push(e.key().into()),
            Some(old) if !same_entity(old, e) => {
                changes.entities.modified.push(e.key().into());
            }
            _ => {}
        }
    }
    changes.entities.removed = before.into_keys().map(String::from).collect();
    changes.entities.added.sort();
    changes.entities.modified.sort();
    changes.entities.removed.sort();

    fn identity(r: RelationRef<'_>) -> (&str, &RelationKind, &str, Provenance) {
        (r.from().key(), r.kind(), r.to().key(), r.provenance())
    }
    let mut before: HashMap<_, _> = old.relations().map(|r| (identity(r), r)).collect();
    for r in new.relations() {
        match before.remove(&identity(r)) {
            None => changes.relations_added.push(r.into()),
            Some(old) if old.sites() != r.sites() || old.site_flags() != r.site_flags() => {
                changes.relations_modified.push(r.into());
            }
            _ => {}
        }
    }
    changes.relations_removed = before.into_values().map(RelationChange::from).collect();
    fn order(r: &RelationChange) -> (&str, &str, bool, &str, Provenance) {
        (
            &r.from,
            r.kind.as_str(),
            matches!(r.kind, RelationKind::Other(_)),
            &r.to,
            r.provenance,
        )
    }
    for relations in [
        &mut changes.relations_added,
        &mut changes.relations_removed,
        &mut changes.relations_modified,
    ] {
        relations.sort_by(|a, b| order(a).cmp(&order(b)));
    }
    changes
}

#[cfg(test)]
mod tests {
    use super::*;
    use model_core::{EntityKind, LanguageId};

    fn sample(shift_ids: bool, line: u32, flags: SiteFlags) -> Model {
        let mut b = ModelBuilder::new();
        if shift_ids {
            b.entity("extra", EntityKind::Class, "Extra");
        }
        let a = b.entity("a", EntityKind::Method, "a");
        let c = b.entity("c", EntityKind::Variable, "c");
        b.set_language(a, &LanguageId::new("java"));
        b.set_source(a, "A.java", Range::new(0, 0, 10, 0), None);
        b.occurrence_flagged(
            &RelationKind::Accesses,
            a,
            c,
            Provenance::Scip,
            Range::new(line, 0, line, 1),
            flags,
        );
        b.build()
    }

    #[test]
    fn deltas_ignore_numeric_ids_but_include_occurrence_sites_and_flags() {
        let old = sample(false, 2, SiteFlags::READ);
        let shifted = sample(true, 2, SiteFlags::READ);
        let d = model_changes(&old, &shifted);
        assert_eq!(d.entities.added, ["extra"]);
        assert!(d.entities.modified.is_empty());
        assert!(d.relations_added.is_empty());
        assert!(d.relations_removed.is_empty());
        assert!(d.relations_modified.is_empty());

        for new in [
            sample(false, 3, SiteFlags::READ),
            sample(false, 2, SiteFlags::WRITE),
        ] {
            let d = model_changes(&old, &new);
            assert!(d.entities.modified.is_empty());
            assert_eq!(d.relations_modified.len(), 1);
            assert_eq!(d.relations_modified[0].from, "a");
            assert_eq!(d.relations_modified[0].to, "c");
            let removed = model_changes(&new, &ModelBuilder::new().build());
            assert_eq!(removed.entities.removed, ["a", "c"]);
            assert_eq!(removed.relations_removed.len(), 1);
        }
    }
}
