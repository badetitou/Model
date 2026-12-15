# Refactoring detection — design

Status: decided 2026-12-14 (§11). §2 crate split complete (`model-diff`, `model-refactor-ops`, `model-refactor`). Implemented (uncommitted at the time of
writing): `model-diff`, opt-in fingerprints (tree-sitter, Pharo and Rust SCIP; cost measured, §6.3), `model-refactor` with every tier 1
and tier 2 operator of §3.4, the five language profiles, the `Plugin` hook and
the `model diff` / `model refactorings` commands, application / what-if
(`model apply`, `model_refactor::apply`, `ModelBuilder::from_model_rewritten`) —
§9 PRs 1, 2, 3, 6, 7, 8, 9 and
the profile half of 5 and the differential harness (PR 5; commands in
[refactoring-evaluation.md](refactoring-evaluation.md), metrics still to be
run by the user). Not done: fluid-coding
(PR 4) and Structure (PR 5b) integrations, MCP/FFI exposure of `apply`. MCP, WASM and FFI expose diff and refactorings (§8). Profile reference: [refactoring-profiles.md](refactoring-profiles.md).

Goal: given two models of the same code base (before / after, typically two
commits), produce the **ordered steps of standard refactoring operators**
that explain their difference, plus a **residual** (what no operator
explains), each step with a confidence, its evidence and a
behaviour-preservation flag that may be `unknown`.

Conventions in this document:

- **[verified]** — read in the code or produced by running code on
  synthetic sources in a scratch crate (§13 lists the probes).
- **[assumed]** — a hypothesis not checked; the text says what would check it.
- Operator ids and JSON field names are proposals.

---

## 1. What the models give today

### 1.1 Facts available [verified]

| Fact | Where | Use for detection |
|---|---|---|
| Stable `key` (SCIP grammar), `kind` (archetype + fine kind), `name`, `parent` | `model-core` (`EntityRow`, `SymbolKey`) | identity, containment, renames by descriptor |
| `file`, `range`, `name_range` (0-based line/col, end exclusive) | `EntityRow`, `source.rs` | anchors; ranges shift with every edit above them |
| Open `props` (`annotations`, `decorators`, `modifiers` (Python `async` only), `rust.*`, `pharo.*`, `http.*`, `complexity.branches`) | `value.rs`, queries, frontends | modifier / annotation changes, container identity (Rust impls) |
| Relations `(from, kind, to, provenance)` with every site | `RelationKind`, `Provenance` | caller/callee sets: the strongest move/rename signal when resolved |
| Parameters as entities (`m().(x)`) | Java and Python queries only | signature changes |
| Local variables (`m().y.`) | Java query only | local renames (out of scope, §3.4) |
| Content hash of a body | **nowhere** (no `src.hash`, no fingerprint prop) | — must be added (§6.3) |

`model_factory::incremental::model_changes(old, new)` **[verified]**
(`crates/model-factory/src/incremental.rs:836`) is the only diff in the
workspace besides Moose's `diff`:

- private, used only by `IncrementalBuild::update`;
- entities matched by **exact key**; a rename or a move is `removed + added`;
- `modified` compares `range` and `name_range` too, so inserting one line at
  the top of a file marks every entity below it as modified;
- relations matched on `(from key, kind, to key, provenance)`, so the same
  call asserted by tree-sitter and by SCIP is two relations, and a renamed
  callee moves every caller relation to added/removed.

