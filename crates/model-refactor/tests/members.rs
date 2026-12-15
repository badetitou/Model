//! Member-level operators on source-level round trips, with body fingerprints
//! on: renames, moves, hierarchy changes, annotations, declared types and
//! signatures, in the languages of the bundled profiles.

mod common;

use common::*;
use model_core::Model;
use model_refactor::ops::{Confidence, Tri};
use model_refactor::{Report, Step};

fn show(r: &Report) -> String {
    serde_json::to_string_pretty(&r.to_json(0)).expect("json")
}

fn step<'a>(r: &'a Report, op: &str) -> &'a Step {
    r.steps
        .iter()
        .find(|s| s.operator.as_str() == op)
        .unwrap_or_else(|| panic!("no `{op}` step in {:?}\n{}", ops(r), show(r)))
}

fn count(r: &Report, op: &str) -> usize {
    r.steps.iter().filter(|s| s.operator.as_str() == op).count()
}

fn role<'a>(s: &'a Step, name: &str) -> Vec<&'a str> {
    s.roles
        .iter()
        .filter(|r| r.name == name)
        .map(|r| r.key.as_str())
        .collect()
}

fn assert_explained(r: &Report) {
    assert!(
        r.residual.is_empty(),
        "steps {:?}, residual: {}",
        ops(r),
        r.to_json(0)["residual"]
    );
}

fn run(before: &Model, after: &Model) -> Report {
    engine().run(before, after)
}

fn has_evidence(s: &Step, kind: &str) -> bool {
    s.evidence.iter().any(|e| e.kind == kind)
}

// ---- rename in place ----

#[test]
fn java_method_rename_in_place_is_likely_with_equal_fingerprints() {
    let src = |name: &str| {
        format!(
            "package p;\npublic class A {{ public int {name}(int x) {{ return x + 1; }} void keep() {{ }} }}\n"
        )
    };
    let r = run(
        &fp_model(&[("src/A.java", &src("m"))]),
        &fp_model(&[("src/A.java", &src("n"))]),
    );
    assert_eq!(ops(&r), ["rename"]);
    assert_explained(&r);
    let s = &r.steps[0];
    assert_eq!(s.confidence, Confidence::Likely);
    assert!(has_evidence(s, "fingerprints_equal"));
    assert!(has_evidence(s, "parameters_equal"));
    assert_eq!(role(s, "source"), ["model java . . p/A#m()."]);
    assert_eq!(role(s, "target"), ["model java . . p/A#n()."]);
    assert_eq!(s.aliases["refactoringminer"], ["Rename Method"]);
    assert_eq!(s.aliases["fowler2"][0], "Change Function Declaration");
    assert_eq!(s.preserves_behaviour, Tri::Unknown);
}

#[test]
fn java_same_length_edit_of_the_owner_body_is_not_hidden_by_a_member_rename() {
    let src = |name: &str, init: &str| {
        format!(
            "package p;\npublic class A {{ int limit = {init}; public int {name}(int x) {{ return x + 1; }} void keep() {{ }} }}\n"
        )
    };
    // The rename alone explains everything.
    let r = run(
        &fp_model(&[("src/A.java", &src("m", "1"))]),
        &fp_model(&[("src/A.java", &src("n", "1"))]),
    );
    assert_eq!(ops(&r), ["rename"]);
    assert_explained(&r);
    // The initializer of the owner's own field changed too, with as many
    // tokens: the owner stays in the residual.
    let r = run(
        &fp_model(&[("src/A.java", &src("m", "1"))]),
        &fp_model(&[("src/A.java", &src("n", "2"))]),
    );
    assert_eq!(ops(&r), ["rename"], "{}", show(&r));
    assert!(
        r.residual
            .entities_changed
            .iter()
            .any(|e| e.before == "model java . . p/A#"),
        "{}",
        show(&r)
    );
}

#[test]
fn typescript_method_rename_in_place_is_reflective_so_behaviour_is_unknown() {
    let src = |name: &str| {
        format!("export class S {{\n  {name}() {{ return 1; }}\n  get() {{ return 2; }}\n}}\n")
    };
    let r = run(
        &fp_model(&[("src/s.ts", &src("load"))]),
        &fp_model(&[("src/s.ts", &src("fetch"))]),
    );
    assert_eq!(ops(&r), ["rename"]);
    assert_explained(&r);
    assert_eq!(r.steps[0].confidence, Confidence::Likely);
    assert_eq!(r.steps[0].preserves_behaviour, Tri::Unknown);
}

#[test]
fn python_method_rename_in_place() {
    let src = |name: &str| format!("class A:\n    def {name}(self, a):\n        return a\n");
    let r = run(
        &fp_model(&[("pkg/a.py", &src("load"))]),
        &fp_model(&[("pkg/a.py", &src("fetch"))]),
    );
    assert_eq!(ops(&r), ["rename"]);
    assert_explained(&r);
    let s = &r.steps[0];
    assert_eq!(s.confidence, Confidence::Likely);
    assert!(
        s.behaviour_reason.contains("reflective"),
        "{}",
        s.behaviour_reason
    );
}

