//! A new fine kind forces a decision: every language-prefixed kind and every
//! attached kind (parameters, locals, comments...) of the language data is
//! either mentioned by the matching profile or listed below with the reason
//! the archetype is enough.

mod common;

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use model_refactor::Profile;

/// Kind name prefix -> language id.
const PREFIXES: [(&str, &str); 5] = [
    ("java.", "java"),
    ("ts.", "typescript"),
    ("python.", "python"),
    ("rust.", "rust"),
    ("pharo.", "pharo"),
];

/// Kinds that are entities below a member or a file: language-neutral names
/// the profile may or must place in a role.
const ATTACHED: [&str; 5] = [
    "parameter",
    "local_variable",
    "comment",
    "annotation",
    "type_parameter",
];

/// `(language, kind)` pairs the profile deliberately does not mention: the
/// archetype alone gives the role the operators need.
const ALLOWED: [(&str, &str, &str); 9] = [
    (
        "java",
        "type_parameter",
        "generic parameters are not members and are never matched on their own",
    ),
    (
        "typescript",
        "ts.interface",
        "archetype interface: already a type",
    ),
    (
        "typescript",
        "ts.type_alias",
        "archetype type_alias: already a type",
    ),
    (
        "typescript",
        "ts.namespace",
        "archetype namespace: already a namespace",
    ),
    (
        "typescript",
        "ts.abstract_class",
        "archetype class: already a type",
    ),
    (
        "typescript",
        "ts.arrow_function",
        "archetype function: already a callable",
    ),
    (
        "typescript",
        "ts.module",
        "archetype file: already a file (the module of a source file)",
    ),
    (
        "python",
        "python.module",
        "archetype file: already a file (the module of a source file)",
    ),
    (
        "rust",
        "rust.enum_variant",
        "archetype constant: a variable of its enum",
    ),
];

fn crates() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn kind_names(crate_dir: &str) -> Vec<String> {
    let path = crates().join(crate_dir).join("kinds.json");
    let text = fs::read_to_string(&path).expect("read kinds.json");
    let v: serde_json::Value = serde_json::from_str(&text).expect("kinds.json");
    v.as_array()
        .expect("array")
        .iter()
        .map(|k| k["name"].as_str().expect("name").to_string())
        .collect()
}

/// Languages whose tree-sitter query defines `@definition.<kind>`.
fn languages_defining(kind: &str) -> Vec<String> {
    let dir = crates().join("model-treesitter").join("queries");
    let needle = format!("@definition.{kind}");
    let mut out = Vec::new();
    for entry in fs::read_dir(dir).expect("queries") {
        let p = entry.expect("entry").path();
        if p.extension().is_none_or(|e| e != "scm") {
            continue;
        }
        let text = fs::read_to_string(&p).expect("read query");
        let found = text.match_indices(&needle).any(|(i, _)| {
            text[i + needle.len()..]
                .chars()
                .next()
                .is_none_or(|c| !(c.is_alphanumeric() || c == '_' || c == '.'))
        });
        if found {
            out.push(p.file_stem().expect("stem").to_string_lossy().to_string());
        }
    }
    out
}

/// Every fine kind a profile names.
fn mentioned(p: &Profile) -> BTreeSet<String> {
    let mut s: BTreeSet<String> = BTreeSet::new();
    s.extend(p.keys.ignore_kinds.iter().cloned());
    s.extend(p.roles.member_container.iter().map(|m| m.kind.clone()));
    for list in [
        &p.roles.types,
        &p.roles.parameter,
        &p.roles.local,
        &p.roles.annotation,
    ] {
        s.extend(list.iter().cloned());
    }
    s
}

#[test]
fn every_fine_kind_is_mentioned_or_allowed() {
    let profiles = common::profiles();
    let mut decided: BTreeSet<(String, String)> = BTreeSet::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for crate_dir in [
        "model-treesitter",
        "model-lang-rust",
        "model-lang-typescript",
    ] {
        for name in kind_names(crate_dir) {
            seen.insert(name.clone());
            let mut languages: Vec<String> = PREFIXES
                .iter()
                .filter(|(p, _)| name.starts_with(p))
                .map(|(_, l)| l.to_string())
                .collect();
            if ATTACHED.contains(&name.as_str()) {
                languages.extend(languages_defining(&name));
            }
            for language in languages {
                let profile = profiles.get(Some(&language));
                assert_eq!(profile.language, language, "no profile for `{language}`");
                if mentioned(profile).contains(&name) {
                    continue;
                }
                let allowed = ALLOWED.iter().any(|(l, k, _)| *l == language && *k == name);
                assert!(
                    allowed,
                    "fine kind `{name}` ({language}) is neither in the `{language}` profile \
                     nor in the allow-list of this test: decide its role"
                );
                decided.insert((language, name.clone()));
            }
        }
    }
    // An allow-list entry for a kind that no longer exists, or that the
    // profile now mentions, is stale.
    for (language, kind, _) in ALLOWED.iter() {
        assert!(
            seen.contains(*kind),
            "allow-list: `{kind}` no longer exists"
        );
        assert!(
            decided.contains(&(language.to_string(), kind.to_string())),
            "allow-list: `{kind}` ({language}) is now mentioned by the profile or not checked"
        );
    }
}
