//! Source-level round trips: models extracted from in-memory sources.

mod common;

use common::*;
use model_refactor::Report;
use model_refactor::ops::{Confidence, Tri};

const TS_BODY: &str = "export class S {\n  load() { return 1; }\n  get() { return 2; }\n}\n";

fn assert_explained(r: &Report) {
    assert!(
        r.residual.is_empty(),
        "residual: {}",
        r.to_json(0)["residual"]
    );
    assert_eq!(r.explained, r.total);
}

fn only_step(r: &Report) -> &model_refactor::Step {
    assert_eq!(r.steps.len(), 1, "steps: {:?}", ops(r));
    &r.steps[0]
}

#[test]
fn typescript_file_move_is_one_move_file_and_children_follow() {
    let before = ts_model(&[("src/a/s.ts", TS_BODY)]);
    let after = ts_model(&[("src/b/s.ts", TS_BODY)]);
    let r = engine().run(&before, &after);
    assert_eq!(ops(&r), ["move-file"]);
    assert_explained(&r);
    let s = only_step(&r);
    assert_eq!(s.confidence, Confidence::Exact);
    assert!(!s.approximate);
    assert_eq!(s.source, "builtin");
    assert_eq!(s.explains_entities, 10);
    assert_eq!(s.roles[0].file.as_deref(), Some("src/a/s.ts"));
    assert_eq!(s.roles[1].file.as_deref(), Some("src/b/s.ts"));
    // The alternatives dropped in favour of the file move are named.
    let alts: Vec<_> = s
        .evidence
        .iter()
        .filter(|e| e.kind == "alternative")
        .map(|e| e.detail["op"].as_str())
        .collect();
    assert!(alts.contains(&"move-namespace") && alts.contains(&"move-type"));
    // Without fingerprints the bodies are unchecked: nothing is folded.
    assert!(r.spans.is_empty());
    // With them, exact steps fold the lines they explain.
    let r = engine().run(
        &fp_model(&[("src/a/s.ts", TS_BODY)]),
        &fp_model(&[("src/b/s.ts", TS_BODY)]),
    );
    assert!(r.spans.contains_key("src/a/s.ts") && r.spans.contains_key("src/b/s.ts"));
}

#[test]
fn edited_body_of_a_moved_file_is_never_folded() {
    let before = fp_model(&[("src/a/s.ts", "export class S {\n load(){return 1;}\n}\n")]);
    let after = fp_model(&[(
        "src/b/s.ts",
        "export class S {\n load(){return 2;\n doSomethingElse();}\n}\n",
    )]);
    let r = engine().run(&before, &after);
    assert!(
        r.steps
            .iter()
            .all(|s| s.confidence != Confidence::Exact || r.spans.is_empty())
    );
}

#[test]
fn file_move_with_callers_keeps_relations_explained() {
    let user = "import { S } from './a/s';\nexport function f() { return new S().load(); }\n";
    let user_after = user.replace("./a/s", "./b/s");
    let before = ts_model(&[("src/a/s.ts", TS_BODY), ("src/use.ts", user)]);
    let after = ts_model(&[("src/b/s.ts", TS_BODY), ("src/use.ts", &user_after)]);
    assert!(
        !before.relations().next().is_none(),
        "the sources should produce relations"
    );
    let r = engine().run(&before, &after);
    assert_eq!(ops(&r), ["move-file"]);
    assert_explained(&r);
}

#[test]
fn python_module_move() {
    let src = "class C:\n    def f(self, a):\n        return a\n";
    let r = engine().run(
        &ts_model(&[("pkg/m.py", src)]),
        &ts_model(&[("other/m.py", src)]),
    );
    assert_eq!(ops(&r), ["move-file"]);
    assert_explained(&r);
}

#[test]
fn rust_file_move_with_impl_blocks() {
    let src = "pub struct P;\nimpl P { pub fn a(&self) {} }\nimpl Clone for P { fn clone(&self) -> P { P } }\n";
    let r = engine().run(
        &ts_model(&[("src/a/foo.rs", src)]),
        &ts_model(&[("src/b/foo.rs", src)]),
    );
    assert_eq!(ops(&r), ["move-file"]);
    assert_explained(&r);
}

fn java(pkg: &str, class: &str, file: &str, body: &str) -> (String, String) {
    (
        format!("src/main/java/{pkg}/{file}.java"),
        format!("package {pkg};\npublic class {class} {{ {body} }}\n"),
    )
}