#[test]
fn rust_method_rename_in_place() {
    let src = |name: &str| {
        format!(
            "pub struct P;\nimpl P {{ pub fn {name}(&self, x: i32) -> i32 {{ x + 1 }} pub fn k(&self) {{}} }}\n"
        )
    };
    let r = run(
        &fp_model(&[("src/p.rs", &src("a"))]),
        &fp_model(&[("src/p.rs", &src("b"))]),
    );
    assert_eq!(ops(&r), ["rename"]);
    assert_explained(&r);
    assert_eq!(r.steps[0].confidence, Confidence::Likely);
}

fn pharo_class(body: &str) -> String {
    format!("Class {{\n\t#name : 'Foo',\n\t#superclass : 'Object',\n\t#package : 'P'\n}}\n\n{body}")
}

#[test]
fn pharo_selector_rename_keeps_arity_and_callers_make_it_exact() {
    let src = |sel: &str| {
        pharo_class(&format!(
            "{{ #category : 'x' }}\nFoo >> {sel} [\n\t^ 1 + 2\n]\n\n{{ #category : 'x' }}\nFoo >> use [\n\t^ self {sel}\n]\n"
        ))
    };
    let r = run(
        &pharo_fp_model(&[("src/P/Foo.class.st", &src("size"))]),
        &pharo_fp_model(&[("src/P/Foo.class.st", &src("count"))]),
    );
    assert_eq!(ops(&r), ["rename"], "{}", show(&r));
    assert_explained(&r);
    let s = &r.steps[0];
    // Frontend relations resolve the send: every caller follows.
    assert_eq!(s.confidence, Confidence::Exact, "{}", show(&r));
    assert!(!s.approximate);
    assert!(has_evidence(s, "arity_equal"));
    assert!(has_evidence(s, "references_retargeted"));
    // The language is reflective (`perform:`): never a behaviour verdict.
    assert_eq!(s.preserves_behaviour, Tri::Unknown);
    assert!(s.behaviour_reason.contains("reflective"));
}

#[test]
fn java_rename_with_a_caller_is_approximate_never_exact() {
    let src = |name: &str| {
        format!(
            "package p;\nclass A {{ int {name}(int x) {{ return x + 1; }} }}\nclass U {{ int use(A a) {{ return a.{name}(1); }} }}\n"
        )
    };
    let r = run(
        &fp_model(&[("src/A.java", &src("m"))]),
        &fp_model(&[("src/A.java", &src("n"))]),
    );
    assert_eq!(ops(&r), ["rename"], "{}", show(&r));
    assert_explained(&r);
    let s = &r.steps[0];
    assert_eq!(s.confidence, Confidence::Likely);
    assert!(s.approximate, "tree-sitter relations are name-matched");
    assert!(has_evidence(s, "callers_retargeted"));
    assert_eq!(s.preserves_behaviour, Tri::Unknown);
}

#[test]
fn pharo_selector_with_another_arity_is_not_a_rename() {
    let src = |sel: &str| {
        pharo_class(&format!(
            "{{ #category : 'x' }}\nFoo >> {sel} [\n\t^ 1 + 2\n]\n"
        ))
    };
    let r = run(
        &pharo_fp_model(&[("src/P/Foo.class.st", &src("size"))]),
        &pharo_fp_model(&[("src/P/Foo.class.st", &src("size: n"))]),
    );
    assert_eq!(count(&r, "rename"), 0, "{}", show(&r));
}

#[test]
fn field_rename_is_found_without_fingerprints_on_fields() {
    let src = |name: &str| format!("package p;\nclass A {{ private String {name}; int keep; }}\n");
    let r = run(
        &fp_model(&[("src/A.java", &src("title"))]),
        &fp_model(&[("src/A.java", &src("label"))]),
    );
    assert_eq!(ops(&r), ["rename"]);
    assert_explained(&r);
    let s = &r.steps[0];
    // A field has no body: the declared type is the evidence, tree-sitter's.
    assert_eq!(s.confidence, Confidence::Likely);
    assert!(s.approximate);
    assert!(has_evidence(s, "declared_types_equal"));
    assert_eq!(s.aliases["refactoringminer"], ["Rename Attribute"]);
    assert!(!s.aliases["refactoringminer"].contains(&"Rename Parameter"));
}

#[test]
fn field_rename_without_a_type_is_low() {
    let src = |name: &str| format!("export class S {{\n  {name} = 1;\n  keep = 2;\n}}\n");
    let r = run(
        &fp_model(&[("src/s.ts", &src("a"))]),
        &fp_model(&[("src/s.ts", &src("b"))]),
    );
    assert_eq!(ops(&r), ["rename"]);
    assert_eq!(r.steps[0].confidence, Confidence::Low);
}

// ---- moves ----

