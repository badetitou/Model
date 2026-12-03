//! The few git commands the document cache needs.

use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, bail};

pub(crate) fn git(dir: &Path, args: &[&str]) -> anyhow::Result<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "core.quotepath=false"])
        .args(args)
        .output()
        .context("failed to run git")?;
    if !out.status.success() {
        bail!(crate::IndexError::Git {
            command: args.join(" "),
            message: String::from_utf8_lossy(&out.stderr).trim().to_string(),
        });
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// `<git-common-dir>` of the repository containing `dir`, shared by all its
/// worktrees.
pub(crate) fn common_dir(dir: &Path) -> anyhow::Result<PathBuf> {
    let common = git(dir, &["rev-parse", "--git-common-dir"])?;
    Ok(dir.join(common.trim()))
}

/// Git blob ids of `paths` (relative to `dir`) as they are on disk, in
/// order; works outside a repository too.
///
/// Tracked files that git does not see modified take their id from the
/// index (`ls-files`, no file read); only the others are hashed. On the
/// OpenJDK (53,000 sources) that is 0.3 s instead of 8.6 s.
pub fn hash_paths(dir: &Path, paths: &[String]) -> Result<Vec<String>, crate::IndexError> {
    Ok(hash_paths_inner(dir, paths)?)
}

fn hash_paths_inner(dir: &Path, paths: &[String]) -> anyhow::Result<Vec<String>> {
    if paths.is_empty() {
        return Ok(vec![]);
    }
    let known = indexed_blobs(dir).unwrap_or_default();
    let missing: Vec<String> = paths
        .iter()
        .filter(|p| !known.contains_key(p.as_str()))
        .cloned()
        .collect();
    let mut hashed = hash_objects(dir, &missing)?.into_iter();
    paths
        .iter()
        .map(|p| match known.get(p.as_str()) {
            Some(id) => Ok(id.clone()),
            None => hashed
                .next()
                .context("git hash-object returned too few ids"),
        })
        .collect()
}

/// Blob ids the index holds for the regular files under `dir` (paths
/// relative to it) whose content git does not see changed: stage 0 and not
/// listed by `ls-files -m`, which compares stat data and, for racily clean
/// entries, content. Outside a repository: an error.
fn indexed_blobs(dir: &Path) -> anyhow::Result<HashMap<String, String>> {
    let staged = git(dir, &["ls-files", "-s", "-z"])?;
    let modified = git(dir, &["ls-files", "-m", "-z"])?;
    let modified: HashSet<&str> = modified.split('\0').filter(|s| !s.is_empty()).collect();
    let mut out = HashMap::new();
    for entry in staged.split('\0') {
        let Some((meta, path)) = entry.split_once('\t') else {
            continue;
        };
        let mut fields = meta.split(' ');
        let (Some(mode), Some(id), Some("0")) = (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        // Regular files only: not symlinks (120000) nor submodules (160000).
        if mode.starts_with("100") && !modified.contains(path) {
            out.insert(path.to_string(), id.to_string());
        }
    }
    Ok(out)
}

/// `git hash-object` of `paths` (relative to `dir`), in order.
fn hash_objects(dir: &Path, paths: &[String]) -> anyhow::Result<Vec<String>> {
    if paths.is_empty() {
        return Ok(vec![]);
    }
    // Absolute: git runs in `dir`, so a relative `dir` would not resolve.
    let dir = &dir
        .canonicalize()
        .with_context(|| format!("resolving {}", dir.display()))?;
    let mut child = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["hash-object", "--stdin-paths"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("failed to run git")?;
    let mut stdin = child.stdin.take().context("git stdin")?;
    // Absolute: `--stdin-paths` ignores the subdirectory git runs in.
    let mut input = String::new();
    for p in paths {
        input.push_str(&dir.join(p).to_string_lossy());
        input.push('\n');
    }
    // Written from a thread: git answers while it reads, and a full stdout
    // pipe would otherwise block both sides.
    let writer = std::thread::spawn(move || stdin.write_all(input.as_bytes()));
    let mut out = String::new();
    child
        .stdout
        .take()
        .context("git stdout")?
        .read_to_string(&mut out)?;
    let status = child.wait()?;
    let written = writer.join();
    if !status.success() {
        // Git's own message, not the broken pipe it caused on our side.
        let mut err = String::new();
        if let Some(mut e) = child.stderr.take() {
            let _ = e.read_to_string(&mut err);
        }
        bail!("git hash-object failed: {}", err.trim());
    }
    written.map_err(|_| anyhow::anyhow!("git hash-object writer panicked"))??;
    let ids: Vec<String> = out.lines().map(str::to_string).collect();
    if ids.len() != paths.len() {
        bail!(
            "git hash-object returned {} ids for {} paths",
            ids.len(),
            paths.len()
        );
    }
    Ok(ids)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}");
        String::from_utf8(out.stdout).unwrap()
    }

    /// Ids from the index, from hashing (modified, untracked) and outside a
    /// repository all equal `git hash-object`'s.
    #[test]
    fn blob_ids_match_hash_object() {
        let d = std::env::temp_dir().join(format!("model-git-ids-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("sub")).unwrap();
        for (p, text) in [("a.txt", "a"), ("sub/b.txt", "b"), ("sub/c.txt", "c")] {
            std::fs::write(d.join(p), text).unwrap();
        }
        let paths: Vec<String> = ["a.txt", "sub/b.txt", "sub/c.txt", "new.txt"]
            .map(String::from)
            .to_vec();
        let expected = |d: &Path| -> Vec<String> {
            paths
                .iter()
                .map(|p| run(d, &["hash-object", p]).trim().to_string())
                .collect()
        };
        std::fs::write(d.join("new.txt"), "n").unwrap();
        // Not a repository yet: everything is hashed.
        if git(&d, &["rev-parse", "--git-dir"]).is_err() {
            assert_eq!(hash_paths(&d, &paths).unwrap(), expected(&d));
        }
        run(&d, &["init", "-q"]);
        run(&d, &["add", "a.txt", "sub"]);
        run(&d, &["commit", "-q", "-m", "x"]);
        // Tracked and modified after the commit; `new.txt` untracked.
        std::fs::write(d.join("sub/c.txt"), "changed").unwrap();
        assert_eq!(hash_paths(&d, &paths).unwrap(), expected(&d));
        // From a sub-directory, paths are relative to it.
        let sub = vec!["b.txt".to_string(), "c.txt".to_string()];
        let want: Vec<String> = sub
            .iter()
            .map(|p| run(&d.join("sub"), &["hash-object", p]).trim().to_string())
            .collect();
        assert_eq!(hash_paths(&d.join("sub"), &sub).unwrap(), want);
        let _ = std::fs::remove_dir_all(&d);
    }
}
