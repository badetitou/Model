//! Builder-made models: noise, determinism, behaviour verdicts and plug-ins.

mod common;

use common::*;
use model_core::{
    EntityKind, LanguageId, Model, ModelBuilder, Provenance, Range, RelationKind, Value,
};
use model_diff::{Facts, diff};
use model_refactor::ops::{
    Alias, Binding, Candidate, Check, Confidence, DetectCx, Edit, Evidence, Explained, Needs,
    Operator, OperatorId, Phase, Plugin, RoleClass, RoleSpec, Side, Tier, Tri,
};
use model_refactor::{Engine, Options, Profiles, Report};

#[derive(Clone)]
struct Ent {
    key: String,
    kind: EntityKind,
    name: String,
    parent: Option<String>,
    file: Option<String>,
    line: u32,
    props: Vec<(String, Value)>,
}

fn ent(
    key: &str,
    kind: EntityKind,
    name: &str,
    parent: Option<&str>,
    file: Option<&str>,
    line: u32,
) -> Ent {
    Ent {
        key: key.to_string(),
        kind,
        name: name.to_string(),
        parent: parent.map(String::from),
        file: file.map(String::from),
        line,
        props: Vec::new(),
    }
}

type Rel = (String, String, RelationKind, Provenance);

fn build(lang: &str, ents: &[Ent], rels: &[Rel]) -> Model {
    let mut b = ModelBuilder::new();
    for e in ents {
        let id = b.entity(&e.key, e.kind, &e.name);
        b.set_language(id, &LanguageId::new(lang));
        if let Some(f) = &e.file {
            b.set_source(
                id,
                f,
                Range::new(e.line, 0, e.line + 1, 0),
                Some(Range::new(e.line, 1, e.line, 2)),
            );
        }
        for (k, v) in &e.props {
            b.set_prop(id, k, v.clone());
        }
    }
    for e in ents {
        if let (Some(p), Some(id)) = (&e.parent, b.get(&e.key)) {
            let parent = b.get(p);
            b.set_parent(id, parent);
        }
    }
    for (from, to, kind, prov) in rels {
        let (Some(f), Some(t)) = (b.get(from), b.get(to)) else {
            continue;
        };
        b.relate(kind, f, t, *prov);
    }
    b.build()
}

/// A TypeScript-keyed project: `dir/file.ts` with a class and two methods,
/// plus a second file in `other/`.
fn project(dir: &str) -> Vec<Ent> {
    let ns = |d: &str| format!("model typescript . . {d}/");
    let file = format!("model typescript . . {dir}/`s.ts`/");
    let class = format!("{file}S#");
    let path = format!("{dir}/s.ts");
    let other_file = "model typescript . . other/`t.ts`/";
    vec![
        ent(&ns(dir), EntityKind::Namespace, dir, None, None, 0),
        ent(&ns("other"), EntityKind::Namespace, "other", None, None, 0),
        ent(
            &file,
            EntityKind::File,
            "s.ts",
            Some(&ns(dir)),
            Some(&path),
            0,
        ),
        ent(&class, EntityKind::Class, "S", Some(&file), Some(&path), 0),
        ent(
            &format!("{class}load()."),
            EntityKind::Method,
            "load",
            Some(&class),
            Some(&path),
            1,
        ),
        ent(
            &format!("{class}get()."),
            EntityKind::Method,
            "get",
            Some(&class),
            Some(&path),
            2,
        ),
        ent(
            other_file,
            EntityKind::File,
            "t.ts",
            Some(&ns("other")),
            Some("other/t.ts"),
            0,
        ),
        ent(
            &format!("{other_file}T#use()."),
            EntityKind::Method,
            "use",
            Some(&format!("{other_file}T#")),
            Some("other/t.ts"),
            1,
        ),
        ent(
            &format!("{other_file}T#"),
            EntityKind::Class,
            "T",
            Some(other_file),
            Some("other/t.ts"),
            0,
        ),
    ]
}

fn project_rels(dir: &str) -> Vec<Rel> {
    vec![(
        "model typescript . . other/`t.ts`/T#use().".to_string(),
        format!("model typescript . . {dir}/`s.ts`/S#load()."),
        RelationKind::Calls,
        Provenance::TreeSitter,
    )]
}

