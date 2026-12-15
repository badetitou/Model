# Changelog

## Unreleased

### Fixed (review pass)

- `ModelBuilder::from_model` keeps per-site flags (READ/WRITE) and the traits of the default kinds
  (derived models of `model-session` lost them).
- `model apply`: emptied containers are dropped in one pass (one copy instead of one per nesting
  level). `SymbolKey::replace_prefix` removed (no caller).
- Refactoring detection: a file the step rekeys is no longer removed and re-added (a file move with
  extra added content left the target file in the residual); a file paired by shape alone also
  compares member fingerprints (unrelated files sharing member names are `approximate`); `spans`
  (folds) are only produced when the models carry fingerprints; overload matching in `model-diff`
  also compares declared parameter types.
- `model_refactor::Options::from_args` shared by the CLI, FFI and wasm; wasm/FFI refactoring
  options accept `before_label` / `after_label`.
- `model-refactor` dev-dependencies are path-only so the publish order holds. `rm_compare --pairs`
  picks the longest matching directory; the RM harness lists exact steps it cannot judge
  (`unjudged_exact_steps`).

### Added

- What-if application in the clients (design §6.4, PR 9): `model_refactor::{StepEdits, select,
  apply_selected, Applied}` (step selection with dependency checks, touched keys; the CLI's
  `model apply` uses them); `model_cli::api::{apply, apply_summary, ApplySource}`; `model-mcp` tool
  `model_apply` (base = loaded or saved model, a `model.refactor/1` report or an `after` model, step
  ids, optional impact of the touched entities, `replace_loaded` to swap the loaded model); `model-ffi`
  `model_apply_json(before, refactor_json, steps_json)` (feature `diff`) returning a new handle.
- Labels on `diff`: `model_diff_json_with(before, after, options_json)` (FFI, `{limit, before_label,
  after_label}`) and `Engine::diff_with` / wasm `diff_with` (same options); `model_diff_json` and
  `Engine::diff` keep their signatures.
