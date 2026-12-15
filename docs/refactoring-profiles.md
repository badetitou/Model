# Refactoring profiles

Developer reference for the language profiles of `model-refactor` and for
writing a plug-in. The design is in [refactoring-detection.md](refactoring-detection.md)
(§5 profiles, §5.1 plug-ins); this page documents what is implemented, field
by field. To run the detection from the command line, see
[cli.md](cli.md#refactorings).

## Purpose

`model-refactor` and `model-refactor-ops` name no language and no fine kind (a test greps their `src/`).
Everything it needs to know about a language is a **profile**: a JSON document
that says how keys are normalised before two models are matched, which fine
kinds play which role beyond what their archetype says, where a callable's
signature comes from, which props carry annotations and modifiers, how body
fingerprints are counted, and for which operators the language is reflective.
A profile is chosen by the `language` id of the entities (the ids of
`model-detect`: `java`, `typescript`, `python`, `rust`, `pharo`). An entity
whose language has no profile gets the empty one: default key rules, no role
beyond the archetype, no signature fact, no annotation or modifier prop.

## Where profiles live and how they are loaded

A profile is data owned by the crate that owns the language, next to its
`kinds.json`, embedded with `include_str!` and exposed as a plain string, so
that no language crate depends on `model-refactor`:

| Where | What |
|---|---|
| `crates/model-treesitter/refactor/{java,typescript,python,rust}.json` | one file per grammar |
| `model_treesitter::refactor_profiles()` | `&'static [(&str /* language id */, &str /* JSON */)]`, only for the grammars compiled in (features `java`, `typescript`, `python`, `rust`) |
| `crates/model-lang-pharo/refactor.json` | the Pharo profile |
| `model_lang_pharo::REFACTOR_PROFILE` | `&str` |
| `model_factory::refactor_profiles()` | `Vec<(&'static str, &'static str)>`: all of the above. A convenience only: a client linking fewer languages (a WebAssembly build, Structure) collects the ones of the crates it links |

The files are part of the published packages (neither crate restricts its
package with `include` or `exclude`).

A client parses them with `Profiles::from_json_strs`, which takes one JSON
string per profile (a later profile of the same language replaces an earlier
one), and gives them to the engine:

```rust
use model_refactor::{Engine, Profiles};

let mut sources: Vec<&str> = model_treesitter::refactor_profiles()
    .iter()
    .map(|(_, json)| *json)
    .collect();
sources.push(model_lang_pharo::REFACTOR_PROFILE);
let profiles = Profiles::from_json_strs(&sources)?;
let report = Engine::new(profiles).run(&before, &after);
let document = report.to_json(100); // model.refactor/1
```

`model refactorings` does the same with `model_factory::refactor_profiles()`,
or with its own files when given `--profiles FILE.json` (repeatable). The
report lists the languages and versions it used under `engine.profiles`.

Parsing is strict: **an unknown field is an error** (code `refactor.profile`)
at every level (`Profile`, `roles`, each `member_container` entry,
`signature`, `props`, `fingerprints`, and `keys`, whose type lives in
`model-diff` and is checked by `model-refactor`). So are invalid JSON, a
missing `language` or `version`, and an unknown `signature.source` (same
code); an empty `language` is `refactor.profile_invalid`. The exceptions are
the maps `reflective` and `operators`: their keys are **validated at load**
against the operator ids of the catalogue (an unknown id is `refactor.profile_invalid`,
reason `` `reflective.renme`: unknown operator id `renme` ``). The ids of
plug-in operators are accepted only when the caller names them
(`Profile::from_json_str_with`, `Profiles::from_json_strs_with`), or later, once
the plug-ins are attached to an engine: `Profiles::from_json_strs_deferred`
parses without checking the ids and `Engine::validate()` checks them against
the catalogue plus the operators of the plug-ins registered with
`with_plugin` (`Profile::check_operators` / `Profiles::check_operators` take
the ids by hand).

## The schema

All fields but `language` and `version` are optional. A section left out takes
the default below.

```json
{
  "language": "java",
  "version": 1,
  "keys": { "ordinal": true, "ignore_package": true, "ignore_kinds": ["comment", "annotation"] },
  "roles": {
    "member_container": [],
    "type": ["record", "annotation_type"],
    "parameter": ["parameter"],
    "local": ["local_variable"],
    "annotation": ["annotation"]
  },
  "signature": { "source": "parameters" },
  "props": { "annotations": "annotations", "modifiers": null, "move_props": [] },
  "fingerprints": { "name_tokens": 1, "empty_body_tokens": 0 },
  "reflective": { "rename": false, "move-member": false },
  "operators": { "extract-callable": { "enabled": false } }
}
```

### `language` and `version`

| Field | Type | Default | Read by |
|---|---|---|---|
| `language` | string, required, non-empty | — | the choice of the profile: matched against the `language` id of each entity (`Profiles::get`) |
| `version` | unsigned integer, required | — | reported as `engine.profiles.<language>` in the output; no operator reads it. Bump it when a change of the profile changes what is detected |

### `keys`

The `KeyRules` of `model-diff`: how an entity key is turned into the **group
key** shared by the entities that may be the same one on both sides. Read by
the matching (`Profiles::to_diff_options`, one rule set per language), and by
the engine when it rewrites keys for container moves and renames and when it
re-matches. Each field of `KeyRules` may be omitted.

| Field | Type | Default | Effect | Example |
|---|---|---|---|---|
| `ignore_kinds` | list of fine kind names | `[]` | entities of these kinds are not matched at all (line-keyed comments, annotation instances) | `["comment", "annotation"]` (Java) |
| `ordinal` | bool | `false` | strips ordinal disambiguators: SCIP method `(+n)` and the sibling suffix `name+n` of any descriptor, so overloads and repeated names match across a reordering | `true` for Java and Rust |
| `normalise_impl_generics` | bool | `false` | in a descriptor like ``impl#[`EntityRef<'m>`]`` drops the `<...>` part, so changing the generics of an impl block does not change its identity | `true` for Rust |
| `ignore_package` | bool | `true` | compares descriptors only: scheme, manager, package and version are ignored, so a version bump does not show | `true` everywhere |

### `roles`

Fine kinds by role, beyond what the archetype says. Every list holds fine kind
names (as in `kinds.json`) and defaults to `[]`.

| Field | Type | Read by | Effect |
|---|---|---|---|
| `member_container` | list of `{ "kind": string, "attached_to_type": bool }` | `role_class` (every operator); `attached_to_type`: the container moves (`move-type`, `move-and-rename`) and is renamed with the type | the kind holds members without being a type (a Rust `impl` block): its role class is `MemberContainer`, not `Type`. `attached_to_type` (default `false`) says the container is a sibling of the type it is named after (same parent, same name, same descriptor tail): when the type moves or is renamed, the unmatched containers of the same name under the old parent are taken along (explained and rekeyed) with the type's counterparts under the new one. `identity_props` existed in format 1 and was removed: no operator could use it (two containers of one name are told apart by their key, `Name:`, `Name+1:`, and by the relations they carry), and the field is now an unknown-field error |
| `type` | list of kinds | `role_class` | kinds that are types although their archetype is not (Java `record` is a class, `annotation_type` an interface: listed so a record is always a type) |
| `parameter` | list of kinds | `members::params`, signature comparison, `change-signature`, `rename-parameter`, `introduce-parameter-object` | the kinds of parameter entities, in declaration order of their ranges. They are never candidates of the member operators |
| `local` | list of kinds | member candidates | local variables: never members |
| `annotation` | list of kinds | member candidates; `change-annotation` | annotation instances that are entities (and not only a prop): never members. `change-annotation` reports itself as not looked for only when `props.annotations` is `null` and this list is empty |

The role of a kind that no list names comes from its archetype: classes,
interfaces, traits, enums, structs and type aliases are types; methods,
constructors and functions are callables; fields, properties, constants and
variables are variables; namespaces and files are themselves.

### `signature`

| Field | Type | Default | Meaning |
|---|---|---|---|
| `source` | `"parameters"`, `"none"` or `{ "arity_from_name": "<separator>" }` | `"none"` | where a callable's signature comes from |

- `"parameters"`: parameter entities (kinds in `roles.parameter`). Member
  pairing compares parameter names (`parameters_equal`) then counts
  (`parameter_count_equal`); `change-signature`, `rename-parameter` and
  `introduce-parameter-object` run only with this source.
- `{ "arity_from_name": ":" }`: the arity is the number of separators in the
  name (Pharo keyword selectors). Pairing compares arities (`arity_equal`);
  `change-signature` is reported as not looked for, because a selector change
  is a rename.
- `"none"`: no signature fact: pairing finds no signature evidence
  (`NoFact`); the three parameter operators are reported as not looked for.

### `props`

Names of the entity props the operators read. All default to `null` or `[]`.

| Field | Type | Read by | Effect |
|---|---|---|---|
| `annotations` | string or `null` | `change-annotation` | the list prop that holds annotations or decorators; its added and removed names are the step |
| `modifiers` | string or `null` | `change-modifier` | the list prop that holds modifiers; `null` makes `change-modifier` not looked for |
| `move_props` | list of strings | `move-type` | a change of one of these props means a type moved although its key did not change (Pharo `pharo.package`) |

### `fingerprints`

How the language's body fingerprints count tokens. Read by the accounting of
content changes (a container is explained by its members only when its own
tokens did not change). Both fields default as shown; a partial section keeps
the other default. The fingerprints themselves exist only in models built
with `--fingerprints` (`BuildOptions::fingerprints`; props `src.fp`,
`src.fpn`, `src.sim`, `src.tokens`).

| Field | Type | Default | Meaning |
|---|---|---|---|
| `name_tokens` | unsigned integer | `1` | tokens a child's own name adds to its parent's count: excluded from the child's own count, part of the parent's body. `1` for an identifier, `0` when the frontend counts bodies without selectors (Pharo) |
| `empty_body_tokens` | unsigned integer | `0` | tokens the language requires in a type with no member (a placeholder statement, Python `pass`): they disappear when the first member arrives |

### `reflective`

A map from **operator id** to bool: the language is reflective for that
operator (string or dynamic dispatch can reach what the step changes). The
behaviour verdict of a step with a reflective operator is never `true`: it is
`unknown`, with a reason that says so. A missing entry means `false`.

The ids consulted today are `rename` (also used by the member renames),
`move-type`, `move-file`, `move-namespace` and `move-member` (also used by
pull-up and push-down). The keys are validated at load (see above): an id the
catalogue does not know is an error with the path `reflective.<id>`; an id
that exists but that no operator consults is accepted and has no effect.

### `operators`

A map from operator id to `{ "enabled": bool, "settings": any }`, both
optional (`enabled` defaults to `true`, `settings` to `null`); unknown fields
are an error and the ids are validated at load.

- `enabled: false` switches the operator off for the entities of this
  language: a candidate whose first bound `before` entity (the `after` one for
  an operator with none) has this language is dropped, and the output lists the
  operator as not looked for, with the language and the reason
  `disabled by the language profile`. Other languages are unaffected. Use it
  for an operator whose evidence is unreliable in a language.
- `settings` is kept for a plug-in operator that owns the entry; it is read
  through `cx.profiles.get(language).operators`. No built-in operator reads it.

## The five profiles side by side

| Field | Java | TypeScript | Python | Rust | Pharo |
|---|---|---|---|---|---|
| `keys.ordinal` | `true` | `false` | `false` | `true` | `false` |
| `keys.normalise_impl_generics` | — | — | — | `true` | — |
| `keys.ignore_kinds` | `comment`, `annotation` | — | — | — | — |
| `roles.member_container` | — | — | — | `rust.impl` (`attached_to_type`) | — |
| `roles.type` | `record`, `annotation_type` | — | — | — | — |
| `roles.parameter` | `parameter` | — | `parameter` | — | — |
| `roles.local` | `local_variable` | — | — | — | — |
| `roles.annotation` | `annotation` | — | — | — | — |
| `signature.source` | `parameters` | `none` | `parameters` | `none` | `arity_from_name` `":"` |
| `props.annotations` | `annotations` | `decorators` | `decorators` | — | — |
| `props.modifiers` | — | — | `modifiers` | — | — |
| `props.move_props` | — | — | — | — | `pharo.package` |
| `fingerprints` | defaults | defaults | `empty_body_tokens: 1` | defaults | `name_tokens: 0` |
| `reflective` | none | `rename`, `move-member` | `rename`, `move-member` | none | `rename`, `move-member` |
| `operators` | `{}` | `{}` | `{}` | `{}` | `{}` |

`keys.ignore_package` is `true` in all five. The Rust profile is for the
`rust` language id whatever produced the entities; no separate profile is
shipped for the rust-analyzer frontend.

## Adding a language

1. **Fine kinds.** Declare the kinds the language needs in its `kinds.json`
   (language-prefixed names such as `ts.interface`, `rust.impl`).
2. **Profile.** Write `refactor.json` (or `refactor/<language>.json` in
   `model-treesitter`) next to the `kinds.json`. Start from the closest
   profile above; the `language` is the id the entities carry.
3. **Expose it.** Tree-sitter grammar: add a line to
   `model_treesitter::refactor_profiles()` under the grammar's feature. Other
   crate: a `pub const REFACTOR_PROFILE: &str = include_str!(...)`, and a line
   in `model_factory::refactor_profiles()`. Check the file is inside the
   crate's package (no `include`/`exclude` that leaves it out).
4. **Keep the tests honest.** `crates/model-refactor/tests/common/mod.rs`
   collects the profiles from the language crates; `tests/structure.rs`
   (`bundled_profiles_load`) lists the languages expected; and
   `tests/kinds.rs` forces a decision for every fine kind of
   `model-treesitter`, `model-lang-rust` and `model-lang-typescript`
   `kinds.json` whose name starts with a language prefix (`java.`, `ts.`,
   `python.`, `rust.`, `pharo.`) or that is attached to a member (`parameter`,
   `local_variable`, `comment`, `annotation`, `type_parameter`, when the
   language's query defines it): the profile mentions it (in `roles` or
   `keys.ignore_kinds`) or the test's `ALLOWED` list says why the archetype
   is enough. A stale `ALLOWED` entry also fails. Add the new prefix to the
   test's `PREFIXES`.
5. **Round trip.** Add a source-level test in `tests/detect.rs` style: two
   small in-memory versions of the language, one refactoring, the expected
   steps.

## What needs code and what is data

Data (a profile): key normalisation within `KeyRules`; which fine kinds are
types, parameters, locals, annotations or member containers; where a signature
comes from among the three sources; the annotation, modifier and move props;
the token accounting of fingerprints; reflectivity per operator.

Code:

- a new key convention or normalisation (in `model-diff`'s `KeyRules`);
- a new signature source, or member identity that is not "kind + props";
- computing body fingerprints for a language: done by the frontend that reads
  the sources (`model-treesitter`, `model-lang-pharo` and `model-lang-rust`, behind
  `--fingerprints`);
- a language- or framework-specific refactoring, or extra evidence (a Pharo
  `perform:` check, evidence read from rust-analyzer's symbols): a plug-in;
- a new generic operator: a file under `crates/model-refactor-ops/src/ops/builtin/`
  and one line in `ops/registry.rs`.

## Writing a plug-in

A plug-in crate depends on `model-refactor-ops` only (operator trait, `Plugin`,
catalogue, profiles); `model-refactor` re-exports the same items, so
`model_refactor::ops::Plugin` is the same type.

A profile says what a language's keys and kinds mean; a **plug-in** adds
detection the generic operators cannot do. It implements `Plugin`, from
`model_refactor::ops`:

```rust
pub trait Plugin: Send + Sync {
    /// Stable id, reported as the `source` of the steps and evidence it adds.
    fn id(&self) -> &'static str;
    /// Languages it applies to (`model-detect` ids); empty means all.
    fn languages(&self) -> &[&'static str];
    /// Extra operators, detected like the built-in ones.
    fn operators(&self) -> Vec<Box<dyn Operator>> { Vec::new() }
    /// Extra evidence on candidates of any operator; may raise or lower the
    /// confidence, never above what provenance allows.
    fn review(&self, _cx: &DetectCx<'_>, _candidate: &mut Candidate) {}
}
```

- **Operators.** An `Operator` has an id (`OperatorId("my-op")`), a `tier`,
  its `roles`, `aliases`, `needs`, a `phase` (container, member or content),
  and `detect`, `precondition`, `postcondition`, `explains`, `edits`,
  `preserves_behaviour`; the optional `inverse`, `alias_applies`,
  `requires_fingerprints`, `not_looked_for` and `components` have defaults.
  Plug-in operators go through the same coverage, ordering and validation as
  the built-in ones; read the profile through `cx.profiles`, never a language
  name, whenever a profile field can say it.
- **Review.** `review` runs on every candidate whose first bound before entity
  is in one of the plug-in's `languages()` (every candidate when the list is
  empty). The evidence it adds is stamped with the plug-in's `id()`.
- **Dependency direction.** A `model-lang-*` crate that ships a plug-in
  depends on `model-refactor-ops` behind an optional feature, e.g.
  `[features] refactor = ["dep:model-refactor-ops"]` with
  `model-refactor-ops = { workspace = true, optional = true }`. `model-refactor`
  never depends on a language crate. (No language crate ships a plug-in
  today.) `model-refactor-ops` comes before the language crates in
  `scripts/crates.sh`, so the publish order already allows it.
- **Registration.** The caller assembles the plug-ins it links:
  `Engine::new(profiles).with_plugin(Box::new(MyPlugin))`; profiles that name
  the plug-in's operator ids load with `Profiles::from_json_strs_deferred`
  and are checked by `Engine::validate()` once the plug-ins are attached. The `model` CLI
  registers none, and its `--op` accepts built-in operator ids only;
  `Options::enabled` of the library API filters plug-in operators by id too.
- **Output.** Every step and every evidence item of `model.refactor/1`
  carries `source`: `"builtin"` or the plug-in `id()`.
