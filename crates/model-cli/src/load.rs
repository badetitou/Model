//! Loading and writing saved models (JSON or binary, see
//! [`model_core::binary`]), with optional timing and atomic output.

use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use model_core::Model;
use serde::Serialize;

fn timing_enabled() -> bool {
    std::env::var_os("MODEL_TIMING").is_some_and(|v| !v.is_empty() && v != "0")
}

/// Reports a duration when `MODEL_TIMING=1`. The CLI is stateless, so this is
/// paid on every invocation: useful to know before choosing a long-lived
/// client for a large model.
pub fn note(label: &str, elapsed: Duration) {
    if timing_enabled() {
        eprintln!("[timing] {label}: {:.1} ms", elapsed.as_secs_f64() * 1000.0);
    }
}

/// Format of a saved model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelFormat {
    /// `model.json`: readable, loaded through the builder.
    Json,
    /// Columns of the frozen model: loads tens of times faster.
    Binary,
}

impl ModelFormat {
    /// JSON for `-` (stdout) and `*.json`, binary otherwise.
    pub fn of_path(path: &Path) -> ModelFormat {
        let json = path == Path::new("-")
            || path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("json"));
        if json {
            ModelFormat::Json
        } else {
            ModelFormat::Binary
        }
    }

    /// `json` or `binary`.
    pub fn parse(s: &str) -> Result<ModelFormat> {
        match s {
            "json" => Ok(ModelFormat::Json),
            "binary" => Ok(ModelFormat::Binary),
            other => bail!("--format json|binary, not {other:?}"),
        }
    }
}

/// Loads a model saved by `model build --out`, JSON or binary (told apart by
/// the binary magic). A source directory is not accepted here: use
/// `model build` first.
pub fn model(path: &Path) -> Result<Model> {
    let start = Instant::now();
    let file = File::open(path).with_context(|| {
        format!(
            "opening {} (build it with `model build --out`)",
            path.display()
        )
    })?;
    let mut reader = BufReader::with_capacity(1 << 20, file);
    let prefix = reader
        .fill_buf()
        .with_context(|| format!("reading {}", path.display()))?;
    let loaded = if model_core::binary::is_binary(prefix) {
        Model::read_binary(reader)
            .with_context(|| format!("reading {} as a binary model", path.display()))?
    } else {
        serde_json::from_reader(reader)
            .with_context(|| format!("reading {} as a Model JSON", path.display()))?
    };
    note(&format!("load {}", path.display()), start.elapsed());
    Ok(loaded)
}

/// Writes through `write` to `path`, or to stdout when `path` is `-`; a file
/// is replaced atomically (temporary file, then rename).
fn write_with(
    path: &Path,
    write: impl FnOnce(&mut dyn Write) -> std::io::Result<()>,
) -> Result<()> {
    if path == Path::new("-") {
        let mut out = std::io::stdout().lock();
        write(&mut out)?;
        return Ok(out.flush()?);
    }
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
    let name = path
        .file_name()
        .context("output path has no file name")?
        .to_string_lossy();
    let tmp = parent.join(format!(".{name}.tmp-{}", std::process::id()));
    let written = File::create(&tmp).and_then(|f| {
        let mut w = BufWriter::with_capacity(1 << 20, f);
        write(&mut w)?;
        w.into_inner().map_err(|e| e.into_error())?.sync_all()
    });
    if let Err(e) = written {
        let _ = std::fs::remove_file(&tmp);
        return Err(e).with_context(|| format!("writing {}", tmp.display()));
    }
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e).with_context(|| format!("replacing {}", path.display()));
    }
    Ok(())
}

fn write_bytes(path: &Path, bytes: &[u8]) -> Result<()> {
    let stdout = path == Path::new("-");
    write_with(path, |w| {
        w.write_all(bytes)?;
        if stdout {
            w.write_all(b"\n")?;
        }
        Ok(())
    })
}

/// Saves `model` in `format`, replacing `path` atomically (`-`: stdout).
pub fn write_model(path: &Path, model: &Model, format: ModelFormat) -> Result<()> {
    let start = Instant::now();
    match format {
        ModelFormat::Json => write_json(path, model)?,
        ModelFormat::Binary => write_with(path, |w| model.write_binary(w))?,
    }
    note(&format!("write {}", path.display()), start.elapsed());
    Ok(())
}

/// Serialises `value` as compact JSON, replacing `path` atomically.
pub fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    write_bytes(path, &serde_json::to_vec(value)?)
}