#[test]
fn typescript_method_moved_to_an_unrelated_class_is_move_member() {
    let before = fp_model(&[(
        "src/a.ts",
        "export class A {\n  m(x: number) { return x + 1; }\n  k() { return 2; }\n}\nexport class C {\n  z() { return 4; }\n}\n",
    )]);
    let after = fp_model(&[(
        "src/a.ts",
        "export class A {\n  k() { return 2; }\n}\nexport class C {\n  z() { return 4; }\n  m(x: number) { return x + 1; }\n}\n",
    )]);
    let r = run(&before, &after);
    assert_eq!(ops(&r), ["move-member"]);
    assert_explained(&r);
    let s = &r.steps[0];
    assert_eq!(s.confidence, Confidence::Likely);
    assert_eq!(role(s, "old_owner"), ["model typescript . . src/`a.ts`/A#"]);
    assert_eq!(role(s, "new_owner"), ["model typescript . . src/`a.ts`/C#"]);
    assert_eq!(s.aliases["fowler2"], ["Move Function", "Move Method"]);
}

#[test]
fn java_method_moved_between_classes_and_python_likewise() {
    let java = |a: &str, b: &str| format!("package p;\nclass A {{ {a} }}\nclass B {{ {b} }}\n");
    let m = "void m(int x) { foo(x); }";
    let r = run(
        &fp_model(&[("src/A.java", &java(m, "void z() { }"))]),
        &fp_model(&[("src/A.java", &java("", &format!("void z() {{ }} {m}")))]),
    );
    assert_eq!(ops(&r), ["move-member"]);
    assert_explained(&r);

    let py = |a: &str, b: &str| format!("class A:\n{a}\nclass B:\n{b}\n");
    let m = "    def m(self, x):\n        return x\n";
    let r = run(
        &fp_model(&[("pkg/a.py", &py(m, "    def z(self):\n        pass\n"))]),
        &fp_model(&[(
            "pkg/a.py",
            &py(
                "    pass\n",
                &format!("    def z(self):\n        pass\n{m}"),
            ),
        )]),
    );
    assert_eq!(ops(&r), ["move-member"], "{}", show(&r));
    assert_explained(&r);
}

#[test]
fn pharo_method_moved_to_another_class() {
    let class = |name: &str, body: &str| {
        format!(
            "Class {{\n\t#name : '{name}',\n\t#superclass : 'Object',\n\t#package : 'P'\n}}\n\n{body}"
        )
    };
    let m = "{ #category : 'x' }\n%C% >> size [\n\t^ 1 + 2\n]\n";
    let (a, b) = ("Foo", "Bar");
    let before = pharo_fp_model(&[
        ("src/P/Foo.class.st", &class(a, &m.replace("%C%", a))),
        ("src/P/Bar.class.st", &class(b, "")),
    ]);
    let after = pharo_fp_model(&[
        ("src/P/Foo.class.st", &class(a, "")),
        ("src/P/Bar.class.st", &class(b, &m.replace("%C%", b))),
    ]);
    let r = run(&before, &after);
    assert_eq!(ops(&r), ["move-member"], "{}", show(&r));
    assert_explained(&r);
}

#[test]
fn typescript_method_moved_to_a_class_in_another_file() {
    let a = "export class A {\n  m(x: number) { return x + 1; }\n  k() { return 2; }\n}\n";
    let a2 = "export class A {\n  k() { return 2; }\n}\n";
    let c = "export class C {\n  z() { return 4; }\n}\n";
    let c2 = "export class C {\n  z() { return 4; }\n  m(x: number) { return x + 1; }\n}\n";
    let r = run(
        &fp_model(&[("src/a.ts", a), ("src/c.ts", c)]),
        &fp_model(&[("src/a.ts", a2), ("src/c.ts", c2)]),
    );
    assert_eq!(ops(&r), ["move-member"], "{}", show(&r));
    assert_explained(&r);
    assert_eq!(r.steps[0].roles[0].file.as_deref(), Some("src/a.ts"));
}

#[test]
fn moved_and_renamed_method_is_one_composite() {
    let before = fp_model(&[(
        "src/a.ts",
        "export class A {\n  q() { return 3; }\n}\nexport class C {\n  z() { return 4; }\n}\n",
    )]);
    let after = fp_model(&[(
        "src/a.ts",
        "export class A {\n}\nexport class C {\n  z() { return 4; }\n  r() { return 3; }\n}\n",
    )]);
    let r = run(&before, &after);
    assert_eq!(ops(&r), ["move-member+rename"]);
    assert_explained(&r);
    let s = &r.steps[0];
    assert_eq!(s.operator.as_str(), "move-and-rename");
    assert_eq!(s.aliases["refactoringminer"], ["Move and Rename Method"]);
    assert_eq!(s.aliases["refdiff"], ["Move and Rename"]);
    assert_eq!(s.confidence, Confidence::Likely);
}

// ---- signatures ----

const JAVA_SIG: &str = "package p;\nclass A { int m(int x, int y) { return x + y; } void n(int a) { } void o(int a, int b) { } }\n";

