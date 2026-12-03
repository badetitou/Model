//! `cargo run --release -p model-factory --example incremental_bench -- <root> --edit <file> [--scip] [--reindex if-stale|always] [--index-dir <dir>] [--fragment-cache <dir>] [--runs <n>]`
//!
//! Measures an `IncrementalBuild` on a **scratch copy** of a project (the
//! example edits `--edit` and puts it back; never point it at a checkout you
//! care about):
//!
//! 1. initial build;
//! 2. `update()` with nothing changed (walk + metadata pre-check);
//! 3. `update_paths(&[])` with nothing changed (no walk);
//! 4. `update_paths(&[edit])` after appending a comment to `--edit`: the cost
//!    of one changed file; and the same with `update()`;
//! 5. restoring the file (`update_paths` again).
//!
//! Tree-sitter only by default. `--scip` turns the project's SCIP indexer on
//! (default `--reindex if-stale`: a changed source then re-runs it, which is
//! the cost this benchmark exists to expose); it needs the indexer installed
//! and is never run unless asked. Medians over `--runs` (default 5) are
//! printed as one JSON object on stdout, details on stderr.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use model_factory::index::Reindex;
use model_factory::{BuildOptions, IncrementalBuild};

fn median(mut v: Vec<Duration>) -> f64 {
    v.sort();
    v.get(v.len() / 2).map_or(0.0, |d| d.as_secs_f64() * 1e3)
}

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let mut root: Option<PathBuf> = None;
    let mut edit: Option<PathBuf> = None;
    let mut runs = 5usize;
    let mut opts = BuildOptions {
        scip: false,
        ..BuildOptions::default()
    };
    opts.index.reindex = Reindex::IfStale;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--edit" => edit = Some(args.next().context("--edit <file>")?.into()),
            "--scip" => opts.scip = true,
            "--runs" => runs = args.next().context("--runs <n>")?.parse()?,
            "--index-dir" => {
                opts.index.output_dir = Some(args.next().context("--index-dir <dir>")?.into())
            }
            "--fragment-cache" => {
                opts.fragment_cache_dir =
                    Some(args.next().context("--fragment-cache <dir>")?.into())
            }
            "--reindex" => {
                opts.index.reindex = match args.next().as_deref() {
                    Some("never") => Reindex::Never,
                    Some("if-missing") => Reindex::IfMissing,
                    Some("if-stale") => Reindex::IfStale,
                    Some("always") => Reindex::Always,
                    other => bail!("--reindex never|if-missing|if-stale|always, not {other:?}"),
                }
            }
            _ if root.is_none() => root = Some(a.into()),
            other => bail!("unexpected argument {other:?}"),
        }
    }
    let root = root.context("usage: incremental_bench <root> --edit <file> [options]")?;
    let edit = edit.context("--edit <file> (relative to <root>) is required")?;
    let target: PathBuf = root.join(&edit);
    let original =
        std::fs::read(&target).with_context(|| format!("reading {}", target.display()))?;

    let t = Instant::now();
    let mut live = IncrementalBuild::new(&root, opts, &|_| {})?;
    let initial = t.elapsed();
    eprintln!(
        "initial: {:.0} ms, {} entities, {} files parsed, {} indexes",
        initial.as_secs_f64() * 1e3,
        live.model().entity_count(),
        live.build().fragments.extracted,
        live.build().indexes.len()
    );

    let mut noop = Vec::new();
    let mut noop_paths = Vec::new();
    for _ in 0..runs {
        let t = Instant::now();
        live.update(&|_| {})?;
        noop.push(t.elapsed());
        let t = Instant::now();
        live.update_paths::<&Path>(&[], &|_| {})?;
        noop_paths.push(t.elapsed());
    }

    let mut one_file = Vec::new();
    let mut one_file_walk = Vec::new();
    let mut refreshed = 0usize;
    for i in 0..runs {
        let mut edited = original.clone();
        edited.extend_from_slice(format!("\n// bench {i}\n").as_bytes());
        std::fs::write(&target, &edited)?;
        let t = Instant::now();
        let u = live.update_paths(&[&edit], &|_| {})?;
        one_file.push(t.elapsed());
        refreshed += usize::from(u.rebuilt);

        edited.extend_from_slice(b"// again\n");
        std::fs::write(&target, &edited)?;
        let t = Instant::now();
        live.update(&|_| {})?;
        one_file_walk.push(t.elapsed());
    }
    std::fs::write(&target, &original)?;
    live.update_paths(&[&edit], &|_| {})?;

    println!(
        "{}",
        serde_json::json!({
            "root": root,
            "scip": live.build().indexes.iter().map(|i| i.indexer).collect::<Vec<_>>(),
            "entities": live.model().entity_count(),
            "runs": runs,
            "initial_ms": initial.as_secs_f64() * 1e3,
            "noop_update_ms": median(noop),
            "noop_update_paths_ms": median(noop_paths),
            "one_file_update_paths_ms": median(one_file),
            "one_file_update_ms": median(one_file_walk),
            "rebuilt": refreshed,
        })
    );
    Ok(())
}