/// Deterministic shuffle (an LCG), no dependency.
fn shuffled<T: Clone>(items: &[T], seed: u64) -> Vec<T> {
    let mut v = items.to_vec();
    let mut x = seed;
    for i in (1..v.len()).rev() {
        x = x
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        v.swap(i, (x >> 33) as usize % (i + 1));
    }
    v
}

fn json(r: &Report) -> String {
    r.to_json(0).to_string()
}

#[test]
fn builder_file_move_is_one_step_and_deterministic_under_shuffled_insertion() {
    let rels_b = project_rels("a");
    let rels_a = project_rels("b");
    let reference = {
        let before = build("typescript", &project("a"), &rels_b);
        let after = build("typescript", &project("b"), &rels_a);
        let r = engine().run(&before, &after);
        assert_eq!(ops(&r), ["move-file"]);
        assert!(r.residual.is_empty(), "{}", r.to_json(0)["residual"]);
        json(&r)
    };
    for seed in [1, 2, 3, 99, 12345] {
        let before = build(
            "typescript",
            &shuffled(&project("a"), seed),
            &shuffled(&rels_b, seed),
        );
        let after = build(
            "typescript",
            &shuffled(&project("b"), seed + 7),
            &shuffled(&rels_a, seed),
        );
        assert_eq!(
            json(&engine().run(&before, &after)),
            reference,
            "seed {seed}"
        );
    }
}

#[test]
fn same_input_twice_gives_byte_identical_json() {
    let before = ts_model(&[(
        "src/a/s.ts",
        "export class S {\n  load() { return 1; }\n}\n",
    )]);
    let after = ts_model(&[(
        "src/b/s.ts",
        "export class S {\n  load() { return 1; }\n}\n",
    )]);
    let e = engine();
    assert_eq!(json(&e.run(&before, &after)), json(&e.run(&before, &after)));
}

#[test]
fn noise_reformat_reorder_and_comments_give_no_step() {
    let ts_before = "export class S {\n  load() { return 1; }\n  get() { return 2; }\n}\n";
    let ts_after = "// header comment\n\nexport class S {\n\n  get() {\n    return 2;\n  }\n\n  load() {\n    return 1;\n  }\n}\n";
    let java_before = "package a;\npublic class A {\n  void m(int x) {}\n  void n() {}\n}\n";
    let java_after = "package a;\n\n// now documented\n/* block */\npublic class A {\n  void n() {}\n\n  // about m\n  void m(int x) {\n  }\n}\n";
    for (path, b, a) in [
        ("src/s.ts", ts_before, ts_after),
        ("src/main/java/a/A.java", java_before, java_after),
    ] {
        let r = engine().run(&ts_model(&[(path, b)]), &ts_model(&[(path, a)]));
        assert!(r.steps.is_empty(), "{path}: {:?}", ops(&r));
        assert!(
            r.residual.is_empty(),
            "{path}: {}",
            r.to_json(0)["residual"]
        );
    }
}

#[test]
fn noise_scip_package_version_bump_gives_no_step() {
    let make = |version: &str| {
        let pkg = format!("semanticdb maven maven/org.x/lib {version} ");
        let a = format!("{pkg}a/A#");
        let m = format!("{pkg}a/A#m().");
        let c = format!("{pkg}a/C#");
        let run = format!("{pkg}a/C#run().");
        let ents = vec![
            ent(&a, EntityKind::Class, "A", None, Some("A.java"), 0),
            ent(&m, EntityKind::Method, "m", Some(&a), Some("A.java"), 1),
            ent(&c, EntityKind::Class, "C", None, Some("C.java"), 0),
            ent(&run, EntityKind::Method, "run", Some(&c), Some("C.java"), 1),
        ];
        build(
            "java",
            &ents,
            &[(run, m, RelationKind::Calls, Provenance::Scip)],
        )
    };
    let before = make("1.0.0");
    let after = make("1.1.0");
    let r = engine().run(&before, &after);
    assert!(r.steps.is_empty());
    assert!(r.residual.is_empty());
    assert_eq!(r.total, 0);
}