- Plug-in operator ids in profiles: `Profiles::from_json_strs_deferred` and `Engine::validate()`
  (catalogue plus the registered plug-ins' operators); `Profile::check_operators` /
  `Profiles::check_operators`.
- `model-scip` reads `Document.position_encoding` (`ScipDocument::encoding`, `PositionEncoding`,
  `byte_col`); Rust fingerprints convert UTF-16/UTF-32 columns to the lexer's byte columns
  (unspecified or UTF-8 means bytes, as rust-analyzer emits).

### Fixed

- `IncrementalBuild` fingerprints Rust through its input snapshot (`model_lang_rust::prepare_source` /
  `fingerprint_prepared`): sources are lexed once per content and re-read only when they change,
  instead of every file from disk at each update.

- `model-refactor-ops` (new crate, final split of design §2): the operator trait, catalogue,
  built-in operators, language profiles (`profile`), `props`, `Error` and the `Plugin` trait move
  out of `model-refactor`, which depends on it and re-exports it (`model_refactor::ops::...`
  unchanged). Plugin authors depend on `model-refactor-ops` only. Twenty-three published crates;
  publish order: after `model-diff`, before `model-refactor`.

- Refactoring detection in the clients (design §8): `model-mcp` tools `model_diff` and
  `model_refactorings` (`base` saved model against the loaded one; `op`, `min_confidence`,
  `limit`), `model_cli::api::{diff_json, refactorings_json}`; `model-wasm` `Engine::diff` /
  `Engine::refactorings` and the wasm exports `diff` / `refactorings` (both models built in
  memory, fingerprints on); `model-ffi` feature `diff`: `model_diff_json`,
  `model_refactorings_json`, `model_string_free`, `model_has_diff`.
- Application / what-if (design §6.4, PR 9): `model-core`
  `ModelBuilder::from_model_rewritten(model,
  &Rewrite)` (drops entities, rewrites keys and parents, compacts ids; errors
  on key collisions, dropped parents and unknown parents; optional relation
  filter) and `ModelBuilder::set_name`. `model-refactor`: `apply` /
  `apply_edits` replay the edits of selected steps on the `before` model;
  `Step::edits`, serialised as an additive `edits` array in `model.refactor/1`.
  CLI: `model apply <before> <refactor.json|after> [--step ID]... --out FILE`.
- `model-refactor` remaining gaps: a pure parameter reorder is a
  `change-signature` with a `parameters_reordered` facet (Java, Python);
  `encapsulate-field` tells getters from setters by the sites' read/write
  flags (`accessor_getters`/`accessor_setters`, shape fallback) and no longer
  counts two getters as an encapsulation; a same-length edit of an owner's own
  body is no longer hidden by a member step; replay pruning scales with a
  work budget (`Options::validation_budget`) instead of a fixed 256 steps, and
  the limit names the counts. `model-diff`: `RelFacts::flags` (site flags) for
  `Model` and `Neighbourhood`; `model-core`: `SiteFlags` is serialisable.
- `model-refactor` detection gaps: extract/inline callable use a token budget
  built from the call site, the declaration and the parameters of the callable
  (it accepts a caller that grew); an added or removed file whose content is
  all explained by steps is covered by them; a type that moves or is renamed
  takes its attached containers (Rust `impl` blocks) along; profile
  `operators.<id>.enabled` disables an operator for a language; `reflective`
  and `operators` ids are validated at load (`refactor.profile_invalid`);
  profile `member_container.identity_props` (never read) is replaced by
  `attached_to_type`.
- `model-diff` (new crate): matching of two models with key normalisation
  (package/version, ordinal disambiguators, impl generics, ignored kinds),
  primitive delta with range-only `shifted`, `model.diff/1`, `Facts` and
  `Neighbourhood`; `model diff <before> <after>`. `model_changes` moved here
  (`model_diff::keyed`), still re-exported by `model-factory`.
- `model-refactor` (new crate): refactoring detection between two models,
  tiers 1 and 2 (rename, moves, pull-up/push-down, extract/collapse
  hierarchy, signature, annotations, modifiers, declared types, extract/inline
  method and class, encapsulate field, introduce parameter object), JSON
  language profiles, plug-ins, `model.refactor/1`;
  `model refactorings <before> <after>`. Design: `docs/refactoring-detection.md`.
- `model-refactor` RefactoringMiner differential harness (test-only):
  `tests/common/rm.rs`, `examples/rm_compare.rs` (precision/recall per operator
  and confidence, false positive/negative lists, JSON and markdown),
  `docs/refactoring-evaluation.md`.
- Opt-in body fingerprints (`src.fp`, `src.fpn`, `src.sim`, `src.tokens`):
  `BuildOptions::fingerprints`, `ExtractOptions::fingerprints`,
  `model_lang_pharo::extract_sources_with`, `model build --fingerprints`.
  Off by default: models are unchanged. Rust models built from a rust-analyzer
  index get them too (`model_lang_rust::fingerprint`, own Rust lexer). Cost on
  the synthetic `examples/memory` model: +38 B per fingerprinted entity, +3.9 %
  of the heap.
- `model-ffi`: `model_version` returns the library version as a `StrRef`
  (`0.12.0` for a release, `0.12.0-alpha` when the checkout is not exactly the
  matching `vX.Y.Z` tag). `model_abi_version` stays the ABI revision counter.

### Fixed

- `model-index`: `cs launch` now names scip-java's main class
  (`-M org.scip_code.scip_java.ScipJava`); without it the fallback failed with
  `NoMainClassFound` and every Java build silently fell back to tree-sitter.
- `model-index`: a `JAVA_HOME` pointing at a removed JDK (a stale Homebrew
  version) is dropped for the indexer, with a warning, instead of failing
  Maven's wrapper. A project path containing whitespace skips scip-java (its
  `javac` wrapper splits it) with an explicit warning, and the bash 3.2 failure
  of that wrapper now carries a hint to install a newer bash.

## 0.12.0 — 2026-12-03

- TypeScript tree-sitter frontend: fields, interface properties and
  (constructor) parameters now carry `declared_type` relations, so hosts can see
  `HttpClient` or `BehaviorSubject` used by a class. Parameters are not
  entities in TypeScript: the relation goes to the enclosing member. Type
  arguments are included.

## 0.11.1 — 2026-12-03

- `IncrementalBuild`: a `fragment_cache_dir` (or index `output_dir`) inside the
  analysed root is no longer an input. Writing fragments during the build used
  to fail it with `factory.input_changed` unless the directory was git-ignored.

## 0.11.0 — 2026-12-03

Gaps found by running the incremental build on a real Rust/TypeScript/Python
project. **Breaking** (hence 0.11): typed errors replace `anyhow::Error` in the
signatures listed below, `Cycles` no longer lists self-recursion as a cycle, and
`IndexOptions` has a new public field (code building it with a struct literal
needs `..Default::default()`).

### Added

