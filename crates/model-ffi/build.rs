//! Reports the library version over the C ABI.
//!
//! `model_version` returns the crate version for a release, and
//! `<crate version>-alpha` when the checkout is not exactly the matching
//! `vX.Y.Z` tag (a build from `main`, a PR, or a local branch). Builds without
//! a git checkout (crates.io tarball, `cargo package` extraction) have no way
//! to tell, so they report the plain crate version.

use std::env;
use std::path::Path;
use std::process::Command;

/// Runs `git` in the crate directory; `None` when it fails or is missing.
fn git(args: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .args(args)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8(output.stdout)
        .ok()
        .map(|text| text.trim().to_owned())
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");

    // Watch the refs so a checkout, commit or tag re-runs this script: the
    // version depends on where HEAD points, not only on the crate's sources.
    if let Some(dir) = git(&["rev-parse", "--absolute-git-dir"]) {
        for watch in ["HEAD", "packed-refs", "refs"] {
            let path = Path::new(&dir).join(watch);
            if path.exists() {
                println!("cargo:rerun-if-changed={}", path.display());
            }
        }
    }

    let version = env::var("CARGO_PKG_VERSION").unwrap_or_default();
    let expected_tag = format!("v{version}");
    let in_repo = git(&["rev-parse", "--is-inside-work-tree"]).as_deref() == Some("true");
    let is_release = in_repo
        && git(&["tag", "--points-at", "HEAD"])
            .is_some_and(|tags| tags.lines().any(|tag| tag == expected_tag.as_str()));

    // A crate version that already carries a pre-release suffix is reported
    // as is, so `-alpha` is never appended twice. Outside a git checkout
    // there is nothing to compare against (crates.io tarball, `cargo package`
    // extraction built elsewhere), so the crate version is the release.
    let reported = if !in_repo || is_release || version.contains('-') {
        version
    } else {
        format!("{version}-alpha")
    };
    println!("cargo:rustc-env=MODEL_FFI_VERSION={reported}");
}
