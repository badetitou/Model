//! Compares `model refactorings` with RefactoringMiner's JSON (design §7.2).
//!
//! ```text
//! cargo run --release -p model-refactor --example rm_compare -- \
//!     rm.json --pairs DIR [--json OUT] [--markdown OUT] [--profiles FILE ...]
//! cargo run --release -p model-refactor --example rm_compare -- \
//!     rm.json --before B --after A --commit SHA [...]
//! ```
//!
//! `DIR/<commit>/before.<ext>` and `after.<ext>` are models saved by
//! `model build --fingerprints --out` (JSON or binary); the directory name is
//! the commit id, or a prefix of it. JSON goes to stdout (or `--json`),
//! markdown to stderr (or `--markdown`; `-` is stdout). Nothing here builds a
//! model: see `docs/refactoring-evaluation.md`.

#[path = "../tests/common/rm.rs"]
mod rm;

use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

use model_core::Model;
use model_refactor::{Engine, Profiles};

fn load(path: &Path) -> Result<Model, String> {
    let file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut r = BufReader::with_capacity(1 << 20, file);
    let prefix = r.fill_buf().map_err(|e| e.to_string())?;
    if model_core::binary::is_binary(prefix) {
        Model::read_binary(r).map_err(|e| format!("{}: {e}", path.display()))
    } else {
        serde_json::from_reader(r).map_err(|e| format!("{}: {e}", path.display()))
    }
}

/// `dir/before.*` and `dir/after.*`.
fn pair_in(dir: &Path) -> Option<(PathBuf, PathBuf)> {
    let find = |stem: &str| {
        std::fs::read_dir(dir)
            .ok()?
            .flatten()
            .map(|e| e.path())
            .find(|p| p.file_stem().is_some_and(|s| s == stem))
    };
    Some((find("before")?, find("after")?))
}

fn run() -> Result<(), String> {
    let usage = "usage: rm_compare <rm.json> (--pairs DIR | --before F --after F --commit SHA) [--json OUT] [--markdown OUT] [--profiles FILE ...]";
    let mut args = std::env::args().skip(1);
    let mut rm_file = None;
    let (mut pairs, mut before, mut after, mut commit) = (None, None, None, None);
    let (mut json_out, mut md_out) = (None, None);
    let mut profile_files: Vec<String> = Vec::new();
    while let Some(a) = args.next() {
        let mut value = |name: &str| args.next().ok_or(format!("{name} needs a value\n{usage}"));
        match a.as_str() {
            "--pairs" => pairs = Some(PathBuf::from(value("--pairs")?)),
            "--before" => before = Some(PathBuf::from(value("--before")?)),
            "--after" => after = Some(PathBuf::from(value("--after")?)),
            "--commit" => commit = Some(value("--commit")?),
            "--json" => json_out = Some(value("--json")?),
            "--markdown" => md_out = Some(value("--markdown")?),
            "--profiles" => profile_files.push(value("--profiles")?),
            _ if a.starts_with("--") => return Err(format!("unexpected {a}\n{usage}")),
            _ => rm_file = Some(a),
        }
    }
    let rm_file = rm_file.ok_or(usage)?;
    let text = std::fs::read_to_string(&rm_file).map_err(|e| format!("{rm_file}: {e}"))?;
    let refactorings = rm::parse(&text)?;
    let commits = rm::commits(&text)?;

    let sources: Vec<String> = if profile_files.is_empty() {
        let mut v: Vec<String> = model_treesitter::refactor_profiles()
            .iter()
            .map(|(_, j)| j.to_string())
            .collect();
        v.push(model_lang_pharo::REFACTOR_PROFILE.to_string());
        v
    } else {
        profile_files
            .iter()
            .map(|p| std::fs::read_to_string(p).map_err(|e| format!("{p}: {e}")))
            .collect::<Result<_, _>>()?
    };
    let refs: Vec<&str> = sources.iter().map(String::as_str).collect();
    let engine = Engine::new(Profiles::from_json_strs(&refs).map_err(|e| e.to_string())?);

    let mut cmp = rm::Comparison::default();
    let mut jobs: Vec<(String, PathBuf, PathBuf)> = Vec::new();
    match (&pairs, &before, &after, &commit) {
        (Some(dir), None, None, None) => {
            // Directory names are commit prefixes: the longest one that
            // prefixes the commit wins, so `ab` and `abc` never mix up.
            let mut dirs: Vec<(String, PathBuf)> = std::fs::read_dir(dir)
                .map_err(|e| format!("{}: {e}", dir.display()))?
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_dir())
                .filter_map(|p| {
                    let n = p.file_name()?.to_str()?.to_string();
                    (!n.is_empty()).then_some((n, p))
                })
                .collect();
            dirs.sort_by(|x, y| y.0.len().cmp(&x.0.len()).then_with(|| x.0.cmp(&y.0)));
            for c in &commits {
                let found = dirs
                    .iter()
                    .find(|(n, _)| c.starts_with(n.as_str()))
                    .and_then(|(_, d)| pair_in(d));
                match found {
                    Some((b, a)) => jobs.push((c.clone(), b, a)),
                    None => cmp.skipped_commits.push(c.clone()),
                }
            }
        }
        (None, Some(b), Some(a), Some(c)) => {
            if !commits.contains(c) {
                return Err(format!("commit {c} is not in {rm_file}"));
            }
            jobs.push((c.clone(), b.clone(), a.clone()));
        }
        _ => return Err(usage.to_string()),
    }
    for (c, b, a) in jobs {
        let report = engine.run(&load(&b)?, &load(&a)?);
        cmp.add(&c, &refactorings, &report);
    }

    let json = serde_json::to_string_pretty(&cmp.to_json()).map_err(|e| e.to_string())?;
    match json_out {
        Some(p) => std::fs::write(&p, json).map_err(|e| format!("{p}: {e}"))?,
        None => println!("{json}"),
    }
    match md_out.as_deref() {
        Some("-") => println!("{}", cmp.to_markdown()),
        Some(p) => std::fs::write(p, cmp.to_markdown()).map_err(|e| format!("{p}: {e}"))?,
        None => eprintln!("{}", cmp.to_markdown()),
    }
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(2);
    }
}