- **Rust tree-sitter frontend** (`rust` feature of `model-treesitter`, on by
  default; `queries/rust.scm`): modules, structs, unions, enums and variants,
  traits, aliases, functions and methods, constants, fields, macros and
  `impl` blocks (`rust.impl` containers keyed `Type:`), with calls, supertraits,
  `impl Trait for Type`, overrides, `use` of project types, type references and
  cyclomatic complexity. A build without SCIP now models Rust. With a
  rust-analyzer index, SCIP still owns Rust, unchanged.
- `IndexOptions::output_dir` / `--index-dir`: SCIP indexes are written outside
  the analysed checkout, by default under `<git-common-dir>/<cache>/indexes`
  (one file per checkout, project root and tool). A fresh index the user left
  in the tree is still read, never rewritten. `model_index::{output_path,
  default_output_dir}`. Custom commands get an absolute `{output}` then.
- `IncrementalBuild` honours `BuildOptions::fragment_cache_dir`: fragments
  persist across processes (any directory, git or not); corrupt entries are
  re-parsed.
- `IncrementalBuild::update_paths(&[...])`: update from a known list of changed
  paths (`git status`, a watcher) with no directory walk.
- Typed errors with stable codes: `model_factory::Error` (`factory.*`),
  `model_scip::ScipError` (`scip.*`), `model_index::IndexError` (`index.*`),
  each with `code()`; `Error::is_retryable()`.
- `Cycles::self_loops`; GraphQL `runAnalysis("cycles")` returns `selfLoops`,
  `model analysis … cycles` returns `self_loops`.
