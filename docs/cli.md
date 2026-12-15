# CLI (`model`)

The `model` command line builds a code model from sources and runs read-only
queries against a saved `model.json`. It is the stateless path: **each
invocation loads the JSON file from disk again**. For interactive sessions or
agents that make many calls, prefer the [MCP server](mcp.md) or the GraphQL
server, which keep the model in memory. The `graph` commands are deterministic:
the same model and options produce byte-identical output, with no timestamps.
All `graph` commands emit JSON except `graph report`, which emits Markdown.

## Install

### From crates.io (when published)

The `model-cli` crate is listed in the repository release pipeline and published
to [crates.io](https://crates.io) as **`model-cli`** when a version tag (e.g.
`v0.13.0`) is released. **Whether a given version is already on crates.io depends
on what has been published:** if you see `model-cli` on crates.io for the version
you need, you can install the `model` binary:

```sh
cargo install model-cli
```

Then run `model --help`. (The binary/package is named `model-cli`; the installed
command is `model`.)

If installation fails because the crate/version is not published yet, use a
source checkout instead.

### From a source checkout

From the repository root (any branch with the crate):

```sh
cargo run -q -p model-cli -- --help
```

Or build and install from the local tree:

```sh
cargo install --path crates/model-cli
```

## Build

Example using a source checkout:

Build a model from a source tree (progress on stderr, JSON summary on stdout
with `--json`):

```sh
cargo run -q -p model-cli -- detect ../my-project --json
cargo run -q -p model-cli -- build ../my-project --out model.json --reindex never
```

By default `build` uses `--reindex never` (no indexer run). Use
`--reindex if-missing|if-stale|always` only when you intentionally want indexers
to run. Use `--out -` to write JSON to stdout (not compatible with `--json`).

The output format follows the file name: `*.json` and `-` write JSON, any other
name (`model.bin`) writes the binary format, which loads about 50× faster and
is about half the size (design §3.4). `--format json|binary` overrides the
name. Every command that reads a model accepts either format.

Common flags on `build`:

| Flag | Effect |
|---|---|
| `--out <path\|->` | Write the model (atomic write); JSON for `*.json` and `-`, binary otherwise. |
| `--format json\|binary` | Force the output format whatever the file name. |
| `--reindex …` | Indexer policy (`never`, `if-missing`, `if-stale`, `always`). |
| `--no-scip` | Tree-sitter only (no SCIP linking). |
| `--no-cache` / `--from-cache` | Document cache control. |
| `--scope <path>` | Limit extraction to paths (repeatable). |
| `--languages <lang>` | Limit to detected language ids (repeatable). |
| `--index-command LANGUAGE=COMMAND` | Custom index command (also `MODEL_INDEX_COMMAND`). |
| `--fragment-cache <dir>` | Per-file fragment cache directory. |
| `--fingerprints` | Add body fingerprints (`src.fp`, `src.fpn`, `src.sim`, `src.tokens`) to types and callables read by tree-sitter, the Pharo frontend or the Rust SCIP frontend (from the definitions' enclosing ranges, reading the sources). Off by default, so models are unchanged; needed by the content operators of `refactorings`. Cached fragments with and without fingerprints are kept apart. |
| `--quiet` | Less progress on stderr. |
| `--json` / `--pretty` | Machine-readable build summary. |

## Query a saved model

All data commands print JSON to stdout (except `graph report`, below, which
prints Markdown).

```sh
cargo run -q -p model-cli -- query model.json --kind method --limit 20
cargo run -q -p model-cli -- query model.json --key "<entity key>"
cargo run -q -p model-cli -- context model.json --key "<entity key>"
cargo run -q -p model-cli -- impact model.json --seed "<entity key>" --direction callers
cargo run -q -p model-cli -- analysis model.json cycles
```

### `query`

Filters (combine as needed):

- `--key <key>`: exact key; if the key is missing this is an error unless you also filter and get no rows.
- `--kind <kind>`: archetype or fine kind (e.g. `method`, `http.endpoints`).
- `--name <substring>`: case-insensitive substring of the name.
- `--file <substring>`: substring of the source path.
- `--relation <kind>`: repeatable; include relation information in results when used.
- `--direction in|out|both`: limit relations to one side.
- `--limit <n>`: default is 50 (0 means no limit in the API; the CLI default applies unless overridden).

### `context`

One call returns the entity plus incoming and outgoing neighbours (default
relation kinds: calls and references). Use `--relation` to restrict, `--limit`
for neighbours per side (default 20).

### `impact`

Propagation from one or more `--seed <key>` (repeatable). Options:
`--direction callers|callees|both`, `--depth <n>` (omit for full reach),
`--kinds <comma,list>`, `--limit <n>` (default 50).

### `analysis`

`model analysis <model.json> <metrics|code-metrics|cycles|unused|degrees>` with
optional `--kinds`, `--limit`. `code-metrics` reports LOC and cyclomatic
complexity (model-wide, by file/language, and the `--limit` most complex
entities).

## Compare two models

```sh
cargo run -q -p model-cli -- diff before.json after.json --limit 100 --pretty
cargo run -q -p model-cli -- build ../project --fingerprints --out before.bin
cargo run -q -p model-cli -- refactorings before.bin after.bin --pretty
```

Both commands take two saved models (binary or JSON, like every command that
reads a model) and print JSON. Entities are matched on normalised keys, so a
version bump of the package does not show.

### `diff`

`model diff <before> <after> [--limit <n>] [--pretty]` prints `model.diff/1`:
the entities matched by key (package and version ignored), what was added,
removed, changed or only shifted, and the relations that differ. `--limit`
caps each list (default 100; `0` means no limit).

### `refactorings`

`model refactorings <before> <after> [options]` prints `model.refactor/1`: the
ordered refactoring steps (renames, moves, extractions, signature changes...)
that explain the difference of the two models, the residual they do not
explain, the coverage, and what was not looked for. The design is in
[refactoring-detection.md](refactoring-detection.md); the language profiles it
reads are described in [refactoring-profiles.md](refactoring-profiles.md); how
to compare its output with RefactoringMiner is in
[refactoring-evaluation.md](refactoring-evaluation.md).

- `--limit <n>`: cap each list of the document (default 100; `0` means no limit).
- `--pretty`: indent the JSON.
- `--op <id>`: run only this operator (repeatable); an unknown id is an error.
- `--min-confidence exact|likely|low`: drop candidates below this confidence (default `low`).
- `--profiles <file.json>`: use these language profiles instead of the bundled ones (repeatable; a later profile of the same language replaces an earlier one). An invalid profile, including an unknown field, is an error.

Build both models with `build --fingerprints`: without body fingerprints the
content operators (extract, inline, pull up...) find nothing and the report
says so in `not_looked_for`. The same language must be built the same way on
both sides.

### `apply`

`model apply <before> <refactor.json|after> --out <file> [options]` is the
what-if: it replays refactoring steps on the `before` model and writes the
rewritten model (binary, or JSON for `*.json`/`-`), so `impact`, `query` or
`analysis` can show what the refactoring changes. The second argument is
either a `model.refactor/1` document saved from `model refactorings --limit 0`
(a document cut by `--limit` is an error: it lists only some steps) or the
`after` model, in which case detection runs first.

- `--out <model.bin|model.json|->`: required; replaced atomically. The JSON
  summary (`applied` step ids, counts, `output`) goes to stdout, or to stderr
  when the model itself goes to stdout.
- `--step <id>`: apply only this step (repeatable; default all, in report
  order). A step whose `depends_on` steps are not selected is an error, as is
  an unknown id.
- `--format json|binary`, `--profiles <file.json>` (detection only), `--pretty`.

```sh
cargo run -q -p model-cli -- refactorings before.bin after.bin --limit 0 > refactor.json
cargo run -q -p model-cli -- apply before.bin refactor.json --out applied.bin
cargo run -q -p model-cli -- diff applied.bin after.bin   # empty when all steps are applied
```

Applying every step of a detected pure rename or move gives a model whose
keyed diff against `after` is empty. Application is by key: it does not
rewrite relation sites or ranges the refactoring changes in the source.

## Graph analyses

`model graph <projection|report|path|explain|communities> <model.json> [options]`
projects a saved model into the deterministic `model.graph/1` graph and runs
read-only graph analyses over it. The format, invariants and limits are in
[graph.md](graph.md). `projection`, `path`, `explain` and `communities` print
JSON to stdout; **`report` prints Markdown**. `projection` and `report` accept
`--out <file|->` to write to a file (`-` keeps stdout); the other three do not
have an `--out` flag.

```sh
cargo run -q -p model-cli -- graph projection model.json --out graph.json --pretty
cargo run -q -p model-cli -- graph report model.json --top 20 --out report.md
cargo run -q -p model-cli -- graph path model.json --from '<key A>' --to '<key B>' --direction both --depth 5
cargo run -q -p model-cli -- graph explain model.json --key '<key>' --limit 20
cargo run -q -p model-cli -- graph communities model.json --top 10 --pretty
```

### `graph projection`

Write the full `model.graph/1` document (`schema`, `summary`, `communities`,
`nodes`, `edges`). Node ids are stable entity keys; every edge endpoint is a
node, externals included; lines are 1-based. Omitting a filter keeps all
relation kinds and all provenances.

- `--out <path|->`: destination (default stdout; atomic file write).
- `--kinds <kind,kind>`: comma-separated relation kinds to project (e.g. `calls,references`). An empty list selects no kinds.
- `--provenance <name>`: keep only relations with that provenance; `tree_sitter`, `scip`, `frontend` or `derived`.
- `--no-communities`: emit no communities, `modularity: 0.0`, and node `community: 0` with an empty label.
- `--no-props`: emit `{}` for every node's `props`.
- `--no-sites`: emit empty `sites` and a `summary.sites` count of `0` (weights stay).
- `--pretty`: indent the JSON. Deterministic either way.

### `graph report`

**Markdown**, not JSON: a summary, the communities, the most connected nodes
(god nodes, from `Degrees::ranked()`), the strongest cross-community relations
and suggested `context`/`impact` questions. It builds its projection with the
default options (all kinds and provenances, communities/properties/sites
included), so it has no filter flags.

- `--out <path|->`: destination (default stdout; atomic file write).
- `--top <n>`: cap the ranked and cross-community lists (default 10; `0` means no cap).

### `graph path`

A breadth-first shortest chain of relations between two entities, with stable
tie-breaking. An unreachable pair returns empty `nodes` and `hops`.

- `--from <key>` and `--to <key>`: stable entity keys (required).
- `--kinds <kind,kind>`: relation kinds to traverse; defaults to `calls,references`. An empty list selects no kinds.
- `--depth <n>`: maximum number of hops; `0` (or omitting the flag) means no cap.
- `--direction callers|callees|both`: which side of the graph to walk (default `both`).
- `--provenance <name>`: `tree_sitter`, `scip`, `frontend` or `derived`; all provenances by default.
- `--pretty`: indent the JSON.

### `graph explain`

The neighborhood of one entity: aggregated incoming and outgoing neighbours
and their occurrence sites. Degrees count all matching relations even when the
neighbour list is capped.

- `--key <key>`: stable entity key (required).
- `--kinds <kind,kind>`: relation kinds to include; all by default. An empty list selects no kinds.
- `--limit <n>`: maximum neighbours to report (`0` or omitted means no cap).
- `--pretty`: indent the JSON.

There is no provenance filter on this command.

### `graph communities`

The deterministic Louvain-like community partition alone: numeric ids, labels,
sizes, members, internal weight and degree, plus `modularity` and the full
`total` count. The CLI exposes no kind or provenance filter here.

- `--top <n>`: truncate the emitted `communities` array; `total` keeps the full count. `0` (the default) means no cap.
- `--pretty`: indent the JSON.

## Timing

Set `MODEL_TIMING=1` to print how long `model.json` loading took (stderr). This
measures the cost of a stateless reload; on large exports it is often seconds
and gigabytes of RSS, which is why long-lived tools should keep the model in
memory.

## Exit codes and output

- Data: JSON on **stdout**, except `graph report`, which prints Markdown.
- Progress and diagnostics: **stderr**.
- Non-zero exit on errors (missing file, unknown key with `--key`, parse errors, etc.).