#[test]
fn java_parameter_added_removed_and_renamed() {
    let after = "package p;\nclass A { int m(int x, int z) { return x + z; } void n(int a, int b) { } void o(int a) { } }\n";
    let r = run(
        &fp_model(&[("src/A.java", JAVA_SIG)]),
        &fp_model(&[("src/A.java", after)]),
    );
    assert_eq!(count(&r, "change-signature"), 2, "{}", show(&r));
    assert_eq!(count(&r, "rename"), 1);
    assert_explained(&r);
    let added = r
        .steps
        .iter()
        .find(|s| role(s, "added") == ["model java . . p/A#n().(b)"])
        .expect("n gains b");
    assert_eq!(added.confidence, Confidence::Exact);
    assert!(has_evidence(added, "parameters_added"));
    let removed = r
        .steps
        .iter()
        .find(|s| role(s, "removed") == ["model java . . p/A#o().(b)"])
        .expect("o loses b");
    assert!(has_evidence(removed, "parameters_removed"));
    let renamed = step(&r, "rename");
    assert_eq!(role(renamed, "source"), ["model java . . p/A#m().(y)"]);
    assert_eq!(role(renamed, "target"), ["model java . . p/A#m().(z)"]);
    assert_eq!(renamed.confidence, Confidence::Likely);
    assert_eq!(renamed.aliases["refactoringminer"], ["Rename Parameter"]);
    assert!(renamed.approximate);
}

#[test]
fn java_parameter_reorder_is_a_change_of_signature() {
    let before = "package p;\nclass A { int m(int x, String s, long y) { return x; } void k(int a, int b) { } }\n";
    let after = "package p;\nclass A { int m(String s, int x, long y) { return x; } void k(int a, int b) { } }\n";
    let r = run(
        &fp_model(&[("src/A.java", before)]),
        &fp_model(&[("src/A.java", after)]),
    );
    assert_eq!(ops(&r), ["change-signature"], "{}", show(&r));
    assert_explained(&r);
    let s = step(&r, "change-signature");
    assert!(has_evidence(s, "parameters_reordered"), "{}", show(&r));
    assert!(!has_evidence(s, "parameters_added"));
    assert_eq!(role(s, "source").len(), 1);
    assert_eq!(role(s, "reordered").len(), 2);
    assert_eq!(s.confidence, Confidence::Exact);
}

#[test]
fn python_parameter_reorder_is_a_change_of_signature() {
    let before = "class A:\n    def m(self, x, y):\n        return x\n";
    let after = "class A:\n    def m(self, y, x):\n        return x\n";
    let r = run(
        &fp_model(&[("pkg/a.py", before)]),
        &fp_model(&[("pkg/a.py", after)]),
    );
    assert_eq!(ops(&r), ["change-signature"], "{}", show(&r));
    assert_explained(&r);
    assert!(has_evidence(
        step(&r, "change-signature"),
        "parameters_reordered"
    ));
}

#[test]
fn unchanged_parameter_order_is_not_a_reorder() {
    let src = "package p;\nclass A { int m(int x, String s) { return x; } }\n";
    let r = run(
        &fp_model(&[("src/A.java", src)]),
        &fp_model(&[("src/A.java", src)]),
    );
    assert_eq!(count(&r, "change-signature"), 0);
}

#[test]
fn python_parameter_added_and_renamed() {
    let before = "class A:\n    def m(self, x, y):\n        return x + y\n    def n(self, a):\n        pass\n";
    let after = "class A:\n    def m(self, x, z):\n        return x + z\n    def n(self, a, b):\n        pass\n";
    let r = run(
        &fp_model(&[("pkg/a.py", before)]),
        &fp_model(&[("pkg/a.py", after)]),
    );
    assert_eq!(count(&r, "change-signature"), 1, "{}", show(&r));
    assert_eq!(count(&r, "rename"), 1);
    assert_explained(&r);
    assert_eq!(step(&r, "rename").confidence, Confidence::Likely);
}

#[test]
fn signature_is_not_looked_for_without_parameter_facts() {
    let r = run(
        &fp_model(&[("src/s.ts", "export function f(a: number) { return a; }\n")]),
        &fp_model(&[(
            "src/s.ts",
            "export function f(a: number, b: number) { return a; }\n",
        )]),
    );
    assert_eq!(count(&r, "change-signature"), 0);
    let gap = |op: &str, reason: &str| {
        r.not_looked_for
            .iter()
            .find(|n| n.op.as_str() == op && n.reason.contains(reason))
            .unwrap_or_else(|| panic!("no gap `{op}` `{reason}`: {:?}", r.not_looked_for))
    };
    let sig = gap("change-signature", "no parameter facts");
    assert_eq!(sig.languages, ["rust", "typescript"]);
    let selector = gap("change-signature", "selector change is a rename");
    assert_eq!(selector.languages, ["pharo"]);
    assert!(
        gap("rename", "no parameter entities")
            .languages
            .contains(&"typescript".to_string())
    );
    assert_eq!(
        gap("change-modifier", "no modifiers prop").languages,
        ["java", "pharo", "rust", "typescript"]
    );
}

#[test]
fn java_overload_insertion_is_one_added_method_and_no_rename() {
    let before = "package p;\nclass A { void m(int x) { foo(x); } void k() { } }\n";
    let after = "package p;\nclass A { void m(String s) { bar(s); } void m(int x) { foo(x); } void k() { } }\n";
    let r = run(
        &fp_model(&[("src/A.java", before)]),
        &fp_model(&[("src/A.java", after)]),
    );
    assert_eq!(count(&r, "rename"), 0, "{}", show(&r));
    assert_eq!(count(&r, "move-member"), 0);
    let added_methods = r
        .residual
        .entities_added
        .iter()
        .filter(|e| e.kind == "method")
        .count();
    assert_eq!(added_methods, 1, "{}", show(&r));
}

