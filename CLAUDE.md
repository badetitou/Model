# Model — notes for Claude

Language-neutral code model from tree-sitter + SCIP, with language
auto-detection. Design and roadmap: `docs/design.md`. Extracted from
Structure (`../Structure`), its first client.

## Commands

- `cargo fmt --check`
- `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo test --workspace`

## Map

- `crates/model-core` — serde only. `key` (SCIP-like `SymbolKey`),
  `builder` (`ModelBuilder`: get-or-create by key, relations deduplicated,
  every occurrence site kept), `rewrite` (`from_model_rewritten(model, &Rewrite)`:
  drop/rekey/reparent copy, ids compacted), `model` (frozen compact `Model`: interned
  strings, fixed rows, CSR relations/sites; views `EntityRef`/`RelationRef`),
  `serial` (JSON, loaded through the builder), `binary` (versioned column
  dump, `MODELBIN` magic, read back without the builder and checked; any
  corruption is an error), `strings` (interner),
  `BRANCHES_PROP` (frontend fact behind cyclomatic complexity).
  `examples/memory.rs` measures the storage cost (design §3.2) and the cost of fingerprint props (§6.3). `KindInfo` also
  carries optional `graphql_type`/`graphql_root` (concept names, set by the
  languages' data, serialised in the metamodel).
- `crates/model-diff` — core only (+ serde, serde_json, thiserror); wasm32. `keyed::changes`
  (exact-key `ModelChanges`, moved from model-factory, re-exported there);
  `Facts` (read-only view by key, for `Model` and the serialisable
  `Neighbourhood`; `RelFacts` carry sites and their read/write `flags`); `KeyRules`/`DiffOptions` (key normalisation: package,
  ordinals, impl generics, ignored kinds); `diff()` → `Matching` (pairs with
  basis, `aliases_broken`) + `Delta` (facets, `shifted`, provenance-merged
  relations); `model.diff/1` JSON. No language name in `src/` (a test checks).
- `crates/model-refactor-ops` — core + diff only (+ serde, serde_json, thiserror); wasm32. What plugin authors
  depend on: `src/ops/` (operator trait, catalogue with literature aliases,
  `Plugin`, `registry.rs` + one file per operator in `builtin/`), `profile`
  (language profiles as data, read by the operators), `props`, `Error`. Never
  imports detection code (a test in model-refactor checks). Split out of
  `model-refactor` (design §2); the path `model_refactor::ops::...` still works.
- `crates/model-refactor` — core + diff + refactor-ops only (+ serde, serde_json, thiserror); wasm32; re-exports
  `model-refactor-ops` (`ops`, `profile`, `props`, `Error`, `Profile(s)`). Refactoring detection,
  design `docs/refactoring-detection.md`, profiles `docs/refactoring-profiles.md`,
  RefactoringMiner differential harness (test-only `tests/common/rm.rs`,
  `examples/rm_compare.rs`; user-run commands) `docs/refactoring-evaluation.md`.
  `engine/` (container-first fixpoint, coverage, ordering, overlay, replay →
  residual, `select.rs`: `StepEdits`/`select`/`apply_selected` choose steps by id from a report or
  a document, `apply.rs`: what-if on a model through
  `ModelBuilder::from_model_rewritten`; `Step::edits`); `json.rs` (`model.refactor/1`). Profiles are JSON data in the
  language crates (`model-treesitter/refactor/*.json`,
  `model-lang-pharo/refactor.json`), read by name; fingerprint props
  (`src.fp`/`src.fpn`/`src.sim`/`src.tokens`, opt-in `fingerprints` build
  option, `model_core::fingerprint`) are tier 2's evidence. Profile
  `operators.<id>.enabled` switches an operator off per language; `reflective`/
  `operators` ids are validated at load (`Profiles::from_json_strs_deferred` + `Engine::validate()` for plug-in ids); `member_container.attached_to_type`
  (`rust.impl`) moves a container with its type; added/removed files whose
  content is all explained are covered by the step (`engine::cover_files`). No
  language or fine kind name in `src/`.
- `crates/model-scip` — `load(index.scip)` → `ScipIndex` (interned symbols,
  per-document definitions with enclosing range / references with import
  role, symbol infos with `EntityKind`; `ScipDocument::encoding` = `Document.position_encoding`,
  columns are otherwise used as given); raw-document helpers for caching.
  Documents and occurrences are decoded by hand (`Wire`): legacy `range`
  and scip-java 0.14's typed `single_line_range`/`multi_line_range` (8-11).
  Port of Structure's `structure-scip::scip`.
- `crates/model-link` — `link(builder, index, opts)`: match definitions to
  entities (rekey to SCIP symbol), `Unmapped::Lift|Create`, references →
  `Calls`/`References`/`Imports` with sites, externals with ancestors,
  `Implements`/`Inherits`; `from_scip` = SCIP-only model. `symbols.rs`:
  per-symbol facts computed once. `examples/scip_model.rs` runs on a real
  index (Structure's `fixtures/*/index.scip`).
- `crates/model-treesitter` — `extract(builder, root, opts)`: `facts.rs`
  runs a grammar's query (capture roles, nesting by extent), `apply.rs` makes
  entities/keys and resolves uses by name (`FragmentSet::compose`); per-file
  serialisable `Fragment` (`Extractor`, `load_fragments`, `FragmentStore`); `grammars.rs` registry (features
  `java`, `typescript`, `python`, `rust`; `Desc::Impl` fine kinds are containers named after a type, see README); `queries/*.scm` (`@complexity.branch` →
  `complexity.branches` int prop). Captures documented in its README.
  `ExtractOptions::match_limit` (`--match-limit`, unbounded by default)
  bounds the query cursor (deep expressions are quadratic without); `apply.rs` formats keys in parallel (`file_keys`) before the
  sequential builder.
  `tests/fixtures.rs` needs `MODEL_FIXTURES` (absolute path, e.g.
  Structure's `fixtures/`), skipped otherwise; `examples/build_model.rs`.
- `crates/model-lang-pharo` — direct Tonel frontend (`extract` on disk,
  `extract_sources` in memory): STON headers → classes/traits/methods,
  heritage and references, hand-resolved sends → `Calls` with
  `Provenance::Frontend`; `PharoStats` reported through `model::build`.
- `crates/model-lang-python` — enricher (`enrich`/`enrich_sources`) run by
  `model-factory` before linking: Flask/FastAPI/Django HTTP endpoints as
  `http.endpoint` entities (`Provenance::Frontend`). Richer
  `queries/python.scm` (imports, decorators, fields, properties, async).
- `crates/model-lang-java` — enricher run after linking: Spring/JAX-RS
  endpoints (prop `http.endpoints`) and GWT RPC (`rpc.*` props, relation
  `gwt-rpc`), ported from Structure. Extension facts: not exported to Moose.
- `crates/model-lang-typescript` — enricher run by `model-factory` after linking
  (`enrich` on disk, `enrich_sources` in memory): HTTP calls (fetch, axios,
  Angular `HttpClient`) and endpoints (NestJS, Express-style) as `http.call` /
  `http.endpoint` entities (kinds in `kinds.json`) + `http.calls`/`http.endpoints`
  relations (`Provenance::Frontend`) and owner list props. README holds the
  Model → FamixTypeScript class mapping; ported from Structure's `lang-ts/http.rs`.
- `crates/model-lang-rust` — rust-analyzer SCIP frontend (owns Rust when an index is loaded; tree-sitter reads `.rs` otherwise) (`build`/`from_scip`,
  `enrich` from the index after linking; `fingerprint`/`fingerprint_with`: body fingerprints from
  the definitions' enclosing ranges, own lexer `lex.rs`; `prepare_source`/`fingerprint_prepared`
  for caching the lexed files, UTF-16/32 columns converted to bytes): modules, `rust.impl` blocks with
  `rust.self_type`/`rust.trait`, `Implements`/`Overrides` and `rust.enum_variant`
  kinds from symbol names (`kinds.json` concepts `RustImpl`/`rustImpls`,
  `RustEnumVariant`/`rustEnumVariants`); no grammar
- `crates/model-index` — typed `IndexError` (`code()`); `IndexOptions::output_dir` +
  `output_path`/`default_output_dir` (indexes out of the analysed tree); `ensure_index` (reuse / staleness / run, only the
  index's own tool; none for a custom one), `custom.rs` (`CustomIndex`: user-only
  `sh -c` index command, never read from the analysed repo; `--index-command
  LANGUAGE=COMMAND`, `MODEL_INDEX_COMMAND`, cache tag `custom-<hash>`; a custom
  command makes the analysed root a project root), `process::run` (indexer process), `indexers.rs`
  registry (command per output file, hints), `cache.rs` (`DocumentCache`,
  `FragmentCache`, git-blob keyed), `git.rs`. Port of Structure's `pipeline/{indexer,process,progress,scip_cache}`.
- `crates/model-factory` (crate `model-factory`) — typed `Error` with stable `code()` (also
  `ScipError` in model-scip); `IncrementalBuild`: `update` (mtime/size pre-check), `model_with_overrides` (what-if model with files replaced/absent, clone of the state, stale SCIP docs dropped),
  `update_paths` (no walk), persistent fragments via `fragment_cache_dir`, Rust fingerprints
  lexed once per content through the snapshot (`BuildState::fingerprint_rust`);
  `examples/incremental_bench.rs` (scratch copies only). Facade `build(root, opts, progress)`: detect → one index
  job per indexer and outermost marker root → tree-sitter (relations off
  for indexed languages) → link (`Lift`, or `Create` without grammar).
  `examples/build.rs`: defaults to `--reindex never`; never run indexers or
  builds on fixtures (the user does).
- `crates/model-cli` — bin `model` (`main.rs` dispatch, `commands.rs`, `load.rs`, `output.rs`):
  `detect`, `build` (atomic `--out`: binary unless `*.json`/`-`, `--format`;
  default `--reindex never`; `--fingerprints`), `query`, `diff` (`model.diff/1`),
  `refactorings` (`model.refactor/1`, profiles from `model_factory::refactor_profiles`),
  `apply` (what-if: replays steps of a `model.refactor/1` document or of a detection run on `before`, writes the rewritten model),
  `context` (entity + callers + callees in one call), `impact`, `analysis`
  (`metrics|code-metrics|cycles|unused|degrees`); JSON on stdout, progress on stderr,
  `MODEL_TIMING=1` reports the per-invocation load of `model.json` (measured
  ~1.9 s and ~1.1 GB peak RSS on a 212 MB export). Tests in `tests/cli.rs`
  drive the binary with `CARGO_BIN_EXE_model` and write fixtures under unique
  temp dirs. Stateless by design; a long-lived client should hold the model in
  memory rather than reload it.
- `crates/model-analysis` — read-only `Analysis` over a frozen `Model`:
  `Metrics` (structural counts), `CodeMetrics` (LOC from ranges, cyclomatic
  complexity from `BRANCHES_PROP`), degrees, cycles, unused, impact, quotient,
  `InterfaceCalls`. GraphQL and Moose export use the same helpers.
- `crates/model-session` — `Session::require(&Scope, &Requirement)`: traits →
  layers (`layers.rs`: structure / resolution / derived, declarative, a trait
  needs resolution iff it carries relations), scope → files
  (`All|Files|Package|GitDiff`), per-scope memo, `Report` (layers run,
  indexing events). Uses `BuildOptions::scope`. `examples/measure.rs`.
- `crates/model-graphql` — `schema.rs` (async-graphql *dynamic* schema built
  from the model: `ARCHETYPES` table, `Entity` interface from `ENTITY_SPECS`,
  one object type + root list + `…ByKey` per kind whose `KindInfo` names a
  `graphql_type`/`graphql_root`; invalid or clashing names fall back to the
  archetype type), `lib.rs` (`schema(model)`, `router`: GraphiQL `/`, API
  `/graphql`), `main.rs` (bin: build or load JSON, serve; `--schema [input]`;
  `--no-cache` on fixtures). `analysis.rs` also registers the analyses as a
  table: `Query.analyses` discovery and `Query.runAnalysis(name, args)` with
  JSON arguments, next to the typed `Query.analysis` namespace and per-entity
  facts. `ondemand.rs` (`OnDemand`, `requirement_of`:
  selection set → traits → session; an unknown root field is a typed concept,
  structure layer only; `--on-demand`). No language or kind name in `src/` (a
  test checks): concepts come from data, `kinds.json`/`define_kind` (issue #16).
  `schema.graphql` is checked by a test (bundled language data via
  `model_factory::default_model`): regenerate with
  `UPDATE_SCHEMA=1 cargo test -p model-graphql`.
- `crates/model-fm3` — `Metamodel::from_json_str|from_path`: typed reader for
  Moose FM3 metamodel JSON (packages, classes, traits, properties, `Ref`);
  fixture `tests/fixtures/famixjava-subset.json` (real export, trimmed).
- `crates/model-traits` — traits as data (`TraitDef`: name, bit, props,
  relations, `carries`, containment), `generated.rs` produced from
  `traits.json` + the FamixJava FM3 export by `examples/generate.rs`
  (`cargo run -p model-traits --example generate`); `mask`, `trait_def`,
  `mask_of_fm3_class` feed `Metamodel::define`, then `Model::of_trait` /
  `EntityRef::has_trait` (core only sees opaque `TraitMask` bits). A test
  fails when `generated.rs` is stale.
- `crates/model-moose` — Moose JSON import (`import_json`/`import_path` →
  `ImportReport`; tolerant streaming reader `json`, FM3→kind/relation tables
  in `mapping`; entities keyed `moose:<id>`, props `moose.id`/`moose.fm3`/
  `moose.<prop>`) and `diff(left, right)` → `DiffReport` by FM3 class,
  archetype and relation. Depends on core, analysis, traits, fm3.
  `examples/import.rs`; `MOOSE_JSON=file cargo test -p model-moose` runs a
  real export. Export: `export_json`/`export_path` (`export.rs`, streaming,
  hand-written JSON; class/container/domain tables in `mapping`; LOC and
  cyclomatic complexity computed by `model-analysis`; anchors need
  the source files, see the module doc); `tests/export.rs` validates every
  property against the full FamixJava FM3 fixture and round-trips through the
  importer. `examples/export.rs`. Acceptance in Moose: load with
  `FamixJavaModel new importFromJSONStream:`.
- `crates/model-mcp` — stdio MCP server (`rmcp`) keeping a `Model` in memory (`service.rs`
  state, `main.rs` tools). `model_diff` / `model_refactorings { base, op, min_confidence,
  limit }`: the saved model at `base` against the loaded one, through
  `model_cli::api::{diff_json, refactorings_json}` (bundled profiles). `model_apply
  { base?, refactor | after, steps, impact, replace_loaded }`: what-if through
  `model_cli::api::apply` (`model_refactor::apply_selected`); replaces the loaded model only
  with `replace_loaded`.
- `crates/model-wasm` — `Engine` (build in-memory files, GraphQL) + `wasm-bindgen` face;
  `Engine::diff` / `Engine::diff_with` / `Engine::refactorings(before, after, options_json)` build both models in
  memory with fingerprints on (wasm exports `diff`, `diff_with`, `refactorings`, files as JSON
  `[[path, text], ...]`); profiles from `model-treesitter` + `model-lang-pharo`.
- `crates/model-ffi` — C ABI (cdylib + rlib) over a frozen `Model` for foreign
  importers (Pharo UFFI). Depends on `model-core` + `model-analysis` (+ `serde_json`
  to open a `model.json`): no language, no Famix. Optional feature `build` (off by
  default; test it with `cargo test -p model-ffi --features build`) adds
  `model_build`: sources → handle in-process via `model-factory`, no JSON, no
  cache, no indexer unless asked; hence `model-ffi` is published after
  `model-factory`. Optional feature `diff` (`cargo test -p model-ffi --features diff`;
  adds `model-diff`, `model-refactor`, `model-factory` for the profiles):
  `model_diff_json(before, after)` / `model_diff_json_with(before, after, options_json)`
  (`limit`, `before_label`, `after_label`) and `model_refactorings_json(before, after,
  options_json)` over two open handles return an owned C string
  (`model.diff/1` / `model.refactor/1`) freed with `model_string_free`;
  `model_apply_json(before, refactor_json, steps_json)` returns a NEW handle (what-if
  application, summary in `model_build_report`, freed with `model_free`); `model_has_diff`. `model_open` → handle; flat
  columns (entities, relations, CSR sites, kinds/languages, `StrRef` strings
  pointing into the model); `model_entity_props_json`; `model_entity_metrics`
  and `model_entity_metrics_batch` (LOC + cyclomatic complexity);
  `model_char_offsets` (byte columns → 1-based inclusive char offsets, Moose
  anchors). `unsafe` is
  allowed here only, each block with `// SAFETY:` (user's agreement, 2026-11).
  `KindInfo.fm3` is empty for models built from sources: the client maps kind
  names to FM3 classes. Pharo side: the separate repository
  [Model-Moose-Importer](https://github.com/badetitou/Model-Moose-Importer) holds
  the Tonel sources (`ModelLibrary` UFFI binding, `ModelImporter`,
  `BaselineOfModelMooseImporter` depending on
  `github://moosetechnology/Famix:development/src`, groups `Minimal` +
  `ModelJava`); parity with the JSON import checked on a small Java project.
  Never read columns with
  `FFIExternalArray fromPointer:type:size:` (crashed the image): copy with
  `LibC memCopy:to:size:`.
- `scripts/openjdk-index.sh` — SCIP index of an OpenJDK checkout without
  building it (configure, `make gensrc`, parallel javac + scip-java plugin,
  aggregate); the `--index-command` for `~/jdk` (docs/usage.md).
- `crates/model-detect` — `detect(root)`: languages, file counts, project
  roots; `languages.rs` is the data table (`LanguageSpec`); `par_walk`
  (parallel `ignore` walk, used by every crate that scans a tree).

## Rules

1. Before calling a change done: fmt, clippy `-D warnings` and tests pass.
2. No `unwrap()`/`expect()` outside tests and `main`.
3. No `unsafe` without a `// SAFETY:` comment and the user's agreement.
4. New dependencies only when justified; grammars behind Cargo features.
5. Keep `EntityRow`/`RelRow`/`Range` sizes (test `rows_stay_compact`);
   re-run `examples/memory` after storage changes.
6. Language-specific knowledge goes in data (language table, query files) or
   frontends/enrichers (`model-lang-*`), never in `model-core`.
7. Commit only when asked.

## Releasing

The twenty-three crates listed in `scripts/crates.sh` are publishable on crates.io;
`model-wasm` has `publish = false`. `model-mcp` inherits
`publish = true` but is not in the list: it is not released to crates.io yet. Keep the workspace version, the internal path
dependency versions in `[workspace.dependencies]`, `CHANGELOG.md` and the
version references in `README.md` and `docs/` in sync. The facade is
`model-factory` because `model` is taken on crates.io.

To release: bump those versions, add a `## X.Y.Z — date` section to
`CHANGELOG.md`, commit, then `git tag -a vX.Y.Z -m vX.Y.Z` and push the tag.
The `release` job in `.github/workflows/ci.yml` waits for lint/test/features/msrv,
checks that the tag matches `Cargo.toml`, publishes every crate with
`scripts/publish.sh` (crate list and order in `scripts/crates.sh`), then creates
a GitHub Release whose notes come from `scripts/release-notes.sh`.

The repository needs a `CARGO_REGISTRY_TOKEN` secret with publish rights on all
twenty-three crates. Local equivalent: `./scripts/publish.sh`. Re-running a tag fails:
crates.io versions are immutable.
