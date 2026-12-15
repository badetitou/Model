use std::path::{Path, PathBuf};
use std::sync::Mutex;

use protobuf::Message;
use scip::types::{Document, Index, Occurrence};

use model_core::{EntityKind as K, Provenance, RelationKind as R};
use model_index::{CustomIndex, IndexOptions, Reindex};
use model_link::Unmapped;

use crate::{BuildOptions, IndexOrigin, build, outermost};

fn tree(tag: &str, files: &[(&str, &str)]) -> PathBuf {
    let d = std::env::temp_dir().join(format!("model-build-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    for (f, text) in files {
        let p = d.join(f);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    d
}

/// Never runs an indexer: tests only use the `index.scip` they write.
fn offline() -> BuildOptions {
    BuildOptions {
        index: IndexOptions {
            reindex: Reindex::Never,
            timeout_secs: 1,
            ..IndexOptions::default()
        },
        cache: None,
        ..BuildOptions::default()
    }
}

fn occ(symbol: &str, range: Vec<i32>, roles: i32) -> Occurrence {
    Occurrence {
        symbol: symbol.into(),
        range,
        symbol_roles: roles,
        ..Default::default()
    }
}

fn write_index(dir: &Path, docs: Vec<(&str, Vec<Occurrence>)>) {
    write_index_by(dir, None, docs);
}

fn write_index_by(dir: &Path, tool: Option<&str>, docs: Vec<(&str, Vec<Occurrence>)>) {
    let mut idx = Index::new();
    if let Some(t) = tool {
        let mut meta = scip::types::Metadata::new();
        meta.tool_info.mut_or_insert_default().name = t.into();
        idx.metadata = protobuf::MessageField::some(meta);
    }
    for (path, occs) in docs {
        let mut d = Document::new();
        d.relative_path = path.into();
        d.occurrences = occs;
        idx.documents.push(d);
    }
    std::fs::write(dir.join("index.scip"), idx.write_to_bytes().unwrap()).unwrap();
}

const A_JAVA: &str = "package app;\n\nclass A {\n    void run() { go(); }\n    void go() { }\n}\n";
const APP_TS: &str = "export class App {\n  start() { this.stop(); }\n  stop() { }\n}\n";

#[test]
fn outermost_roots() {
    let p = |s: &str| PathBuf::from(s);
    assert_eq!(
        outermost(vec![p("b/c"), p("a"), p("b"), p("a")]),
        [p("a"), p("b")]
    );
    assert_eq!(outermost(vec![p("x"), p("")]), [p("")]);
}

#[test]
fn tree_sitter_only() {
    let d = tree(
        "ts-only",
        &[
            ("backend/pom.xml", ""),
            ("backend/src/A.java", A_JAVA),
            ("frontend/package.json", "{}"),
            ("frontend/src/app.ts", APP_TS),
        ],
    );
    let opts = BuildOptions {
        scip: false,
        ..offline()
    };
    let b = build(&d, &opts, &|_| {}).unwrap();
    assert!(b.indexes.is_empty());
    assert_eq!(b.extracted.len(), 1);
    assert!(b.extracted[0].1, "relations resolved by name");
    let m = &b.model;
    let run = m.by_key("model java . . app/A#run().").unwrap();
    assert_eq!(run.file(), Some("backend/src/A.java"));
    let calls: Vec<_> = run.targets(&R::Calls).map(|e| e.name()).collect();
    assert_eq!(calls, ["go"]);
    assert!(
        m.by_key("model typescript . . frontend/src/`app.ts`/App#start().")
            .is_some()
    );
    assert!(
        m.relations()
            .all(|r| r.provenance() == Provenance::TreeSitter)
    );
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn index_in_a_sub_project_is_linked_onto_tree_sitter_entities() {
    let d = tree(
        "sub-index",
        &[
            ("backend/pom.xml", ""),
            ("backend/src/A.java", A_JAVA),
            ("frontend/package.json", "{}"),
            ("frontend/src/app.ts", APP_TS),
        ],
    );
    let sym = |s: &str| format!("semanticdb maven m 1 app/{s}");
    // Paths relative to backend/, where scip-java runs.
    write_index(
        &d.join("backend"),
        vec![(
            "src/A.java",
            vec![
                occ(&sym("A#"), vec![2, 6, 7], 1),
                occ(&sym("A#run()."), vec![3, 9, 12], 1),
                occ(&sym("A#go()."), vec![4, 9, 11], 1),
                occ(&sym("A#go()."), vec![3, 17, 19], 0),
            ],
        )],
    );
    let progress = Mutex::new(Vec::new());
    let b = build(&d, &offline(), &|p| progress.lock().unwrap().push(p.step)).unwrap();
    assert!(b.warnings.is_empty(), "{:?}", b.warnings);

    assert_eq!(b.indexes.len(), 1, "scip-typescript has no index here");
    let r = &b.indexes[0];
    assert_eq!(
        (r.indexer, r.root.as_path()),
        ("scip-java", Path::new("backend"))
    );
    assert_eq!(
        (r.origin.clone(), r.unmapped),
        (IndexOrigin::Reused, Unmapped::Lift)
    );
    assert_eq!(r.link.mapped, 3);

    let m = &b.model;
    let run = m.by_key(&sym("A#run().")).unwrap();
    assert_eq!(run.file(), Some("backend/src/A.java"));
    let calls: Vec<_> = run
        .outgoing()
        .filter(|r| r.kind() == &R::Calls)
        .map(|r| (r.to().name(), r.provenance(), r.sites().len()))
        .collect();
    assert_eq!(
        calls,
        [("go", Provenance::Scip, 1)],
        "Java relations come from SCIP only"
    );
    // TypeScript has no index: its relations are tree-sitter's.
    let start = m
        .by_key("model typescript . . frontend/src/`app.ts`/App#start().")
        .unwrap();
    assert_eq!(
        start
            .targets(&R::Calls)
            .map(|e| e.name())
            .collect::<Vec<_>>(),
        ["stop"]
    );
    let steps = progress.into_inner().unwrap();
    assert_eq!(steps.first(), Some(&"detecting"));
    assert_eq!(steps.last(), Some(&"done"));
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn languages_without_grammar_get_a_scip_only_model() {
    let d = tree(
        "go",
        &[
            ("go.mod", "module example.com/hello\n"),
            ("main.go", "package main\n\nfunc main() {}\n"),
        ],
    );
    write_index(
        &d,
        vec![(
            "main.go",
            vec![occ(
                "scip-go gomod example.com/hello v1 `example.com/hello`/main().",
                vec![2, 5, 9],
                1,
            )],
        )],
    );
    let b = build(&d, &offline(), &|_| {}).unwrap();
    assert!(b.extracted.is_empty());
    assert_eq!(b.indexes[0].unmapped, Unmapped::Create);
    let main = b
        .model
        .by_key("scip-go gomod example.com/hello v1 `example.com/hello`/main().")
        .unwrap();
    assert_eq!((main.kind(), main.file()), (K::Method, Some("main.go")));
    assert_eq!(main.language().map(|l| l.as_str()), Some("go"));
    let _ = std::fs::remove_dir_all(&d);
}

/// vscode's case: one `index.scip` by scip-typescript at a root that also
/// has Java and Go files. It is linked once, by its own indexer.
#[test]
fn an_index_is_only_used_by_the_indexer_that_wrote_it() {
    let d = tree(
        "shared-root",
        &[
            ("pom.xml", ""),
            ("package.json", "{}"),
            ("src/A.java", A_JAVA),
            ("src/app.ts", APP_TS),
            ("tools/main.go", "package main\n\nfunc main() {}\n"),
        ],
    );
    let ts = |s: &str| format!("scip-typescript npm app 1 src/`app.ts`/{s}");
    write_index_by(
        &d,
        Some("scip-typescript"),
        vec![("src/app.ts", vec![occ(&ts("App#"), vec![0, 13, 16], 1)])],
    );
    let b = build(&d, &offline(), &|_| {}).unwrap();
    let used: Vec<_> = b.indexes.iter().map(|r| r.indexer).collect();
    assert_eq!(used, ["scip-typescript"], "Go has no go.mod: not indexed");
    assert_eq!(b.indexes[0].link.mapped, 1);
    assert!(b.model.by_key(&ts("App#")).is_some());
    // Java relations are then resolved by tree-sitter.
    let java = b
        .extracted
        .iter()
        .find(|e| e.0.contains(&"java".to_string()))
        .unwrap();
    assert!(java.1, "{:?}", b.extracted);
    assert!(b.model.of_kind(K::Method).all(|m| m.language().is_some()));
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn language_filter_and_missing_root() {
    let d = tree("filter", &[("a/A.java", A_JAVA), ("b/app.ts", APP_TS)]);
    let opts = BuildOptions {
        languages: Some(vec!["typescript".into()]),
        ..offline()
    };
    let b = build(&d, &opts, &|_| {}).unwrap();
    assert_eq!(b.model.languages().len(), 1);
    assert!(
        b.model
            .entities()
            .all(|e| e.file().is_none_or(|f| f.ends_with(".ts")))
    );
    assert!(build(&d.join("nope"), &opts, &|_| {}).is_err());
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn pharo_is_extracted_without_a_grammar_or_indexer() {
    let d = tree(
        "pharo",
        &[
            ("src/.properties", "{ #format : #tonel }"),
            ("src/package.st", "Package { #name : 'App' }"),
            (
                "src/App/A.class.st",
                "Class { #name : #A, #superclass : #Object, #package : 'App' }\nA >> go [ ^ self stop ]\nA >> stop [ ^ 1 ]\n",
            ),
        ],
    );
    let opts = BuildOptions {
        scip: false,
        ..offline()
    };
    let b = build(&d, &opts, &|_| {}).unwrap();
    assert!(b.warnings.is_empty(), "{:?}", b.warnings);
    assert!(b.indexes.is_empty());
    assert!(b.extracted.is_empty(), "Pharo has no tree-sitter grammar");
    let stats = b.pharo.expect("Pharo frontend did not run");
    assert_eq!(stats.files, 1);
    assert_eq!(stats.classes, 1);
    assert_eq!(stats.methods, 2);
    assert_eq!(stats.sends_resolved, 1);
    assert_eq!(stats.calls, 1);

    let m = &b.model;
    let go = m.by_key("model pharo . . A#go().").unwrap();
    assert_eq!(go.file(), Some("src/App/A.class.st"));
    let targets: Vec<_> = go.targets(&R::Calls).map(|e| e.name()).collect();
    assert_eq!(targets, ["stop"]);
    assert!(
        m.relations()
            .all(|r| r.provenance() == Provenance::Frontend)
    );
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn facade_exposes_generic_analyses() {
    let d = tree("analysis", &[("A.java", A_JAVA)]);
    let opts = BuildOptions {
        scip: false,
        ..offline()
    };
    let b = build(&d, &opts, &|_| {}).unwrap();

    let metrics = crate::analysis::Metrics::default();
    let out = crate::analysis::run(&metrics, &b.model).unwrap();
    assert_eq!(out.entities, b.model.entity_count());
    assert_eq!(crate::Analysis::name(&metrics), "metrics");
    assert!(out.relations_by_kind.contains_key("calls"));
    let _ = std::fs::remove_dir_all(&d);
}

fn sh_git(dir: &Path, args: &[&str]) {
    let ok = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(args)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    assert!(ok, "git {args:?}");
}

fn json(b: &crate::Build) -> String {
    serde_json::to_string(&b.model).unwrap()
}

#[test]
fn cached_fragments_skip_extraction_and_give_the_same_model() {
    let files = [
        (
            "src/a/A.java",
            "package a;\npublic class A { void m() { new B().n(); } }",
        ),
        ("src/a/B.java", "package a;\npublic class B { void n() {} }"),
    ];
    let root = tree("fragments", &files);
    sh_git(&root, &["init", "-q"]);
    let cache = root.join("frag-cache");
    let opts = BuildOptions {
        scip: false,
        fragment_cache_dir: Some(cache.clone()),
        ..offline()
    };
    let uncached = build(
        &root,
        &BuildOptions {
            fragment_cache_dir: None,
            ..opts.clone()
        },
        &|_| {},
    )
    .unwrap();
    assert_eq!(uncached.fragments.extracted, 2);

    let first = build(&root, &opts, &|_| {}).unwrap();
    assert_eq!((first.fragments.reused, first.fragments.extracted), (0, 2));
    let second = build(&root, &opts, &|_| {}).unwrap();
    assert_eq!(
        (second.fragments.reused, second.fragments.extracted),
        (2, 0)
    );
    assert_eq!(json(&uncached), json(&first));
    assert_eq!(json(&first), json(&second));

    // One edited file: only its fragment is read again.
    std::fs::write(
        root.join("src/a/B.java"),
        "package a;\npublic class B { void n() {} void o() {} }",
    )
    .unwrap();
    let third = build(&root, &opts, &|_| {}).unwrap();
    assert_eq!((third.fragments.reused, third.fragments.extracted), (1, 1));
    let fresh = build(
        &root,
        &BuildOptions {
            fragment_cache_dir: None,
            ..opts
        },
        &|_| {},
    )
    .unwrap();
    assert_eq!(json(&third), json(&fresh));
    assert!(json(&third).contains("o()"));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn incremental_checkout_reuses_fragments_and_updates_cross_file_relations() {
    let root = tree(
        "incremental-checkout",
        &[
            ("A.java", "class A { void run() { new B().go(); } }"),
            ("B.java", "class B { void go() {} }"),
            ("Gone.java", "class Gone {}"),
        ],
    );
    sh_git(&root, &["init", "-q"]);
    sh_git(&root, &["add", "."]);
    sh_git(
        &root,
        &["-c", "commit.gpgsign=false", "commit", "-qm", "before"],
    );
    let opts = BuildOptions {
        scip: false,
        ..offline()
    };
    let mut inc = crate::IncrementalBuild::new(&root, opts.clone(), &|_| {}).unwrap();
    assert_eq!(inc.build().fragments.extracted, 3);
    let old = json(inc.build());
    let noop = inc.update(&|_| panic!("no-op must not build")).unwrap();
    assert!(!noop.rebuilt);
    assert!(noop.files.is_empty());
    assert!(noop.changes.is_empty());
    assert_eq!(noop.fragments, Default::default());

    std::fs::write(root.join("B.java"), "class B { void stop() {} }").unwrap();
    std::fs::remove_file(root.join("Gone.java")).unwrap();
    std::fs::write(root.join("New.java"), "class New {}").unwrap();
    sh_git(&root, &["add", "-A"]);
    sh_git(
        &root,
        &["-c", "commit.gpgsign=false", "commit", "-qm", "after"],
    );
    sh_git(&root, &["checkout", "-q", "HEAD~1"]);
    assert!(
        !inc.update(&|_| {}).unwrap().rebuilt,
        "same content at old commit"
    );
    sh_git(&root, &["checkout", "-q", "-"]);

    let update = inc.update(&|_| {}).unwrap();
    assert_eq!(update.files.added, ["New.java"]);
    assert_eq!(update.files.removed, ["Gone.java"]);
    assert_eq!(update.files.modified, ["B.java"]);
    assert_eq!(
        (update.fragments.reused, update.fragments.extracted),
        (1, 2)
    );
    assert_eq!(
        (update.enrichments.reused, update.enrichments.extracted),
        (1, 2)
    );
    assert!(
        update
            .changes
            .entities
            .added
            .iter()
            .any(|k| k.contains("stop()"))
    );
    assert!(
        update
            .changes
            .entities
            .removed
            .iter()
            .any(|k| k.contains("go()"))
    );
    assert!(
        update
            .changes
            .relations_removed
            .iter()
            .any(|r| r.kind == R::Calls)
    );
    assert_eq!(
        json(inc.build()),
        json(&build(&root, &opts, &|_| {}).unwrap())
    );
    assert!(!inc.update(&|_| {}).unwrap().rebuilt);
    assert!(
        !root.join(".git/model").exists(),
        "no incremental state on disk"
    );

    sh_git(&root, &["checkout", "-q", "HEAD~1"]);
    let back = inc.update(&|_| {}).unwrap();
    assert_eq!((back.fragments.reused, back.fragments.extracted), (1, 2));
    assert_eq!(json(inc.build()), old);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn incremental_scip_requires_fresh_semantics_and_errors_are_retryable() {
    let root = tree(
        "incremental-scip",
        &[
            ("pom.xml", ""),
            ("A.java", A_JAVA),
            (".gitignore", "*.scip\n"),
        ],
    );
    sh_git(&root, &["init", "-q"]);
    let sym = |s: &str| format!("semanticdb maven m 1 app/{s}");
    let docs = |method: &str| {
        vec![(
            "A.java",
            vec![
                occ(&sym("A#"), vec![2, 6, 7], 1),
                occ(&sym("A#run()."), vec![3, 9, 12], 1),
                occ(&sym(&format!("A#{method}().")), vec![4, 9, 11], 1),
                occ(&sym(&format!("A#{method}().")), vec![3, 17, 19], 0),
            ],
        )]
    };
    write_index(&root, docs("go"));
    let mut inc = crate::IncrementalBuild::new(&root, offline(), &|_| {}).unwrap();
    let old = json(inc.build());
    std::fs::write(root.join("A.java"), A_JAVA.replace("go", "to")).unwrap();
    let error = inc.update(&|_| {}).unwrap_err();
    assert!(error.to_string().contains("was not refreshed"), "{error:#}");
    assert_eq!(json(inc.build()), old, "failure preserves previous model");

    write_index(&root, docs("to"));
    let update = inc.update(&|_| {}).unwrap();
    assert_eq!(update.fragments.extracted, 1);
    assert!(update.changes.entities.added.contains(&sym("A#to().")));
    assert!(update.changes.entities.removed.contains(&sym("A#go().")));
    assert!(update.changes.relations_added.iter().any(|r| {
        r.kind == R::Calls && r.to == sym("A#to().") && r.provenance == Provenance::Scip
    }));
    assert_eq!(
        json(inc.build()),
        json(&build(&root, &offline(), &|_| {}).unwrap())
    );
    assert!(!inc.update(&|_| {}).unwrap().rebuilt);

    // Index-only updates must not parse any source, including ignored indexes.
    let mut changed = docs("to");
    changed[0].1.push(occ(&sym("A#run()."), vec![4, 17, 20], 0));
    write_index(&root, changed);
    let update = inc.update(&|_| {}).unwrap();
    assert_eq!(update.files.modified, ["index.scip"]);
    assert_eq!(
        (update.fragments.reused, update.fragments.extracted),
        (1, 0)
    );
    assert!(!update.changes.relations_added.is_empty());
    std::fs::write(root.join("index.scip"), [0xff]).unwrap();
    let before_error = json(inc.build());
    assert!(
        inc.update(&|_| {}).is_err(),
        "corrupt index must not silently degrade"
    );
    assert_eq!(json(inc.build()), before_error);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn incremental_tolerates_non_utf8_sources() {
    let root = tree("incremental-latin1", &[("A.java", "class A {}")]);
    sh_git(&root, &["init", "-q"]);
    let opts = BuildOptions {
        scip: false,
        ..offline()
    };
    let mut inc = crate::IncrementalBuild::new(&root, opts, &|_| {}).unwrap();
    std::fs::write(root.join("B.java"), b"// caf\xe9\nclass B {}").unwrap();
    let update = inc.update(&|_| {}).unwrap();
    assert_eq!(update.files.added, ["B.java"]);
    assert!(
        update
            .changes
            .entities
            .added
            .iter()
            .any(|k| k.contains("B#"))
    );
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn incremental_working_tree_additions_ignore_changes_and_empty_project() {
    let root = tree("incremental-untracked", &[("A.java", "class A {}")]);
    sh_git(&root, &["init", "-q"]);
    let opts = BuildOptions {
        scip: false,
        ..offline()
    };
    let mut inc = crate::IncrementalBuild::new(&root, opts.clone(), &|_| {}).unwrap();
    std::fs::write(root.join("B.java"), "class B {}").unwrap();
    let update = inc.update(&|_| {}).unwrap();
    assert_eq!(update.files.added, ["B.java"]);
    assert_eq!(
        (update.fragments.reused, update.fragments.extracted),
        (1, 1)
    );
    std::fs::write(root.join(".gitignore"), "B.java\n").unwrap();
    let update = inc.update(&|_| {}).unwrap();
    assert_eq!(update.files.removed, ["B.java"]);
    assert!(
        update
            .changes
            .entities
            .removed
            .iter()
            .any(|k| k.contains("B#"))
    );
    assert_eq!(
        json(inc.build()),
        json(&build(&root, &opts, &|_| {}).unwrap())
    );
    std::fs::remove_file(root.join("A.java")).unwrap();
    inc.update(&|_| {}).unwrap();
    assert_eq!(inc.model().entity_count(), 0);
    assert!(!inc.update(&|_| {}).unwrap().rebuilt);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn incremental_enrichers_reuse_facts_and_refresh_generated_inheritance() {
    let root = tree(
        "incremental-enrichers",
        &[
            (".gitignore", "target/\n"),
            ("A.java", "class A implements Api { public void run() {} }"),
            (
                "target/generated-sources/Api.java",
                "interface Api { @GetMapping(\"/old\") void run(); }",
            ),
            ("app.ts", "export class App { run() { fetch('/old'); } }"),
            (
                "app.py",
                "from flask import Flask\napp = Flask(__name__)\n@app.get('/old')\ndef run(): pass\n",
            ),
        ],
    );
    sh_git(&root, &["init", "-q"]);
    let opts = BuildOptions {
        scip: false,
        ..offline()
    };
    let mut inc = crate::IncrementalBuild::new(&root, opts.clone(), &|_| {}).unwrap();
    assert_eq!(
        json(inc.build()),
        json(&build(&root, &opts, &|_| {}).unwrap())
    );
    assert!(inc.model().entities().any(|e| e.name() == "GET /old"));

    for (path, old, new, parsed_fragments) in [
        ("app.ts", "/old", "/new-ts", 1),
        ("target/generated-sources/Api.java", "/old", "/new-java", 0),
        ("app.py", "/old", "/new-python", 1),
    ] {
        let text = std::fs::read_to_string(root.join(path)).unwrap();
        std::fs::write(root.join(path), text.replace(old, new)).unwrap();
        let update = inc.update(&|_| {}).unwrap();
        assert_eq!(update.files.modified, [path]);
        assert_eq!(update.fragments.extracted, parsed_fragments);
        assert_eq!(update.fragments.reused, 3 - parsed_fragments);
        assert_eq!(
            (update.enrichments.reused, update.enrichments.extracted),
            (3, 1)
        );
        assert!(
            inc.model().entities().any(|e| e.name().contains(new)),
            "updated HTTP fact {new} missing"
        );
        assert_eq!(
            json(inc.build()),
            json(&build(&root, &opts, &|_| {}).unwrap())
        );
    }
    assert!(!inc.update(&|_| {}).unwrap().rebuilt);
    std::fs::remove_dir_all(&root).unwrap();
}

// ---- user-supplied index command (a fake `sh` script, no real indexer) ----

/// A SCIP index (bytes) for `A.java`, written by `tool`.
fn a_java_index_bytes(scratch: &Path, tool: &str) -> PathBuf {
    let sym = |s: &str| format!("semanticdb maven m 1 app/{s}");
    let dir = scratch.join("fake-index");
    std::fs::create_dir_all(&dir).unwrap();
    write_index_by(
        &dir,
        Some(tool),
        vec![(
            "src/A.java",
            vec![
                occ(&sym("A#"), vec![2, 6, 7], 1),
                occ(&sym("A#run()."), vec![3, 9, 12], 1),
                occ(&sym("A#go()."), vec![4, 9, 11], 1),
                occ(&sym("A#go()."), vec![3, 17, 19], 0),
            ],
        )],
    );
    dir.join("index.scip")
}

fn custom_opts(reindex: Reindex, timeout: u64, command: &str) -> BuildOptions {
    let mut o = offline();
    o.index.reindex = reindex;
    o.index.timeout_secs = timeout;
    o.index.set_custom(CustomIndex::new("java", command));
    o
}

/// A markerless Java project (no pom.xml) with a nested marker that the
/// built-in indexer would have tried to build; the scratch dir (outside the
/// analysed root) holds the fake index.
fn markerless(tag: &str) -> (PathBuf, PathBuf) {
    let d = tree(
        tag,
        &[
            ("src/A.java", A_JAVA),
            ("third_party/lib/pom.xml", ""),
            ("third_party/lib/L.java", "class L {}\n"),
        ],
    );
    let scratch =
        std::env::temp_dir().join(format!("model-build-{tag}-scratch-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&scratch);
    std::fs::create_dir_all(&scratch).unwrap();
    (d, scratch)
}

fn runs(d: &Path) -> usize {
    std::fs::read_to_string(d.join("runs.log")).map_or(0, |s| s.lines().count())
}

#[test]
fn custom_command_runs_at_the_markerless_root_and_is_linked() {
    let (d, scratch) = markerless("custom-run");
    let fake = a_java_index_bytes(&scratch, "some-make-wrapper");
    // Records its working directory and expanded placeholders; the output
    // file is written where {output} says.
    let cmd = format!(
        "pwd > ran-in.txt; echo $MODEL_INDEX_OUTPUT {{output}} {{root}} > args.txt; echo x >> runs.log; cp '{}' {{output}}",
        fake.display()
    );
    let b = build(&d, &custom_opts(Reindex::IfMissing, 20, &cmd), &|_| {}).unwrap();
    assert!(b.warnings.is_empty(), "{:?}", b.warnings);
    assert_eq!(b.indexes.len(), 1, "{:?}", b.indexes);
    let r = &b.indexes[0];
    assert_eq!(r.root, Path::new(""));
    assert!(r.custom);
    assert_eq!(r.origin, IndexOrigin::Indexed);
    assert_eq!(r.link.mapped, 3);
    let canon = d.canonicalize().unwrap();
    let pwd = std::fs::read_to_string(d.join("ran-in.txt")).unwrap();
    assert_eq!(Path::new(pwd.trim()).canonicalize().unwrap(), canon);
    let args = std::fs::read_to_string(d.join("args.txt")).unwrap();
    assert!(args.starts_with("index.scip index.scip "), "{args}");
    assert!(args.trim_end().ends_with(d.to_str().unwrap()), "{args}");
    // Java relations come from SCIP; the nested pom.xml triggered nothing.
    let run = b.model.by_key("semanticdb maven m 1 app/A#run().").unwrap();
    assert_eq!(
        run.outgoing()
            .filter(|r| r.kind() == &R::Calls)
            .map(|r| r.provenance())
            .collect::<Vec<_>>(),
        [Provenance::Scip]
    );
    assert_eq!(runs(&d), 1);
    let _ = std::fs::remove_dir_all(&d);
    let _ = std::fs::remove_dir_all(&scratch);
}

#[test]
fn custom_command_reuse_and_staleness() {
    let (d, scratch) = markerless("custom-reuse");
    let fake = a_java_index_bytes(&scratch, "scip-java");
    let cmd = format!("echo x >> runs.log; cp '{}' {{output}}", fake.display());
    // Never: a hand-made index at a markerless root is used, nothing runs.
    std::fs::copy(&fake, d.join("index.scip")).unwrap();
    let b = build(&d, &custom_opts(Reindex::Never, 20, &cmd), &|_| {}).unwrap();
    assert_eq!(b.indexes.len(), 1);
    assert_eq!(b.indexes[0].origin, IndexOrigin::Reused);
    assert_eq!(runs(&d), 0);
    // Without the command the same root has no project: nothing is used.
    let b = build(&d, &offline(), &|_| {}).unwrap();
    assert!(b.indexes.is_empty());
    // IfStale: up to date -> reused; a newer source -> the command reruns.
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(100);
    let set = |p: &Path, t| {
        std::fs::File::options()
            .write(true)
            .open(p)
            .unwrap()
            .set_modified(t)
            .unwrap();
    };
    set(
        &d.join("index.scip"),
        old + std::time::Duration::from_secs(50),
    );
    for f in ["src/A.java", "third_party/lib/L.java"] {
        set(&d.join(f), old);
    }
    let b = build(&d, &custom_opts(Reindex::IfStale, 20, &cmd), &|_| {}).unwrap();
    assert_eq!(b.indexes[0].origin, IndexOrigin::Reused);
    assert_eq!(runs(&d), 0);
    set(&d.join("src/A.java"), std::time::SystemTime::now());
    let b = build(&d, &custom_opts(Reindex::IfStale, 20, &cmd), &|_| {}).unwrap();
    assert_eq!(b.indexes[0].origin, IndexOrigin::Indexed);
    assert_eq!(runs(&d), 1);
    // The tool that wrote the index is not checked for a custom command.
    let b = build(&d, &custom_opts(Reindex::Always, 20, &cmd), &|_| {}).unwrap();
    assert_eq!(b.indexes[0].origin, IndexOrigin::Indexed);
    assert_eq!(runs(&d), 2);
    let _ = std::fs::remove_dir_all(&d);
    let _ = std::fs::remove_dir_all(&scratch);
}

#[test]
fn incremental_deletion_forces_reindex_without_newer_sources() {
    let (root, scratch) = markerless("incremental-reindex");
    std::fs::write(root.join(".gitignore"), "runs.log\n*.scip\n").unwrap();
    sh_git(&root, &["init", "-q"]);
    let fake = a_java_index_bytes(&scratch, "scip-java");
    let cmd = format!("echo x >> runs.log; cp '{}' {{output}}", fake.display());
    std::fs::copy(&fake, root.join("index.scip")).unwrap();
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(100);
    for path in ["src/A.java", "third_party/lib/L.java"] {
        std::fs::File::options()
            .write(true)
            .open(root.join(path))
            .unwrap()
            .set_modified(old)
            .unwrap();
    }
    let mut inc =
        crate::IncrementalBuild::new(&root, custom_opts(Reindex::IfStale, 20, &cmd), &|_| {})
            .unwrap();
    assert_eq!(runs(&root), 0);
    std::fs::remove_file(root.join("third_party/lib/L.java")).unwrap();
    let update = inc.update(&|_| {}).unwrap();
    assert_eq!(
        runs(&root),
        1,
        "deletion invalidates SCIP independently of mtimes"
    );
    assert_eq!(inc.build().indexes[0].origin, IndexOrigin::Indexed);
    assert_eq!(update.fragments.extracted, 0);
    assert_eq!(update.fragments.reused, 1);
    assert!(
        update
            .changes
            .entities
            .removed
            .iter()
            .any(|k| k.ends_with("L#"))
    );
    assert!(!inc.update(&|_| {}).unwrap().rebuilt);
    assert_eq!(runs(&root), 1);
    std::fs::remove_dir_all(&root).unwrap();
    std::fs::remove_dir_all(&scratch).unwrap();
}

#[test]
fn custom_command_failures_fall_back_to_tree_sitter() {
    let (d, scratch) = markerless("custom-fail");
    let go = |cmd: &str, timeout: u64| {
        let b = build(&d, &custom_opts(Reindex::Always, timeout, cmd), &|_| {}).unwrap();
        assert!(b.indexes.is_empty(), "{:?}", b.indexes);
        // Tree-sitter still gives entities and name-resolved relations.
        assert!(b.model.by_key("model java . . app/A#run().").is_some());
        assert!(b.extracted.iter().any(|e| e.1));
        b.warnings
    };
    let w = go("echo compiling; echo 'boom: no rule' >&2; exit 2", 20);
    assert!(
        w.len() == 1
            && w[0].contains("custom index command failed")
            && w[0].contains("boom: no rule"),
        "{w:?}"
    );
    assert!(w[0].contains("run it there by hand"), "{w:?}");
    let w = go("definitely-not-a-program-xyz", 20);
    assert!(
        w[0].contains("failed") && w[0].contains("exit 127"),
        "{w:?}"
    );
    let w = go("true", 20);
    assert!(w[0].contains("succeeded but wrote no index.scip"), "{w:?}");
    let t = std::time::Instant::now();
    let w = go("sleep 30", 1);
    assert!(w[0].contains("timed out after 1 s"), "{w:?}");
    assert!(t.elapsed() < std::time::Duration::from_secs(15));
    let _ = std::fs::remove_dir_all(&d);
    let _ = std::fs::remove_dir_all(&scratch);
}

#[test]
fn custom_command_leaves_other_languages_and_cache_tags_apart() {
    let (d, scratch) = markerless("custom-other");
    std::fs::create_dir_all(d.join("web/src")).unwrap();
    std::fs::write(d.join("web/package.json"), "{}").unwrap();
    std::fs::write(d.join("web/src/app.ts"), APP_TS).unwrap();
    let fake = a_java_index_bytes(&scratch, "scip-java");
    std::fs::copy(&fake, d.join("index.scip")).unwrap();
    let b = build(&d, &custom_opts(Reindex::Never, 20, "false"), &|_| {}).unwrap();
    // TypeScript keeps its built-in indexer (a root of its own, no index
    // here), so only the Java job exists.
    assert_eq!(b.indexes.len(), 1);
    assert_eq!(b.indexes[0].indexer, "scip-java");
    let a = CustomIndex::new("java", "make a").cache_tag();
    assert_ne!(a, model_index::for_language("java").unwrap().cache_tag());
    assert_ne!(a, CustomIndex::new("java", "make b").cache_tag());
    let _ = std::fs::remove_dir_all(&d);
    let _ = std::fs::remove_dir_all(&scratch);
}

fn plain() -> BuildOptions {
    BuildOptions {
        scip: false,
        ..offline()
    }
}

#[test]
fn update_paths_matches_a_full_update() {
    let files = [
        ("A.java", "class A { void run() { new B().go(); } }"),
        ("B.java", "class B { void go() {} }"),
        ("Gone.java", "class Gone {}"),
        ("sub/D.java", "class D {}"),
    ];
    let (full_root, paths_root) = (tree("paths-full", &files), tree("paths-given", &files));
    let mut full = crate::IncrementalBuild::new(&full_root, plain(), &|_| {}).unwrap();
    let mut given = crate::IncrementalBuild::new(&paths_root, plain(), &|_| {}).unwrap();
    for root in [&full_root, &paths_root] {
        std::fs::write(root.join("B.java"), "class B { void go2() {} }").unwrap();
        std::fs::write(root.join("C.java"), "class C {}").unwrap();
        std::fs::remove_file(root.join("Gone.java")).unwrap();
        std::fs::write(root.join("sub/E.java"), "class E {}").unwrap();
    }
    let a = full.update(&|_| {}).unwrap();
    // Relative, absolute, a removal and a whole directory.
    let b = given
        .update_paths(
            &[
                PathBuf::from("B.java"),
                paths_root.canonicalize().unwrap().join("C.java"),
                PathBuf::from("Gone.java"),
                PathBuf::from("sub"),
                PathBuf::from("node_modules/ignored.java"),
            ],
            &|_| {},
        )
        .unwrap();
    assert_eq!(a.files, b.files);
    assert_eq!(a.changes, b.changes);
    assert_eq!(json(full.build()), json(given.build()));
    assert!(
        !given.update_paths::<&str>(&[], &|_| {}).unwrap().rebuilt,
        "nothing reported, nothing to do"
    );
    let error = given
        .update_paths(&["../outside.java"], &|_| {})
        .unwrap_err();
    assert_eq!(error.code(), "factory.invalid_path");
    for r in [full_root, paths_root] {
        std::fs::remove_dir_all(r).unwrap();
    }
}

#[test]
fn unsettled_files_are_rehashed_even_when_size_and_mtime_match() {
    let root = tree("racy", &[("A.java", "class A {}")]);
    let mut inc = crate::IncrementalBuild::new(&root, plain(), &|_| {}).unwrap();
    // Same size, written within the timestamp granularity of the last scan.
    let mtime = std::fs::metadata(root.join("A.java"))
        .unwrap()
        .modified()
        .unwrap();
    std::fs::write(root.join("A.java"), "class Z {}").unwrap();
    std::fs::File::options()
        .write(true)
        .open(root.join("A.java"))
        .unwrap()
        .set_modified(mtime)
        .unwrap();
    let update = inc.update(&|_| {}).unwrap();
    assert_eq!(update.files.modified, ["A.java"]);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn settled_files_skip_hashing_on_a_no_change_update() {
    let root = tree("settled", &[("A.java", "class A {}")]);
    let past = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
    let touch = |text: &str| {
        std::fs::write(root.join("A.java"), text).unwrap();
        std::fs::File::options()
            .write(true)
            .open(root.join("A.java"))
            .unwrap()
            .set_modified(past)
            .unwrap();
    };
    touch("class A {}");
    let mut inc = crate::IncrementalBuild::new(&root, plain(), &|_| {}).unwrap();
    // Same size and mtime on a settled file: the pre-check trusts the old id
    // (this is the documented trade-off that makes the no-change path cheap).
    touch("class B {}");
    assert!(inc.update(&|_| {}).unwrap().files.is_empty());
    // A different size is always noticed.
    touch("class Bigger {}");
    assert_eq!(inc.update(&|_| {}).unwrap().files.modified, ["A.java"]);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn incremental_fragment_cache_survives_a_restart_and_ignores_corruption() {
    let root = tree(
        "inc-cache",
        &[
            ("A.java", "class A { void run() { new B().go(); } }"),
            ("B.java", "class B { void go() {} }"),
        ],
    );
    let cache = tree("inc-cache-dir", &[]);
    let opts = BuildOptions {
        fragment_cache_dir: Some(cache.clone()),
        ..plain()
    };
    let first = crate::IncrementalBuild::new(&root, opts.clone(), &|_| {}).unwrap();
    assert_eq!(first.build().fragments.extracted, 2);
    let second = crate::IncrementalBuild::new(&root, opts.clone(), &|_| {}).unwrap();
    let stats = second.build().fragments;
    assert_eq!((stats.reused, stats.extracted), (2, 0));
    assert_eq!(json(first.build()), json(second.build()));

    // Corrupt every entry: they are parsed again, never an error.
    for e in walk(&cache) {
        std::fs::write(e, b"not json").unwrap();
    }
    let third = crate::IncrementalBuild::new(&root, opts, &|_| {}).unwrap();
    assert_eq!(third.build().fragments.extracted, 2);
    assert_eq!(json(first.build()), json(third.build()));
    for d in [root, cache] {
        std::fs::remove_dir_all(d).unwrap();
    }
}

#[test]
fn a_fragment_cache_inside_the_root_is_not_an_input() {
    let root = tree(
        "inc-cache-inside",
        &[
            ("A.java", "class A { void run() { new B().go(); } }"),
            ("B.java", "class B { void go() {} }"),
        ],
    );
    // Neither git-ignored nor created yet: the build fills it as it runs.
    let cache = root.join(".model-cache");
    let opts = BuildOptions {
        fragment_cache_dir: Some(cache.clone()),
        ..plain()
    };
    let mut inc = crate::IncrementalBuild::new(&root, opts, &|_| {}).unwrap();
    assert!(cache.is_dir(), "the cache was never written");
    assert!(inc.update(&|_| {}).unwrap().files.is_empty());
    let cached = walk(&cache).pop().unwrap();
    let rel = cached.strip_prefix(&root).unwrap().to_path_buf();
    assert!(inc.update_paths(&[rel], &|_| {}).unwrap().files.is_empty());
    std::fs::remove_dir_all(&root).unwrap();
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            out.extend(walk(&p));
        } else {
            out.push(p);
        }
    }
    out
}

fn listing(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = walk(dir)
        .into_iter()
        .map(|p| p.strip_prefix(dir).unwrap().display().to_string())
        .collect();
    v.sort();
    v
}

#[test]
fn indexes_go_to_the_output_directory_and_leave_the_tree_untouched() {
    let (d, scratch) = markerless("index-dir");
    let fake = a_java_index_bytes(&scratch, "scip-java");
    let out = scratch.join("indexes");
    let cmd = format!("cp '{}' {{output}}", fake.display());
    let mut opts = custom_opts(Reindex::IfMissing, 20, &cmd);
    opts.index.output_dir = Some(out.clone());
    let before = listing(&d);
    let b = build(&d, &opts, &|_| {}).unwrap();
    assert!(b.warnings.is_empty(), "{:?}", b.warnings);
    assert_eq!(b.indexes[0].origin, IndexOrigin::Indexed);
    assert_eq!(b.indexes[0].link.mapped, 3);
    assert_eq!(listing(&d), before, "the analysed tree was modified");
    let written = listing(&out);
    assert_eq!(written.len(), 1, "{written:?}");
    assert!(written[0].ends_with("/scip-java-root.scip"), "{written:?}");

    // Second build reuses the index from there (the command is not run again).
    let b = build(&d, &opts, &|_| {}).unwrap();
    assert_eq!(b.indexes[0].origin, IndexOrigin::Reused);

    // The same project analysed from another checkout gets its own file.
    let other = tree("index-dir-other", &[("src/A.java", A_JAVA)]);
    build(&other, &opts, &|_| {}).unwrap();
    assert_eq!(listing(&out).len(), 2);
    for p in [d, other, scratch] {
        let _ = std::fs::remove_dir_all(p);
    }
}

#[test]
fn a_fresh_index_left_in_the_tree_is_read_not_rewritten() {
    let (d, scratch) = markerless("index-dir-intree");
    let fake = a_java_index_bytes(&scratch, "scip-java");
    std::fs::copy(&fake, d.join("index.scip")).unwrap();
    let mut opts = custom_opts(Reindex::IfStale, 20, "exit 1");
    opts.index.output_dir = Some(scratch.join("indexes"));
    let before = listing(&d);
    let b = build(&d, &opts, &|_| {}).unwrap();
    assert_eq!(b.indexes[0].origin, IndexOrigin::Reused);
    assert_eq!(listing(&d), before);
    assert!(!scratch.join("indexes").exists());
    for p in [d, scratch] {
        let _ = std::fs::remove_dir_all(p);
    }
}

#[test]
fn incremental_builds_keep_indexes_out_of_the_tree() {
    let (d, scratch) = markerless("index-dir-inc");
    let fake = a_java_index_bytes(&scratch, "scip-java");
    let cmd = format!(
        "cp '{}' {{output}}; echo x >> '{}/runs.log'",
        fake.display(),
        scratch.display()
    );
    let mut opts = custom_opts(Reindex::IfStale, 20, &cmd);
    opts.index.output_dir = Some(scratch.join("indexes"));
    let before = listing(&d);
    let mut inc = crate::IncrementalBuild::new(&d, opts, &|_| {}).unwrap();
    assert_eq!(inc.build().indexes[0].origin, IndexOrigin::Indexed);
    assert!(!inc.update(&|_| {}).unwrap().rebuilt);
    std::fs::write(d.join("src/A.java"), format!("{A_JAVA}\n")).unwrap();
    let update = inc.update(&|_| {}).unwrap();
    assert!(update.rebuilt);
    assert_eq!(runs(&scratch), 2, "a changed source refreshes the index");
    assert_eq!(listing(&d), {
        let mut v = before;
        v.sort();
        v
    });
    for p in [d, scratch] {
        let _ = std::fs::remove_dir_all(p);
    }
}

#[test]
fn rust_is_modelled_by_tree_sitter_without_an_index() {
    let d = tree(
        "rust-ts",
        &[
            ("Cargo.toml", "[package]\nname = \"x\"\n"),
            (
                "src/lib.rs",
                "pub trait T { fn t(&self); }\npub struct S;\nimpl T for S { fn t(&self) { go() } }\nfn go() {}\n",
            ),
        ],
    );
    let b = build(&d, &plain(), &|_| {}).unwrap();
    assert!(b.indexes.is_empty());
    let key = |k: &str| format!("model rust . . src/`lib.rs`/{k}");
    assert_eq!(
        b.model.by_key(&key("S#")).map(|e| e.kind()),
        Some(K::Struct)
    );
    let t = b.model.by_key(&key("S:t().")).unwrap();
    assert!(t.outgoing().any(|r| r.kind() == &R::Calls));
    assert!(t.outgoing().any(|r| r.kind() == &R::Overrides));
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn fingerprints_are_opt_in_and_never_share_cached_fragments() {
    let root = tree(
        "fingerprints",
        &[
            (
                "src/a/A.java",
                "package a;\npublic class A { int m(int x) { int t = x + 1; return t * 2; } }",
            ),
            (
                "src/a/Calc.class.st",
                "Class { #name : #Calc, #superclass : #Object, #package : 'App' }\nCalc >> twice: x [ ^ x * 2 ]\n",
            ),
        ],
    );
    sh_git(&root, &["init", "-q"]);
    let cache = root.join("frag-cache");
    let off = BuildOptions {
        scip: false,
        fragment_cache_dir: Some(cache.clone()),
        ..offline()
    };
    let on = BuildOptions {
        fingerprints: true,
        ..off.clone()
    };
    assert!(!BuildOptions::default().fingerprints);
    let has_fp = |b: &crate::Build, name: &str| {
        b.model
            .entities()
            .find(|e| e.name() == name)
            .is_some_and(|e| e.props().contains_key(model_core::FINGERPRINT_PROP))
    };

    let first_off = build(&root, &off, &|_| {}).unwrap();
    assert!(!has_fp(&first_off, "m") && !has_fp(&first_off, "twice:"));
    // The fingerprint build does not reuse the cache filled without them.
    let first_on = build(&root, &on, &|_| {}).unwrap();
    assert_eq!(first_on.fragments.reused, 0);
    assert!(has_fp(&first_on, "m") && has_fp(&first_on, "A"));
    assert!(has_fp(&first_on, "twice:") && has_fp(&first_on, "Calc"));
    // Both are then served from their own entries, with the same models.
    let second_on = build(&root, &on, &|_| {}).unwrap();
    assert_eq!(second_on.fragments.extracted, 0);
    assert_eq!(json(&first_on), json(&second_on));
    let second_off = build(&root, &off, &|_| {}).unwrap();
    assert_eq!(second_off.fragments.extracted, 0);
    assert_eq!(json(&first_off), json(&second_off));
    assert!(!json(&second_off).contains("src.fp"));
    // The incremental build honours the option.
    let inc = crate::IncrementalBuild::new(&root, on, &|_| {}).unwrap();
    assert!(has_fp(inc.build(), "m"));
    let _ = std::fs::remove_dir_all(&root);
}

/// A rust-analyzer index of `(path, [(fn name, line, source line length)])`
/// functions, each defined on one line of its file.
/// One function: name, line, length of that line.
type RustFn<'a> = (&'a str, i32, i32);

fn write_rust_index(dir: &Path, files: &[(&str, &[RustFn])]) {
    let mut idx = Index::new();
    let mut meta = scip::types::Metadata::new();
    meta.tool_info.mut_or_insert_default().name = "rust-analyzer".into();
    idx.metadata = protobuf::MessageField::some(meta);
    for (path, fns) in files {
        let mut d = Document::new();
        d.relative_path = (*path).into();
        for (name, line, len) in *fns {
            let symbol = format!("rust-analyzer cargo probe 0.1.0 {name}().");
            let mut o = occ(&symbol, vec![*line, 7, 7 + name.len() as i32], 1);
            o.enclosing_range = vec![*line, 0, *line, *len];
            d.occurrences.push(o);
            let mut info = scip::types::SymbolInformation::new();
            info.symbol = symbol;
            info.kind = scip::types::symbol_information::Kind::Function.into();
            d.symbols.push(info);
        }
        idx.documents.push(d);
    }
    std::fs::write(dir.join("index.scip"), idx.write_to_bytes().unwrap()).unwrap();
}

#[test]
fn incremental_builds_fingerprint_rust_through_the_snapshot() {
    let a = "pub fn add(a: i32, b: i32) -> i32 { a + b }\n";
    let b1 = "pub fn same(a: i32, b: i32) -> i32 { a + b }\n";
    let b2 = "pub fn same(a: i32, b: i32) -> i32 { a + b }\npub fn sub(a: i32, b: i32) -> i32 { a - b }\n";
    let root = tree(
        "rust-fp-inc",
        &[
            ("Cargo.toml", "[package]\nname = \"probe\"\n"),
            ("src/a.rs", a),
            ("src/b.rs", b1),
            (".gitignore", "*.scip\n"),
        ],
    );
    sh_git(&root, &["init", "-q"]);
    let len = |s: &str| s.lines().next().unwrap().len() as i32;
    write_rust_index(
        &root,
        &[
            ("src/a.rs", &[("add", 0, len(a))]),
            ("src/b.rs", &[("same", 0, len(b1))]),
        ],
    );
    let on = BuildOptions {
        fingerprints: true,
        ..offline()
    };
    let fp = |b: &crate::Build, name: &str| {
        b.model
            .entities()
            .find(|e| e.name() == name)
            .and_then(|e| e.props().get(model_core::FINGERPRINT_PROP).cloned())
    };
    let one_shot = build(&root, &on, &|_| {}).unwrap();
    assert!(fp(&one_shot, "add").is_some());

    let mut inc = crate::IncrementalBuild::new(&root, on.clone(), &|_| {}).unwrap();
    assert_eq!(json(inc.build()), json(&one_shot));
    assert_eq!(fp(inc.build(), "add"), fp(inc.build(), "same"));

    // Only b.rs changes (a function is added); a.rs is not lexed again.
    std::fs::write(root.join("src/b.rs"), b2).unwrap();
    write_rust_index(
        &root,
        &[
            ("src/a.rs", &[("add", 0, len(a))]),
            (
                "src/b.rs",
                &[
                    ("same", 0, len(b1)),
                    ("sub", 1, len(b2.lines().nth(1).unwrap())),
                ],
            ),
        ],
    );
    let update = inc.update(&|_| {}).unwrap();
    assert!(update.rebuilt);
    assert!(update.enrichments.reused >= 1, "{:?}", update.enrichments);
    assert!(fp(inc.build(), "sub").is_some());
    assert_ne!(fp(inc.build(), "sub"), fp(inc.build(), "add"));
    let fresh = build(&root, &on, &|_| {}).unwrap();
    assert_eq!(json(inc.build()), json(&fresh));

    // Without the option, nothing is fingerprinted.
    let off = crate::IncrementalBuild::new(&root, offline(), &|_| {}).unwrap();
    assert!(fp(off.build(), "add").is_none());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn refactor_profiles_collects_every_bundled_language() {
    let ids: Vec<&str> = crate::refactor_profiles().iter().map(|(l, _)| *l).collect();
    assert_eq!(ids, ["java", "typescript", "python", "rust", "pharo"]);
    for (language, json) in crate::refactor_profiles() {
        let value: serde_json::Value = serde_json::from_str(json).expect("profile JSON");
        assert_eq!(value["language"], language);
    }
}

const OV_S: &str = "export class S {\n  load() { return 1; }\n  get() { return 2; }\n}\n";
const OV_OTHER: &str = "export class Other {\n  run() { return 3; }\n}\n";

fn override_opts() -> BuildOptions {
    BuildOptions {
        fingerprints: true,
        ..plain()
    }
}

fn keys(m: &crate::Model) -> Vec<String> {
    let mut k: Vec<String> = m.entities().map(|e| e.key().to_string()).collect();
    k.sort();
    k
}

fn override_fixture(tag: &str) -> (PathBuf, crate::IncrementalBuild) {
    let head = OV_S.replace("class S", "class T");
    let root = tree(tag, &[("src/s.ts", &head), ("src/other.ts", OV_OTHER)]);
    let inc = crate::IncrementalBuild::new(&root, override_opts(), &|_| {}).unwrap();
    (root, inc)
}

#[test]
fn no_overrides_gives_the_same_model() {
    let (_root, inc) = override_fixture("ov-none");
    let o = inc.model_with_overrides(&[], &|_| {}).unwrap();
    assert!(model_diff::keyed::changes(inc.model(), &o.model).is_empty());
    assert!(o.report.reparsed.is_empty() && o.report.removed.is_empty());
    assert_eq!(o.report.fragments.extracted, 0);
}

#[test]
fn overriding_a_file_changes_only_its_entities_and_leaves_the_build_alone() {
    let (_root, inc) = override_fixture("ov-rename");
    let before_keys = keys(inc.model());
    let o = inc
        .model_with_overrides(
            &[(PathBuf::from("src/s.ts"), Some(OV_S.as_bytes().to_vec()))],
            &|_| {},
        )
        .unwrap();
    assert_eq!(o.report.reparsed, ["src/s.ts"]);
    assert_eq!(o.report.fragments.extracted, 1);
    let changes = model_diff::keyed::changes(inc.model(), &o.model);
    let moved: Vec<&String> = changes
        .entities
        .added
        .iter()
        .chain(&changes.entities.removed)
        .collect();
    assert!(!moved.is_empty());
    assert!(moved.iter().all(|k| k.contains("s.ts")), "{moved:?}");
    assert!(
        keys(&o.model)
            .iter()
            .any(|k| k.contains("S#") && k.contains("s.ts"))
    );
    assert!(keys(&o.model).iter().any(|k| k.contains("Other")));
    assert_eq!(keys(inc.model()), before_keys, "the build is unchanged");
    // Deterministic.
    let again = inc
        .model_with_overrides(
            &[(PathBuf::from("src/s.ts"), Some(OV_S.as_bytes().to_vec()))],
            &|_| {},
        )
        .unwrap();
    assert_eq!(keys(&again.model), keys(&o.model));
}

#[test]
fn removed_and_added_files() {
    let (root, inc) = override_fixture("ov-add-remove");
    let o = inc
        .model_with_overrides(
            &[
                (PathBuf::from("src/other.ts"), None),
                (
                    PathBuf::from("src/new.ts"),
                    Some(b"export class Fresh {}\n".to_vec()),
                ),
            ],
            &|_| {},
        )
        .unwrap();
    assert_eq!(o.report.removed, ["src/other.ts"]);
    assert_eq!(o.report.reparsed, ["src/new.ts"]);
    let k = keys(&o.model);
    assert!(!k.iter().any(|k| k.contains("Other")), "{k:?}");
    assert!(k.iter().any(|k| k.contains("Fresh")), "{k:?}");
    assert!(!root.join("src/new.ts").exists());
    assert!(keys(inc.model()).iter().any(|k| k.contains("Other")));
}

#[test]
fn overrides_outside_the_root_are_typed_errors() {
    let (_root, inc) = override_fixture("ov-invalid");
    for bad in ["../x.ts", "/abs/x.ts", ""] {
        let e = inc
            .model_with_overrides(&[(PathBuf::from(bad), None)], &|_| {})
            .err()
            .expect("error");
        assert_eq!(e.code(), "factory.invalid_path", "{bad}");
    }
}

#[test]
fn a_stale_scip_document_of_an_overridden_file_is_dropped() {
    let root = tree(
        "ov-scip",
        &[
            ("pom.xml", ""),
            ("A.java", "class A { void go() {} }"),
            ("B.java", "class B {}"),
            (".gitignore", "*.scip\n"),
        ],
    );
    sh_git(&root, &["init", "-q"]);
    let sym = |s: &str| format!("semanticdb maven m 1 app/{s}");
    write_index(
        &root,
        vec![
            ("A.java", vec![occ(&sym("A#"), vec![0, 6, 7], 1)]),
            ("B.java", vec![occ(&sym("B#"), vec![0, 6, 7], 1)]),
        ],
    );
    let inc = crate::IncrementalBuild::new(&root, offline(), &|_| {}).unwrap();
    assert_eq!(inc.build().indexes.len(), 1);
    let o = inc
        .model_with_overrides(
            &[(
                PathBuf::from("A.java"),
                Some(b"class A { void stop() {} }".to_vec()),
            )],
            &|_| {},
        )
        .unwrap();
    assert_eq!(o.report.scip_dropped, ["A.java"]);
    assert!(keys(&o.model).iter().any(|k| k.contains("stop")));
    assert!(keys(&o.model).iter().any(|k| k.contains('B')));
}

#[test]
fn refactoring_detection_between_the_overridden_base_and_the_head_finds_the_rename() {
    let (_root, inc) = override_fixture("ov-refactor");
    let base = inc
        .model_with_overrides(
            &[(PathBuf::from("src/s.ts"), Some(OV_S.as_bytes().to_vec()))],
            &|_| {},
        )
        .unwrap();
    let sources = crate::refactor_profiles();
    let refs: Vec<&str> = sources.iter().map(|(_, j)| *j).collect();
    let engine = model_refactor::Engine::new(
        model_refactor::Profiles::from_json_strs(&refs).expect("profiles"),
    );
    let report = engine.run(&base.model, inc.model());
    let ops: Vec<String> = report
        .steps
        .iter()
        .map(|s| s.operator.0.to_string())
        .collect();
    assert_eq!(ops, ["rename"], "{}", report.to_json(0));
}

fn relations_of(m: &crate::Model) -> Vec<String> {
    let mut v: Vec<String> = m
        .relations()
        .map(|r| {
            format!(
                "{} -{:?}-> {} @{:?}",
                r.from().key(),
                r.kind(),
                r.to().key(),
                r.sites()
            )
        })
        .collect();
    v.sort();
    v
}

fn bytes(s: &str) -> Option<Vec<u8>> {
    Some(s.as_bytes().to_vec())
}

#[test]
fn overrides_are_deterministic_over_entities_and_relations() {
    let (_root, inc) = override_fixture("ov-det");
    let ov = [(PathBuf::from("src/s.ts"), bytes(OV_S))];
    let a = inc.model_with_overrides(&ov, &|_| {}).unwrap();
    let b = inc.model_with_overrides(&ov, &|_| {}).unwrap();
    assert_eq!(keys(&a.model), keys(&b.model));
    assert_eq!(relations_of(&a.model), relations_of(&b.model));
}

#[test]
fn override_paths_are_normalised_and_the_last_entry_wins() {
    let (_root, inc) = override_fixture("ov-norm");
    let o = inc
        .model_with_overrides(
            &[
                (PathBuf::from("src/s.ts"), bytes("export class Early {}\n")),
                (PathBuf::from("./src/s.ts"), bytes(OV_S)),
            ],
            &|_| {},
        )
        .unwrap();
    assert_eq!(o.report.reparsed, ["src/s.ts"]);
    let k = keys(&o.model);
    assert!(k.iter().any(|k| k.contains("S#")), "{k:?}");
    assert!(!k.iter().any(|k| k.contains("Early")), "{k:?}");
}

#[test]
fn an_override_equal_to_the_head_reuses_its_fragment() {
    let (root, inc) = override_fixture("ov-same");
    let head = std::fs::read(root.join("src/s.ts")).unwrap();
    let o = inc
        .model_with_overrides(&[(PathBuf::from("src/s.ts"), Some(head))], &|_| {})
        .unwrap();
    assert_eq!(o.report.fragments.extracted, 0);
    assert!(o.report.fragments.reused >= 2);
    assert_eq!(o.report.reparsed, ["src/s.ts"]);
    assert!(model_diff::keyed::changes(inc.model(), &o.model).is_empty());
}

#[test]
fn enrichers_run_again_on_overridden_files() {
    let root = tree(
        "ov-enrich",
        &[
            ("app.ts", "export class App { run() { return 1; } }\n"),
            (
                "api.py",
                "from flask import Flask\napp = Flask(__name__)\n@app.get('/old')\ndef run(): pass\n",
            ),
        ],
    );
    let inc = crate::IncrementalBuild::new(&root, plain(), &|_| {}).unwrap();
    let has = |m: &crate::Model, name: &str| m.entities().any(|e| e.name() == name);
    assert!(has(inc.model(), "GET /old"));
    assert!(!has(inc.model(), "GET /new"));
    let o = inc
        .model_with_overrides(
            &[
                (
                    PathBuf::from("app.ts"),
                    bytes("export class App { run() { fetch('/x'); } }\n"),
                ),
                (
                    PathBuf::from("api.py"),
                    bytes(
                        "from flask import Flask\napp = Flask(__name__)\n@app.get('/new')\ndef run(): pass\n",
                    ),
                ),
            ],
            &|_| {},
        )
        .unwrap();
    assert!(has(&o.model, "GET /x"), "{:?}", keys(&o.model));
    assert!(has(&o.model, "GET /new"));
    assert!(!has(&o.model, "GET /old"));
    assert!(!has(inc.model(), "GET /x"));
    assert!(o.report.warnings.is_empty(), "{:?}", o.report.warnings);
}

#[test]
fn pharo_overrides_are_unsupported() {
    let root = tree(
        "ov-pharo",
        &[
            ("src/.properties", "{ #format : #tonel }"),
            ("src/package.st", "Package { #name : 'App' }"),
            (
                "src/App/A.class.st",
                "Class { #name : #A, #superclass : #Object, #package : 'App' }\nA >> go [ ^ 1 ]\n",
            ),
        ],
    );
    let inc = crate::IncrementalBuild::new(&root, plain(), &|_| {}).unwrap();
    let o = inc
        .model_with_overrides(
            &[(
                PathBuf::from("src/App/A.class.st"),
                bytes(
                    "Class { #name : #A, #superclass : #Object, #package : 'App' }\nA >> other [ ^ 1 ]\n",
                ),
            )],
            &|_| {},
        )
        .unwrap();
    assert_eq!(o.report.unsupported, ["src/App/A.class.st"]);
    assert!(o.report.reparsed.is_empty());
    assert!(keys(&o.model).iter().any(|k| k.contains("go")));
}

#[test]
fn indexed_overrides_keep_other_files_and_fall_back_for_the_overridden_one() {
    let root = tree(
        "ov-scip2",
        &[
            ("pom.xml", ""),
            ("A.java", "class A { void go() {} void run() { go(); } }"),
            ("B.java", "class B { void call(A a) { a.go(); } }"),
            (".gitignore", "*.scip\n"),
        ],
    );
    sh_git(&root, &["init", "-q"]);
    let sym = |s: &str| format!("semanticdb maven m 1 app/{s}");
    write_index(
        &root,
        vec![
            (
                "A.java",
                vec![
                    occ(&sym("A#"), vec![0, 6, 7], 1),
                    occ(&sym("A#go()."), vec![0, 16, 18], 1),
                ],
            ),
            (
                "B.java",
                vec![
                    occ(&sym("B#"), vec![0, 6, 7], 1),
                    occ(&sym("B#call()."), vec![0, 16, 20], 1),
                    occ(&sym("A#go()."), vec![0, 35, 37], 0),
                ],
            ),
        ],
    );
    let inc = crate::IncrementalBuild::new(&root, offline(), &|_| {}).unwrap();
    assert_eq!(inc.build().indexes.len(), 1);

    // No override: the same model.
    let none = inc.model_with_overrides(&[], &|_| {}).unwrap();
    assert_eq!(keys(&none.model), keys(inc.model()));
    assert_eq!(relations_of(&none.model), relations_of(inc.model()));
    assert!(none.report.scip_dropped.is_empty());

    let has = |m: &crate::Model, name: &str| m.entities().any(|e| e.name() == name);
    // Overridden: A is read by tree-sitter, B keeps its SCIP facts.
    let o = inc
        .model_with_overrides(
            &[(PathBuf::from("A.java"), bytes("class A { void stop() {} }"))],
            &|_| {},
        )
        .unwrap();
    // B still references the old `go`, which stays a symbol without a file.
    assert!(has(&o.model, "stop"));
    assert!(
        o.model
            .entities()
            .filter(|e| e.name() == "go")
            .all(|e| e.file() != Some("A.java"))
    );
    assert!(has(&o.model, "call") && has(&o.model, "B"));
    assert!(
        o.model
            .entities()
            .filter(|e| e.name() == "call")
            .all(|e| e.file() == Some("B.java"))
    );
    assert!(
        relations_of(&o.model)
            .iter()
            .any(|r| r.contains("call()") && r.contains("go()")),
        "{:?}",
        relations_of(&o.model)
    );

    // Absent file: its SCIP document goes with it.
    let gone = inc
        .model_with_overrides(&[(PathBuf::from("A.java"), None)], &|_| {})
        .unwrap();
    assert_eq!(gone.report.removed, ["A.java"]);
    assert!(!has(&gone.model, "stop") && !has(&gone.model, "run"));
    assert!(has(&gone.model, "call"));

    // Added file on an indexed project: tree-sitter reads it.
    let added = inc
        .model_with_overrides(
            &[(
                PathBuf::from("C.java"),
                bytes("class C { void fresh() {} }"),
            )],
            &|_| {},
        )
        .unwrap();
    assert_eq!(added.report.reparsed, ["C.java"]);
    assert!(has(&added.model, "fresh") && has(&added.model, "go"));
    assert!(added.report.scip_dropped.is_empty());
}

#[test]
fn rust_overrides_under_a_rust_analyzer_index_fall_back_to_tree_sitter() {
    let a = "pub fn add(a: i32, b: i32) -> i32 { a + b }\n";
    let b = "pub fn same(a: i32, b: i32) -> i32 { a + b }\n";
    let root = tree(
        "ov-rust",
        &[
            ("Cargo.toml", "[package]\nname = \"probe\"\n"),
            ("src/a.rs", a),
            ("src/b.rs", b),
            (".gitignore", "*.scip\n"),
        ],
    );
    sh_git(&root, &["init", "-q"]);
    let len = |s: &str| s.lines().next().unwrap().len() as i32;
    write_rust_index(
        &root,
        &[
            ("src/a.rs", &[("add", 0, len(a))]),
            ("src/b.rs", &[("same", 0, len(b))]),
        ],
    );
    let inc = crate::IncrementalBuild::new(&root, offline(), &|_| {}).unwrap();
    assert_eq!(inc.build().indexes.len(), 1);
    let has = |m: &crate::Model, name: &str| m.entities().any(|e| e.name() == name);
    assert!(has(inc.model(), "same"));

    let none = inc.model_with_overrides(&[], &|_| {}).unwrap();
    assert_eq!(keys(&none.model), keys(inc.model()));

    let o = inc
        .model_with_overrides(
            &[(
                PathBuf::from("src/b.rs"),
                bytes("pub fn renamed(a: i32) -> i32 { a }\n"),
            )],
            &|_| {},
        )
        .unwrap();
    assert_eq!(o.report.reparsed, ["src/b.rs"]);
    assert!(o.report.unsupported.is_empty(), "{:?}", o.report);
    assert_eq!(o.report.scip_dropped, ["src/b.rs"]);
    assert!(has(&o.model, "renamed") && !has(&o.model, "same"));
    assert!(has(&o.model, "add"));
    let renamed = o.model.entities().find(|e| e.name() == "renamed").unwrap();
    assert_eq!(renamed.file(), Some("src/b.rs"));

    // An added Rust file is read too.
    let added = inc
        .model_with_overrides(
            &[(PathBuf::from("src/c.rs"), bytes("pub fn fresh() {}\n"))],
            &|_| {},
        )
        .unwrap();
    assert_eq!(added.report.reparsed, ["src/c.rs"]);
    assert!(has(&added.model, "fresh") && has(&added.model, "same"));
}
