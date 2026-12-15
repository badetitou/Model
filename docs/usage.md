# Usage guide

The reference for the APIs and the servers of the 0.14.0 release: what each
layer gives you, how to call it, and its limits. For worked scenarios with
output you can reproduce, see [examples.md](examples.md).

## Which document for what

| Document | Read it to... |
|---|---|
| [README](../README.md) | understand what Model is, build a first model, see the crates |
| [dependencies.md](dependencies.md) | see which `model-*` crate depends on which, including optional features and dev-only edges |
| **usage.md** (this page) | look up an API: kinds, traits, relations, sessions, GraphQL, fragments, Moose, index command |
| [examples.md](examples.md) | follow ten end-to-end scenarios on a sample project (`docs/examples/shop`), with commands, output and pitfalls (scenario j's output omitted) |
| [on-demand.md](on-demand.md) | understand on-demand import: which query costs which layer, scopes, caching, troubleshooting |
| [cli.md](cli.md) | install and use `model detect|build|query|context|impact|analysis|graph` |
| [graph.md](graph.md) | project a saved model into the deterministic `model.graph/1` graph: paths, neighborhoods, communities, god nodes |
| [mcp.md](mcp.md) | use the stdio MCP server that keeps a model in memory for agents |
| [traits.md](traits.md) | see which traits the kinds of each language carry |
| [famix.md](famix.md) | compare Model with FamixJava / Fame (analysis written before epic #1: its "Gap" tables are history) |
| [design.md](design.md) | storage layout, pipeline, measurements, design decisions |
| [baseline.md](baseline.md) | the measurements taken before epic #1 |
| [verveinej-comparison.md](verveinej-comparison.md) | the measured comparison of Model's Moose export with VerveineJ's, on VerveineJ's own sources |
| [Pharo importer](https://github.com/badetitou/Model-Moose-Importer) | load a model into Moose from Pharo through FFI, without JSON (separate repository) |

The Rust snippets below are kept compiling by
`crates/model-moose/tests/usage.rs` and `crates/model-session/tests/usage.rs`;
the runnable versions are the examples of [examples.md](examples.md)
(`cargo test --workspace` runs them all).

**Defaults to know.** The command-line tools (`build`, `model-graphql`) default
to `--reindex never`: they use an existing `index.scip` and never start an
indexer. The *library* default (`BuildOptions::default()`,
`IndexOptions::default()`) is `Reindex::IfStale`: a project root with a build
marker and no up-to-date index **will** start its indexer. Set
`opts.index.reindex = Reindex::Never` when embedding Model in a service.

## 1. Overview

| Layer | Crate | What it gives you |
|---|---|---|
| Fine kinds | `model-core` | `EntityKind` (15 archetypes) stays; each entity also has a 1-byte `KindId` into a `Metamodel` table (`record`, `annotation_type`, `enum_constant`, `parameter`, `local_variable`, `type_parameter`, `annotation`, `comment`, `ts.interface`, ...) with archetype, trait mask and optional FM3 class |
| New relations | `model-core` | `RelationKind::{DeclaredType, Accesses, Throws, Overrides}`; each site has a 1-byte `SiteFlags` (`READ`, `WRITE`, `RECEIVER`) |
| FM3 reader | `model-fm3` | `Metamodel::from_path` reads a Moose FM3 metamodel exported as JSON |
| Traits | `model-traits` | traits as data, generated from the FM3 of FamixJava (`Named`, `WithMembers`, `WithInheritances`, `Invocation`, `Access`, `Modifiers`, `Annotations`, `Typed`, `Exceptions`); `mask`, `mask_of_fm3_class`; `Model::of_trait` / `EntityRef::has_trait` |
| Fragments | `model-treesitter`, `model-index` | one serialisable `Fragment` per file, cached by git blob; the model is composed from fragments |
| Session | `model-session` | `require(scope, requirement)`: only the layers the requested traits need, on the scope's files |
| Moose | `model-moose` | export a `Model` as Moose JSON, import Moose JSON, diff report |

```
sources ─ tree-sitter ─► Fragment (per file, cached) ─┐
                                                      ├─► ModelBuilder ─► Model ─► model-moose ─► Moose JSON
SCIP index (optional) ─ model-link ───────────────────┘        │            ▲
                                                               ▼            │
            model-session: require(scope, traits)          GraphQL     import_json
            traits ─► layers (structure | resolution | derived)
            scope  ─► files  (All | Files | Package | GitDiff)
```

## 2. Build a Java model, query by kind and trait

```rust
use model_core::{EntityKind, ModelBuilder};
use model_treesitter::{ExtractOptions, extract_sources};

let mut b = ModelBuilder::new();
extract_sources(
    &mut b,
    &[("app/Base.java", BASE), ("app/App.java", APP)], // (relative path, text)
    &ExtractOptions::default(),
)?;
let model = b.build();

// By archetype, or by fine kind (a row of the metamodel).
let classes = model.of_kind(EntityKind::Class);
let params = model.of_kind_id(model.metamodel().find("parameter").unwrap());
```

From a directory (and, with a SCIP index, compiler-grade relations):
`cargo run --release -p model-factory --example build -- <root> [--no-scip]`,
or `model_factory::build(root, &BuildOptions::default(), &|_| {})`.

**Traits.** A kind carries a `TraitMask`; `model_traits::mask(&["WithMembers"])`
builds one, `Model::of_trait(mask)` / `EntityRef::has_trait(mask)` test it.
Tree-sitter models carry traits without any indexer: the default kinds of the
archetypes get theirs from `crates/model-treesitter/archetype_traits.json`
(class: `Named`, `WithMembers`, `WithInheritances`, `Invocation`, `Modifiers`,
`Annotations`; method: `Named`, `Invocation`, `Access`, `Modifiers`,
`Annotations`, `Typed`, `Exceptions`; field, namespace...), and the fine kinds
(`record`, `parameter`, `local_variable`...) from `kinds.json`. Both are data.

```rust
let with_members = model_traits::mask(&["WithMembers"]);
let types: Vec<_> = model.of_trait(with_members).map(|e| e.name()).collect();
let throwing = model.of_trait(model_traits::mask(&["Exceptions"])); // methods, constructors
```

A kind can also be defined from an FM3 class (Moose imports do it
automatically):

```rust
let record = b.define_kind(
    "record",
    EntityKind::Class,
    model_traits::mask_of_fm3_class("Famix-Java-Entities.Class"),
    Some("Famix-Java-Entities.Record"),
);
```

## 3. Read the new relations

```rust
use model_core::{RelationKind, SiteFlags};

let run = model.of_kind(EntityKind::Method)
    .find(|m| m.name() == "run" && m.parent().is_some_and(|p| p.name() == "App"))
    .unwrap();
let overridden = run.targets(&RelationKind::Overrides);          // App.run -> Base.run
let access = run.outgoing().find(|r| *r.kind() == RelationKind::Accesses).unwrap();
let f = access.site_flags()[0];                                   // `count += 1`
assert!(f.contains(SiteFlags::READ) && f.contains(SiteFlags::WRITE));
let thrown = name_method.targets(&RelationKind::Throws);          // method -> exception type
let typed = field.targets(&RelationKind::DeclaredType);           // typed entity -> its type
```

| Relation | From → to | Site | Flags |
|---|---|---|---|
| `declared_type` | field, parameter, local, method return → type | type position | none |
| `accesses` | member → field / parameter / local | the identifier | `READ`, `WRITE`, `RECEIVER` |
| `throws` | method → exception type | `throws` clause | none |
| `overrides` | method → overridden/implemented method | none | none |

`sites()` and `site_flags()` are parallel slices. In GraphQL,
`Relation.flaggedSites` returns each occurrence with its flags
(`flags: ["read","write"]`, `read`, `write`, `receiver`). Provenance
matters: SCIP gives `accesses` (when the indexer reports read/write roles),
`declared_type` and `overrides`; `throws`, parameters/locals accesses and the
rest come from tree-sitter, by name (`Provenance::TreeSitter`).

## 4. Sessions and GraphQL

This section is the quick start; the full guide to on-demand import (what
triggers which layer, scopes, caching, limits, troubleshooting) is
[on-demand.md](on-demand.md).

```rust
use model_session::{Requirement, Scope, Session};

let mut s = Session::new("path/to/repo");
// Entities only: structure layer, no SCIP index read, no indexer started.
let p = s.require(&Scope::Package("src/main/java/app".into()),
                  &Requirement::traits(&["Named", "WithMembers"]))?;
println!("{} entities, layers run: {:?}", p.model.entity_count(), p.report.layers_run);
// A trait that carries relations (Invocation, Access...) adds the resolution layer.
let p = s.require(&Scope::All, &Requirement::traits(&["Invocation"]))?;
```

To check that no indexer ran: `p.report.indexing_events == 0` (the indexing
step never looked for an index) and `p.report.indexers_started == 0`
(processes actually spawned). Runnable: `cargo run -p model-session --example sessions`.

Scopes: `All`, `Files(..)`, `Package(dir)`, `GitDiff { base }`. A session
remembers what it computed per scope: the same or fewer traits return the
stored model (`report.layers_run` is empty), more traits rebuild with the
union. `Requirement::with_analysis("interface-calls")` adds the only derived
analysis registered so far.

From GraphQL, `--on-demand` lets each query's selection set decide:

```bash
cargo run --release -p model-graphql -- path/to/repo --on-demand            # whole root
cargo run --release -p model-graphql -- path/to/repo --on-demand --package src/main/java/app
cargo run --release -p model-graphql -- path/to/repo --on-demand --diff origin/main
```

`{ methods { nodes { name } } }` starts no indexer; following
`outgoing(kind: "calls")` adds the resolution layer, which *uses* an existing
`index.scip` and starts an indexer only with `--reindex if-stale|if-missing|always`
(the server defaults to `never`). `OnDemand` and `requirement_of` (selection → traits) are in
`crates/model-graphql/src/ondemand.rs`. Use `--no-cache` on fixtures.

### Fine kinds, traits and typed concepts in GraphQL

`model-graphql` carries no language knowledge. Its schema is built from the
model at startup (async-graphql's dynamic schema): the 15 archetype types
(`Class`, `Method`, `Variable`, ...) are always there, and every kind of the
model's `Metamodel` that **names a GraphQL concept** gets one more object type,
implementing `Entity`, with a list field and a lookup by key:

```graphql
{
  parameters(first: 5) { totalCount nodes { name traits parent { name } } }  # type Parameter
  parameterByKey(key: "...") { name }
  tsInterfaces { nodes { name } }                    # TypeScript, from kinds.json
  pharoClasses { nodes { name children(kind: METHOD) { totalCount } } }
}
```

- A concept is a root list `parameters(first, after)` (a `ParameterConnection`)
  and `parameterByKey(key: String!)`. The by-key name is the type name,
  lower-cased first letter, plus `ByKey`.
- Concept types exist **when the model has the kind**: they appear as the
  frontend meets the kind (a Java file without parameters defines no
  `parameter` kind), and `--schema <root | model.json>` prints the schema of a
  given model. `--schema` alone prints the one of the bundled language data
  (`crates/model-graphql/schema.graphql`).
- `__typename` of an entity is its kind's concept type when the kind has one,
  otherwise the archetype type. So `... on Class` and the `classes` list hold
  the class-archetype entities that have **no** concept type of their own (a
  Java `record` is a `Record`, not a `Class`); `entities(kind: CLASS)` still
  matches all of them. `methods(first)` on containers lists only entities typed
  `Method`; use `children(kind: METHOD)` for every kind of method.
- Generic access stays available for every kind, with or without a concept:
  `Entity.fineKind: String!` (exact kind name, `record`, `parameter`, ...),
  `Entity.traits: [String!]!` (`Named`, `Typed`, `Invocation` ...), and
  `entities(fineKind: "parameter", trait: "Invocation", ...)` (an unknown trait
  is an error listing the known ones; an unknown `fineKind` is just an empty
  list). A kind without a concept name keeps its
  archetype type.
- `--on-demand`: typed roots and by-key fields need only the structure layer;
  no indexer runs unless the query follows relations.

A name is dropped, and the kind keeps its archetype type, when it is not a
valid GraphQL name or is already taken (by an archetype, `Query` fields, an
earlier kind); a root name already taken only drops the list field.

#### How a language declares its concepts

Each kind carries two optional strings in the `Metamodel`
(`KindInfo::graphql_type`, `KindInfo::graphql_root`); they are serialised in
model JSON, so a saved model keeps its concepts.

- **tree-sitter languages**: add the two fields to the kind's row in
  `crates/model-treesitter/kinds.json`; no Rust change:

  ```json
  {"name": "ts.interface", "archetype": "interface",
   "graphql_type": "TsInterface", "graphql_root": "tsInterfaces",
   "traits": ["Named", "WithMembers"]}
  ```

- **Rust frontends** (`model-lang-*`): call the builder when defining the kind:

  ```rust
  let k = b.define_kind("pharo.class", EntityKind::Class, mask, Some("Famix-Smalltalk-Entities.Class"));
  b.set_kind_concept(k, Some("PharoClass"), Some("pharoClasses"));
  ```

- **Moose imports**: derived from the FM3 class (`Famix-Java-Entities.Record`
  → `JavaRecord`, `javaRecords`).

Archetype default kinds cannot carry a concept (`set_kind_concept` returns
false): they already have their archetype type.

### The Java indexer on macOS

`scip-java` runs Maven's wrapper, so the environment must be able to start a
JDK. Three traps, each of which used to end in a silent tree-sitter-only build:

- **`bash` ≥ 4.4.** macOS ships 3.2 as `/bin/bash`, and scip-java's generated
  `javac` wrapper expands an empty array under `set -u`, which bash < 4.4
  rejects (`LAUNCHER_ARGS[@]: unbound variable`). `brew install bash` is enough
  when `/opt/homebrew/bin` comes before `/bin` in `PATH`.
- **A real `JAVA_HOME`.** A Homebrew upgrade deletes the version a stale
  `export JAVA_HOME=/opt/homebrew/Cellar/openjdk/<old>/...` points at; Maven's
  wrapper then refuses to start. Model drops such a `JAVA_HOME` for the indexer
  and says so in the build warnings, but prefer fixing the shell profile
  (`export JAVA_HOME=$(/usr/libexec/java_home -v 21)`).
- **No whitespace in the project path.** scip-java passes the build root to
  `javac` unquoted (`scip-javac: unknown flag 'Models/jpetstore/...'`). Move the
  checkout to a path without spaces, or index a copy of it; Model skips the
  indexer with a warning when the root contains whitespace.
- **The full build, not just javac.** scip-java runs `mvnw clean verify
  -DskipTests` (or the Gradle equivalent): a project whose `verify` starts a
  container or runs integration tests fails there (jpetstore's `cargo` plugin
  starts Tomcat). Compiling main and test sources is enough for an index, so
  pass a build command after `--` and reuse the result:
  `scip-java index --output index.scip -- -q -DskipTests test-compile`, then a
  build with reindexing off (`--reindex never`, or `reindex: 0` from the FFI)
  uses that `index.scip`.

`cs launch` also needs the artifact's main class spelled out (`-M
org.scip_code.scip_java.ScipJava`); Model does that itself when `scip-java` is
not installed, so `cs` alone is enough.

### Indexing a project the built-in indexers cannot build

(Scenario g of [examples.md](examples.md) shows the failure messages.)

`scip-java index` only drives Gradle, Maven and Bazel, and a project root needs
a build marker to be indexed at all. For a `make`-built project (or any custom
pipeline) say yourself how its index is produced:

```bash
# flag (repeatable, one per language) or environment variable
cargo run --release -p model-graphql -- path/to/repo \
  --reindex if-stale --index-command 'java=./tools/make-index.sh {root} {output}'
MODEL_INDEX_COMMAND='java=make -C {root} scip' cargo run --release -p model-factory --example build -- path/to/repo
```

```rust
let mut opts = BuildOptions::default();
opts.index.set_custom(CustomIndex::new("java", "./tools/make-index.sh {root} {output}"));
```

- **Only you can set it.** The command comes from the flag, `MODEL_INDEX_COMMAND`
  or `IndexOptions::custom`; it is **never read from a file of the analysed
  repository**, so a repository cannot run commands on whoever analyses it.
  Do not forward untrusted text into it.
- **`LANGUAGE=COMMAND`.** The language (a `model-detect` id with a SCIP indexer:
  `java`, `typescript`, `python`, `go`, `rust`...) is required, there is no
  implicit default: it names the indexer being replaced, so `java=` also
  replaces scip-java for `kotlin` and `scala`. Other languages keep their normal
  indexers. A flag replaces the environment variable for the same language.
- **How it runs.** `sh -c <command>` in the project root with the usual timeout
  (`MODEL_INDEXER_TIMEOUT`, default 600 s, killed on expiry), progress from its
  output and the tail of its output on failure. `{root}` is the absolute project
  root (also the working directory) and `{output}` the file name the index must
  have in it (`index.scip`, or `index.scip-java.scip` when another indexer shares
  the root). Both are replaced by **shell-quoted** values: write them bare, not
  inside quotes (`"{root}"` would nest quotes). Scripts can read the same values
  from `$MODEL_INDEX_ROOT` and `$MODEL_INDEX_OUTPUT`. It needs `sh` (no Windows
  without a POSIX shell).
- **Roots.** The analysed root itself is the project root for that language,
  with or without a build marker, and nested markers do not start the built-in
  indexer in that run. With `--reindex never` an existing `{output}` there is
  used and nothing runs.
- **Reuse and staleness** are unchanged: `never`, `if-missing`, `if-stale`
  (default for the library: stale = a source file of the language, outside
  `build/`, `target/`, `node_modules/`..., newer than the index) and `always`.
- **Which tool wrote the index** is *not* checked for a custom command: it is
  yours and may legitimately be scip-java's, or another tool's. (Built-in
  indexers still refuse an index written by another tool.) Document cache keys
  use a distinct stable tag `custom-<hash of the command text>`, so they are
  never mixed with `scip-java-0.12.3` documents; changing the command string
  starts a new cache.
- **Failures** are warnings and the language falls back to tree-sitter:
  program not found (exit 127, shown with the command), non-zero exit (tail of
  the output), exit 0 but no `{output}` written, timeout (`MODEL_INDEXER_TIMEOUT`).

**The OpenJDK: `scripts/openjdk-index.sh`.** The JDK is built by `make`, which
scip-java cannot drive, and a full JDK build is long. The script indexes it
without building it: `configure` (once), `make gensrc` for the generated Java
sources (NIO buffers, charsets...), then javac on the boot JDK with
scip-java's plugin over every module's sources for the build platform, split
in parallel chunks and stopped after flow analysis (no class files), and
`scip-java aggregate` (fetched with coursier, `cs`). Compilation errors
(platform files the JDK build would exclude) do not stop it: javac goes on
and the plugin writes what it resolved. Everything it writes is under
`<jdk>/build`, ignored by the JDK's git, apart from the index itself.

```bash
model build ~/jdk --reindex if-missing --match-limit 1024 \
  --index-command 'java=/path/to/Model/scripts/openjdk-index.sh {root} {output}'
```

`--match-limit 1024` bounds tree-sitter's in-progress query matches, which
are unbounded by default. The JDK's tests hold a 32,000-term string
concatenation (`test/langtools/tools/javac/DeepStringConcat.java`) on which
the unbounded query is quadratic: that one file takes 2 minutes, and the
whole build 135 s instead of about 15 s. With the SCIP index the limit
changes nothing in the model (same entities, and the Java relations come
from SCIP); without an index, it loses 215 of 3.5 million name-resolved
relations, all in 18 such files.

Measured on the OpenJDK (Valhalla branch, 53,500 Java files of which 15,300 are
module sources, 16 cores, macOS): from a fresh checkout 2 min 20 s in all,
of which the index is 2 min (`configure` 1 min, `make gensrc` 30 s, javac
50 s, aggregate 4 s); re-indexing takes 1 min. The model then has
3.1 million entities and 2.05 million SCIP relations, and builds (with
`--match-limit 1024`) in 12.5 s without the cache (`--no-cache`), 22 s when
it fills the cache, 11 s from it. Tests (`test/`) are not module sources: they have tree-sitter entities
only. Environment: `JDK_CONF`, `JDK_CONFIGURE_ARGS` (e.g. `--with-boot-jdk=`),
`JOBS`, `JAVAC_HEAP`, `SCIP_JAVA_VERSION`, `SKIP_GENSRC=1` (see the script's
header). On macOS without Xcode's Metal toolchain, `configure` is given a stub
`metal`: only the Java sources matter here.

For another `make`-built Java project, the same pattern applies in your own
script: run javac with `-Xplugin:scip -sourceroot:<root> -targetroot:<dir>`
(plugin jar `scip-plugin.jar`, inside `scip-java-<version>.jar`) on the
sources, then `scip-java aggregate --output <output> <dir>`. Safer
alternatives: `--no-scip` (tree-sitter entities and name-resolved relations,
nothing to run), or `--on-demand --package <dir>` to model only part of the
tree.

## 5. Fragments and incremental rebuild

Each source file yields a `Fragment` (JSON-serialisable) keyed by its git
blob; a changed file recomputes only its own fragment, then the model is
composed again from the set.

```rust
use model_factory::index::FragmentCache;
use model_factory::extract_fragments;
use model_factory::treesitter::ExtractOptions;

let cache = FragmentCache::at(".git/model-fragments".into());
let (set, stats, _warning) = extract_fragments(root, &ExtractOptions::default(), Some(&cache))?;
// first run: stats.extracted = N; unchanged files later: stats.reused = N
let mut b = ModelBuilder::new();
set.compose(&mut b, true);            // true = relations by name
```

`BuildOptions::fragment_cache_dir` (or the default under
`<git-common-dir>/<cache>/fragments`) does the same inside `model_factory::build`
and `Session`. Blob ids are hashed from the files on disk (uncommitted edits count), and an
explicit `FragmentCache::at(dir)` works anywhere, git or not. Only the default
location, `<git-common-dir>/<cache>/fragments`, needs a git repository: outside
one there is simply no cache. If the blob ids cannot be computed,
`extract_fragments` returns a warning and parses everything. Lower level:
`Extractor`, `load_fragments`, `FragmentSet::{insert, remove, compose}`.

### Index output directory

SCIP indexers used to write `index.scip` (`index.scip-typescript.scip`...) into
the analysed checkout. `IndexOptions::output_dir` (`--index-dir <dir>`) moves
the files out: one file per checkout, project root and tool under `<dir>`.
`model_factory::build` defaults it to `<git-common-dir>/<cache>/indexes`
(`BuildOptions::cache`, `Some("model")` by default; `IncrementalBuild` resolves
the same default before it turns the document cache off), so with the defaults
the analysed tree is not modified. Without a cache or outside git there is no
default and the legacy in-tree location applies, unless you set the directory.
An index left in the tree by the user is still read (never rewritten) when it
is ours and fresh, or whatever its age when reindexing is off. Custom
commands receive the absolute path in `{output}` and `MODEL_INDEX_OUTPUT`.

### Errors

`model_factory::build`, `IncrementalBuild::{new, update, update_paths}` return
`model_factory::Error`, `model_scip::{load, from_bytes, tool}` return
`ScipError` and the git/cache helpers of `model-index` return `IndexError`. Match
on the variant or on `code()`, never on the message; the codes are stable:

| Code | Meaning |
|---|---|
| `factory.not_a_directory` | the root is not a directory |
| `factory.index_stale` | inputs changed but the SCIP index was not refreshed (reindexing off) |
| `factory.index_unavailable` | a SCIP index that must be refreshed could not be produced |
| `factory.input_changed` | an input changed during the build: retry (`is_retryable()`) |
| `factory.invalid_path` | a path given to `update_paths` is outside the root |
| `factory.io`, `factory.internal` | filesystem failure; anything else (message for humans) |
| `scip.io`, `scip.decode` | cannot open / cannot decode an index |
| `index.git`, `index.io`, `index.cache` | git command, I/O or cache failure |

All implement `std::error::Error`, so `?` into `anyhow` keeps working.

### What a changed file costs

`cargo run --release -p model-factory --example incremental_bench -- <scratch-copy> --edit <file> [--scip]`
edits a file of a **scratch copy** and reports medians. On this repository's own
crates (138 Rust files, 5,900 entities; Apple M4 Max, release build,
rust-analyzer 1.100.0, 2 runs for SCIP, 7 for the rest):

| Step | tree-sitter only | with SCIP (rust-analyzer) |
|---|---|---|
| initial build | 0.53 s | 19.7 s |
| `update()`, nothing changed | 8 ms | 10 ms |
| `update_paths(&[])`, nothing changed | 0.03 ms | 0.04 ms |
| one changed file, `update_paths` | 0.13 s | 8.5 s |
| one changed file, `update()` | 0.13 s | 8.8 s |

With SCIP the indexer re-runs on any changed source (`refresh_indexes`), which
is 98% of an update: it dominates as soon as an indexer is on. For an
interactive host: update tree-sitter-only between SCIP refreshes (build with
`scip: false`, or `Reindex::Never` and refresh the index yourself on a
timer), debounce edits, and let the indexer run in the background on a
checkout copy. A changed `index.scip` (yours, out of band) is picked up
without running anything.

### Retained builds across checkouts (no state files)

For a long-lived client, use `model_factory::IncrementalBuild` instead of
calling `build` repeatedly:

```rust,no_run
use std::path::Path;
use model_factory::{BuildOptions, IncrementalBuild};

let mut live = IncrementalBuild::new(
    Path::new("/path/to/repository"),
    BuildOptions::default(),
    &|_| {},
)?;
// The caller checks out another commit, or edits the working tree.
let update = live.update(&|_| {})?; // or live.update_paths(&["src/a.rs"], &|_| {})?
println!("parsed {}, reused {}", update.fragments.extracted, update.fragments.reused);
println!("added: {:?}", update.changes.entities.added);
println!("removed: {:?}", update.changes.entities.removed);
println!("modified: {:?}", update.changes.entities.modified);
let model = live.model();
# anyhow::Ok(())
```

- `live.model_with_overrides(&[(path, Some(bytes) | None)], &|_| {})` returns
  the model the build would have with those files replaced (or absent), e.g.
  the base of a patch without checking it out. Only overridden files are
  parsed, the build is not modified; SCIP documents of overridden files are
  dropped (tree-sitter facts instead, listed in `report.scip_dropped`) and no
  indexer runs.
- The initial build retains compiled queries, per-file tree-sitter fragments,
  parsed Java/Python/TypeScript enrichment facts, and decoded SCIP indexes.
  Keep this object alive; a saved frozen `Model` alone does not hold those inputs.
- Updates compare git blob IDs (including working-tree edits and untracked
  files), parse only changed/new source files, and remove deleted/ignored files.
  Generated Java sources and ignored SCIP outputs are watched too.
- An unchanged checkout returns `rebuilt = false`, empty deltas and zero
  parsing counts, without recomposing the model. `update()` still walks the
  tree but re-hashes only files whose size or modification time moved (a file
  modified within the last two seconds of being hashed is always re-hashed, to
  survive coarse timestamps). A caller that knows what changed (from
  `git status`, a file watcher...) calls `update_paths(&[...])`: no walk, no
  hashing of anything else. The list must be complete; paths are relative to
  the root or absolute under it, a missing file is a removal and a directory
  means everything under it (`factory.invalid_path` outside the root).
- `BuildOptions::fragment_cache_dir` is honoured: parsed fragments persist
  there (any directory, git or not), so a new process starts from them. A
  corrupt entry is just parsed again. Enricher preparations (Java, Python,
  TypeScript) are not persisted; the SCIP document cache stays off.
- A changed build globally recomposes the compact model, reapplies enrichment
  facts and relinks references, including callers in unchanged files. This is
  **file-granular incremental parsing**, not in-place graph patching or
  tree-sitter byte-edit/AST reuse. Composition, linking and delta comparison
  still cost work proportional to the whole model. The Pharo frontend still
  reads its whole root on changed builds.
- `update.files` reports added/removed/modified input paths (including config
  and index files). `update.changes` reports entity keys and added/removed/
  modified relations, including occurrence ranges and access flags. An entity's
  own properties/parent/ranges determine `entities.modified`; changed edges
  appear separately. Renames are remove+add; numeric IDs are model-local.
- The report owns its data and survives later updates. No update history,
  snapshot, fragment or document cache is written to disk; cache-related
  `BuildOptions` fields are disabled by this API. Normal indexer outputs may
  still be written when indexing is enabled. `live.build()` exposes the latest
  successful build and warnings; `update.enrichments` counts preparations
  reused/read on this update.
- SCIP cannot safely be patched from syntax alone. Changed non-SCIP inputs
  conservatively invalidate existing semantic indexes, even for config changes
  or deletions that timestamp-based staleness misses. With the library default
  `Reindex::IfStale` (or `Always`), unchanged indexes are regenerated.
  Alternatively regenerate the index externally before updating: changed index
  content is accepted without rerunning the indexer. `Never`/`IfMissing` reject
  changed inputs with unchanged index content rather than returning stale
  semantic relations. A compiler/indexer may still need a full project run;
  this API does not make the external indexer incremental.
- Updates are transactional in memory: an error preserves the preceding model
  and baseline for a retry (external indexer side effects are not rolled back).
  Do not mutate sources concurrently with an update.

## 6. Moose JSON

**Export and load in Moose.**

```rust
use model_moose::{ExportOptions, export_path};
let report = export_path(&model, "model.json", &ExportOptions::default())?;
print!("{report}");   // objects written, skipped entities/relations by reason
```

`ExportOptions { root, no_sources }`: `root` resolves relative file names to
read the sources for character-offset anchors; `no_sources` writes no anchors.
From a Model JSON file: `cargo run --release -p model-moose --example export -- model.json out.json [--root DIR]`.
In a Pharo image with Moose:

```smalltalk
model := FamixJavaModel new.
'out.json' asFileReference readStreamDo: [ :s | model importFromJSONStream: s ].
```

(The export of the sample project of [examples.md](examples.md) was loaded in a
Moose image for the 0.4.0 documentation: 253 objects, equal to the export
report, 10 classes, 16 methods, 5 invocations, 31 accesses. Earlier, a jpetstore
export was accepted by a Moose image too.)

**Import and diff.** Import a Moose JSON (e.g. VerveineJ output) and compare it
with a model built from the same sources:

```rust
use model_moose::{ImportOptions, diff, import_json};
let mut b = ModelBuilder::new();
let imported = import_json(&mut b, &bytes, &ImportOptions::default());
let moose = b.build();                     // keys `moose:<id>`, props `moose.*`
let report = diff(&moose, &model);        // rows by FM3 class, archetype, relation kind
```

A real comparison (VerveineJ on its own sources) is in
[verveinej-comparison.md](verveinej-comparison.md); a reproducible walk-through
on a small project is scenarios e and f of [examples.md](examples.md).

Command line: `cargo run --release -p model-moose --example import -- moose.json [--root DIR] [--no-sources] [--diff model.json]`.
`ImportOptions::with_fm3(&fm3_metamodel)` adds the containment properties a
newer FM3 metamodel flags as `container`.

## 7. Regenerate the traits from an FM3 export

`crates/model-traits/traits.json` maps each Model trait to the FM3 traits it
aggregates; `src/generated.rs` is generated.

```bash
# export the FamixJava FM3 from Moose as JSON, then:
cargo run -p model-fm3 --example summary -- famixjava-fm3.json       # sanity check
cargo run -p model-traits --example generate -- famixjava-fm3.json   # rewrites src/generated.rs
cargo test -p model-traits                                            # fails when generated.rs is stale
```

Without an argument, `generate` reads the trimmed FamixJava subset fixture of
`model-fm3`. Edit `traits.json` to add or regroup traits.

## 8. Known limits

Taken from the crates' docs and commit messages; nothing here is new
research.

- **Traits are per archetype, not per language**: `class`, `method`... carry
  the same Famix-like mask for Java, TypeScript and Python (a TypeScript method
  has `Exceptions` too). Only the fine kinds are language-specific. The FM3
  class of those default kinds is not set (it would be Java-only); the Moose
  export maps them by kind name. Sessions use traits only to choose layers.
- **Name-based relations** (tree-sitter): receivers and inheritance are
  ignored (`a.save()` resolves only when `save` is unique), overloads are not
  told apart for `overrides`, generics and lambdas are out of scope. Use a SCIP
  index for exactness.
- **Accesses** read/write come from SCIP only when the indexer sets a role,
  else the use stays a `references`.
- **Session**: Pharo is always read whole; growing the layers of a scope
  rebuilds (the structure is recomposed from fragments, not kept); only one
  derived analysis (`interface-calls`); per request fixed cost ~28 ms of query
  compilation, so skipping files gains little on small projects (design §4.1);
  the GraphQL field table is Java/Famix based, unknown fields mean all traits.
- **Fragments**: on vscode a warm rebuild (7.6–10.6 s) is slower than a direct
  parse (3.9 s): the JSON fragments are 219 MB and every blob is hashed;
  composing is a full pass. A binary format is a follow-up.
- **Moose export** is an approximation: the receiver of a call is not kept, so
  only `self` receivers are generated; derived properties, metrics,
  `previous`/`next`, signatures (unless imported), generic arguments are not
  written; `overrides` is derived in Famix and omitted; associations Famix
  refuses are skipped (counted in `ExportReport`); kinds with no FM3 class
  (files, comments, functions, plain variables) are not exported. Class `Exception`
  promotion and `Access.variable` are workarounds learned from a Moose image.
- **Moose import**: real VerveineJ exports can be invalid strict JSON (raw
  control characters); the reader is tolerant.
- **Other languages**: TypeScript/Python/Pharo have few fine kinds;
  FM3 class names for TypeScript and Smalltalk were written from the Famix
  repositories and **not** checked against an export; Pharo trait usage,
  extensions, stubs and metaclasses are missing ([traits.md](traits.md)).
- [famix.md](famix.md) §3 is the analysis made *before* the epic: its "Gap"
  tables describe what was missing then.

## 9. Graph projection and graph analyses

The reference is [graph.md](graph.md). `model-analysis` adds deterministic,
read-only graph analyses over a frozen `Model`: `path`, `explain` (neighborhood),
Louvain-like `communities`, and god nodes taken from the existing
`Degrees::ranked()`. `model-cli` exposes them as
`model graph projection|report|path|explain|communities <model.json>`; the
projection format is `model.graph/1` (stable entity keys as node ids, 1-based
lines, byte-identical output, externals included as nodes).

These analyses run on an already-built model: `model build` is still how
`model.json` is produced, and a session or the MCP server keeps the model in
memory for repeated queries instead of reloading it. `graph projection`, `path`,
`explain` and `communities` print JSON; `graph report` prints Markdown. The
graph layer has no external dependency, generates no visualization, and makes
no compatibility claim with other graph formats.

With the MCP server, the same in-memory analyses are available as the tools
`model_path`, `model_explain`, `model_communities` and `model_god_nodes`, and
`model_export_graph` writes a full `model.graph/1` projection plus the Markdown
report to a directory; see [mcp.md](mcp.md) for the tool list and arguments.