const JAVA_OTHER: (&str, &str) = (
    "src/main/java/a/Other.java",
    "package a;\npublic class Other { }\n",
);
const JAVA_BODY: &str = "void m(int x) {} void n() {}";

#[test]
fn java_class_moved_to_another_package_is_move_type() {
    let (p1, s1) = java("a", "A", "A", JAVA_BODY);
    let (p2, s2) = java("b", "A", "A", JAVA_BODY);
    let r = engine().run(
        &ts_model(&[(&p1, &s1), JAVA_OTHER]),
        &ts_model(&[(&p2, &s2), JAVA_OTHER]),
    );
    assert_eq!(ops(&r), ["move-file", "move-type"]);
    assert_explained(&r);
    let mv = &r.steps[1];
    assert_eq!(mv.confidence, Confidence::Exact);
    assert_eq!(mv.roles[0].key, "model java . . a/A#");
    assert_eq!(mv.roles[1].key, "model java . . b/A#");
    assert_eq!(mv.aliases["refactoringminer"], ["Move Class"]);
    assert_eq!(mv.aliases["opdyke"], ["move class"]);
}

#[test]
fn java_class_rename_with_file_rename_is_rename_type() {
    let (p1, s1) = java("a", "A", "A", JAVA_BODY);
    let (p2, s2) = java("a", "B", "B", JAVA_BODY);
    let r = engine().run(
        &ts_model(&[(&p1, &s1), JAVA_OTHER]),
        &ts_model(&[(&p2, &s2), JAVA_OTHER]),
    );
    assert_eq!(ops(&r), ["move-file", "rename"]);
    assert_explained(&r);
    let rename = &r.steps[1];
    // Tree-sitter relations are name-matched: no better than likely.
    assert_eq!(rename.confidence, Confidence::Likely);
    assert_eq!(rename.aliases["refactoringminer"], ["Rename Class"]);
    // Fowler's names are for callables and variables: none applies to a type.
    assert!(!rename.aliases.contains_key("fowler2"));
    assert_eq!(rename.preserves_behaviour, Tri::Unknown);
}

#[test]
fn typescript_class_rename_in_place() {
    let before = ts_model(&[("src/s.ts", TS_BODY)]);
    let after = ts_model(&[("src/s.ts", &TS_BODY.replace("class S", "class T"))]);
    let r = engine().run(&before, &after);
    assert_eq!(ops(&r), ["rename"]);
    assert_explained(&r);
    // Reflective language: never a behaviour verdict.
    assert_eq!(r.steps[0].preserves_behaviour, Tri::Unknown);
    assert!(r.steps[0].behaviour_reason.contains("reflective"));
}

#[test]
fn directory_rename_with_several_files_is_one_move_namespace() {
    let y = "export class Y {\n  z() { return 3; }\n}\n";
    let before = ts_model(&[("src/a/x.ts", TS_BODY), ("src/a/y.ts", y)]);
    let after = ts_model(&[("src/b/x.ts", TS_BODY), ("src/b/y.ts", y)]);
    let r = engine().run(&before, &after);
    assert_eq!(ops(&r), ["move-namespace"]);
    assert_explained(&r);
    assert_eq!(r.steps[0].aliases["refactoringminer"][0], "Move Package");
}

#[test]
fn one_file_of_a_directory_moving_does_not_move_the_directory() {
    let y = "export class Y {\n  z() { return 3; }\n}\n";
    let before = ts_model(&[("src/a/x.ts", TS_BODY), ("src/a/y.ts", y)]);
    let after = ts_model(&[("src/a/y.ts", y), ("src/b/x.ts", TS_BODY)]);
    let r = engine().run(&before, &after);
    assert_eq!(ops(&r), ["move-file"]);
    assert_explained(&r);
}

#[test]
fn type_moved_to_another_file_and_renamed_is_one_composite() {
    let before = ts_model(&[("src/a.ts", TS_BODY), ("src/b.ts", "export const k = 1;\n")]);
    let after = ts_model(&[
        ("src/a.ts", "export const j = 1;\n"),
        ("src/b.ts", &TS_BODY.replace("class S", "class T")),
    ]);
    let r = engine().run(&before, &after);
    let composite = r
        .steps
        .iter()
        .find(|s| s.operator.as_str() == "move-and-rename")
        .expect("a move-and-rename step");
    assert_eq!(
        composite.op.iter().map(|o| o.as_str()).collect::<Vec<_>>(),
        ["move-type", "rename"]
    );
    assert_eq!(
        composite.aliases["refactoringminer"],
        ["Move and Rename Class"]
    );
    assert_eq!(composite.aliases["refdiff"], ["Move and Rename"]);
    assert_eq!(composite.confidence, Confidence::Likely);
}