/// `a/A` (with a method) referenced by `a/C#run()` through SCIP; the class is
/// renamed to `B`. With `keep_reference` the caller follows.
fn rename_models(keep_reference: bool) -> (Model, Model) {
    let side = |class: &str, referenced: bool| {
        let a = format!("semanticdb maven . . a/{class}#");
        let m = format!("semanticdb maven . . a/{class}#m().");
        let c = "semanticdb maven . . a/C#";
        let run = "semanticdb maven . . a/C#run().";
        let ents = vec![
            ent(
                "semanticdb maven . . a/",
                EntityKind::Namespace,
                "a",
                None,
                None,
                0,
            ),
            ent(
                &a,
                EntityKind::Class,
                class,
                Some("semanticdb maven . . a/"),
                Some("A.java"),
                0,
            ),
            ent(&m, EntityKind::Method, "m", Some(&a), Some("A.java"), 1),
            ent(
                c,
                EntityKind::Class,
                "C",
                Some("semanticdb maven . . a/"),
                Some("C.java"),
                0,
            ),
            ent(run, EntityKind::Method, "run", Some(c), Some("C.java"), 1),
        ];
        let rels: Vec<Rel> = if referenced {
            vec![
                (
                    run.to_string(),
                    m.clone(),
                    RelationKind::Calls,
                    Provenance::Scip,
                ),
                (
                    run.to_string(),
                    a.clone(),
                    RelationKind::References,
                    Provenance::Scip,
                ),
            ]
        } else {
            Vec::new()
        };
        build("java", &ents, &rels)
    };
    (side("A", true), side("B", keep_reference))
}

#[test]
fn rename_is_exact_and_preserves_behaviour_with_resolved_references() {
    let (before, after) = rename_models(true);
    let r = engine().run(&before, &after);
    assert_eq!(ops(&r), ["rename"], "{}", r.to_json(0)["residual"]);
    assert!(r.residual.is_empty());
    let s = &r.steps[0];
    assert_eq!(s.confidence, Confidence::Exact);
    assert!(!s.approximate);
    assert_eq!(s.preserves_behaviour, Tri::True);
    assert!(s.behaviour_reason.contains("resolved"));
    assert!(s.evidence.iter().any(|e| e.kind == "references_retargeted"));
}

#[test]
fn lost_reference_makes_behaviour_false() {
    let (before, after) = rename_models(false);
    let r = engine().run(&before, &after);
    let s = r
        .steps
        .iter()
        .find(|s| s.operator.as_str() == "rename")
        .expect("rename step");
    assert_eq!(s.preserves_behaviour, Tri::False);
    assert!(s.behaviour_reason.contains("no longer reach"));
    // The lost references are what is left.
    assert!(!r.residual.relations_removed.is_empty());
}

#[test]
fn tree_sitter_evidence_makes_a_rename_approximate_and_unknown() {
    let (before, after) = {
        let side = |class: &str| {
            let a = format!("model java . . a/{class}#");
            let m = format!("model java . . a/{class}#m().");
            let ents = vec![
                ent(
                    "model java . . a/",
                    EntityKind::Namespace,
                    "a",
                    None,
                    None,
                    0,
                ),
                ent(
                    &a,
                    EntityKind::Class,
                    class,
                    Some("model java . . a/"),
                    Some("A.java"),
                    0,
                ),
                ent(&m, EntityKind::Method, "m", Some(&a), Some("A.java"), 1),
                ent(
                    "model java . . a/C#",
                    EntityKind::Class,
                    "C",
                    Some("model java . . a/"),
                    Some("C.java"),
                    0,
                ),
                ent(
                    "model java . . a/C#run().",
                    EntityKind::Method,
                    "run",
                    Some("model java . . a/C#"),
                    Some("C.java"),
                    1,
                ),
            ];
            let rels = vec![(
                "model java . . a/C#run().".to_string(),
                a.clone(),
                RelationKind::References,
                Provenance::TreeSitter,
            )];
            build("java", &ents, &rels)
        };
        (side("A"), side("B"))
    };
    let r = engine().run(&before, &after);
    let s = &r.steps[0];
    assert_eq!(s.operator.as_str(), "rename");
    assert!(s.approximate);
    assert_ne!(s.confidence, Confidence::Exact);
    assert_eq!(s.preserves_behaviour, Tri::Unknown);
}