- `examples/incremental_bench.rs` and the numbers in `docs/usage.md` ("What a
  changed file costs").

### Changed

- **Breaking:** `model_factory::{build, IncrementalBuild::new, update}` return
  `model_factory::Result` (`Error`); `model_scip::{load, from_bytes, tool}`
  return `ScipError`; `model_index::{blob_ids, DocumentCache::{store, compose},
  FragmentCache::put}` return `IndexError`. All implement `std::error::Error`,
  so `?` into `anyhow` is unchanged.
- **Breaking:** `Cycles::components` holds only cycles of two or more entities;
  direct recursion is in `self_loops`, and `is_cyclic()` ignores it.
- `IncrementalBuild::update` re-hashes only files whose size or modification
  time moved (files modified within 2 s of their last hash are always
  re-hashed): a no-change update walks but no longer hashes.
- `thiserror` is a dependency of `model-scip`, `model-index` and `model-factory`.

## 0.10.1 — 2026-12-02

### Fixed

- Incremental builds no longer fail on source files that are not valid UTF-8
  (`stream did not contain valid UTF-8`); they are decoded lossily, as the Java
  enricher already did.

## 0.10.0 — 2026-12-02

Retained incremental builds reuse unchanged source fragments, queries,
enricher preparations and SCIP indexes across updates. This release also adds
binary model files and a GraphQL analysis registry, with faster SCIP imports
and support for scip-java's typed range encoding.

### Added

- GraphQL analysis registry: `Query.analyses` lists the analyses available from
  `model-analysis` (name, description, result, accepted JSON arguments) and
  `Query.runAnalysis(name, args)` runs one, returning JSON.
  `metrics`, `code-metrics`, `cycles` (with `minSize`), `unused`, `degrees`
  (with `kinds`, `provenance`, `weighted`), `communities`, `explain`, `path`,
  `impact` and `interface-calls` are available; entity and seed arguments take
  stable keys, and `limit: 0` means no limit. Unknown names, arguments and
  malformed values are GraphQL errors.
- `model_factory::IncrementalBuild`: retained, in-memory builds across git
  checkouts and working-tree edits. Reuses unchanged tree-sitter fragments,
  compiled queries, language-enricher preparations and decoded SCIP indexes;
  no-op updates skip the build. Returns owned path/entity/relation deltas
  (including sites/flags), without state files. Changed builds still globally
  compose/link; stale semantic indexes must be refreshed, and failed updates
  preserve the preceding model. See docs/usage.md, "Retained builds".
- Binary model format (`model_core::binary`, design §3.4):
  `Model::write_binary`/`read_binary` save and reload the frozen columns
  without the builder. On a 220k-entity, 5M-site model it is 199 MiB instead
  of 460 MiB of JSON and loads in 61 ms instead of 3.1 s. Reading checks every
  index, so a corrupted file is an error, not a panic.
- `model build --out` writes binary unless the path ends in `.json`;
  `--format json|binary` overrides it. `model-mcp` saves `--model` the same
  way. The CLI, the MCP server, the FFI (`model_open`) and `model-graphql`
  read either format.
- `scripts/openjdk-index.sh`: SCIP index of an OpenJDK checkout without
  building the JDK (`configure`, `make gensrc`, parallel javac with
  scip-java's plugin, `scip-java aggregate`), for
  `--index-command 'java=…/openjdk-index.sh {root} {output}'`. About 2 min
  from a fresh checkout, 1 min to re-index (docs/usage.md).
- `model_lang_java::{prepare_files, prepare_sources, Prepared}`: the
  enricher's parse, without a builder; `enrich_files` takes the file list a
  caller already has. `model_detect::par_walk`: parallel directory walk.
- Optional bound on tree-sitter's in-progress query matches:
  `ExtractOptions::match_limit`, `BuildOptions::match_limit`,
  `model build --match-limit <n>`; unbounded by default. A very deep
  expression makes the unbounded query quadratic: the OpenJDK's
  `DeepStringConcat.java` (32,000 terms) takes 2 minutes alone, and its
  build 135 s instead of about 15 s with `--match-limit 1024`. With SCIP the
  model is the same; without, 215 of 3.5 million name-resolved relations, in
  18 such files, are lost. The limit is part of the fragment cache tag.

### Fixed

- SCIP indexes written by scip-java 0.14 (the pinned version) linked nothing:
  their occurrences carry the typed `single_line_range`/`multi_line_range`
  fields (and the typed enclosing ranges), which `model-scip` ignored. Both
  encodings are read now; occurrences are decoded without allocating.

### Performance

- OpenJDK with its SCIP index: `model build` 150 s → 12.5 s (`--no-cache`,
  `--match-limit 1024`), same model byte for byte; peak memory 5.6 → 5.1 GB. Directory walks are
  parallel and done once for every grammar and the Java enricher; the Java
  enricher parses while the model is composed and linked; definition keys are
  formatted in parallel; the builder's string interner stores each string
  once and the builder hashes with a fast seeded hash instead of SipHash.
- The fragment and document caches take the blob ids of unmodified tracked
  files from the git index (`ls-files`) and hash only the others: 0.3 s
  instead of 8.6 s on the OpenJDK. A warm-cache rebuild there went from 18 s
  to 11 s.

### Changed

- `model-mcp` and both code-model plugins (Claude Code, OpenCode) default to
  `model.bin` instead of `model.json`. When it is missing, a `model.json`
  beside it is loaded and saved as `model.bin`, so existing installs keep
  their model.

## 0.9.0 — 2026-11-30

Rust joins the supported languages, code metrics reach every output, and the
model can be read as a graph: paths, neighbourhoods and communities from the
CLI and the MCP server.

### Added

- Graph layer (`docs/graph.md`): a deterministic `model.graph/1` JSON
  projection of a saved model (nodes, edges, sites, communities) and a Markdown
  report (communities, god nodes, strongest cross-community relations).
  `model-analysis` gains shortest paths, entity neighbourhoods and community
  detection; `model graph projection|report|path|explain|communities` exposes
  them in the CLI, and the MCP server gains matching graph tools.
- OpenCode plugin (`plugins/opencode-code-model`): registers the `model` MCP
  server, the four skills and a `/model-impact-review` command.
- `model-lang-rust` (new crate): rust-analyzer SCIP frontend. Links a Rust
  index into entities keyed by SCIP symbols, then rebuilds what the indexer
  only encodes in names: `rust.impl` blocks with `rust.self_type`/`rust.trait`,
  `Implements`/`Overrides` relations, Rust modules and enum variants.
  Wired into `model-factory` and the release list; two new GraphQL concepts
  (`RustImpl`, `RustEnumVariant`).
- Code metrics: LOC (source range span) and cyclomatic complexity (frontend
  branch facts, Java/TypeScript/Python). Available through `model-analysis`
  (`CodeMetrics`, `lines_of_code`, `cyclomatic_complexity`), the CLI/MCP
  `code-metrics` analysis, typed GraphQL fields `numberOfLinesOfCode` and
  `cyclomaticComplexity`, the Moose export, and the FFI for importers.

### Changed

- The `pharo/` directory has been removed: the Tonel sources of the Pharo
  importer now live in the separate
  [Model-Moose-Importer](https://github.com/badetitou/Model-Moose-Importer)
  repository. Documentation links point there.

## 0.8.0 — 2026-11-24

The model is now usable from a terminal and from an MCP client. `model-cli`
(new publishable crate) and `model-mcp` (new crate, built from source) expose
the library's facts to scripts and agents; the `code-model` plugin wires the
MCP server into a Claude Code session.

### Added

- `model-cli` (new crate, bin `model`): `detect` a source tree, `build` a model
  with atomic JSON output, `query` and `context` an entity, `impact` a seed, and
  run `metrics`, `cycles`, `unused` or `degrees`. Data commands print JSON for
  scripts and agents; `MODEL_TIMING=1` reports the cost of reloading a saved
  model on each stateless invocation.
- `model-mcp` (new crate, bin `model-mcp`): a stdio MCP server that keeps a
  `Model` in memory, so repeated calls do not reload `model.json`. Tools:
  `model_status`, `model_query`, `model_context`, `model_impact`,
  `model_analysis` and `model_rebuild` (reload JSON or rebuild from sources).
  Built from source; deliberately not part of the tag release's crate list.
- `plugins/code-model` (Claude Code plugin): starts `model-mcp` against the
  session's `model.json` and ships `model-context`, `model-architecture` and
  `model-impact` skills plus an `impact-reviewer` agent.

## 0.7.0 — 2026-11-23

Model in the browser, and the analyses visible over GraphQL. A new private
crate, `model-wasm`, builds a model from in-memory files and answers GraphQL
in the browser; `model-analysis` becomes queryable from `model-graphql`.

### Added

- `model-graphql`: entity facts `inDegree`, `outDegree`, `isUnused` and
  `inCycle` on every entity. `isUnused` means isolation (no call, reference or
  implementation in or out, nor on the members, and not external), not just a
  zero fan-in.
- `model-graphql`: `Query.analysis` with `metrics` (counts and per-kind,
  per-provenance and per-language breakdowns as JSON), `cycles` (count,
  cyclic entity count and components, biggest first, with `minSize` to leave
  out self-recursion), `unused` (a paged, kind-filterable connection) and
  `mostConnected` (ten project entities by default). Analyses run once, on
  first use, and do not mutate the model.
- `model-wasm` (new crate, `publish = false`): `Engine` builds a model from
  in-memory files — tree-sitter fragments, the Pharo frontend and the Python,
  TypeScript and Java enrichers — and answers GraphQL with the same schema as
  `model-graphql`, without a filesystem, threads or a server. `ModelSession`
  is its `wasm-bindgen` face (`add_file` / `build` / `execute` / `warnings`).
  `scripts/build-wasm.sh` builds the module with wasm-pack.

### Changed

- `model-graphql`: a default-on `server` feature isolates axum, tokio, the
  binary and the on-demand session. With `default-features = false` the crate
  is only the executable schema, which compiles to WebAssembly and is used by
  `model-wasm`.

## 0.6.0 — 2026-11-23

Framework enrichers. Three new crates add what the grammars and SCIP indexes
cannot see: HTTP endpoints and calls, and GWT RPC. The workspace goes from
fifteen to eighteen crates. The indexers are upgraded.

### Added

- `model-lang-python`: Flask / FastAPI / Django HTTP endpoints as
  `http.endpoint` entities, run by `model-factory` before linking; richer
  `queries/python.scm` (imports, decorators, fields, properties, async).
- `model-lang-java`: Spring / JAX-RS endpoints (prop `http.endpoints`) and GWT
  RPC (`rpc.*` props, relation `gwt-rpc`), run after linking.
- `model-lang-typescript`: HTTP calls (fetch, axios, Angular `HttpClient`) and
  endpoints (NestJS, Express-style) as `http.call` / `http.endpoint` entities
  and `http.calls` / `http.endpoints` relations.

### Fixed

- `model-index`: scip-java moved to `org.scip-code:scip-java` on Maven Central;
  upgraded to scip-java 0.14.2 and scip-typescript 0.6.2.
- `model-lang-java`: build-generated source trees are never treated as main
  sources.

## 0.5.0 — 2026-11-23

Pharo import without JSON. A new crate, `model-ffi`, exposes a frozen `Model`
over a C ABI so a Pharo image can build its Famix model straight from the
columns, and can even build the model from sources in-process. The workspace
goes from fourteen to fifteen crates.

### Added

- `model-ffi` (new crate, cdylib + rlib): flat columns (entities, relations,
  CSR sites, kinds, languages, `StrRef` strings pointing into the model),
  `model_entity_props_json`, and `model_char_offsets` (byte columns to 1-based
  inclusive character offsets, as Moose anchors need). Depends on `model-core`
  only; `unsafe` is confined to this crate, each block with a `// SAFETY:`.
- `model-ffi` optional feature `build` (off by default): `model_build` builds
  the model of a source tree in-process through `model-factory` and returns the
  same handle as `model_open`; `model_has_build`, `model_build_report`. No
  cache and no indexer unless asked.
- `pharo/` (now
  [Model-Moose-Importer](https://github.com/badetitou/Model-Moose-Importer)):
  Tonel sources (`ModelLibrary` UFFI binding, `ModelImporter`) and
  `BaselineOfModelMooseImporter` (groups `Minimal` and `ModelJava`). On
  java/util: 8.7 s through Moose JSON, 2.3 s from a `model.json`, 2.5 s from the
  sources in one call. Remaining differences with the JSON import are listed in
  [the importer README](https://github.com/badetitou/Model-Moose-Importer#parity-with-the-json-import).

### Fixed

- `model-graphql`: the typed `methods` field no longer errors on containers
  that have methods (#18).

### Changed

- `scripts/crates.sh`: `model-ffi` is published after `model-factory`.

## 0.4.0 — 2026-11-20

Famix-like models. Model now builds models at the level of FamixJava from
tree-sitter and SCIP: fine-grained kinds, traits generated from the FM3
description of FamixJava, new relations, per-file fragments, demand-driven
import, typed GraphQL concepts, and a separate crate that exports a `Model` as
Moose JSON (and imports Moose JSON to diff against VerveineJ). The workspace
goes from ten to fourteen crates; the new ones are `model-fm3`, `model-traits`,
`model-moose` and `model-session`. Tracked in issue #1.

### Breaking

- `model-core`: `RelationKind` gains `DeclaredType`, `Accesses`, `Throws` and
  `Overrides`; exhaustive matches must handle them. Sites carry one more byte
  (`SiteFlags`), 42.7 B/site instead of 41.7.
- `model-index`: `IndexOptions` is no longer `Copy` and has a `custom` field;
  `ensure_index` takes the `custom` command; `IndexReport` has `custom: bool`.
- `model-graphql`: `schema` returns a `Result` and `ModelSchema` is the dynamic
  `Schema`; the Rust object types (`Class`, `Method`...) are gone. The schema
  is built from the model: the 15 archetype types are unchanged, every kind
  that names a GraphQL concept adds a type. `__typename` is that concept type
  when the kind has one, so `... on Class` and `classes` no longer hold
  entities with their own concept type (a Java `record` is a `Record`);
  `entities(kind: CLASS)` still matches all of them. `methods` on a container
  lists only entities typed `Method`; use `children(kind: METHOD)` for every
  kind of method.

### Added

#### Metamodel and storage (`model-core`)

- Fine-grained kinds: `KindId` (1 byte in the entity row) and a `Metamodel`
  table (kind -> archetype, `TraitMask`, optional FM3 class, optional GraphQL
  concept names) carried by the `Model`; `EntityKind` stays the archetype.
  Builder: `define_kind`, `entity_of_kind`, `set_kind_id`, `kind_id`,
  `set_kind_traits`, `set_kind_concept`; views: `EntityRef::{kind_id,
  kind_name, kind_info}`, `Model::{metamodel, of_kind_id}`. JSON gains
  optional `fine_kind` and a top-level `metamodel`.
- Traits on kinds: `Model::of_trait` and `EntityRef::has_trait`.
- Relations `declared_type`, `accesses`, `throws`, `overrides` and a 1-byte
  `SiteFlags` column on sites (`READ`, `WRITE`, `RECEIVER`;
  `ModelBuilder::occurrence_flagged`, `RelationRef::site_flags`, JSON `flags`).
- `ModelBuilder::from_model` re-opens a frozen model.

#### Extraction and linking

- `model-treesitter`: Java `record`, `annotation_type` and `enum_constant` are
  distinct kinds; Java parameters, locals, type parameters, annotation
  instances and comments are entities (fine kinds `parameter`,
  `local_variable`, `type_parameter`, `annotation`, `comment`), keyed SCIP-like
  under their enclosing definition. All four new relations are produced by name
  for Java (`@typed`, `@reference.declared_type|throws`, `@access.*`).
- Fine kinds are data (`model-treesitter/kinds.json`: archetype, traits, FM3
  class, GraphQL concept) and the default kinds of the archetypes carry their
  traits from `archetype_traits.json`, so `of_trait` / `has_trait` work on a
  model built without an indexer. TypeScript: `ts.interface`, `ts.type_alias`,
  `ts.namespace`, `ts.abstract_class`, `ts.arrow_function`, `ts.module`.
  Python: its own query (superclasses, parameters), `python.module`. See
  `docs/traits.md`.
- Per-file fragments: a serialisable `Fragment` per source file (entities,
  intra-file facts, unresolved references), cached by git blob
  (`FragmentCache`), and a model composed from the set (`FragmentSet::{insert,
  remove, compose}`, `Extractor`, `load_fragments`, `extract_fragments`).
  Models built from fragments are byte-identical to direct builds on the
  fixtures; a changed file only recomputes its own fragment.
- `model-scip` exposes the read/write roles of references; `model-link`
  produces `accesses`, `declared_type` and `overrides` from SCIP.
- `model-lang-pharo`: kinds against Famix-Smalltalk (`pharo.class`,
  `pharo.trait`, `pharo.method`, `pharo.extension_method`).

#### New crates

- `model-fm3`: reads a Moose FM3 metamodel exported as JSON (packages, classes,
  traits, properties with type, multivalued, container, derived, opposite).
- `model-traits`: traits as data (Named, WithMembers, WithInheritances,
  Invocation, Access, Modifiers, Annotations, Typed, Exceptions: typed props,
  relations carried, containment rules) generated from the FamixJava FM3
  export (`cargo run -p model-traits --example generate`), plus a
  per-FM3-class trait table to fill kinds' `TraitMask`.
- `model-session`: demand-driven import. `Session::require(scope,
  requirement)` runs only the layers the traits need (structure, resolution,
  derived; a trait needs resolution when it carries relations) on the scope's
  files (`Scope::{All, Files, Package, GitDiff}`), remembers per scope what it
  computed and reports it (`Report`). Guide: `docs/on-demand.md`.
- `model-moose`: imports Moose JSON into a `ModelBuilder` (tolerant streaming
  reader, FM3 classes to fine kinds, associations to relations with sites,
  `moose.id` kept) with an `ImportReport`, `diff(left, right)` by FM3 class,
  archetype and relation, and `export_json` / `export_path`, which write a
  `Model` as Moose JSON (streaming, `FM3` then `id` first, references only):
  kinds to FamixJava classes, containment through the container property of
  the (child, parent) pair, relations as reified associations anchored per
  site (`Invocation`, `Access` with `isWrite`, `Reference`, `Inheritance`,
  `Implementation`, `Import`), `EntityTyping`, `declaredExceptions`,
  `IndexedFileAnchor` with character offsets read from the sources. Derived
  properties, metrics and associations Famix refuses are left out and counted
  in `ExportReport`. Loads in Moose with `FamixJavaModel new
  importFromJSONStream:`. Examples `export` and `import`.

#### Facade, index, GraphQL

- `model-factory`: `BuildOptions::{scope, syntactic_relations,
  fragment_cache_dir}`, `in_scope`, `extract_fragments_in`, `default_model`
  (the bundled language data).
- `model-index`: user-supplied index command for builds `scip-java index`
  cannot drive (`make`), issue #17: `CustomIndex` / `IndexOptions::custom`
  (`set_custom`), `--index-command LANGUAGE=COMMAND` on `model-graphql` and the
  `build` example, `MODEL_INDEX_COMMAND`. Run with `sh -c` at the analysed root
  (`{root}`, `{output}`), never read from the analysed repository; the root is
  a project root without a build marker; the writer tool is not checked and the
  document cache uses the tag `custom-<hash>`.
- `model-graphql`: `fineKind`, `fm3Class` and `traits` on every entity;
  `fineKind` and `trait` filters on `entities(...)`; `Relation.flaggedSites`;
  typed concepts from data (`KindInfo::graphql_type|graphql_root`, set by
  `kinds.json`, `model-lang-pharo` and Moose imports): each named concept adds
  an object type implementing `Entity`, a root list and `…ByKey`;
  `--schema [<root | model.json>]`; `--on-demand [--package <dir> | --diff
  <base>]` (`OnDemand`, `requirement_of`): a query on `methods { name }`
  starts no indexer.

### Documentation

`docs/usage.md` and `docs/examples.md` (usage and worked examples),
`docs/on-demand.md`, `docs/traits.md`, `docs/famix.md` (Famix/Fame analysis
and conformity matrix), `docs/baseline.md` (measurements), and
`docs/verveinej-comparison.md` (Model's Moose export against VerveineJ on a
real project, with and without dependencies).

### Known limits

- The Moose export is an approximation: derived properties, metrics,
  signatures, generic arguments, modifiers and anonymous classes are not
  exported, and call receivers are kept only for `self`; `docs/verveinej-comparison.md`
  lists the measured gaps.
- Relations resolved by name (tree-sitter) ignore receivers and inheritance;
  a SCIP index is needed for exact relations.
- Per-file fragments skip parsing but a full rebuild from a warm cache is not
  faster than a direct build on very large repositories (vscode); the gain is
  skipping layers and files on demand.
- The `make` recipe for indexing a project that `scip-java index` cannot drive
  is documented but untested on the OpenJDK.

## 0.3.0 — 2026-11-18

All ten crates are now published on crates.io; git tags remain available for
pinning the whole workspace. The facade is named `model-factory` (`model` is already
taken on crates.io): in Rust, use `model_factory::build` and `model_factory::…`.

### Added

- `model-graphql`: one by-key root field per entity kind (`classByKey`,
  `methodByKey`, …, plus `entityByKey`), each with a single required
  `key: String!` argument. Introspection-driven clients such as fluid use this
  shape as a concept's by-id lookup: it enables links in generated tables and
  opens detail columns. `Class` and the other containers also expose a typed
  `methods: [Method!]!` relation, so a class's methods can be listed and
  navigated without a hand-written query.
- `model-lang-pharo`: direct Pharo/Tonel frontend. Parses `Class`, `Trait` and
  `Extension` files into `model pharo . . Name#` entities, emits `Inherits` and
  `References`, and resolves message sends into `Calls` with
  `Provenance::Frontend` and their source sites. Files, classes, methods,
  resolved/unresolved sends and emitted calls are reported as `PharoStats`.
- `model_factory::build` runs the Pharo frontend for detected Pharo projects
  and exposes its report as `Build.pharo`; the crate is re-exported as
  `model_factory::lang_pharo`. No Structure change is needed.

## 0.2.0

### Breaking — `model-graphql`

- `Entity` is now a GraphQL interface with one concrete object per
  `EntityKind`: `Namespace`, `File`, `Class`, `Interface`, `Trait`, `Enum`,
  `Struct`, `TypeAlias`, `Method`, `Constructor`, `Function`, `Field`,
  `Property`, `Constant`, `Variable`. Navigation fields keep returning
  `Entity`, so queries using only common fields still work, but `__typename`
  now returns the concrete name instead of `Entity`, and fragments can target
  a kind. The concrete types are also exported from the crate.
- `Query` gains one list field per kind (`classes`, `methods`, `interfaces`,
  …), each returning a typed connection, so introspection-driven clients see
  the kinds as distinct concepts. `entities(kind:)` and `entity(key/id:)`
  remain available and return the interface.

### Added

- `model-graphql`: `--allow-origin <origin|*>` (repeatable, comma-separated)
  enables CORS for browser clients such as Fluid. Without it the server keeps
  sending no CORS header. `router_with_origins` exposes it as a library API;
  introspection stays enabled.
- Documentation and clients now point at tag `v0.2.0`.

## 0.1.2

- `model-analysis`: language-neutral `Analysis` trait and generic analyses —
  `Metrics`, `Degree`/`Degrees`, `Cycle`/`Cycles` (iterative Tarjan),
  `Unused`, `Propagation`/`Impact`, `quotient`/`QuotientAnalysis`, and
  `InterfaceCalls` returning `Provenance::Derived` relations with their sites.
- `model` re-exports the crate as `model::analysis` and the trait as
  `model::Analysis`.
- Refreshed README and build example output; clients now point at tag `v0.1.2`.

## 0.1.1

Toolchain and dependency refresh; no API change.

- Rust 1.100, pinned by `rust-toolchain.toml`. `rust-version` and CI's MSRV
  job updated accordingly.
- `scip` 0.10 (protobuf 3.7.2) and refreshed lockfile.
- CI verified on Linux and macOS, with each grammar feature alone.

## 0.1.0

First version, extracted from [Structure](https://github.com/badetitou/Structure).

- `model-core`: language-neutral metamodel (entities, containment,
  relations with provenance and every occurrence site), SCIP-like keys,
  compact in-memory storage (~40 B per site), JSON.
- `model-detect`: languages of a tree, file counts, project roots (15
  languages).
- `model-scip`: SCIP index reader (parallel, bounded memory).
- `model-link`: SCIP onto tree-sitter entities (`Lift`), or SCIP-only models
  (`Create`).
- `model-treesitter`: query-driven extraction for Java, TypeScript/TSX and
  Python (its grammar's `tags.scm`).
- `model-index`: runs SCIP indexers (scip-java, scip-typescript,
  scip-python, scip-go, rust-analyzer), staleness policy, git-blob keyed
  document cache.
- `model`: `build(root)` runs detection, indexing, extraction and linking.
- `model-graphql`: serves a model over GraphQL, with GraphiQL.

Requires Rust 1.100.
