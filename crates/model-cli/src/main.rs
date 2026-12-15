//! `model <command> [options]`: a small, scriptable client for a Model.
//!
//! Data commands (`query`, `impact`, `context`, `analysis`, `graph projection`,
//! `graph path`, `graph explain`, `graph communities`) print JSON to stdout, so
//! an agent (or a shell script) can consume them without parsing prose.
//! `graph report` prints Markdown. Progress and timings go to stderr. `detect`
//! and `build` print a short human summary
//! unless `--json` is given; `build --out <file>` writes the model itself
//! (use `--out -` for stdout).
//!
//! Set `MODEL_TIMING=1` to print how long loading a `model.json` took on each
//! invocation. That is the cost a stateless CLI pays on every call, and the
//! reason a long-lived client keeps the model in memory.

use std::env;

use anyhow::{Context, Result, bail};

use model_cli::commands;

const HELP: &str = "\
model — command-line client for a code model

Usage:
  model detect <root> [--json] [--pretty]
  model build <root> [--out <model.json|->] [--reindex never|if-missing|if-stale|always]
                     [--no-scip] [--no-cache] [--from-cache] [--scope <path> ...]
                     [--languages <lang> ...] [--index-command LANGUAGE=COMMAND ...]
                     [--index-dir <dir>] [--fragment-cache <dir>] [--match-limit <n>] [--fingerprints] [--quiet] [--json] [--pretty]
  model query <model.json> [--key <key>] [--kind <kind>] [--name <substring>]
                           [--file <substring>] [--relation <kind> ...]
                           [--direction in|out|both] [--limit <n>] [--pretty]
  model context <model.json> --key <key> [--relation <kind> ...] [--limit <n>] [--pretty]
  model impact <model.json> --seed <key> ... [--direction callers|callees|both]
                            [--depth <n>] [--kinds <kind,kind>] [--limit <n>] [--pretty]
  model diff <before> <after> [--limit <n>] [--pretty]
  model refactorings <before> <after> [--limit <n>] [--pretty] [--op <id> ...]
                     [--min-confidence exact|likely|low] [--profiles <file.json> ...]
  model apply <before> <refactor.json|after> [--step <id> ...] --out <model.bin|model.json|->
              [--format json|binary] [--profiles <file.json> ...] [--pretty]
  model analysis <model.json> <metrics|code-metrics|cycles|unused|degrees>
                 [--kinds <kind,kind>] [--limit <n>] [--pretty]
  model graph projection <model.json> [--out <file|->] [--kinds <kind,kind>]
                         [--provenance <name>] [--no-communities] [--no-props]
                         [--no-sites] [--pretty]
  model graph report <model.json> [--out <file|->] [--top <n>]
  model graph path <model.json> --from <key> --to <key> [--kinds <kind,kind>]
                  [--depth <n>] [--direction callers|callees|both]
                  [--provenance <tree_sitter|scip|frontend|derived>] [--pretty]
  model graph explain <model.json> --key <key> [--kinds <kind,kind>]
                       [--limit <n>] [--pretty]
  model graph communities <model.json> [--top <n>] [--pretty]
  model help

Kinds are snake_case (`calls`, `references`, `method`, `http.endpoints`...).
A `--kind` filter matches the archetype or the fine kind of an entity.
`model diff` prints `model.diff/1`: entities matched by normalised key
(package and version ignored), what was added, removed, changed or only
shifted, and the relations that differ. `--limit 0` means no limit. MODEL_TIMING=1 prints load times on stderr.
`model refactorings` prints `model.refactor/1`: the refactoring steps that explain \
the difference of two models (build both with `--fingerprints` for body-level operators).
`model apply` replays the steps (all, or the `--step` ones) of a `model.refactor/1` document \
(from `model refactorings --limit 0`) or of a detection run against `after` on \
`before`, and writes the rewritten model: a what-if to feed `impact` or `query`.
`--match-limit <n>` bounds tree-sitter's in-progress query matches
(unbounded by default): 1024 keeps very deep expressions from going
quadratic, at the cost of a few name-resolved relations in such files.
";

fn main() -> Result<()> {
    let mut args = env::args();
    args.next(); // argv[0]: the binary's own path
    let command = args.next().context(HELP)?;
    match command.as_str() {
        "detect" => commands::detect(&mut args),
        "build" => commands::build(&mut args),
        "query" => commands::query(&mut args),
        "context" => commands::context(&mut args),
        "impact" => commands::impact(&mut args),
        "diff" => commands::diff(&mut args),
        "refactorings" => commands::refactorings(&mut args),
        "apply" => commands::apply(&mut args),
        "analysis" => commands::analysis(&mut args),
        "graph" => commands::graph(&mut args),
        "-h" | "--help" | "help" => {
            print!("{HELP}");
            Ok(())
        }
        other => bail!("unknown command {other:?}\n\n{HELP}"),
    }
}