// ---- plug-in ----

/// Renames of callables under a matched type: exactly one callable removed
/// and one added.
struct RenameCallable;

static CALLABLE_ROLES: [RoleSpec; 2] = [
    RoleSpec {
        name: "source",
        side: Side::Before,
        accepts: RoleClass::Callable,
        many: false,
    },
    RoleSpec {
        name: "target",
        side: Side::After,
        accepts: RoleClass::Callable,
        many: false,
    },
];

impl Operator for RenameCallable {
    fn id(&self) -> OperatorId {
        OperatorId("test-rename-callable")
    }
    fn tier(&self) -> Tier {
        Tier::One
    }
    fn phase(&self) -> Phase {
        Phase::Member
    }
    fn roles(&self) -> &'static [RoleSpec] {
        &CALLABLE_ROLES
    }
    fn aliases(&self) -> &'static [Alias] {
        &[]
    }
    fn needs(&self) -> Needs {
        Needs::default()
    }
    fn detect(&self, cx: &DetectCx<'_>) -> Vec<Candidate> {
        let callables =
            |side: Side, set: &std::collections::BTreeSet<String>| -> Vec<(String, String)> {
                set.iter()
                    .filter_map(|k| {
                        let e = cx.facts(side).entity(k)?;
                        (cx.role_class(&e) == RoleClass::Callable)
                            .then(|| (k.clone(), e.parent.unwrap_or_default().to_string()))
                    })
                    .collect()
            };
        let removed = callables(Side::Before, &cx.state.unmatched_before);
        let added = callables(Side::After, &cx.state.unmatched_after);
        let mut out = Vec::new();
        for (b, pb) in &removed {
            let image = cx.state.pairs.get(pb);
            let same: Vec<_> = added.iter().filter(|(_, pa)| Some(pa) == image).collect();
            if let [(a, _)] = same.as_slice() {
                out.push(Candidate {
                    operator: self.id(),
                    binding: Binding::new().with("source", Side::Before, b.clone()).with(
                        "target",
                        Side::After,
                        a.clone(),
                    ),
                    evidence: vec![Evidence::new("only_candidate")],
                    score: 0.7,
                    confidence: Confidence::Likely,
                    approximate: false,
                });
            }
        }
        out
    }
    fn precondition(&self, state: &dyn Facts, b: &Binding) -> Check {
        match b.first("source") {
            Some(s) if state.entity(s).is_some() => Check::Held,
            _ => Check::Failed(vec!["source missing".into()]),
        }
    }
    fn postcondition(&self, after: &dyn Facts, b: &Binding) -> Check {
        match b.first("target") {
            Some(t) if after.entity(t).is_some() => Check::Held,
            _ => Check::Failed(vec!["target missing".into()]),
        }
    }
    fn explains(&self, _cx: &DetectCx<'_>, b: &Binding) -> Explained {
        let mut e = Explained::default();
        if let (Some(s), Some(t)) = (b.first("source"), b.first("target")) {
            e.removed(s);
            e.added(t);
        }
        e
    }
    fn edits(&self, cx: &DetectCx<'_>, b: &Binding) -> Vec<Edit> {
        let (Some(s), Some(t)) = (b.first("source"), b.first("target")) else {
            return Vec::new();
        };
        let name = cx
            .after
            .entity(t)
            .map(|e| e.name.to_string())
            .unwrap_or_default();
        vec![
            Edit::RekeyPrefix {
                from: s.to_string(),
                to: t.to_string(),
            },
            Edit::SetName {
                key: s.to_string(),
                name,
            },
        ]
    }
    fn preserves_behaviour(&self, _cx: &DetectCx<'_>, _b: &Binding) -> (Tri, String) {
        (
            Tri::Unknown,
            "plug-in operators do not check references".into(),
        )
    }
}

