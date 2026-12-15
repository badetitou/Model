//! Structural checks: layering, language neutrality, profiles, catalogue.

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use model_refactor::ops::{Catalogue, catalogue};
use model_refactor::{Error, Profile, Profiles};

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).expect("read dir") {
        let p = entry.expect("entry").path();
        if p.is_dir() {
            rust_files(&p, out);
        } else if p.extension().is_some_and(|e| e == "rs") {
            out.push(p);
        }
    }
    out.sort();
}

fn src() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src")
}

fn ops_src() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../model-refactor-ops/src")
}

#[test]
fn ops_never_import_engine_detect_or_json() {
    let mut files = Vec::new();
    rust_files(&ops_src().join("ops"), &mut files);
    assert!(files.len() >= 10, "ops files not found: {files:?}");
    let forbidden = ["engine", "detect", "json"];
    for f in files {
        let text = fs::read_to_string(&f).expect("read");
        for (n, line) in text.lines().enumerate() {
            let code = line.split("//").next().unwrap_or("");
            let flat: String = code.split_whitespace().collect();
            for w in forbidden {
                let direct = flat.contains(&format!("crate::{w}"))
                    || flat.contains(&format!("super::super::{w}"));
                let grouped = flat.find("crate::{").is_some_and(|i| {
                    let group = &flat[i..];
                    let group = &group[..group.find('}').unwrap_or(group.len())];
                    group
                        .split(|c: char| !c.is_alphanumeric() && c != '_')
                        .any(|t| t == w)
                });
                assert!(
                    !direct && !grouped,
                    "{}:{}: `{}` imports `{w}`",
                    f.display(),
                    n + 1,
                    line.trim()
                );
            }
        }
    }
}

#[test]
fn src_names_no_language_and_no_fine_kind() {
    let mut files = Vec::new();
    rust_files(&src(), &mut files);
    rust_files(&ops_src(), &mut files);
    let words = ["java", "typescript", "python", "pharo", "rust"];
    let prefixes = ["rust.", "pharo.", "ts.", "python.", "java."];
    for f in files {
        let text = fs::read_to_string(&f).expect("read");
        for (n, line) in text.lines().enumerate() {
            let lower = line.to_lowercase();
            for t in lower.split(|c: char| !c.is_alphanumeric() && c != '.' && c != '_') {
                let t = t.trim_matches('.');
                assert!(
                    !words.contains(&t) && !prefixes.iter().any(|p| t.starts_with(p)),
                    "{}:{}: names a language or a fine kind (`{t}`): {}",
                    f.display(),
                    n + 1,
                    line.trim()
                );
            }
        }
    }
}

#[test]
fn bundled_profiles_load() {
    let p = common::profiles();
    let langs: Vec<_> = p.languages().map(|p| p.language.as_str()).collect();
    assert_eq!(langs, ["java", "pharo", "python", "rust", "typescript"]);
    let rust = p.get(Some("rust"));
    assert!(rust.is_member_container("rust.impl"));
    assert!(rust.is_attached_to_type("rust.impl"));
    assert_eq!(p.get(Some("pharo")).props.move_props, ["pharo.package"]);
    assert!(p.get(Some("typescript")).reflective_for("rename"));
    assert!(!p.get(Some("java")).reflective_for("rename"));
    assert!(matches!(
        p.get(Some("pharo")).signature.source,
        model_refactor::profile::SignatureSource::ArityFromName(ref s) if s == ":"
    ));
    assert!(p.to_diff_options().rules["rust"].ordinal);
}