#[test]
fn pharo_class_moved_to_another_package_is_move_type_through_move_props() {
    let class = |pkg: &str| {
        format!(
            "Class {{\n\t#name : 'Foo',\n\t#superclass : 'Object',\n\t#package : '{pkg}'\n}}\n\n{{ #category : 'x' }}\nFoo >> bar: x [\n\t^ x\n]\n"
        )
    };
    let before = pharo_model(&[("src/P1/Foo.class.st", &class("P1"))]);
    let after = pharo_model(&[("src/P2/Foo.class.st", &class("P2"))]);
    // The keys did not change: the move is a prop delta.
    let d = model_diff::diff(&before, &after, &profiles().to_diff_options());
    assert!(d.matching.added.is_empty() && d.matching.removed.is_empty());
    let r = engine().run(&before, &after);
    assert_eq!(ops(&r), ["move-type"]);
    assert_explained(&r);
    let s = only_step(&r);
    assert_eq!(s.roles[0].key, s.roles[1].key);
    assert!(s.evidence.iter().any(|e| e.kind == "move_prop_changed"));
}

#[test]
fn unrelated_files_are_not_paired() {
    let r = engine().run(
        &ts_model(&[("src/a.ts", "export class A {\n  x() { return 1; }\n}\n")]),
        &ts_model(&[("src/b.ts", "export class B {\n  y() { return 2; }\n}\n")]),
    );
    assert!(r.steps.is_empty(), "{:?}", ops(&r));
    assert!(!r.residual.is_empty());
    assert!(r.explained < r.total);
}

#[test]
fn json_document_has_the_documented_shape() {
    let before = ts_model(&[("src/a/s.ts", TS_BODY)]);
    let after = ts_model(&[("src/b/s.ts", TS_BODY)]);
    let r = engine().run(&before, &after);
    let j = r.to_json(0);
    assert_eq!(j["schema"], "model.refactor/1");
    assert_eq!(j["engine"]["profiles"]["typescript"], 1);
    assert!(j["scope"].as_str().unwrap().starts_with("whole models"));
    assert_eq!(j["steps"]["total"], 1);
    let s = &j["steps"]["items"][0];
    assert_eq!(s["id"], "s1");
    assert_eq!(s["op"], serde_json::json!(["move-file"]));
    assert_eq!(s["tier"], 1);
    assert_eq!(s["roles"]["source"]["side"], "before");
    assert_eq!(s["roles"]["target"]["file"], "src/b/s.ts");
    assert_eq!(s["confidence"], "exact");
    assert_eq!(s["approximate"], false);
    assert_eq!(s["preconditions"], "held");
    assert_eq!(s["preserves_behaviour"], "unknown");
    assert_eq!(s["source"], "builtin");
    assert!(s["depends_on"].as_array().unwrap().is_empty());
    assert_eq!(j["residual"]["entities_added"]["total"], 0);
    assert_eq!(j["coverage"]["explained"], j["coverage"]["total"]);
    let limits: Vec<&str> = j["limits"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|l| l.as_str())
        .collect();
    assert!(limits.iter().any(|l| l.contains("tier 3")));
    let not_looked: Vec<&str> = j["not_looked_for"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|n| n["op"].as_str())
        .collect();
    assert!(not_looked.contains(&"change-signature"));
    assert!(!not_looked.contains(&"move-file"));
    // Cutting the lists keeps the totals.
    let cut = r.to_json(1);
    assert_eq!(cut["steps"]["shown"], 1);
}

#[test]
fn options_enable_operators_and_bound_the_confidence() {
    use model_refactor::Options;
    use model_refactor::ops::Confidence as C;
    let before = ts_model(&[("src/a/s.ts", TS_BODY)]);
    let after = ts_model(&[("src/b/s.ts", TS_BODY)]);
    let only_rename = engine().with_options(Options {
        enabled: Some(["rename".to_string()].into()),
        ..Options::default()
    });
    let r = only_rename.run(&before, &after);
    assert!(r.steps.iter().all(|s| s.operator.as_str() == "rename"));
    assert!(
        r.not_looked_for
            .iter()
            .any(|n| n.op.as_str() == "move-file" && n.reason == "disabled by options")
    );
    let strict = engine().with_options(Options {
        min_confidence: C::Exact,
        ..Options::default()
    });
    let r = strict.run(&before, &after);
    assert!(r.steps.iter().all(|s| s.confidence == C::Exact));
    assert_eq!(ops(&r), ["move-file"]);
}

