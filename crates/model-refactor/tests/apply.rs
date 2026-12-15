//! What-if application: applying the detected steps to `before` gives `after`.

mod common;

use common::*;
use model_core::Model;
use model_diff::keyed::changes;
use model_refactor::{Report, apply, apply_edits};

const TS_BODY: &str = "export class S {\n  load() { return 1; }\n  get() { return 2; }\n}\n";

fn assert_applies(before: &Model, after: &Model, expect_ops: &[&str]) -> (Report, Model) {
    let r = engine().run(before, after);
    assert_eq!(ops(&r), expect_ops);
    let applied = apply(before, &r.steps).expect("apply");
    let c = changes(&applied, after);
    assert!(c.is_empty(), "keyed diff after apply: {c:?}");
    assert_eq!(applied.entity_count(), after.entity_count());
    assert_eq!(applied.relation_count(), after.relation_count());
    (r, applied)
}

#[test]
fn file_move_applies() {
    let before = ts_model(&[("src/a/s.ts", TS_BODY)]);
    let after = ts_model(&[("src/b/s.ts", TS_BODY)]);
    assert_applies(&before, &after, &["move-file"]);
}

#[test]
fn file_move_with_callers_keeps_the_relations() {
    let user = "import { S } from './a/s';\nexport function f() { return new S().load(); }\n";
    let user_after = user.replace("./a/s", "./b/s");
    let before = ts_model(&[("src/a/s.ts", TS_BODY), ("src/use.ts", user)]);
    let after = ts_model(&[("src/b/s.ts", TS_BODY), ("src/use.ts", &user_after)]);
    let (_, applied) = assert_applies(&before, &after, &["move-file"]);
    assert!(applied.relation_count() > 0);
}

#[test]
fn directory_rename_applies() {
    let y = "export class Y {\n  z() { return 3; }\n}\n";
    let before = ts_model(&[("src/a/x.ts", TS_BODY), ("src/a/y.ts", y)]);
    let after = ts_model(&[("src/b/x.ts", TS_BODY), ("src/b/y.ts", y)]);
    assert_applies(&before, &after, &["move-namespace"]);
}

#[test]
fn class_rename_in_place_applies() {
    let before = ts_model(&[("src/s.ts", TS_BODY)]);
    let after = ts_model(&[("src/s.ts", &TS_BODY.replace("class S", "class T"))]);
    let (_, applied) = assert_applies(&before, &after, &["rename"]);
    assert!(applied.entities().any(|e| e.name() == "T"));
    assert!(!applied.entities().any(|e| e.name() == "S"));
}

#[test]
fn java_class_move_applies() {
    let java = |pkg: &str| {
        (
            format!("src/main/java/{pkg}/A.java"),
            format!("package {pkg};\npublic class A {{ void m(int x) {{}} void n() {{}} }}\n"),
        )
    };
    let (p1, s1) = java("a");
    let (p2, s2) = java("b");
    let other = (
        "src/main/java/a/Other.java",
        "package a;\npublic class Other { }\n",
    );
    let before = ts_model(&[(&p1, &s1), other]);
    let after = ts_model(&[(&p2, &s2), other]);
    assert_applies(&before, &after, &["move-file", "move-type"]);
}

#[test]
fn a_subset_of_steps_applies_only_those() {
    let java = |pkg: &str| {
        (
            format!("src/main/java/{pkg}/A.java"),
            format!("package {pkg};\npublic class A {{ void m(int x) {{}} void n() {{}} }}\n"),
        )
    };
    let (p1, s1) = java("a");
    let (p2, s2) = java("b");
    let other = (
        "src/main/java/a/Other.java",
        "package a;\npublic class Other { }\n",
    );
    let before = ts_model(&[(&p1, &s1), other]);
    let after = ts_model(&[(&p2, &s2), other]);
    let r = engine().run(&before, &after);
    assert_eq!(r.steps.len(), 2);
    let none = apply(&before, &[]).unwrap();
    assert!(changes(&none, &before).is_empty());
    let first = apply(&before, &r.steps[..1]).unwrap();
    assert!(!changes(&first, &after).is_empty());
    assert!(!changes(&first, &before).is_empty());
}

#[test]
fn steps_survive_the_json_document() {
    let before = ts_model(&[("src/a/s.ts", TS_BODY)]);
    let after = ts_model(&[("src/b/s.ts", TS_BODY)]);
    let r = engine().run(&before, &after);
    let j = r.to_json(0);
    let edits: Vec<model_refactor::ops::Edit> =
        serde_json::from_value(j["steps"]["items"][0]["edits"].clone()).expect("edits");
    assert_eq!(edits, r.steps[0].edits);
    let applied = apply_edits(&before, &edits).unwrap();
    assert!(changes(&applied, &after).is_empty());
}