`model_moose::diff` **[verified]** compares two models of the *same sources*
(an oracle and Model's output) by multisets of names; it is a validation tool,
not a change detector, and identifies entities by ancestor names, which a
rename breaks.

### 1.2 Key shapes per language

Measured on synthetic before/after sources with `extract_sources` (tree-sitter
and the Pharo frontend), and read from the existing SCIP indexes of
Structure's fixtures with `strings` (no indexer run) **[verified]**:

| Language / source | Example key | Path in key | Package/version in key | Ordinal disambiguators |
|---|---|---|---|---|
| Java, tree-sitter | `model java . . a/A#m(+1).` | **no** (declared package); the `File` entity has the path | no | overloads `m(+n).` in declaration order; same-named siblings `a+1.`; comments `A#L6C2:` (line/column) |
| Java, scip-java | `semanticdb maven maven/org.mybatis/jpetstore 6.4.1-SNAPSHOT org/…/A#m().` | no | **yes** for main sources (artifact and version); test sources get `semanticdb maven . .` (observed in jpetstore) | overloads `(+n)` |
| TypeScript, tree-sitter | ``model typescript . . src/a/`s.ts`/S#load().`` | **yes** | no | none observed; no parameters, no locals |
| TypeScript, scip-typescript | ``scip-typescript npm angular-realworld 0.0.0 src/…/`a.service.ts`/A#favorite().`` | **yes** | **yes** (npm package and version) | — |
| Python, tree-sitter | ``model python . . pkg/`m.py`/C#f().(a)`` | **yes** | no | — ; parameters as entities |
| Rust, tree-sitter | ``model rust . . src/`lib.rs`/P+1:clone().`` | **yes** | no | **impl blocks `P:`, `P+1:` in file order** |
| Rust, rust-analyzer SCIP | `rust-analyzer cargo model-core 0.12.0 builder/impl#[ModelBuilder]new().` | **module path**, not file path (crate-root items have none: `impl#[Engine]`) | **yes** (crate name and version; std uses a URL as version) | none: impls are named `impl#[Self][Trait]`; the self type is written verbatim, generics and lifetimes included (``impl#[`EntityRef<'m>`]``) |
| Pharo (Tonel frontend) | `model pharo . . Foo#bar().` | **no** | no — **not even the package** (`pharo.package` prop) | class side `bar(class).` |

Consequences, observed on synthetic sources and, for Rust SCIP, on an index of this repository (§13) **[verified]**:

1. **Path languages turn every file move into a mass rename.** Moving
   `src/a/s.ts` to `src/b/s.ts` removes and adds all six entities of the file;
   the same holds for Python modules and tree-sitter Rust files. A detector
   that does not first explain file/module moves reports N unrelated
   "move class" and "move method" steps.
2. **Ordinal disambiguators make keys *alias*.** Adding `m(long)` before
   `m(int)` and `m(String)` in Java keeps the keys `m().` and `m(+1).` present
   on both sides, but they now denote different methods; the key diff reports
   "`m(+2).` added" while the real addition is `m(long)`. Swapping two Rust
   impl blocks swaps the keys of their methods (`P:a()` ↔ `P+1:a()`).
   **Exact key equality is therefore not identity**: it must be verified.
3. **Line-keyed entities churn on any edit above them** (Java comments
   `L6C2:` → `L7C2:`). They must be excluded from matching (profile, §5).
4. **Package versions in SCIP keys** change every key on a version bump
   (and, with scip-java, moving a class between test and main sources changes
   its package part);
   `SymbolKey::same_descriptors` already ignores scheme and package and must be
   the first normalisation.
5. **Java and Pharo moves within a package are invisible in keys** (Java file
   moved to another directory, same package: only the `File` entity changes;
   Pharo class moved to another package: keys unchanged, only `pharo.package`
   changes). So "move class to another package" in Pharo is a *prop* delta,
   not a key delta.
6. **TypeScript signature changes are invisible**: adding a parameter to a TS
   method changes no entity (no parameter entities, no signature prop).

7. **Rust SCIP keys carry the crate version.** This workspace bumps every
   crate's version at each release, so a release commit changes every key of
   every crate; normalisation by `same_descriptors` is mandatory, not an
   optimisation.
8. **Rust SCIP keys follow modules, not files.** Moving `foo.rs` to
   `foo/mod.rs` changes no key; moving an item to another module does. The
   `File` entities still carry paths, so `move-file` and `move-namespace` are
   separate facts in Rust.
9. **Rust impl keys embed the self type as written.** Renaming a lifetime or a
   type parameter in `impl<'m> EntityRef<'m>` rekeys every method of the
   block. Profile: normalise the generic part of `impl#[…]` before grouping.
10. **rust-analyzer emits duplicate symbols.** On this repository it reported
    37 duplicates: `crate/` for every example, test and binary target of a
    crate, and `main().` shared by several examples (items nested in
    functions are a known cause too). One key then names several entities;
    the matcher treats a key with more than one definition on a side as an
    ambiguous group (§6.1 step 3), never as an identity.

### 1.3 Relation quality by provenance

- `Scip`: resolved references; caller sets are reliable evidence.
- `Frontend` (Pharo): precision-first sends; reliable when present, many
  sends unresolved.
- `TreeSitter`: calls resolved by name, in the enclosing type or when the name
  is unique in the project (README "Known limits") **[verified]**. A rename
  can *change* which methods a call resolves to on its own (a call to `get`
  that was ambiguous becomes unique once the other `get` is renamed). Caller
  sets are weak evidence, and anything that uses them is `approximate`.

fluid-coding runs **tree-sitter only** by default (`ModelIndex` `scip: false`,
`crates/fluid-index/src/model_index.rs:95-101`) **[verified]**. The first
client will therefore mostly see `TreeSitter` relations: the design must be
useful without SCIP and honest about it.

---

## 2. Architecture

### 2.0 Why not wrap RefactoringMiner

RefactoringMiner now detects refactorings in Java, Python, Kotlin, JavaScript,
TypeScript and C/C++ with published precision near 99 % (§13). It is the
right oracle, and for Java it will stay more precise than a model-level
detector, because it matches statements and expressions, which the model does
not store. It is not the right engine for Model's clients:

- it is a JVM tool working on sources and git; Model's clients run in-process
  in Rust, in `wasm32` and through a C ABI, on models that may come from SCIP
  indexes or Tonel files with no AST;
- it covers neither Rust nor Pharo, two of fluid-coding's languages;
- its unit is the AST; ours is the model, so detection reuses the relations
  (callers, inheritance, accesses) that the model already resolved, and its
  results are keyed by `Model::by_key` keys that fluid can use directly.

So: build a model-level detector for tiers 1–2, import RefactoringMiner as an
oracle in tests (and possibly as a hint source, §11), and leave tier 3 to it.

### 2.1 Options

| | (a) one crate `model-diff` | (b) `model-diff` + `model-refactor` | (c) `model-diff` + `model-refactor-ops` + `model-refactor` |
|---|---|---|---|
| Contents | match, delta, operators, detection, application | diff = matching + primitive delta; refactor = catalogue + detection + validation (+ application later) | ops = catalogue, roles, pre/postconditions, application; refactor = detection only |
| Consumers that only need a delta (`IncrementalBuild`, fluid's changed entities, Structure's git impact) | pull the catalogue and detection | pull only `model-diff` | pull only `model-diff` |
| Publishing cost | +1 crate | +2 crates | +3 crates (each one a crates.io name, an entry in `scripts/crates.sh`, a token right) |
| Second consumer of operators without detection | — | none today | what-if application, fluid "preview a refactoring" (not requested) |
| Risk | the catalogue grows inside a crate whose delta API others depend on; semver churn hits `model-factory` | low | the split ops/detection is not stable yet: preconditions and detection share the same fact queries |

### 2.2 Decision (recommended): (b), with a module boundary ready for (c)

Detection must be a **separate crate** from the diff, because the diff is a
low-level primitive (the factory, fluid and Structure need it with no
catalogue), while detection is a moving, heuristic, data-heavy layer whose
precision will be tuned for months. Splitting operators from detection now (c)
buys nothing until a second consumer exists: inside `model-refactor`, the
`ops` module exposes the catalogue and the `Operator` trait without the
detection code, so moving it out later is a file move, not a redesign.

```
model-core
  ^
  ├── model-diff        matching + primitive delta + Facts trait   (core, serde)
  │     ^
  │     └── model-refactor  catalogue (ops), profiles, detection,
  │                          coverage, ordering, validation          (core, diff, serde)
  │
  model-factory  ──► model-diff        (IncrementalBuild uses the public delta)
  model-cli      ──► model-diff, model-refactor   (`model diff`, `model refactorings`)
  model-mcp      ──► via model-cli
  model-wasm     ──► model-diff, model-refactor   (pure, no fs, no git)
  Structure's wasm crate (external) ──► model-diff, model-refactor + the
                    model-treesitter / model-lang-pharo it already links
  model-ffi      ──► model-diff, model-refactor   (optional feature `diff`)
  model-graphql  ──► (none in v1; optional later, §8)
  model-analysis     unchanged; does not depend on either
```

Both new crates: depend on `model-core` + `serde` (+ `serde_json` in
`model-refactor` for profile loading, + `thiserror` for typed errors, already
a workspace dependency); no `anyhow` in their public API (typed `Error` with a
stable `code()`, as `model-factory` does); no `std::fs`, no git, no process,
no tree-sitter: they compile for `wasm32-unknown-unknown` **[assumed: holds
by construction; checked by a CI target build in PR 1]**. Determinism:
`BTreeMap`/sorted `Vec` in every output path; `FastMap` only for internal
lookups whose iteration order never reaches the output.

Language profiles (§5) are **data**, embedded by the crates that own the
language (`model-treesitter`, `model-lang-rust`, `model-lang-pharo`) next to
their `kinds.json`, each exposed as a constant by that crate, and passed to
the engine. They must not be reachable *only* through `model-factory`:
Structure's WebAssembly build links `model-core`, `model-analysis`,
`model-treesitter` and the `model-lang-*` crates directly and has
`model-factory` as a dev-dependency only **[verified:
`../Structure/crates/model/Cargo.toml`]**. `model-refactor` names no
language and no fine kind; a test greps its `src/` the way `model-graphql`
already does.

### 2.3 What changes for existing crates

| Crate | Change |
|---|---|
| `model-core` | v1: **none required** for detection. Later (PR 9, application): an additive `ModelBuilder::from_model_rewritten(model, &Rewrite)` (§6.4) (`SymbolKey::replace_prefix` was dropped, unused). No change to `ModelBuilder`'s get-or-create contract, rows or binary format. |
| `model-factory` | `model_changes` moves to `model_diff::keyed::changes` with the same semantics; `model-factory` re-exports `ModelChanges` and its types, so its API is unchanged. New optional `BuildOptions::fingerprints` (§6.3). Exports `refactor_profiles()` beside `default_model()`. |
| `model-treesitter` | optional fingerprint props (fragment layout version bump); `refactor.json` profile data for Java/TS/Python/Rust-tree-sitter. |
| `model-lang-rust`, `model-lang-pharo` | their `refactor.json`; Pharo computes fingerprints in its own reader. |
| `model-analysis` | none. |
| `model-cli` | `model diff <before> <after>` (`model.diff/1`), `model refactorings <before> <after>` (`model.refactor/1`). |
| `model-mcp` | `model_refactorings` tool (base model path or a second loaded model). |
| `model-wasm` | `refactorings(beforeSources, afterSources)`: builds both models in memory, as it already does for one. |
| `model-ffi` | feature `diff`: `model_refactorings_json(before, after)`; Pharo/Moose side visualises. |
| `model-graphql` | nothing in v1 (one model per server; §8). |

---

### 2.4 Layering rules (decision 1)

- `model-diff` depends on `model-core` only (+ `serde`, `serde_json`,
  `thiserror`). It owns key normalisation rules (`KeyRules`, the `keys`
  section of a profile), because matching needs them.
- `model-refactor` depends on `model-core` and `model-diff` only. Inside it,
  `ops` (operator trait, `Binding`, `Edit`, `Check`, catalogue, aliases,
  `Plugin`) depends on nothing in `detect`/`engine`; a test checks that no
  `use crate::{detect,engine}` appears under `src/ops/`. The split is done:
  `ops` (with `profile`, `props`, `Error`) is the crate `model-refactor-ops`
  (core + diff), re-exported by `model-refactor`; the test now scans its sources.
- Language crates expose their profiles as plain JSON strings (no dependency
  on `model-refactor`); only a crate shipping a plug-in depends on it, behind
  a feature.
- Nothing below `model-factory` depends on `model-factory`; `model-analysis`
  depends on neither new crate.

## 3. Operator model

### 3.1 Principles

- Operators are **language-neutral**: their roles are constrained by
  archetype classes (`type`, `callable`, `variable`, `namespace`, `file`) and
  traits (`WithInheritances`, `WithMembers`), never by fine kind names. A
  profile maps fine kinds to role classes when the archetype is not enough
  (`rust.impl` is archetype `class` but a *member container*, not a type).
- One operator = one **primitive** refactoring. "Move and rename method" is a
  composite of `move-member` + `rename`, reported as one step with both
  operator ids (§4.3), because the literature catalogues name it as one.
- Every operator declares what it **explains** in the primitive delta, so the
  residual is computed, not guessed.
- Stable ids are kebab-case, never renamed; catalogue names are **aliases**.

### 3.2 Trait sketch

```rust
/// Stable identifier: never renamed, never reused.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub struct OperatorId(pub &'static str);            // "rename", "move-member"...

/// Archetype classes a role accepts (bit set over archetype classes + traits).
pub struct RoleSpec {
    pub name: &'static str,     // "source", "target", "old_owner", "new_owner", "extracted"
    pub side: Side,             // Before | After | Both
    pub accepts: RoleClass,     // Type | Callable | Variable | Namespace | File | MemberContainer
    pub many: bool,             // e.g. pull-up from several subclasses
}

pub struct Alias {
    pub catalogue: Catalogue,   // Fowler2 | Fowler1 | Opdyke | RefactoringMiner | RefDiff
    pub name: &'static str,     // exact name as listed by that catalogue
    pub when: Option<RoleClass>,// alias applies only to this role class ("Rename Class" vs "Rename Method")
}

/// What evidence the operator needs, so a profile/provenance can rule it out
/// before detection and the output can say why it was not looked for.
pub struct Needs {
    pub fingerprints: bool,
    pub callers: Option<Provenance>,   // minimal provenance for caller evidence
    pub parameters: bool,
}

pub trait Operator: Sync {
    fn id(&self) -> OperatorId;
    fn tier(&self) -> Tier;
    fn roles(&self) -> &'static [RoleSpec];
    fn aliases(&self) -> &'static [Alias];
    fn needs(&self) -> Needs;

    /// Candidates over the unexplained delta. Pure, deterministic, no side
    /// effect; may read both sides through `Facts`.
    fn detect(&self, cx: &DetectCx<'_>) -> Vec<Candidate>;

    /// Checked on the *intermediate* state (before + the steps already
    /// ordered before this one), through an overlay (§6.2).
    fn precondition(&self, state: &dyn Facts, b: &Binding) -> Check;

    /// Checked on `after`.
    fn postcondition(&self, after: &dyn Facts, b: &Binding) -> Check;

    /// The primitive delta items this binding accounts for.
    fn explains(&self, cx: &DetectCx<'_>, b: &Binding) -> Explained;

    /// Virtual application: the key rewrites and structural edits this step
    /// makes, used by the overlay and by replay. Real application on a model
    /// (what-if) goes through the same edits (§6.4).
    fn edits(&self, b: &Binding) -> Vec<Edit>;

    /// The inverse step, when one exists (rename ↔ rename, extract ↔ inline,
    /// pull-up ↔ push-down).
    fn inverse(&self, b: &Binding) -> Option<(OperatorId, Binding)>;

    /// Behaviour preservation of *this instance*, given the profile and the
    /// evidence (§4.4). Never `True` without resolved reference evidence.
    fn preserves_behaviour(&self, cx: &DetectCx<'_>, b: &Binding) -> Tri;
}

pub enum Check { Held, Failed(Vec<Reason>), Unchecked(&'static str) }
pub enum Tri { True, False, Unknown }

pub struct Binding {                 // roles → entities, by key on their side
    pub roles: Vec<(&'static str, Side, Vec<Key>)>,
}

pub enum Edit {                      // what replay and application understand
    RekeyPrefix { from: KeyPrefix, to: KeyPrefix },   // rename/move of a container
    Reparent { key: Key, new_parent: Key },
    SetName { key: Key, name: String },
    Add { key: Key, facts: EntityFacts },
    Remove { key: Key },
    SetProp { key: Key, prop: String, value: Option<Value> },
    RetargetRelations { from: Key, to: Key },        // references follow a rename
}
```

`Facts` (defined in `model-diff`) is the read-only view both a `Model` and the
narrow serialised input implement (§6.1):

```rust
pub trait Facts {
    fn entity(&self, key: &str) -> Option<EntityFacts<'_>>;
    fn children(&self, key: &str) -> Box<dyn Iterator<Item = &str> + '_>;
    fn outgoing(&self, key: &str, kind: Option<&RelationKind>) -> Box<dyn Iterator<Item = RelFacts<'_>> + '_>;
    fn incoming(&self, key: &str, kind: Option<&RelationKind>) -> Box<dyn Iterator<Item = RelFacts<'_>> + '_>;
    fn coverage(&self) -> Coverage;   // what this view holds: whole model or a neighbourhood
}
```

### 3.3 Literature aliases

Names below were checked against the primary sources of §13
(RefactoringMiner README, RefDiff README and TSE abstract, the online catalogue
at refactoring.com, Opdyke's thesis), on 2026-12-14. Only names are
reproduced. An empty cell means the catalogue has no equivalent. Fowler's
online catalogue lists each card under its 2nd-edition name with its
1st-edition aliases; Opdyke's names are written with spaces, as in the thesis.

| Model id | Role classes | Fowler 2nd ed. (aliases) | Opdyke (1992) | RefactoringMiner | RefDiff 2.0 |
|---|---|---|---|---|---|
| `rename` | type / callable / variable / namespace | Change Function Declaration (aliases incl. Rename Function, Rename Method); Rename Variable; Rename Field | change class name, change member function name, change variable name | Rename Class, Rename Method, Rename Attribute, Rename Package, Rename Parameter, Rename Variable | Rename |
| `move-member` | callable / variable → other owner | Move Function (Move Method), Move Field | — | Move Method, Move Attribute | Move |
| `move-type` | type → namespace / file / outer type | — | move class (composite) | Move Class | Move |
| `move-file` | file / module → namespace | — | — | — (no file-level type in the README list; reported as one Move Class per class) | — |
| `move-namespace` | namespace → namespace | — | — | Move Package (also Split Package, Merge Package) | Move |
| `move-and-rename` (composite) | as above | — | — | Move and Rename Class, Move and Rename Method, Move and Rename Attribute | Move and Rename |
| `change-signature` | callable | Change Function Declaration (aliases Add Parameter, Remove Parameter, Change Signature) | add function argument, delete function argument, reorder function arguments | Add Parameter, Remove Parameter, Reorder Parameter, Change Parameter Type, Change Return Type | Change Signature |
| `pull-up-member` | callable / variable → supertype | Pull Up Method, Pull Up Field | move member variable to superclass | Pull Up Method, Pull Up Attribute | Pull Up Method |
| `push-down-member` | callable / variable → subtype(s) | Push Down Method, Push Down Field | move member variables to subclasses | Push Down Method, Push Down Attribute | Push Down Method |
| `extract-supertype` | type(s) → new type | Extract Superclass (Extract Interface is not a card of the online catalogue) | — | Extract Superclass, Extract Interface | Extract Supertype |
| `collapse-hierarchy` | type ← supertype | Collapse Hierarchy | — | Collapse Hierarchy | — |
| `extract-callable` | callable → new callable | Extract Function (Extract Method) | convert code segment to function (composite) | Extract Method | Extract Method/Function |
| `inline-callable` | callable → callers | Inline Function (Inline Method) | inline function call | Inline Method | Inline Method/Function |
| `extract-and-move-callable` (composite) | callable → new callable in another type | — | — | Extract and Move Method | — |
| `move-and-inline-callable` (composite) | | — | — | Move and Inline Method | — |
| `extract-type` | type → new type with moved members | Extract Class | — | Extract Class, Extract Subclass | — |
| `inline-type` | type → type | Inline Class | — | Merge Class (closest; RM's merge keeps neither name) | — |
| `change-declared-type` | variable / parameter / callable return | — | change type | Change Attribute Type, Change Parameter Type, Change Variable Type, Change Return Type | Convert Type (closest) |
| `change-modifier` | any | — | change access control mode | Change Method / Attribute / Class Access Modifier; Add / Remove Method / Attribute / Class Modifier | — |
| `change-annotation` | any | — | — | Add / Remove / Modify Method, Attribute, Class, Parameter, Variable Annotation | — |
| `change-supertype` | type | — | change superclass | — (supertype changes are not a type of their own) | — |
| `encapsulate-field` | field → accessors | Encapsulate Variable (Encapsulate Field) | abstract access to member variable (composite) | Encapsulate Attribute | — |
| `introduce-parameter-object` | callable | Introduce Parameter Object | — | — (not in RM's list) | — |

Opdyke's thesis is the source of the **precondition** discipline: each of
its twenty-six low-level refactorings comes with enabling conditions and an
argument that it preserves seven program properties, the last of which
(semantically equivalent references) no compiler can check — the reason this
design never claims more than `unknown` without resolved references (§4.4).
Roberts' thesis (1999) is commonly credited with adding **postconditions** so
that a sequence can be checked by matching each step's preconditions against
earlier steps' postconditions; this design uses that idea (§6.2), but the
primary text could not be read for this study (the repository returned an
error), so the attribution is **[assumed, from secondary sources]**.

### 3.4 Catalogue by tier

Tiers here are defined by **the evidence required**, not by popularity:

- **Tier 1 — structural**: decidable from keys, containment, kinds, props and
  relations. No body content needed beyond an optional fingerprint used as a
  tie-breaker.
- **Tier 2 — content**: needs a per-callable body fingerprint (§6.3) to tell
  "the same code moved" from "different code with the same name".
- **Tier 3 — intra-body**: needs statements or expressions, which the model
  does not store. Out of scope (§3.5).

Languages: ✅ detectable with today's facts (+ fingerprints where marked),
◐ detectable with a weaker confidence (cap given), ✗ not detectable.
"TS-only" = tree-sitter without SCIP, which is fluid-coding's default.

| Op | Tier | Facts needed | Min provenance for `likely` | Java | TS | Python | Rust | Pharo |
|---|---|---|---|---|---|---|---|---|
| `move-file` / rename file | 1 | `File` keys, children's relative descriptors equal | none (structure) | ✅ (File only; types unaffected) | ✅ (rekeys every child) | ✅ | ✅ TS-only; SCIP: module move | n/a (no files in keys) |
| `move-namespace` | 1 | namespace prefix rewrite explains descendants | none | ✅ | ✅ (directory) | ✅ | ✅ | ◐ (`pharo.package` prop delta, `low`→`likely` with fingerprints) |
| `rename` type | 1 | same parent, same members (by relative descriptor), fingerprints of members | none; callers raise to `exact` only with Scip/Frontend | ✅ | ✅ | ✅ | ✅ (impl blocks follow via `rust.self_type`) | ✅ |
| `move-type` | 1 | same relative descriptors under another parent | none | ✅ | ✅ | ✅ | ✅ | ◐ (prop delta) |
| `rename` callable | 1 (+2 fingerprint) | same owner, same arity/params, equal fingerprint | fingerprint `likely`; without fingerprint `low` | ✅ | ◐ (no params: `likely` only with fingerprint) | ✅ | ✅ | ✅ (selector arity = colons) |
| `move-member` | 1 (+2) | owner changes, fingerprint equal/similar, callers retarget | Scip/Frontend for callers; else `likely` cap | ✅ | ◐ | ◐ | ✅ SCIP, ◐ TS-only | ✅ |
| `rename` field/property/constant | 1 | same owner, same declared type, accesses retarget | `Accesses` exists only for Java TS-only and SCIP | ✅ | ◐ (fields without accesses) | ◐ | ◐ | ✗ (inst vars are not entities) |
| `rename` parameter | 1 | `(x)` descriptors | — | ✅ | ✗ | ✅ | ✗ | ✗ |
| `change-signature` | 1 | parameter entities, or arity from name (Pharo keywords), or Java overload set | — | ✅ | ✗ (no parameters) | ✅ | ✗ (SCIP links skip params) | ◐ (keyword count; a selector change *is* a rename) |
| `pull-up-member` / `push-down-member` | 1 (+2) | `Inherits`/`Implements` before and after, member moves between related types | none (inheritance is declared) | ✅ | ✅ | ✅ | ◐ (trait default methods) | ✅ |
| `extract-supertype` | 1 (+2) | new type, ≥1 existing type gains `Inherits`/`Implements` to it, members pulled up | none | ✅ | ✅ | ✅ | ◐ (new trait + impls) | ✅ |
| `collapse-hierarchy` | 1 | inverse of extract-supertype | none | ✅ | ✅ | ✅ | ◐ | ✅ |
| `change-modifier` | 1 | props named by the profile | — | ◐ annotations only (**no `modifiers` prop for Java today**) | decorators only | ✅ decorators, `async` | ✗ | ✗ |
| `change-annotation` | 1 | `annotations`/`decorators` props, annotation entities | — | ✅ | ✅ | ✅ | ✗ | ✗ |
| `change-declared-type` | 1 | `DeclaredType` relations | TreeSitter by name: `likely` cap | ✅ | ◐ | ◐ (annotated only) | ◐ | ✗ (untyped) |
| `change-supertype` | 1 | `Inherits`/`Implements` endpoints of a matched type change | none | ✅ | ✅ | ✅ | ◐ | ✅ |
| `extract-callable` | 2 | new callable; source's fingerprint loses tokens, new callable's tokens ⊂ old body; source now calls it | Scip/Frontend for the new call; else `likely` | ✅ | ✅ | ✅ | ✅ | ✅ |
| `inline-callable` | 2 | inverse | same | ✅ | ✅ | ✅ | ✅ | ✅ |
| `extract-and-move-callable`, `move-and-inline-callable` | 2 | composites | same | ✅ | ◐ | ◐ | ◐ | ✅ |
| `extract-type` / `inline-type` | 2 | new type receiving ≥2 members moved from one type, + reference from old to new | none | ✅ | ✅ | ✅ | ◐ | ✅ |
| `encapsulate-field` | 2 | new getter/setter + accesses moved into them | `Accesses` | ✅ | ✗ | ✗ | ✗ | ✗ |
| `introduce-parameter-object` | 2 | new type + params replaced by one of that type | params | ✅ | ✗ | ◐ | ✗ | ✗ |

### 3.5 Out of reach (said explicitly in every output's `limits`)

- **Tier 3, intra-body**: Extract/Inline Variable, Split Variable, Slide
  Statements, Replace Conditional with Polymorphism, Decompose Conditional,
  Replace Loop with Pipeline, Split Loop, Rename local variable (except Java
  locals, which are entities but are keyed by name, so a rename is
  remove+add of a leaf — detectable as `rename` of a variable only with an
  equal declared type and position, `low`).
- Anything whose evidence is a **string or dynamic dispatch** (Python
  `getattr`, Pharo `perform:`, TS index access): `preserves_behaviour` is
  never `true` in those languages for renames of members (profile flag).
- **Generated code, build files, non-code assets** (not in the model).
- Refactorings across **languages** (TS client call to a Java endpoint
  renamed): the `http.*` facts exist, but there is no matching evidence; a
  later operator could use `Derived` HTTP relations.
- Semantic equivalence: no operator claims the bodies are equivalent beyond
  token-level fingerprint equality (§6.3).
- **Parameter order** is read from the ranges of parameter entities, so it is
  found only where parameters are entities (Java, Python): `change-signature`
  with a `parameters_reordered` facet. TypeScript and Rust have none and report
  `change-signature` as not looked for. A profile that keys parameters by
  position is compared by name.
- **Getter or setter** (`encapsulate-field`): the read/write flags of the
  accessor's `accesses` sites (`RelFacts::flags`, from the frontends' `@access.*`
  captures) say which; an accessor whose sites carry none is told by shape
  (parameters: setter), and the evidence says `basis: shape`.
- **Same-length edit of an owner's own body** is kept in the residual only when
  the members with a fingerprint all kept theirs (`src.fpn` compared member by
  member, children matched one to one); the hashes of an owner cannot be split
  into its own part and its members', so an edit of the same length hidden
  among members that also changed is not seen.
- **Scale of pruning by replay**: the steps' replay pruning and per-step
  preconditions cost `steps x (delta items + steps)`; they run up to
  `Options::validation_budget` (default 8 million) and above it the report's
  `limits` give the step and item counts. The verdict depends only on counts.

---

## 4. Contracts

### 4.1 Input: two models, or a matching + a neighbourhood

The engine does **not** require two full `Model`s. Its input is:

```rust
pub struct Input<'a> {
    pub before: &'a dyn Facts,
    pub after: &'a dyn Facts,
    pub matching: Matching,            // from model-diff, or supplied
    pub delta: Delta,                  // primitive delta over the matching
    pub profiles: &'a Profiles,
    pub hints: Vec<Hint>,              // external, optional (git file renames, RefactoringMiner)
    pub options: Options,              // operators enabled, thresholds, limits
}
```

Producers of the matching:

1. **`model-diff`** (default): normalised-key matching with alias checks
   (§6.1). It only produces matches it can justify without heuristics on
   names; everything else is left for the detector.
2. **A client** that already knows the matching (an IDE recording its own
   refactorings, a test generator).
3. **An importer** of RefactoringMiner / RefDiff JSON (test harness first;
   runtime use is a user decision, §11): their steps become `Hint`s with
   `source: "refactoringminer"`, verified by our postconditions, never trusted
   as is.

Two `Facts` implementations:

- `&Model` (full; `coverage = Whole`);
- `Neighbourhood` (owned, `serde`): the entities of the delta, their parents
  up to the root, children, and their 1-hop relations on each side, plus the
  key → file/range anchors. This is what a client sends when it cannot or does
  not want to ship two models (fluid's process plugins, WASM, an MCP client).
  Operators that need more than one hop (pull-up needs supertypes) declare it
  in `Needs`; with a neighbourhood that lacks it the step is not proposed and
  the `limits` list says so (`coverage = Neighbourhood { hops: 1 }`).

`model.diff/1` (output of `model diff`, input of `model refactorings --delta`):

```json
{
  "schema": "model.diff/1",
  "before": { "label": "a1b2c3d", "languages": ["typescript"], "provenance": ["tree_sitter"] },
  "after":  { "label": "e4f5a6b", "languages": ["typescript"], "provenance": ["tree_sitter"] },
  "normalisation": ["package", "ordinal_disambiguators", "ignored_kinds"],
  "matched": { "total": 812, "renamed_key": [ { "before": "…", "after": "…", "basis": "same_descriptors" } ] },
  "aliases_broken": [ { "key": "model java . . a/A#m().", "reason": "parameters differ", "rematched": "model java . . a/A#m(+1)." } ],
  "entities": {
    "added":   { "shown": 3, "total": 3, "items": [ { "key": "…", "kind": "method", "file": "…", "range": [0,0,0,0] } ] },
    "removed": { "shown": 3, "total": 3, "items": [] },
    "changed": { "shown": 2, "total": 2, "items": [ { "before": "…", "after": "…", "facets": ["parent", "props", "fingerprint"] } ] },
    "shifted": { "total": 41 }
  },
  "relations": {
    "added":   { "shown": 5, "total": 5, "items": [ { "from": "…", "kind": "calls", "to": "…", "provenance": "tree_sitter", "sites": 2 } ] },
    "removed": { "shown": 5, "total": 5, "items": [] }
  },
  "neighbourhood": { "...": "optional, the Facts of both sides restricted to the delta" }
}
```

- `shifted` separates "only the range moved" from a real change (the noise
  `model_changes` reports today as `modified`).
- Relations are compared **provenance-merged by default** (`(from, kind, to)`;
  the strongest provenance kept), because the same fact asserted by tree-sitter
  and by SCIP is not a change.

### 4.2 Output: `model.refactor/1`

```json
{
  "schema": "model.refactor/1",
  "before": { "label": "a1b2c3d" }, "after": { "label": "e4f5a6b" },
  "engine": { "version": "0.13.0", "profiles": { "typescript": 1, "rust": 1 } },
  "scope": "whole models, 1 hop, tree-sitter relations (name-matched)",
  "steps": {
    "shown": 2, "total": 2,
    "items": [
      {
        "id": "s1",
        "op": ["move-file"],
        "aliases": {},
        "tier": 1,
        "roles": {
          "source": { "side": "before", "key": "model typescript . . src/a/`s.ts`/", "file": "src/a/s.ts", "range": [0,0,5,0] },
          "target": { "side": "after",  "key": "model typescript . . src/b/`s.ts`/", "file": "src/b/s.ts", "range": [0,0,5,0] }
        },
        "confidence": "exact",
        "approximate": false,
        "score": 1.0,
        "evidence": [
          { "kind": "children_matched", "shown": 5, "total": 5 },
          { "kind": "fingerprints_equal", "shown": 3, "total": 3 }
        ],
        "explains": { "entities": 12, "relations": 4 },
        "depends_on": [],
        "preconditions": "held",
        "postconditions": "held",
        "preserves_behaviour": "unknown",
        "behaviour_reason": "importers not checked: tree-sitter does not resolve TS imports"
      },
      {
        "id": "s2",
        "op": ["rename"],
        "aliases": { "refactoringminer": ["Rename Method"], "fowler2": ["Change Function Declaration"] },
        "roles": { "source": { "side": "before", "key": "model typescript . . src/b/`s.ts`/S#get()." },
                   "target": { "side": "after",  "key": "model typescript . . src/b/`s.ts`/S#fetch()." } },
        "confidence": "likely",
        "approximate": true,
        "evidence": [ { "kind": "fingerprint_similar", "value": 0.94 },
                      { "kind": "callers_retargeted", "shown": 2, "total": 3, "provenance": "tree_sitter" } ],
        "depends_on": ["s1"],
        "preconditions": "held", "postconditions": "held",
        "preserves_behaviour": "unknown"
      }
    ]
  },
  "residual": {
    "entities_added":   { "shown": 1, "total": 1, "items": [ { "key": "…", "kind": "method" } ] },
    "entities_removed": { "shown": 0, "total": 0, "items": [] },
    "entities_changed": { "shown": 0, "total": 0, "items": [] },
    "relations_added":  { "shown": 0, "total": 2, "items": [] },
    "relations_removed":{ "shown": 0, "total": 1, "items": [] }
  },
  "coverage": { "explained": 23, "total": 26 },
  "not_looked_for": [ { "op": "change-signature", "languages": ["typescript"], "reason": "no parameter facts" } ],
  "limits": [ "tier 3 (intra-body) refactorings are never reported" ],
  "spans": { "src/b/s.ts": { "after": [[0,5]] }, "src/a/s.ts": { "before": [[0,5]] } }
}
```

Field rules:

- `confidence ∈ {exact, likely, low}` and `approximate: bool`, with
  `approximate: true ⇒ confidence ≠ exact` — the same vocabulary and rule as
  fluid-coding's ADR-0066 §1 (`crates/fluid-core/src/plugins/result_shapes.rs:161-167`)
  **[verified]**. `approximate` is set when any evidence used
  `TreeSitter`-provenance relations, a similarity < 1, or a neighbourhood that
  lacked a needed hop.
- Every list that can be truncated is `{shown, total, items}`; an empty list
  is a valid answer, and the top-level `scope` says what was searched. The
  engine never writes "no refactoring" — the residual and `not_looked_for` say
  what is left and what was not tried.
- `preserves_behaviour ∈ {true, false, unknown}`; `unknown` is the default.
  There is no "safe" verdict anywhere (§4.4).
- `op` is a list: one id for a primitive step, several for a composite.
- `depends_on` gives the partial order (§6.2); `steps.items` is one
  deterministic linearisation of it.
- `spans` lists, per file and side, the line ranges fully explained by steps
  whose `confidence` is `exact` — what a review UI may fold (§8).
- Keys are valid for `Model::by_key` on their side's model.
- Ordering of every list and map is deterministic (§6.2); identical inputs
  give byte-identical JSON.

### 4.3 Composites

A composite is reported when two primitive candidates bind the same entity
pair and the catalogues name the combination (move-and-rename,
extract-and-move, move-and-inline). It is one step whose `op` lists the
primitives and whose `aliases` gives the composite's catalogue name. It is
preferred over its parts during coverage (§6.2) because it explains the same
items with one step.

### 4.4 Behaviour preservation

| Value | When |
|---|---|
| `true` | operator class preserves behaviour by definition (rename, move, pull-up of an unused-by-subclass member…), **and** every reference of the old entity in `before` is, in `after`, a reference of the new entity from the matched referrer (checked on `Scip` or `Frontend` relations only), **and** the profile does not flag the language as reflective for that role, **and** the bodies' fingerprints are equal modulo the step's renames. |
| `false` | a postcondition shows a lost reference (an old referrer that still references a removed key, or references nothing), or the body fingerprint changed beyond what the step explains (an "extract method" that also changed logic). |
| `unknown` | everything else, including all steps whose evidence is `TreeSitter`-only. |

This is a statement about the *model facts*, not a proof: the output field is
`preserves_behaviour`, and its `behaviour_reason` says which check decided.

---

## 5. Language profiles (data)

One JSON profile per language, in the crate that reads the language
(`model-treesitter/refactor/<language>.json` for Java, TypeScript, Python and
Rust — one Rust profile covers both tree-sitter and rust-analyzer keys —, and
`model-lang-pharo/refactor.json`), embedded with `include_str!` and exposed by
that crate (`model_treesitter::refactor_profiles()`,
`model_lang_pharo::REFACTOR_PROFILE`); `model_factory::refactor_profiles()` is
only a convenience that collects them all. `model-wasm` and Structure collect
the ones of the language crates they link. A client may pass its own.

```json
{
  "language": "java",
  "version": 1,
  "keys": {
    "path_in_key": false,
    "normalise": ["package"],
    "ordinal": ["overload", "sibling"],
    "ignore_kinds": ["comment", "annotation"]
  },
  "roles": {
    "member_container": [],
    "type": ["record", "annotation_type"],
    "parameter": ["parameter"],
    "local": ["local_variable"]
  },
  "signature": { "source": "parameters" },
  "props": {
    "annotations": "annotations",
    "modifiers": null,
    "move_props": []
  },
  "reflective": { "rename-member": false },
  "operators": {
    "extract-supertype": { "alias_by_target_kind": { "interface": "Extract Interface", "class": "Extract Superclass" } }
  }
}
```

Per language, the parts that differ:

| Field | TypeScript | Python | Rust (tree-sitter) | Rust (SCIP) | Pharo |
|---|---|---|---|---|---|
| `keys.path_in_key` | true | true | true | module path (not file) | false |
| `keys.ordinal` | — | — | `["impl"]` | — (normalise generics in `impl#[…]`) | — |
| `roles.member_container` | — | — | `["rust.impl"]` with identity `props: ["rust.self_type", "rust.trait"]` | same | — |
| `signature.source` | `none` | `parameters` | `none` | `none` | `{"arity_from_name": ":"}` |
| `props.move_props` | — | — | — | — | `["pharo.package"]` (a change of this prop is a `move-type`) |
| `reflective` | `{"rename-member": true}` (index access) | true (`getattr`) | false | false | true (`perform:`) |

What stays **code** in `model-refactor` (language-neutral): key grammar
handling (`(+n)` and `+n` ordinals are the SCIP and Model conventions, not
language facts), prefix rewriting, fingerprint comparison, matching, coverage,
ordering, pre/postconditions per operator. What would need **code in a
`model-lang-*` crate** if a profile field cannot express it: a language whose
member identity is not expressible as "kind + props" (none found among the
five), or a language-specific evidence source (e.g. reading rust-analyzer's
`impl` symbol shape, already done by `model-lang-rust`). The engine offers no
plug-in hook for that in v1 (a decision, §11).

---

### 5.1 Plug-ins (decision 7)

Profiles say what a language's keys and kinds mean; a **plug-in** adds
detection the generic operators cannot do (a framework-specific refactoring,
a Pharo `perform:` rename check, evidence read from rust-analyzer's symbols).

```rust
/// In `model-refactor::ops` (so it moves to `model-refactor-ops` with the split).
pub trait Plugin: Send + Sync {
    /// Stable id, reported as the `source` of the steps and evidence it adds.
    fn id(&self) -> &'static str;
    /// Languages it applies to (`model-detect` ids); empty = all.
    fn languages(&self) -> &[&'static str];
    /// Extra operators, detected like the built-in ones (same coverage,
    /// ordering and validation).
    fn operators(&self) -> Vec<Box<dyn Operator>> { Vec::new() }
    /// Extra evidence on candidates of any operator (e.g. a resolved-reference
    /// check); may raise or lower confidence, never above what provenance allows.
    fn review(&self, _cx: &DetectCx<'_>, _candidate: &mut Candidate) {}
}
```

Registered by the caller (`Engine::with_plugin`). Dependency direction: a
`model-lang-*` crate that ships a plug-in depends on `model-refactor` (later
`model-refactor-ops`) behind an optional feature `refactor`; `model-refactor`
never depends on a language crate. `model-factory` and the clients assemble
the plug-ins they link. Every step and evidence item carries the `source`
(`"builtin"` or the plug-in id).

## 6. Algorithms

### 6.1 Matching and delta (`model-diff`)

1. **Exclude** entities of `ignore_kinds` and externals (externals are matched
   by key only and never reported as added/removed unless referenced).
2. **Normalise** keys: compare descriptors only (`same_descriptors`), then
   strip ordinal disambiguators of the kinds the profile lists, giving a
   *group key* (`a/A#m().` for every overload of `m`).
3. **Match groups**: a group present on both sides with one member each is a
   match. With several members (overloads, impl blocks, siblings), assign
   members within the group by, in order: parameter names and count; impl
   identity props; fingerprint; declaration order. The assignment is the
   lexicographically smallest minimal-cost one, so it is deterministic.
   A pair whose exact keys are equal but which the group assignment separates
   is reported in `aliases_broken` (the overload case of §1.2).
4. **Delta** over the matching: per matched pair, the changed *facets*
   (`kind`, `parent` (by matched parent), `props` (keys changed),
   `fingerprint`, `name`); a pair whose only change is its range is `shifted`;
   unmatched entities are `added`/`removed`; relations are mapped through the
   matching (a relation from a matched entity to a matched entity is "the same"
   even if both keys changed) and compared provenance-merged.

Cost: linear in entities plus sorting; on vscode (450k entities) this is two
hash passes and two sorts **[assumed; to be measured in PR 1 with
`examples/`, not on fixtures]**.

### 6.2 Detection, coverage, ordering, validation (`model-refactor`)

**Container-first fixpoint.** File, namespace and type moves/renames rewrite
key prefixes for all descendants. Detecting them first and re-running group
matching *under the rewrite* turns the mass rename of §1.2.1 into one step
plus matched children:

```
rewrite := ∅
repeat (at most depth-of-containment times):
    candidates := container operators over unmatched (removed × added) under rewrite
    accept non-conflicting candidates with confidence ≥ likely (coverage, below)
    rewrite += their RekeyPrefix edits
    re-match unmatched descendants under rewrite (§6.1 step 3)
until no new container step
then: member operators (tier 1), then content operators (tier 2)
```

**Candidate generation** never compares all removed × added pairs: candidates
are blocked by archetype class and by one of (same name, same matched parent,
same fingerprint bucket, same relative descriptor path). Each candidate carries
a score from its evidence (structural equality, fingerprint similarity,
matched-children ratio, retargeted-references ratio, weighted by provenance).

**Coverage** (which candidates to keep): a weighted set-packing over the
primitive delta items:

- each candidate *explains* a set of items and *binds* entities in exclusive
  roles; two candidates conflict when they explain the same item as primary
  or bind the same entity in an exclusive role (an entity cannot be both
  renamed to `X` and moved to `Y` unless one composite says so);
- greedy, in a total order: larger explained weight first, then composite
  before primitives, then higher confidence, then lower tier, then operator id,
  then the lexicographic order of bound keys. Greedy is not optimal for set
  packing; it is deterministic, explainable ("kept because it explains more"),
  and the conflicts it resolves are reported as `evidence: {kind:
  "alternative", op, keys}` on the kept step;
- candidates below `low` are dropped; `low` steps are kept but never fold
  anything.

**Ordering.** Step B depends on step A when one of B's bound keys (on the
before side, after earlier rewrites) is produced by A's edits, or when B's
precondition reads a fact A's postcondition establishes (the
postcondition-based composition attributed to Roberts, §3.3).
`depends_on` is that relation; the emitted order is the
topological order with ties broken by (tier, operator id, keys). Most steps of
a real commit are independent: the output is a **partial order**, and the
linearisation is a convenience, not a claim about the order the developer
followed.

**Validation.**

1. *Preconditions* are evaluated on an **overlay**: `before` + the edits of
   all steps ordered before this one, implemented as a `Facts` wrapper (key
   rewrite map, reparenting map, added/removed sets). No model is rebuilt.
2. *Postconditions* are evaluated on `after`.
3. *Replay*: apply all steps' edits to the overlay of `before`, then run the
   §6.1 delta between the overlay and `after` on structural facets (keys,
   parents, kinds, props, relation endpoints). **The residual is that delta.**
   A step whose removal does not grow the residual explains nothing and is
   dropped; a step whose precondition fails is kept with `preconditions:
   "failed"` and its confidence capped at `low` (the developer may have done
   it in an order we did not guess, or it was not behaviour-preserving).

Replay checks that the script is *consistent* with the two models. It does
not prove behaviour preservation (§4.4), and it never reads sources.

### 6.3 Fingerprints (the missing fact)

Body similarity is the evidence tier 2 needs and tier 1 uses to break ties.
Proposal, computed by the frontends at extraction, **opt-in**
(`BuildOptions::fingerprints`, off by default, so existing models, JSON,
binary and goldens are unchanged):

- for each callable and type, over the leaf tokens of its tree-sitter node
  (Pharo: of the method source), with comments (node kinds containing
  `comment`) and the definition's **own name** (`@name`) excluded, so a
  renamed method with an unchanged body keeps its fingerprints:
  - `src.fp` (`Int`): a 64-bit FNV-1a hash of the token sequence — equal
    means token-identical body;
  - `src.fpn` (`Int`): the same with every identifier leaf (node kinds
    containing `identifier`, a convention shared by the grammars) replaced by
    one placeholder — equal means "identical modulo renamings";
  - `src.sim` (`Int`): a 64-bit SimHash of token 3-grams — Hamming distance
    gives a similarity for extract/inline/move-with-edit;
  - `src.tokens` (`Int`): token count, for containment ratios (extract).
- names as constants in `model-core` next to `BRANCHES_PROP`
  (`FINGERPRINT_PROP`…): they are frontend facts, like branch counts;
- tree-sitter fragments carry them, so the fragment cache keeps them; the
  fragment layout version is bumped;
- rust-analyzer SCIP models: tree-sitter does not read `.rs` when an index is
  loaded, so `model_lang_rust::fingerprint` (called by `model-factory` after
  `enrich` when `BuildOptions::fingerprints` is on) lexes each document with a
  small Rust lexer (`lex.rs`, no dependency; comments dropped, non-keyword
  identifiers marked as identifiers) and fingerprints, through
  `model_core::fingerprint`, the tokens inside each definition's enclosing
  range, the definition's own name excluded, for types and callables; an
  `impl` block (no definition of its own) takes the span of its methods.
  Equal bodies give equal `src.fp`, renamed ones equal `src.fpn`
  (unit-tested on snippets and on a synthetic index).

Cost **[measured]**, `cargo run --release -p model-core --example memory`
(synthetic model: 220 200 entities, 5 M call sites; every type and callable
carries the four props): 968.5 B/entity without, 1 006.6 B/entity with, that
is **+38.1 B per fingerprinted entity, +3.9 % of the model heap**
(213.3 MB to 221.6 MB). Under the ~5 % threshold, so the props layout stays;
a fixed column is not needed. Real code has fewer callables per call site than
this synthetic model (25 sites per method), so the relative cost there is
higher than 3.9 % only if methods are far more numerous than sites; re-measure
on a real model before changing the layout.

**Token budget of extract / inline callable (`src.tokens`).** Let `S` be the
caller, `N` the new callable, `M` the tokens that moved, `C` the call site and
`D` the declaration. Then `tokens(N) = D + M` and
`tokens(S after) = tokens(S before) - M + C`, so
`tokens(N) - (tokens(S before) - tokens(S after)) = C + D`. The detection
accepts a candidate when this gap lies between a small constant (a call and a
declaration cost at least a few tokens) and a bound that grows with the
parameters of `N` (base cost plus a cost per parameter, from the profile's
signature fact; a fixed room when the language has no signature fact). The
shrink of the caller may be negative: replacing `s += i * 2;` by
`s += this.weight(i);` makes the caller grow while `N` is still an extraction.
Inline is the same budget read backwards. Constants: `ops/tier2.rs`.

**Files that only receive or lose moved code.** An added (removed) file
whose every added (removed) content, entities and entities that moved into it,
is explained by accepted steps is covered by the step that explains most of
that content, as an `added_file` / `removed_file` evidence item and an extra
edit; the file is no residual of its own. A file with one unexplained entity
stays in the residual.

### 6.4 What has to be added to the core, and what does not

- **Detection needs nothing in the core**: matching, overlay and replay work on
  `Facts` views.
- **Real application** (what-if: "apply this rename to the model and show the
  impact") needs to remove entities and rewrite keys of a frozen model.
  `ModelBuilder` has no removal and its ids are dense and referenced by
  relations **[verified: `builder.rs` has `rekey` but no remove]**. Adding
  `remove` to the builder would break "ids passed to setters come from this
  builder" for everyone. Instead, an additive constructor:

  ```rust
  pub struct Rewrite<'a> {
      pub drop: &'a dyn Fn(EntityRef<'_>) -> bool,          // removed entities (and their relations)
      pub key: &'a dyn Fn(EntityRef<'_>) -> Option<String>,  // new key, None = unchanged
      pub parent: &'a dyn Fn(EntityRef<'_>) -> Option<Option<String>>, // reparent by key
  }
  impl ModelBuilder {
      /// Copies `model` like `from_model`, without dropped entities, with keys
      /// and parents rewritten; ids are compacted. Fails on a key collision or
      /// a parent that was dropped.
      pub fn from_model_rewritten(model: &Model, rw: &Rewrite<'_>) -> Result<ModelBuilder, RewriteError>;
  }
  ```

  `SymbolKey::replace_prefix` was dropped (no caller: rewrites are string
  prefixes on keys, see `rewrite_with`). `from_model` now also keeps site
  flags and the default kinds' traits.
  **Done (PR 9).** Differences from the sketch: `Rewrite` has a fourth,
  optional field (`drop_relation`, built with `Rewrite::new(..).with_drop_relation`)
  for relation removals; `ModelBuilder::set_name` renames an entity without
  rekeying it; the archetypes' traits and concepts are carried over, so an
  identity rewrite is keyed-diff-empty. `model_refactor::apply(model, steps)`
  / `apply_edits(model, edits)` (`engine/apply.rs`, outside `ops/`) replay the
  edits of steps: prefix rewrites become `key`, `Remove` drops the entity (its
  children go to the entity now holding its rewritten key, else with it),
  `Reparent` becomes `parent` (a container that does not exist yet is created
  as a namespace from the key's descriptors), additions, renames, props, file
  moves and relation edits are patched on the copy, and containers the edits
  emptied (the directory a file left) are dropped. Not supported:
  `RetargetRelations` (no operator emits it; an error) and `SetFileOf` to no
  file. Steps carry their `edits` (`Step::edits`; `model.refactor/1` gained an
  additive `edits` field per step, so `model apply` can replay a saved
  document). `model_refactor::{StepEdits, select, apply_selected}`
  (`select.rs`) choose steps from a report or a `model.refactor/1` document by
  id (unknown ids, dependencies left out, a document cut by a limit and a
  step without `edits` are errors) and return the model, the ids applied and
  the touched keys. Exposure: the CLI's `model apply`, the MCP tool
  `model_apply` (`base`, `refactor` report or `after` model, `steps`,
  `impact`, `replace_loaded`; the loaded model is replaced only with the
  flag) through `model_cli::api::{apply, apply_summary}`, and the FFI
  `model_apply_json(before, refactor_json, steps_json)` (feature `diff`),
  which returns a new handle (summary in `model_build_report`) freed with
  `model_free`.

---

## 7. Test strategy

### 7.1 Synthetic round-trips (every operator, every PR)

1. **Model-level**: build a small `Model` with the builder, apply an
   operator's `edits` through `from_model_rewritten` (or, before PR 9, a test
   helper that rebuilds from the edited fact list), run diff + detect, assert
   the step (id, roles), an empty residual, and the inverse.
2. **Source-level** per language: before/after source pairs in memory through
   `extract_sources` (tree-sitter, Pharo `extract_sources`), as done for §1.2.
   These catch key churn the model-level tests cannot (overload aliasing,
   impl ordinals, comment keys). Dev-dependency of `model-refactor` on
   `model-treesitter` and `model-lang-pharo` (dev edges do not reach users).
3. **Composition**: random sequences of 1–5 operators on a seed model
   (deterministic PRNG in the test, no new dependency), checking that the
   detected set equals the applied set modulo commuting order and composites.
4. **Determinism**: the same input with entities inserted in shuffled order
   gives byte-identical `model.refactor/1`.
5. **No false positives on noise**: reformatting, reordering members, adding a
   comment, bumping a package version produce zero steps and only `shifted`.

### 7.2 Differential (Java reference, then Python and TypeScript)

RefactoringMiner is the reference. Its current accuracy page reports
precision/recall of 0.999/0.984 and 0.993/0.986 on its two Java benchmarks,
1.000/0.999 on Python and 0.989/1.000 on JavaScript; its README lists
TypeScript as supported with the benchmark still to be created (§13). So it is
a strong oracle for Java and Python, a usable but unvalidated one for
TypeScript, and none for Rust and Pharo. RefDiff 2.0 (Java, JavaScript, C;
Go through a third-party plugin) is a second opinion for Java only: it has not
moved since 2021 and reports lower recall (80 % on Java).

Harness, outside the workspace's normal tests:

- the **user** runs RefactoringMiner on commit ranges and builds the two Model
  models per commit (project rule: no indexer or build on fixtures by the
  agent);
- (implemented: `tests/common/rm.rs`, `examples/rm_compare.rs`, commands in
  [refactoring-evaluation.md](refactoring-evaluation.md)) a test-only importer in `model-refactor` reads RefactoringMiner's JSON
  (`commits[].refactorings[]` with `type`, `description`,
  `leftSideLocations`/`rightSideLocations`, each with `filePath`,
  `startLine`..`endColumn`, `codeElementType`, `codeElement`) **[verified
  field names, §13]**, maps `type` to our ids through the alias table, and
  pairs steps by file + line overlap of the role entities' ranges;
- disagreements are sampled and labelled by hand: RM is a strong oracle, not
  ground truth.

Fixtures **do** have full history **[verified]** (`../Structure/fixtures`:
jpetstore-6 2 364 commits, spring-boot-realworld 114, angular-realworld 265,
vscode 170 658; none shallow), but they are **poor in refactorings**
**[verified]**: only 43 jpetstore commits touch `src/main/java` and 1 of them
renames a file; angular-realworld and spring-boot-realworld have 4 commits each
with file renames under `src`. They are good for the noise suite (no step
expected on most commits) and for runtime, not for recall. Proposed sets:

| Set | Language | Commits | Oracle | Purpose |
|---|---|---|---|---|
| RefactoringMiner's Java oracle (its published commit list) | Java | a sample of 100 commits **[size to agree]** | RM oracle (hand-validated by its authors) | precision **and** recall |
| jpetstore-6 (43 commits on `src/main/java`), spring-boot-realworld (114) | Java | 157 | RefactoringMiner run by the user | precision, noise, runtime |
| angular-realworld (265) | TypeScript | 265 | RefactoringMiner (TS, unvalidated) + hand labels on disagreements | precision, noise |
| vscode, 200 commits selected with `git log -M --diff-filter=R` | TypeScript | 200 | RefactoringMiner + hand labels | recall of move-file / rename at scale, runtime |
| a Python project with RM's Python oracle | Python | 50 | RM oracle | precision and recall |
| Model and fluid-coding repositories | Rust (+ TS) | 100 | hand labels | tier 1 on Rust, fluid's real use |
| a Tonel project with history (e.g. Model-Moose-Importer) | Pharo | 30 | hand labels | tier 1 on Pharo |

### 7.3 Metrics

Per operator id and language: precision, recall, F1 against the oracle;
coverage (`explained / total` delta items) and residual size per commit;
fraction of `exact` steps that are wrong (must be 0 on the labelled sets:
this is what a review fold relies on); runtime and peak memory per commit.
Reported by a `model-refactor` example writing a CSV, never asserted in CI
except the synthetic suites.

---

## 8. Exposure to clients

| Client | Surface | Notes |
|---|---|---|
| CLI | `model diff <before> <after> [--json]` → `model.diff/1`; `model refactorings <before> <after>` or `--delta <file>` → `model.refactor/1` | inputs are saved models (binary or JSON); stateless as today |
| MCP (**done**) | `model_diff` / `model_refactorings { base: <path>, op, min_confidence, limit }` against the loaded model | the server keeps one model; the base is a second saved model |
| GraphQL | none in v1. Later: `Query.runAnalysis("refactorings", {base})` when the server was started with `--base` | the schema is per model; a second model is server state |
| WASM (**done**) | `refactorings(before: Sources, after: Sources, options)` and `diff` (files as JSON `[[path, text]]`) | builds both models in memory (it already builds one); fits Structure's browser extension, which sees PR file contents |
| FFI (**done**) | feature `diff`: `model_diff_json(before, after)`, `model_refactorings_json(before, after, options_json)` over two handles → owned string, freed with `model_string_free` | Moose/Pharo visualises; one new owned-string pair (`CString::into_raw` / `from_raw`), each unsafe block with `// SAFETY:` |
| fluid-coding | in-process Rust API | §8.1 |
| Structure (desktop and browser extension) | in-process Rust API, compiled to `wasm32` for the extension | §8.2 |

### 8.1 fluid-coding

Prior work supports the target: RAID (Brito & Valente, ICPC 2021) annotates
GitHub diffs with RefDiff's results and reports, in a field study with eight
developers, median review size for moves going from 14.5 to 2 lines;
RefactoringMiner ships a "Refactoring Aware Commit Review" browser extension
(§13). Both show folds and chips on the diff, which is the shape ADR-0066
already defines.

What fluid does today **[verified via its code]**: one `Model` per checkout
through `IncrementalBuild`; the base side is a unified diff, not a model
(`structure_impact.rs:26-31`); changed entities are those whose range contains
an added line; review marks are per file (path + sha256), `git diff
--no-renames` (`review_state.rs:157-159`); ADR-0066 already defines `fold`
annotations with `foldReason: rename|move|deletion|format` and a
`Confidence` enum, but **no producer exists**.

Proposal for the other side (fluid ADRs, not this repository):

1. **Base model without a checkout** (implemented):
   `IncrementalBuild::model_with_overrides(&[(path, Option<bytes>)], progress)`
   composes the base model from the head's retained fragments and enricher
   facts with the changed files swapped for their base content
   (`git show base:path`; `None` = absent in the base). Only those files are
   parsed, with the build's options; the build's own state is untouched. SCIP
   documents of overridden files are dropped as stale (tree-sitter facts take
   over, reported in `OverrideReport::scip_dropped`); other documents are kept
   and no indexer runs. Pharo overrides are not applied (`unsupported`).
2. **New ADR "refactoring-aware review"** (after ADR-0066): a built-in
   annotation producer `refactorings` that emits
   - `fold` with `foldReason: rename|move` only for hunks entirely inside
     `spans` of `exact` steps (ADR-0066 says a non-exact fold is drawn open:
     we do not even emit it);
   - `chip` "Moved from `src/a/s.ts`" / "Renamed from `get`" with
     `confidence` and `approximate` copied from the step;
   - counts as "N of M" from `shown/total`.
3. **ADR-0065**: review marks keyed by path lose progress on a moved file; a
   `move-file` step with `exact` confidence lets the server carry a mark from
   the old path to the new one when the content hash is equal. Amend the
   orphan rule to say so.
4. **Versioning**: fluid uses an integer `version` field (ADR-0065), Model uses
   `schema: "model.graph/1"` **[verified: `model-cli/src/graph.rs:21`]**.
   Recommend Model keeps its convention and fluid's adapter maps it (§11).
5. **Wording**: `preserves_behaviour: unknown` must render as nothing, never
   as "safe"; `true` renders as "references updated (resolved)", never as
   "safe refactoring".

---

### 8.2 Structure

Structure is the closest analogue of RefactoringMiner's "Refactoring Aware
Commit Review" extension: its browser extension adds a **Structure** tab to
GitHub pull requests (Chrome and Firefox), computed entirely in the browser.

What it does today **[verified in `../Structure`]**:

- the extension makes three GitHub API calls per pull request: the PR
  (base/head shas), the PR diff (`application/vnd.github.diff`), and the
  **head** tarball (`app/ui/src/extension/pipeline.ts:38-57`); no base sources
  are fetched;
- `structure-wasm::analyze_pr(files, diff, project, base, head)` builds one
  model per language from the head sources with `model_treesitter::extract_sources`
  / `model_lang_pharo::extract_sources` (through `structure-model`), tree-sitter
  only, no SCIP (`crates/wasm/src/lib.rs:168`, `crates/model/src/build.rs`);
- changed symbols come from the diff's changed lines; impact is propagated in
  the `layer × domain` matrix; the extension renders a tab, it does not
  annotate GitHub's "Files changed" view;
- languages: Java, TypeScript, Pharo; Structure pins Model `0.11.0` and does
  not use `model-wasm`.

What refactoring detection adds, in Structure's own vocabulary:

1. **Less false impact.** A renamed method changes a line in every caller, so
   today every caller is "changed" and its cell is red. Lines inside `spans`
   of `exact` steps (§4.2) can be marked *changed by a refactoring* and
   excluded from the changed seeds (or shown in another colour), which is the
   matrix counterpart of fluid's folds. RAID measured the same effect on
   review size (§8.1).
2. **Architectural moves made visible.** A `move-type`, `move-member` or
   `move-namespace` whose source and target fall in different cells is a
   change of the architecture, not of the code: Structure can draw it as an
   arrow between cells ("`AccountService` moved from `business/account` to
   `business/order`"). This is the projection of steps through Structure's
   classification, i.e. the existing `quotient` idea applied to steps; no
   other refactoring tool shows it.
3. **A refactorings list** in the tab, with the `confidence`, `approximate`
   and "N of M" rules of §4.2, and the residual as "changes not explained".

Base model in the browser, without more API calls:

- **modified files**: reverse-apply the PR diff to the head content (the diff
  is already fetched); **deleted files**: their whole content is in the diff;
  **renamed files**: GitHub's diff carries `rename from` / `rename to`, which
  is also a `move-file` hint (§4.1). Added files do not exist on the base
  side;
- the base model is then the head's `FragmentSet` (which is `Clone`
  **[verified: `model-treesitter/src/lib.rs:213`]**) with the changed files'
  fragments replaced: only changed files are parsed twice;
- fallback when the diff is incomplete (GitHub limits the size of diffs it
  serves **[assumed: exact limits not checked]**) or a patch does not apply:
  fetch the **base tarball** (one more API call, against the 60/h anonymous
  limit) and say so in `scope`.

This needs Structure to keep the `FragmentSet` instead of calling
`extract_sources` (a `structure-model` change), and the reverse-patch helper
lives in Structure (it is about GitHub diffs, not about models). Model's
side is unchanged: `model-diff` and `model-refactor` are pure and already
target `wasm32`.

Limits specific to the extension: tree-sitter only, so no call edges in Java
and TypeScript there (README "Limitations"); every step that would use
callers is `approximate`, `move-member` and `rename` of callables rely on
fingerprints. Structure must therefore request fingerprints when it builds
both models (PR 2 makes them an extraction option).

## 9. Phasing (minimal PRs)

Each PR passes `cargo fmt --check`, clippy `-D warnings`, `cargo test
--workspace`, updates `docs/dependencies.md`, `scripts/crates.sh` (publish
order) and `CLAUDE.md`'s map.

| PR | Content | Done when |
|---|---|---|
| 1 | **`model-diff`**: `Facts` (for `&Model`), matching with normalisation and alias detection, delta with `shifted`, `model.diff/1`; `model-factory` uses it instead of the private `model_changes` (same `IncrementalBuild` results except `shifted`); `model diff` CLI | synthetic tests incl. the six §1.2 cases; `wasm32` check build; no change to `IncrementalBuild` tests except the documented range-only case |
| 2 | **Fingerprints** (opt-in) in `model-treesitter` (all four grammars) and `model-lang-pharo`; constants in `model-core`; fragment layout bump; `examples/memory` re-run | equal bodies → equal `src.fp`; renamed-only bodies → equal `src.fpn`; memory delta reported in the PR |
| 3 | **`model-refactor` tier 1, TS + Rust first**: catalogue/alias table, profiles for TS and Rust (tree-sitter + SCIP), container-first fixpoint, `move-file`, `move-namespace`, `rename` (type, callable), `move-type`, `move-member`, coverage, ordering, overlay validation, residual by replay, `model.refactor/1`, `model refactorings` CLI | source-level round-trips for TS and Rust; determinism test; zero steps on the noise suite; the grep test (no language/kind names in `src/`) |
| 4 | **fluid-coding integration** (other repository): base model from fragments, `refactorings` producer, folds for `exact` spans, ADR | a PR with a file move + rename shows one fold and one chip; marks follow a moved file |
| 5 | **Java, Python and Pharo profiles + differential harness**: RM importer (test-only), alias mapping, precision/recall example | metrics on the RM Java oracle sample published in `docs/`; TS (angular-realworld) and Python sets reported; `exact` wrong = 0 on the labelled samples |
| 5b | **Structure integration** (other repository): bump Model, keep the head `FragmentSet`, base model by reverse patch (base tarball as fallback), refactorings list in the tab, refactoring-only lines excluded from changed seeds, cross-cell moves drawn on the matrix | on a PR with one renamed method, its callers' cells are no longer red; a PR moving a class between domains shows one arrow; API calls per PR stay at three when the diff applies |
| 6 | **Tier 1 hierarchy**: `pull-up-member`, `push-down-member`, `extract-supertype`, `collapse-hierarchy`, `change-annotation`, `change-modifier`, `change-declared-type` | round-trips in all five languages where ✅ in §3.4 |
| 7 | **`change-signature`** (Java/Python parameters, Pharo keyword arity, Java overload sets) | round-trips; RM agreement on parameter refactorings |
| 8 | **Tier 2**: `extract-callable`, `inline-callable`, composites, `extract-type`/`inline-type`, `encapsulate-field`, `introduce-parameter-object` | round-trips; differential metrics per operator |
| 9 | **Application / what-if**: `ModelBuilder::from_model_rewritten`, `model apply` CLI (**done**); MCP and FFI exposure (open) | builder tests incl. collisions and dropped parents; `rows_stay_compact` unchanged |

---

## 10. Risks

1. **A wrong `exact` fold hides a real change from a reviewer.** Worst
   outcome. Mitigation: `exact` requires token-identical bodies modulo the
   step's renames (`src.fpn`) *and* complete structural explanation of the
   spans; folds only from `exact`; a regression suite of adversarial commits
   (rename plus one changed line).
2. **Key aliasing** (overload ordinals, Rust impl ordinals) silently pairs
   different entities if group assignment is wrong. Mitigation: never trust key
   equality inside an ordinal group; `aliases_broken` reported.
3. **TreeSitter relations change under renames** (name resolution depends on
   uniqueness): caller evidence can be an artefact. Mitigation: provenance
   caps confidence; `approximate: true`.
4. **Scale** on vscode-sized models: candidate blocking keeps generation
   near-linear; a hard cap on candidates per block with `limits` saying so.
5. **Fingerprint storage cost** in props (§6.3): measured, +3.9 % on the synthetic model.
6. **Profile drift**: a query change (new fine kind) without a profile update
   makes new kinds unclassified. Mitigation: a test that every fine kind in
   `kinds.json` is mentioned in its language's profile or explicitly default.
7. **Alias table maintenance** and the literature's names changing (RM adds
   types often). The table is data with the catalogue's version noted.
8. **Base sources in the browser** (Structure): reconstructing them by reverse patch depends on GitHub serving a complete diff; the fallback costs an API call against a 60/h anonymous limit.
9. **fluid builds no base model today**: the integration depends on PR 4's
   fragment-based base; if that is rejected, fluid must build two models and
   pay the cost.

---

## 11. Decisions (taken 2026-12-14)

| # | Decision |
|---|---|
| 1 | **(c), done.** `model-diff` + `model-refactor-ops` (operator trait, catalogue, aliases, plugin trait, profiles) + `model-refactor` (engine); ops never imports detection code. The current layering is kept: no dependency cycle, no edge that would make the split impossible (§2.4). |
| 2 | **Fingerprints are opt-in props** computed by the frontends (§6.3). |
| 3 | **Model's convention**: `schema: "model.diff/1"`, `schema: "model.refactor/1"`. fluid-coding adapts on its side. |
| 4 | **JSON profiles**, with a developer reference in this repository ([refactoring-profiles.md](refactoring-profiles.md)). The user documentation is written elsewhere. |
| 5 | **fluid's base model is composed from fragments.** |
| 6 | **RefactoringMiner is a test oracle only.** |
| 7 | **Plug-ins** are the way to add more detailed, language-specific detection (§5.1). |
| 8 | **Structure's integration is Structure's work**; Model makes the data available (roles with file and range on both sides, `spans`, evidence). |
| 9 | Application / what-if: done in PR 9 (§6.4); detection needs no core change. |
| 10 | Scope of the first implementation: **tiers 1 and 2** (§3.4), CLI exposure. |

---|---|---|
| 1 | Crate split: (a) one, (b) diff + refactor, (c) three | **(b)**, with an `ops` module ready to move out |
| 2 | Fingerprints: opt-in props computed by frontends, or computed by the client from sources | **opt-in props**, measured; column storage only if props cost > ~5 % |
| 3 | Output versioning: `schema: "model.refactor/1"` (Model's convention) or fluid's integer `version` | **Model's convention**; fluid's adapter maps it |
| 4 | Profiles: JSON next to `kinds.json` passed to the engine, or carried in the model's metamodel (`KindInfo`) | **outside the model** in v1 (no binary-format change); revisit if standalone `model.bin` files need to be self-describing |
| 5 | fluid base model: composed from fragments (needs a factory entry point) or a full second build | **fragments** |
| 6 | RefactoringMiner: test oracle only, or also a runtime hint source | **test-only** until our Java precision is known |
| 7 | Plug-in hook for language-specific detection code in `model-lang-*` | **none in v1**; profiles covered all five languages in this study |
| 8 | Application (what-if) in scope | **PR 9, done**; detection needs no core change |
| 9 | Structure: show refactorings in its own tab first, or also annotate GitHub's "Files changed" view like RefactoringMiner's extension | **tab first** (lists, de-noised impact, cross-cell moves); annotating GitHub's DOM is fragile and fluid already covers the per-hunk view |

---

## 12. Probes run for this document

- Scratch crate (outside the repository) calling `model_treesitter::extract_sources`
  and `model_lang_pharo::extract_sources` on synthetic before/after sources:
  Java overload insertion, Java file move within a package, Java comment line
  shift, TS file move, TS parameter addition, Python parameter removal and
  module move, Rust impl-block swap and file move, Pharo package move. Results
  quoted in §1.2.
- `strings` over the existing `index.scip` of jpetstore-6 and
  angular-realworld to read SCIP key shapes (no indexer run, no model built).
- `git rev-list --count HEAD` in each fixture to check history.
- Reading of fluid-coding (ADR-0065, ADR-0066, `structure_impact.rs`,
  `review_state.rs`, `finding_anchor.rs`, `model_index.rs`, `result_shapes.rs`).

- `strings` over a rust-analyzer index of this repository, generated by the
  user on 2026-12-14 (`rust-analyzer scip . --output index.scip`, 11 s,
  9 408 distinct `model-*` symbols, 37 duplicate-symbol warnings): Rust SCIP
  key shapes quoted in §1.2.

## 13. Sources

Checked on 2026-12-14; only names and figures are reproduced.

- RefactoringMiner — README (type list, languages): https://github.com/tsantalis/RefactoringMiner ;
  JSON output: https://github.com/tsantalis/RefactoringMiner/blob/master/documentation/how-to.md ;
  accuracy: https://github.com/tsantalis/RefactoringMiner/blob/master/documentation/accuracy.md ;
  Tsantalis, Ketkar, Dig, "RefactoringMiner 2.0", IEEE TSE 48(3), 2022,
  doi:10.1109/TSE.2020.3007722 (99.6 % precision, 94 % recall in the abstract);
  RefactoringMiner 3.0 / AST diff: Alikhanifard & Tsantalis, TOSEM 34(2), 2025.
- RefDiff 2.0 — https://github.com/aserg-ufmg/RefDiff ; Silva, da Silva,
  Valente et al., IEEE TSE, doi:10.1109/TSE.2020.2968072 (Code Structure Tree;
  96 % precision / 80 % recall on Java). RefDiff 1.0 (TF-IDF over tokens):
  https://arxiv.org/abs/1704.01544. Go plugin:
  https://github.com/rodrigo-brito/refdiff-go-plugin.
- Fowler, online catalogue (2nd-edition names and 1st-edition aliases):
  https://refactoring.com/catalog/
- Opdyke, "Refactoring Object-Oriented Frameworks", PhD thesis, UIUC, 1992:
  https://www.laputan.org/pub/papers/Opdyke-Thesis.pdf (chapter 5,
  twenty-six low-level refactorings; §4.1, seven properties).
- Roberts, "Practical Analysis for Refactoring", PhD thesis, UIUC, 1999:
  https://hdl.handle.net/2142/81948 (not readable during this study; see §3.3).
- Other detectors: PyRef (Python, SCAM 2021) https://github.com/PyRef/PyRef ;
  Python fork of RefactoringMiner https://github.com/maldil/RefactoringMiner ;
  kotlinRMiner (archived) https://github.com/JetBrains-Research/kotlinRMiner ;
  RefactorInsight (IntelliJ) https://github.com/JetBrains-Research/RefactorInsight .
- Refactoring-aware review: RAID, Brito & Valente, ICPC 2021,
  https://arxiv.org/abs/2103.11453 ,
  https://github.com/rodrigo-brito/refactoring-aware-diff ; RefactoringMiner
  "Refactoring Aware Commit Review" Chrome extension (linked from its README);
  RefactoringMiner GitHub Action https://github.com/Pogut/RefactoringMiner-action .