#[test]
fn java_overload_inserted_first_with_same_parameter_names_is_no_type_change() {
    let before = "package p;\nclass A { void m(int x) { } void m(String x) { } }\n";
    let after =
        "package p;\nclass A { void m(char x) { } void m(int x) { } void m(String x) { } }\n";
    let r = run(&java_model(before), &java_model(after));
    assert_eq!(count(&r, "change-declared-type"), 0, "{}", show(&r));
    let added = r
        .residual
        .entities_added
        .iter()
        .filter(|e| e.kind == "method")
        .count();
    assert_eq!(added, 1, "{}", show(&r));
}

fn java_model(src: &str) -> model_core::Model {
    ts_model(&[("src/A.java", src)])
}

#[test]
fn java_overload_signature_change_is_reported_on_the_overload() {
    let before = "package p;\nclass A { void m(int x) { foo(x); } void m(String s) { bar(s); } }\n";
    let after =
        "package p;\nclass A { void m(int x) { foo(x); } void m(String s, int n) { bar(s); } }\n";
    let r = run(
        &fp_model(&[("src/A.java", before)]),
        &fp_model(&[("src/A.java", after)]),
    );
    let s = step(&r, "change-signature");
    assert!(has_evidence(s, "overload_group"), "{}", show(&r));
    assert_eq!(role(s, "added").len(), 1);
}

// ---- hierarchy ----

#[test]
fn java_pull_up_to_an_existing_superclass_from_two_subclasses() {
    let before = "package p;\nclass S { }\nclass A extends S { int f; void m(int x) { foo(x); } }\nclass B extends S { void m(int x) { foo(x); } }\n";
    let after = "package p;\nclass S { void m(int x) { foo(x); } }\nclass A extends S { int f; }\nclass B extends S { }\n";
    let (b, a) = (
        fp_model(&[("src/A.java", before)]),
        fp_model(&[("src/A.java", after)]),
    );
    let r = run(&b, &a);
    assert_eq!(ops(&r), ["pull-up-member"], "{}", show(&r));
    assert_explained(&r);
    let s = &r.steps[0];
    assert_eq!(s.confidence, Confidence::Likely);
    assert!(s.approximate, "tree-sitter hierarchy is name-resolved");
    assert_eq!(role(s, "source").len(), 2);
    assert_eq!(role(s, "target"), ["model java . . p/S#m()."]);
    assert_eq!(s.aliases["fowler2"], ["Pull Up Method"]);
    assert!(has_evidence(s, "hierarchy_declared"));

    // And the inverse direction is a push-down.
    let r = run(&a, &b);
    assert_eq!(ops(&r), ["push-down-member"], "{}", show(&r));
    assert_explained(&r);
    assert_eq!(r.steps[0].aliases["refactoringminer"], ["Push Down Method"]);
    assert_eq!(role(&r.steps[0], "target").len(), 2);
}

#[test]
fn typescript_and_python_pull_up_and_push_down() {
    let ts = |s: &str, a: &str| {
        format!("export class S {{\n{s}}}\nexport class A extends S {{\n{a}}}\n")
    };
    let m = "  m() { return 1; }\n";
    let up_b = fp_model(&[("src/a.ts", &ts("", m))]);
    let up_a = fp_model(&[("src/a.ts", &ts(m, ""))]);
    assert_eq!(ops(&run(&up_b, &up_a)), ["pull-up-member"]);
    assert_eq!(ops(&run(&up_a, &up_b)), ["push-down-member"]);

    let py = |s: &str, a: &str| format!("class S:\n    pass\n{s}\nclass A(S):\n    pass\n{a}\n");
    // Python methods live in the class body: write the whole classes.
    let before = "class S:\n    pass\nclass A(S):\n    def m(self):\n        return 1\n";
    let after = "class S:\n    def m(self):\n        return 1\nclass A(S):\n    pass\n";
    let _ = py;
    let (pb, pa) = (
        fp_model(&[("pkg/a.py", before)]),
        fp_model(&[("pkg/a.py", after)]),
    );
    let r = run(&pb, &pa);
    assert_eq!(ops(&r), ["pull-up-member"], "{}", show(&r));
    assert_explained(&r);
    assert_eq!(ops(&run(&pa, &pb)), ["push-down-member"]);
}