#[test]
fn a_collision_is_an_error() {
    use model_refactor::ops::Edit;
    let m = ts_model(&[("src/a/s.ts", TS_BODY), ("src/b/s.ts", TS_BODY)]);
    let e = apply_edits(
        &m,
        &[Edit::RekeyPrefix {
            from: "model typescript . . src/a/".into(),
            to: "model typescript . . src/b/".into(),
        }],
    )
    .unwrap_err();
    assert_eq!(e.code(), "refactor.apply");
}

#[test]
fn selection_checks_documents_ids_and_dependencies() {
    use model_refactor::{StepEdits, apply_selected, select};
    let before = ts_model(&[("src/s.ts", TS_BODY)]);
    let after = ts_model(&[("src/s.ts", &TS_BODY.replace("class S", "class T"))]);
    let report = engine().run(&before, &after);
    let doc = report.to_json(0);
    let steps = StepEdits::of_document(&doc).expect("document");
    assert_eq!(steps.len(), report.steps.len());

    let done = apply_selected(&before, &steps, &[]).expect("apply all");
    assert_eq!(done.applied.len(), steps.len());
    assert!(
        done.touched.iter().any(|k| k.contains('T')),
        "{:?}",
        done.touched
    );

    assert!(select(&steps, &["nope".to_string()]).is_err());
    // A dependency left out is refused.
    let mut with_dep = steps.clone();
    with_dep[0].depends_on = vec!["missing".to_string()];
    assert!(select(&with_dep, &[]).is_err());
    // Documents cut by a limit, or of another schema, are refused.
    let cut = report.to_json(0);
    let mut cut = cut;
    cut["steps"]["shown"] = serde_json::json!(0);
    assert!(StepEdits::of_document(&cut).is_err());
    assert!(StepEdits::of_document(&serde_json::json!({"schema": "x"})).is_err());
}

/// Entities a step creates carry the `after` kind, file, range and language,
/// so nothing is reported added or removed (bodies are not rewritten: props
/// such as fingerprints may differ).
fn assert_created_entities_match(before: &Model, after: &Model, op: &str) {
    let r = engine().run(before, after);
    assert!(ops(&r).iter().any(|o| o == op), "{:?}", ops(&r));
    let applied = apply(before, &r.steps).expect("apply");
    let c = changes(&applied, after);
    assert!(
        c.entities.added.is_empty() && c.entities.removed.is_empty(),
        "{c:?}"
    );
    for e in after
        .entities()
        .filter(|e| before.by_key(e.key()).is_none())
    {
        let a = applied.by_key(e.key()).expect("created");
        assert_eq!(a.kind_id(), e.kind_id(), "{}", e.key());
        assert_eq!(a.language(), e.language(), "{}", e.key());
        assert_eq!(a.file(), e.file(), "{}", e.key());
        // Members moved by a step keep their `before` range (a rekey).
        assert!(
            a.range().is_some_and(|r| r != Default::default()),
            "{}",
            e.key()
        );
    }
}

#[test]
fn extract_callable_creates_the_entity_with_after_facts() {
    let big = "int total(int a, int b) {\n        int s = a * 2;\n        s = s + b * 3;\n        s = s - a / 4;\n        System.out.println(s);\n        return s;\n    }";
    let small = "int total(int a, int b) {\n        int s = scale(a, b);\n        System.out.println(s);\n        return s;\n    }\n    int scale(int a, int b) {\n        int s = a * 2;\n        s = s + b * 3;\n        s = s - a / 4;\n        return s;\n    }";
    let class = |b: &str| format!("package p;\npublic class A {{\n    {b}\n}}\n");
    let before = fp_model(&[("src/A.java", &class(big))]);
    let after = fp_model(&[("src/A.java", &class(small))]);
    assert_created_entities_match(&before, &after, "extract-callable");
    let r = engine().run(&before, &after);
    let applied = apply(&before, &r.steps).expect("apply");
    let key = "model java . . p/A#scale().";
    assert_eq!(
        applied.by_key(key).and_then(|e| e.range()),
        after.by_key(key).and_then(|e| e.range())
    );
}

#[test]
fn extract_type_creates_the_entities_with_after_facts() {
    let before = "package p;\npublic class O {\n    private int f1;\n    private int f2;\n    int sum() { return f1 + f2 + 1; }\n    int diff() { return f1 - f2 - 1; }\n    int keep() { return 7; }\n}\n";
    let after = "package p;\npublic class O {\n    private T t;\n    int keep() { return 7; }\n}\nclass T {\n    private int f1;\n    private int f2;\n    int sum() { return f1 + f2 + 1; }\n    int diff() { return f1 - f2 - 1; }\n}\n";
    assert_created_entities_match(
        &fp_model(&[("src/O.java", before)]),
        &fp_model(&[("src/O.java", after)]),
        "extract-type",
    );
}