#[test]
fn rust_struct_moved_between_files_takes_its_impl_blocks() {
    let keep = "pub fn keep() -> u32 { 1 }\n";
    let ty = "pub struct P { pub x: u32 }\nimpl P { pub fn a(&self) -> u32 { self.x } }\nimpl Clone for P { fn clone(&self) -> P { P { x: self.x } } }\n";
    let other = "pub fn other() -> u32 { 2 }\n";
    let before = ts_model(&[("src/a.rs", &format!("{keep}{ty}")), ("src/b.rs", other)]);
    let after = ts_model(&[("src/a.rs", keep), ("src/b.rs", &format!("{other}{ty}"))]);
    let r = engine().run(&before, &after);
    assert_eq!(ops(&r), ["move-type"], "{}", r.to_json(0));
    assert_explained(&r);
    let back = engine().run(&after, &before);
    assert_eq!(ops(&back), ["move-type"], "{}", back.to_json(0));
    assert_explained(&back);
}

#[test]
fn a_profile_can_disable_an_operator_for_its_language() {
    let src = "export class A {\n  m(a: number) { return a + 1; }\n}\n";
    let renamed = "export class B {\n  m(a: number) { return a + 1; }\n}\n";
    let (before, after) = (
        ts_model(&[("src/s.ts", src)]),
        ts_model(&[("src/s.ts", renamed)]),
    );
    let r = engine().run(&before, &after);
    assert_eq!(ops(&r), ["rename"], "{}", r.to_json(0));

    let mut sources: Vec<String> = profile_sources().iter().map(|s| s.to_string()).collect();
    for s in &mut sources {
        let mut v: serde_json::Value = serde_json::from_str(s).expect("json");
        if v["language"] == "typescript" {
            v["operators"] = serde_json::json!({ "rename": { "enabled": false } });
            *s = v.to_string();
        }
    }
    let refs: Vec<&str> = sources.iter().map(String::as_str).collect();
    let engine = model_refactor::Engine::new(
        model_refactor::Profiles::from_json_strs(&refs).expect("profiles"),
    );
    let r = engine.run(&before, &after);
    assert!(!ops(&r).contains(&"rename".to_string()), "{}", r.to_json(0));
    let json = r.to_json(0);
    let off = json["not_looked_for"]
        .as_array()
        .expect("array")
        .iter()
        .any(|n| {
            n["op"] == "rename"
                && n["reason"] == "disabled by the language profile"
                && n["languages"] == serde_json::json!(["typescript"])
        });
    assert!(off, "{json}");
}

#[test]
fn pruning_scales_with_the_delta_and_the_limit_names_the_counts() {
    // More than 256 steps: the old fixed cut-off would have skipped pruning.
    let src = |suffix: &str| {
        let mut s = String::from("package p;\npublic class A {\n");
        for i in 0..260 {
            s.push_str(&format!(
                "  int m{i}{suffix}(int x) {{ return x + {i}; }}\n"
            ));
        }
        s.push_str("}\n");
        s
    };
    let before = fp_model(&[("src/A.java", &src(""))]);
    let after = fp_model(&[("src/A.java", &src("r"))]);
    let r = engine().run(&before, &after);
    assert!(r.steps.len() > 256, "{} steps", r.steps.len());
    assert!(
        !r.limits.iter().any(|l| l.contains("validation budget")),
        "{:?}",
        r.limits
    );
    assert!(
        r.steps
            .iter()
            .all(|s| s.preconditions.as_str() != "unchecked")
    );

    // A budget below the work: the limit is reported, with the counts.
    let small = engine().with_options(model_refactor::Options {
        validation_budget: 1000,
        ..model_refactor::Options::default()
    });
    let r = small.run(&before, &after);
    let limit = r
        .limits
        .iter()
        .find(|l| l.contains("validation budget of 1000"))
        .unwrap_or_else(|| panic!("{:?}", r.limits));
    assert!(limit.starts_with(&format!("{} steps over a delta of", r.steps.len())));
}