#[test]
fn pharo_pull_up_is_exact_with_frontend_hierarchy() {
    let class = |name: &str, sup: &str, body: &str| {
        format!(
            "Class {{\n\t#name : '{name}',\n\t#superclass : '{sup}',\n\t#package : 'P'\n}}\n\n{body}"
        )
    };
    let m = "{ #category : 'x' }\n%C% >> size [\n\t^ 1 + 2\n]\n";
    let before = pharo_fp_model(&[
        ("src/P/Bar.class.st", &class("Bar", "Object", "")),
        (
            "src/P/Foo.class.st",
            &class("Foo", "Bar", &m.replace("%C%", "Foo")),
        ),
    ]);
    let after = pharo_fp_model(&[
        (
            "src/P/Bar.class.st",
            &class("Bar", "Object", &m.replace("%C%", "Bar")),
        ),
        ("src/P/Foo.class.st", &class("Foo", "Bar", "")),
    ]);
    let r = run(&before, &after);
    assert_eq!(ops(&r), ["pull-up-member"], "{}", show(&r));
    assert_explained(&r);
    assert!(!r.steps[0].approximate, "{}", show(&r));
    assert_eq!(r.steps[0].confidence, Confidence::Likely);
    assert_eq!(ops(&run(&after, &before)), ["push-down-member"]);
}

#[test]
fn java_extract_superclass_and_interface_get_their_own_names() {
    let before = "package p;\nclass A { void m(int x) { foo(x); } void k() { } }\nclass B { void m(int x) { foo(x); } }\n";
    let after = "package p;\nclass S { void m(int x) { foo(x); } }\nclass A extends S { void k() { } }\nclass B extends S { }\n";
    let (b, a) = (
        fp_model(&[("src/A.java", before)]),
        fp_model(&[("src/A.java", after)]),
    );
    let r = run(&b, &a);
    assert_eq!(ops(&r), ["extract-supertype"], "{}", show(&r));
    assert_explained(&r);
    let s = &r.steps[0];
    assert_eq!(s.confidence, Confidence::Likely);
    assert_eq!(s.aliases["refactoringminer"], ["Extract Superclass"]);
    assert_eq!(s.aliases["fowler2"], ["Extract Superclass"]);
    assert_eq!(role(s, "subtypes").len(), 2);
    // The inverse is a collapse.
    let r = run(&a, &b);
    assert_eq!(ops(&r), ["collapse-hierarchy"], "{}", show(&r));
    assert_explained(&r);
    assert_eq!(r.steps[0].aliases["fowler2"], ["Collapse Hierarchy"]);

    let before = "package p;\nclass A { void k() { } }\n";
    let after = "package p;\ninterface I { void k(); }\nclass A implements I { void k() { } }\n";
    let r = run(
        &fp_model(&[("src/A.java", before)]),
        &fp_model(&[("src/A.java", after)]),
    );
    assert_eq!(ops(&r), ["extract-supertype"], "{}", show(&r));
    assert_explained(&r);
    let s = &r.steps[0];
    assert_eq!(s.aliases["refactoringminer"], ["Extract Interface"]);
    assert!(!s.aliases.contains_key("fowler2"));
    assert!(has_evidence(s, "members_declared"));
}

#[test]
fn typescript_extract_interface_and_python_extract_superclass() {
    let before = "export class A {\n  k() { return 1; }\n}\n";
    let after = "export interface I {\n  k(): number;\n}\nexport class A implements I {\n  k() { return 1; }\n}\n";
    let r = run(
        &fp_model(&[("src/a.ts", before)]),
        &fp_model(&[("src/a.ts", after)]),
    );
    assert_eq!(ops(&r), ["extract-supertype"], "{}", show(&r));
    assert_eq!(
        r.steps[0].aliases["refactoringminer"],
        ["Extract Interface"]
    );

    let before = "class A:\n    def m(self):\n        return 1\nclass B:\n    def m(self):\n        return 1\n";
    let after = "class S:\n    def m(self):\n        return 1\nclass A(S):\n    pass\nclass B(S):\n    pass\n";
    let r = run(
        &fp_model(&[("pkg/a.py", before)]),
        &fp_model(&[("pkg/a.py", after)]),
    );
    assert_eq!(ops(&r), ["extract-supertype"], "{}", show(&r));
    assert_explained(&r);
    assert_eq!(
        r.steps[0].aliases["refactoringminer"],
        ["Extract Superclass"]
    );
}

#[test]
fn pharo_extract_superclass_between_a_class_and_its_parent() {
    let class = |name: &str, sup: &str| {
        format!("Class {{\n\t#name : '{name}',\n\t#superclass : '{sup}',\n\t#package : 'P'\n}}\n")
    };
    let bar = class("Bar", "Object");
    let before = pharo_fp_model(&[
        ("src/P/Bar.class.st", &bar),
        ("src/P/Foo.class.st", &class("Foo", "Bar")),
    ]);
    let after = pharo_fp_model(&[
        ("src/P/Bar.class.st", &bar),
        ("src/P/Baz.class.st", &class("Baz", "Bar")),
        ("src/P/Foo.class.st", &class("Foo", "Baz")),
    ]);
    let r = run(&before, &after);
    assert_eq!(ops(&r), ["extract-supertype"], "{}", show(&r));
    assert_explained(&r);
    assert!(has_evidence(&r.steps[0], "supertype_taken_over"));
    assert_eq!(ops(&run(&after, &before)), ["collapse-hierarchy"]);
}