struct TestPlugin;

impl Plugin for TestPlugin {
    fn id(&self) -> &'static str {
        "test-plugin"
    }
    fn languages(&self) -> &[&'static str] {
        &[]
    }
    fn operators(&self) -> Vec<Box<dyn Operator>> {
        vec![Box::new(RenameCallable)]
    }
    fn review(&self, _cx: &DetectCx<'_>, candidate: &mut Candidate) {
        candidate.evidence.push(Evidence::new("reviewed"));
    }
}

#[test]
fn plugin_operator_steps_carry_the_plugin_id() {
    let before = ts_model(&[(
        "src/s.ts",
        "export class S {\n  load() { return 1; }\n  get() { return 2; }\n}\n",
    )]);
    let after = ts_model(&[(
        "src/s.ts",
        "export class S {\n  fetch() { return 1; }\n  get() { return 2; }\n}\n",
    )]);
    // Only the file operator runs: nothing explains a renamed method.
    let only = |ids: &[&str]| Options {
        enabled: Some(ids.iter().map(|s| s.to_string()).collect()),
        ..Options::default()
    };
    let without = Engine::new(profiles())
        .with_options(only(&["move-file"]))
        .run(&before, &after);
    assert!(without.steps.is_empty());
    assert!(!without.residual.is_empty());

    let with = Engine::new(profiles())
        .with_options(only(&["move-file", "test-rename-callable"]))
        .with_plugin(Box::new(TestPlugin));
    let r = with.run(&before, &after);
    assert_eq!(
        ops(&r),
        ["test-rename-callable"],
        "{}",
        r.to_json(0)["residual"]
    );
    assert!(r.residual.is_empty());
    let s = &r.steps[0];
    assert_eq!(s.source, "test-plugin");
    let reviewed = s
        .evidence
        .iter()
        .find(|e| e.kind == "reviewed")
        .expect("review evidence");
    assert_eq!(reviewed.source, "test-plugin");
    let json = r.to_json(0);
    assert_eq!(json["steps"]["items"][0]["source"], "test-plugin");
    // Built-in steps keep their source when a plug-in is registered.
    let moved = ts_model(&[(
        "src/t.ts",
        "export class S {\n  load() { return 1; }\n  get() { return 2; }\n}\n",
    )]);
    let r = with.run(&before, &moved);
    assert_eq!(r.steps[0].source, "builtin");
}

#[test]
fn diff_options_come_from_the_profiles() {
    let before = ts_model(&[("src/s.ts", "export class S {\n  load() { return 1; }\n}\n")]);
    let d = diff(&before, &before, &profiles().to_diff_options());
    assert!(d.matching.added.is_empty() && d.matching.removed.is_empty());
    assert!(profiles().to_diff_options().rules["rust"].normalise_impl_generics);
    assert!(profiles().to_diff_options().rules["java"].ignores("comment"));
}

#[test]
fn engine_validation_knows_the_plugin_operator_ids() {
    let plugin = r#"{ "language": "x", "version": 1, "operators": { "test-rename-callable": { "settings": { "k": 1 } } } }"#;
    let unknown = r#"{ "language": "x", "version": 1, "operators": { "nope": {} } }"#;
    // Without the plug-in the id is unknown.
    let profiles = Profiles::from_json_strs_deferred(&[plugin]).expect("parses");
    assert!(Engine::new(profiles.clone()).validate().is_err());
    assert!(Profiles::from_json_strs(&[plugin]).is_err());
    // With the plug-in registered no `_with` variant is needed.
    assert!(
        Engine::new(profiles)
            .with_plugin(Box::new(TestPlugin))
            .validate()
            .is_ok()
    );
    // An id nobody owns still fails; a syntax error fails at parse time.
    let bad = Profiles::from_json_strs_deferred(&[unknown]).expect("parses");
    let err = Engine::new(bad)
        .with_plugin(Box::new(TestPlugin))
        .validate()
        .expect_err("unknown id");
    assert_eq!(err.code(), "refactor.profile_invalid");
    assert!(Profiles::from_json_strs_deferred(&["nope"]).is_err());
}