#[test]
fn profile_with_an_unknown_field_is_an_error() {
    let ok = r#"{ "language": "x", "version": 1 }"#;
    assert!(Profile::from_json_str(ok).is_ok());
    for bad in [
        r#"{ "language": "x", "version": 1, "typo": 1 }"#,
        r#"{ "language": "x", "version": 1, "keys": { "ordnal": true } }"#,
        r#"{ "language": "x", "version": 1, "roles": { "member_containers": [] } }"#,
        r#"{ "language": "x", "version": 1, "props": { "move_prop": [] } }"#,
        r#"{ "language": "x", "version": 1, "signature": { "source": "sideways" } }"#,
        r#"{ "language": "x" }"#,
        r#"not json"#,
    ] {
        let err = Profiles::from_json_strs(&[bad]).expect_err(bad);
        assert_eq!(err.code(), "refactor.profile", "{bad}");
    }
    let err =
        Profiles::from_json_strs(&[r#"{ "language": "", "version": 1 }"#]).expect_err("empty");
    assert!(matches!(err, Error::Invalid { .. }));
}

#[test]
fn signature_sources_parse() {
    for (json, ok) in [
        (r#"{ "source": "parameters" }"#, true),
        (r#"{ "source": "none" }"#, true),
        (r#"{ "source": { "arity_from_name": ":" } }"#, true),
        (r#"{ "source": { "arity_from_name": ":", "x": 1 } }"#, false),
    ] {
        let doc = format!(r#"{{ "language": "x", "version": 1, "signature": {json} }}"#);
        assert_eq!(Profile::from_json_str(&doc).is_ok(), ok, "{json}");
    }
}

#[test]
fn catalogue_lists_every_operator_with_exact_aliases() {
    let c = catalogue();
    let ids: Vec<&str> = c.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "rename",
            "move-member",
            "move-type",
            "move-file",
            "move-namespace",
            "move-and-rename",
            "change-signature",
            "pull-up-member",
            "push-down-member",
            "extract-supertype",
            "collapse-hierarchy",
            "extract-callable",
            "inline-callable",
            "extract-and-move-callable",
            "move-and-inline-callable",
            "extract-type",
            "inline-type",
            "change-declared-type",
            "change-modifier",
            "change-annotation",
            "change-supertype",
            "encapsulate-field",
            "introduce-parameter-object",
        ]
    );
    let implemented: Vec<&str> = c
        .iter()
        .filter(|e| e.implemented)
        .map(|e| e.id.as_str())
        .collect();
    assert_eq!(
        implemented,
        [
            "rename",
            "move-member",
            "move-type",
            "move-file",
            "move-namespace",
            "move-and-rename",
            "change-signature",
            "pull-up-member",
            "push-down-member",
            "extract-supertype",
            "collapse-hierarchy",
            "extract-callable",
            "inline-callable",
            "extract-and-move-callable",
            "move-and-inline-callable",
            "extract-type",
            "inline-type",
            "change-declared-type",
            "change-modifier",
            "change-annotation",
            "change-supertype",
            "encapsulate-field",
            "introduce-parameter-object",
        ]
    );
    let names = |id: &str, cat: Catalogue| -> Vec<&str> {
        c.iter()
            .find(|e| e.id.as_str() == id)
            .expect("entry")
            .aliases
            .iter()
            .filter(|a| a.catalogue == cat)
            .map(|a| a.name)
            .collect()
    };
    assert!(names("rename", Catalogue::RefactoringMiner).contains(&"Rename Package"));
    assert_eq!(names("rename", Catalogue::RefDiff), ["Rename"]);
    assert_eq!(names("move-type", Catalogue::Opdyke), ["move class"]);
    assert!(names("move-file", Catalogue::Fowler2).is_empty());
    assert_eq!(
        names("move-and-rename", Catalogue::RefactoringMiner),
        [
            "Move and Rename Class",
            "Move and Rename Method",
            "Move and Rename Attribute"
        ]
    );
    assert!(
        names("pull-up-member", Catalogue::Opdyke).contains(&"move member variable to superclass")
    );
    assert!(names("extract-callable", Catalogue::RefDiff).contains(&"Extract Method/Function"));
}

#[test]
fn reflective_and_operator_keys_are_validated_at_load() {
    for bad in [
        r#"{ "language": "x", "version": 1, "reflective": { "renme": true } }"#,
        r#"{ "language": "x", "version": 1, "operators": { "move-typ": { "enabled": false } } }"#,
        r#"{ "language": "x", "version": 1, "operators": { "rename": { "enable": false } } }"#,
        r#"{ "language": "x", "version": 1, "roles": { "member_container": [{ "kind": "k", "identity_props": [] }] } }"#,
    ] {
        assert!(Profiles::from_json_strs(&[bad]).is_err(), "{bad}");
    }
    let err = Profiles::from_json_strs(&[
        r#"{ "language": "x", "version": 1, "reflective": { "renme": true } }"#,
    ])
    .expect_err("unknown id");
    assert_eq!(err.code(), "refactor.profile_invalid");
    assert!(err.to_string().contains("`reflective.renme`"), "{err}");
    let ok = r#"{ "language": "x", "version": 1, "reflective": { "rename": true, "move-type": false },
        "operators": { "rename": { "enabled": false } } }"#;
    let p = Profiles::from_json_strs(&[ok]).expect("valid");
    assert!(!p.get(Some("x")).operator_enabled("rename"));
    assert!(p.get(Some("x")).operator_enabled("move-type"));
    // A plug-in operator id is accepted when the caller names it.
    let plugin = r#"{ "language": "x", "version": 1, "operators": { "my-op": { "settings": { "k": 1 } } } }"#;
    assert!(Profiles::from_json_strs(&[plugin]).is_err());
    assert!(Profiles::from_json_strs_with(&[plugin], &["my-op"]).is_ok());
}