#[test]
fn changing_the_superclass_is_change_supertype() {
    let java = |sup: &str| {
        format!(
            "package p;\nclass S {{}}\nclass S2 {{}}\nclass A extends {sup} {{ void k() {{ }} }}\n"
        )
    };
    let r = run(
        &fp_model(&[("src/A.java", &java("S"))]),
        &fp_model(&[("src/A.java", &java("S2"))]),
    );
    assert_eq!(ops(&r), ["change-supertype"], "{}", show(&r));
    assert_explained(&r);
    let s = &r.steps[0];
    assert_eq!(s.confidence, Confidence::Likely);
    assert_eq!(role(s, "removed"), ["model java . . p/S#"]);
    assert_eq!(role(s, "added"), ["model java . . p/S2#"]);

    let py =
        |sup: &str| format!("class S:\n    pass\nclass S2:\n    pass\nclass A({sup}):\n    pass\n");
    let r = run(
        &fp_model(&[("pkg/a.py", &py("S"))]),
        &fp_model(&[("pkg/a.py", &py("S2"))]),
    );
    assert_eq!(ops(&r), ["change-supertype"], "{}", show(&r));

    let ts = |sup: &str| {
        format!("export class S {{}}\nexport class S2 {{}}\nexport class A extends {sup} {{}}\n")
    };
    let r = run(
        &fp_model(&[("src/a.ts", &ts("S"))]),
        &fp_model(&[("src/a.ts", &ts("S2"))]),
    );
    assert_eq!(ops(&r), ["change-supertype"], "{}", show(&r));
}

#[test]
fn pharo_change_of_superclass_is_exact_with_frontend_relations() {
    let class = |name: &str, sup: &str| {
        format!("Class {{\n\t#name : '{name}',\n\t#superclass : '{sup}',\n\t#package : 'P'\n}}\n")
    };
    let mk = |sup: &str| {
        pharo_fp_model(&[
            ("src/P/Bar.class.st", &class("Bar", "Object")),
            ("src/P/Baz.class.st", &class("Baz", "Object")),
            ("src/P/Foo.class.st", &class("Foo", sup)),
        ])
    };
    let r = run(&mk("Bar"), &mk("Baz"));
    assert_eq!(ops(&r), ["change-supertype"], "{}", show(&r));
    assert_eq!(r.steps[0].confidence, Confidence::Exact);
    assert!(!r.steps[0].approximate);
    assert_explained(&r);
}

// ---- annotations and declared types ----

#[test]
fn java_annotation_added_and_typescript_python_decorators() {
    let java = |ann: &str| format!("package p;\nclass A {{ {ann} void m() {{ }} }}\n");
    let r = run(
        &fp_model(&[("src/A.java", &java(""))]),
        &fp_model(&[("src/A.java", &java("@Deprecated"))]),
    );
    assert_eq!(ops(&r), ["change-annotation"], "{}", show(&r));
    assert_explained(&r);
    let s = &r.steps[0];
    assert_eq!(s.confidence, Confidence::Exact);
    assert_eq!(s.evidence[0].kind, "annotations_added");
    assert_eq!(s.evidence[0].items, ["Deprecated"]);
    assert!(s.aliases["refactoringminer"].contains(&"Add Method Annotation"));

    let ts = |d: &str| format!("export class A {{\n  {d} m() {{ return 1; }}\n}}\n");
    let r = run(
        &fp_model(&[("src/a.ts", &ts(""))]),
        &fp_model(&[("src/a.ts", &ts("@Input()"))]),
    );
    assert_eq!(ops(&r), ["change-annotation"], "{}", show(&r));

    let py = |d: &str| format!("class A:\n    {d}\n    def m(self):\n        return 1\n");
    let r = run(
        &fp_model(&[("pkg/a.py", &py(""))]),
        &fp_model(&[("pkg/a.py", &py("@staticmethod"))]),
    );
    assert_eq!(ops(&r), ["change-annotation"], "{}", show(&r));
    assert_explained(&r);
}

#[test]
fn python_modifier_change_is_change_modifier() {
    let py = |m: &str| format!("class A:\n    {m} def f(self):\n        return 1\n");
    let r = run(
        &fp_model(&[("pkg/a.py", &py(""))]),
        &fp_model(&[("pkg/a.py", &py("async"))]),
    );
    assert_eq!(ops(&r), ["change-modifier"], "{}", show(&r));
    assert_explained(&r);
    assert_eq!(r.steps[0].evidence[0].kind, "modifiers_added");
}

#[test]
fn java_declared_type_change() {
    let java = |t: &str| format!("package p;\nclass A {{ {t} f; void m({t} x) {{ }} }}\n");
    let r = run(
        &fp_model(&[("src/A.java", &java("String"))]),
        &fp_model(&[("src/A.java", &java("Integer"))]),
    );
    assert_eq!(count(&r, "change-declared-type"), 2, "{}", show(&r));
    assert_explained(&r);
    for s in r
        .steps
        .iter()
        .filter(|s| s.operator.as_str() == "change-declared-type")
    {
        // Tree-sitter resolves types by name.
        assert_eq!(s.confidence, Confidence::Likely);
        assert!(s.approximate);
        assert_eq!(s.aliases["refactoringminer"].len(), 3);
    }
}

// ---- adversarial ----

#[test]
fn rename_plus_a_changed_line_is_never_exact() {
    let before =
        "package p;\nclass A { int m(int x) { int y = x + 1; return y * 2; } void keep() { } }\n";
    let after =
        "package p;\nclass A { int n(int x) { int y = x + 1; return y * 3; } void keep() { } }\n";
    let r = run(
        &fp_model(&[("src/A.java", before)]),
        &fp_model(&[("src/A.java", after)]),
    );
    assert!(
        r.steps.iter().all(|s| s.confidence != Confidence::Exact),
        "{}",
        show(&r)
    );
    assert!(
        !r.steps
            .iter()
            .any(|s| has_evidence(s, "fingerprints_equal")),
        "{}",
        show(&r)
    );
}

#[test]
fn swapped_method_names_give_no_bogus_steps() {
    let src =
        |a: &str, b: &str| format!("export class S {{\n  a() {{ {a} }}\n  b() {{ {b} }}\n}}\n");
    let before = fp_model(&[("src/s.ts", &src("return 1;", "return 2;"))]);
    let after = fp_model(&[("src/s.ts", &src("return 2;", "return 1;"))]);
    let r = run(&before, &after);
    assert!(
        r.steps.iter().all(|s| s.confidence != Confidence::Exact),
        "{}",
        show(&r)
    );
    assert_eq!(
        count(&r, "rename") + count(&r, "move-member"),
        0,
        "{}",
        show(&r)
    );
    assert!(!r.residual.is_empty());
}

#[test]
fn identical_bodies_make_a_rename_ambiguous_not_exact() {
    let src = |a: &str, b: &str| {
        format!("export class S {{\n  {a}() {{ return 1; }}\n  {b}() {{ return 1; }}\n}}\n")
    };
    let r = run(
        &fp_model(&[("src/s.ts", &src("a", "b"))]),
        &fp_model(&[("src/s.ts", &src("c", "d"))]),
    );
    assert!(
        r.steps.iter().all(|s| s.confidence == Confidence::Low),
        "{}",
        show(&r)
    );
    assert!(
        r.steps
            .iter()
            .all(|s| has_evidence(s, "ambiguous_candidates"))
    );
}

#[test]
fn without_fingerprints_renames_are_never_exact() {
    let java = |n: &str| {
        format!("package p;\nclass A {{ int {n}(int x) {{ return x + 1; }} String f; }}\n")
    };
    let r = run(
        &ts_model(&[("src/A.java", &java("m"))]),
        &ts_model(&[("src/A.java", &java("n"))]),
    );
    for s in &r.steps {
        assert!(s.confidence < Confidence::Exact, "{}", show(&r));
    }
    let method = r
        .steps
        .iter()
        .find(|s| role(s, "source") == ["model java . . p/A#m()."]);
    assert_eq!(
        method.map(|s| s.confidence),
        Some(Confidence::Low),
        "{}",
        show(&r)
    );

    // Two candidates and nothing to tell them apart: left to the residual.
    let ts = |a: &str, b: &str| {
        format!("export class S {{\n  {a}() {{ return 1; }}\n  {b}() {{ return 2; }}\n}}\n")
    };
    let r = run(
        &ts_model(&[("src/s.ts", &ts("a", "b"))]),
        &ts_model(&[("src/s.ts", &ts("c", "d"))]),
    );
    assert_eq!(count(&r, "rename"), 0, "{}", show(&r));
    assert_eq!(r.residual.entities_added.len(), 2);
}

#[test]
fn a_renamed_class_is_reported_once_and_its_members_not_again() {
    let src = |name: &str| {
        format!(
            "export class {name} {{\n  load() {{ return 1; }}\n  get() {{ return 2; }}\n  x = 1;\n}}\n"
        )
    };
    let r = run(
        &fp_model(&[("src/s.ts", &src("S"))]),
        &fp_model(&[("src/s.ts", &src("T"))]),
    );
    assert_eq!(ops(&r), ["rename"]);
    assert_eq!(
        role(&r.steps[0], "source"),
        ["model typescript . . src/`s.ts`/S#"]
    );
    assert_explained(&r);

    // A moved file: only the file moves, whatever the members are.
    let r = run(
        &fp_model(&[("src/a/s.ts", &src("S"))]),
        &fp_model(&[("src/b/s.ts", &src("S"))]),
    );
    assert_eq!(ops(&r), ["move-file"]);
    assert_explained(&r);
}

#[test]
fn member_steps_are_deterministic() {
    let before = fp_model(&[(
        "src/A.java",
        "package p;\nclass S { }\nclass A extends S { int m(int x, int y) { return x + y; } String f; }\nclass B extends S { int m(int x, int y) { return x + y; } }\n",
    )]);
    let after = fp_model(&[(
        "src/A.java",
        "package p;\nclass S { int m(int x, int y) { return x + y; } }\nclass A extends S { Integer g; }\nclass B extends S { }\n",
    )]);
    let first = run(&before, &after).to_json(0);
    for _ in 0..3 {
        assert_eq!(run(&before, &after).to_json(0), first);
    }
}
