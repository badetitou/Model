//! Tier-2 (content) operators on source-level round trips with body
//! fingerprints on, and the engine's accounting of owner fingerprints.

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

fn assert_never_exact(r: &Report) {
    for s in &r.steps {
        assert!(s.confidence < Confidence::Exact, "{}", show(r));
        assert!(s.approximate, "{}", show(r));
    }
}

fn tier2(r: &Report) -> Vec<&Step> {
    r.steps
        .iter()
        .filter(|s| s.tier == model_refactor::ops::Tier::Two)
        .collect()
}

// ---- extract / inline callable ----

const JAVA_BIG: &str = "int total(int a, int b) {\n        int s = a * 2;\n        s = s + b * 3;\n        s = s - a / 4;\n        System.out.println(s);\n        return s;\n    }";
const JAVA_EXTRACTED: &str = "int total(int a, int b) {\n        int s = scale(a, b);\n        System.out.println(s);\n        return s;\n    }\n    int scale(int a, int b) {\n        int s = a * 2;\n        s = s + b * 3;\n        s = s - a / 4;\n        return s;\n    }";

fn java_class(body: &str) -> String {
    format!("package p;\npublic class A {{\n    {body}\n}}\n")
}

fn java_two(a: &str, b: &str) -> String {
    format!("package p;\npublic class A {{\n    {a}\n}}\nclass B {{\n    {b}\n}}\n")
}

#[test]
fn java_extract_and_inline_method_in_the_same_class() {
    let big = fp_model(&[("src/A.java", &java_class(JAVA_BIG))]);
    let small = fp_model(&[("src/A.java", &java_class(JAVA_EXTRACTED))]);
    let r = run(&big, &small);
    assert_eq!(ops(&r), ["extract-callable"], "{}", show(&r));
    assert_explained(&r);
    assert_never_exact(&r);
    let s = step(&r, "extract-callable");
    assert_eq!(s.confidence, Confidence::Likely);
    assert_eq!(role(s, "caller"), ["model java . . p/A#total()."]);
    assert_eq!(role(s, "extracted"), ["model java . . p/A#scale()."]);
    assert_eq!(s.preserves_behaviour, Tri::Unknown);
    assert_eq!(s.tier, model_refactor::ops::Tier::Two);
    assert_eq!(s.aliases["refactoringminer"], ["Extract Method"]);
    assert_eq!(s.aliases["fowler2"], ["Extract Function", "Extract Method"]);
    assert!(s.evidence.iter().any(|e| e.kind == "token_budget_fits"));

    let r = run(&small, &big);
    assert_eq!(ops(&r), ["inline-callable"], "{}", show(&r));
    assert_explained(&r);
    assert_never_exact(&r);
    let s = step(&r, "inline-callable");
    assert_eq!(role(s, "inlined"), ["model java . . p/A#scale()."]);
    assert_eq!(s.aliases["refactoringminer"], ["Inline Method"]);
}

#[test]
fn java_extract_and_move_then_move_and_inline() {
    let big = fp_model(&[("src/A.java", &java_two(JAVA_BIG, "void z() { }"))]);
    let moved_body = "static int scale(int a, int b) {\n        int s = a * 2;\n        s = s + b * 3;\n        s = s - a / 4;\n        return s;\n    }";
    let a_after = "int total(int a, int b) {\n        int s = B.scale(a, b);\n        System.out.println(s);\n        return s;\n    }";
    let small = fp_model(&[(
        "src/A.java",
        &java_two(a_after, &format!("void z() {{ }}\n    {moved_body}")),
    )]);
    let r = run(&big, &small);
    println!("{}", show(&r));
    assert_eq!(ops(&r), ["extract-and-move-callable"], "{}", show(&r));
    assert_explained(&r);
    assert_never_exact(&r);
    let s = step(&r, "extract-and-move-callable");
    assert_eq!(s.aliases["refactoringminer"], ["Extract and Move Method"]);
    assert_eq!(role(s, "extracted"), ["model java . . p/B#scale()."]);

    let r = run(&small, &big);
    assert_eq!(ops(&r), ["move-and-inline-callable"], "{}", show(&r));
    assert_explained(&r);
    assert_eq!(
        step(&r, "move-and-inline-callable").aliases["refactoringminer"],
        ["Move and Inline Method"]
    );
}

#[test]
fn typescript_extract_and_inline_method() {
    let ts = |body: &str| format!("export class A {{\n{body}\n}}\n");
    let big = "  total(a: number, b: number) {\n    let s = a * 2;\n    s = s + b * 3;\n    s = s - a / 4;\n    console.log(s);\n    return s;\n  }";
    let small = "  total(a: number, b: number) {\n    let s = this.scale(a, b);\n    console.log(s);\n    return s;\n  }\n  scale(a: number, b: number) {\n    let s = a * 2;\n    s = s + b * 3;\n    s = s - a / 4;\n    return s;\n  }";
    let (b, a) = (
        fp_model(&[("src/a.ts", &ts(big))]),
        fp_model(&[("src/a.ts", &ts(small))]),
    );
    let r = run(&b, &a);
    assert_eq!(ops(&r), ["extract-callable"], "{}", show(&r));
    assert_explained(&r);
    assert_never_exact(&r);
    assert_eq!(
        role(step(&r, "extract-callable"), "extracted"),
        ["model typescript . . src/`a.ts`/A#scale()."]
    );
    let r = run(&a, &b);
    assert_eq!(ops(&r), ["inline-callable"], "{}", show(&r));
    assert_explained(&r);
}

#[test]
fn python_extract_and_inline_method() {
    let big = "class A:\n    def total(self, a, b):\n        s = a * 2\n        s = s + b * 3\n        s = s - a / 4\n        print(s)\n        return s\n";
    let small = "class A:\n    def total(self, a, b):\n        s = self.scale(a, b)\n        print(s)\n        return s\n\n    def scale(self, a, b):\n        s = a * 2\n        s = s + b * 3\n        s = s - a / 4\n        return s\n";
    let (b, a) = (
        fp_model(&[("pkg/a.py", big)]),
        fp_model(&[("pkg/a.py", small)]),
    );
    let r = run(&b, &a);
    assert_eq!(ops(&r), ["extract-callable"], "{}", show(&r));
    assert_explained(&r);
    assert_never_exact(&r);
    let r = run(&a, &b);
    assert_eq!(ops(&r), ["inline-callable"], "{}", show(&r));
    assert_explained(&r);
}

#[test]
fn rust_extract_and_inline_method() {
    let rs = |body: &str| format!("pub struct A;\nimpl A {{\n{body}\n}}\n");
    let big = "    pub fn total(&self, a: i32, b: i32) -> i32 {\n        let mut s = a * 2;\n        s = s + b * 3;\n        s = s - a / 4;\n        println!(\"{}\", s);\n        s\n    }";
    let small = "    pub fn total(&self, a: i32, b: i32) -> i32 {\n        let s = self.scale(a, b);\n        println!(\"{}\", s);\n        s\n    }\n    fn scale(&self, a: i32, b: i32) -> i32 {\n        let mut s = a * 2;\n        s = s + b * 3;\n        s = s - a / 4;\n        s\n    }";
    let (b, a) = (
        fp_model(&[("src/a.rs", &rs(big))]),
        fp_model(&[("src/a.rs", &rs(small))]),
    );
    let r = run(&b, &a);
    assert_eq!(ops(&r), ["extract-callable"], "{}", show(&r));
    assert_explained(&r);
    assert_never_exact(&r);
    let r = run(&a, &b);
    assert_eq!(ops(&r), ["inline-callable"], "{}", show(&r));
    assert_explained(&r);
}

fn pharo_class(methods: &str) -> String {
    format!(
        "Class {{\n\t#name : 'A',\n\t#superclass : 'Object',\n\t#package : 'P'\n}}\n\n{methods}"
    )
}

#[test]
fn pharo_extract_and_inline_method_use_frontend_calls() {
    let big = "{ #category : 'x' }\nA >> total: a [\n\t| s |\n\ts := a * 2.\n\ts := s + (a * 3).\n\ts := s - (a / 4).\n\tTranscript show: s printString.\n\t^ s\n]\n";
    let small = "{ #category : 'x' }\nA >> total: a [\n\t| s |\n\ts := self scale: a.\n\tTranscript show: s printString.\n\t^ s\n]\n\n{ #category : 'x' }\nA >> scale: a [\n\t| s |\n\ts := a * 2.\n\ts := s + (a * 3).\n\ts := s - (a / 4).\n\t^ s\n]\n";
    let (b, a) = (
        pharo_fp_model(&[("src/P/A.class.st", &pharo_class(big))]),
        pharo_fp_model(&[("src/P/A.class.st", &pharo_class(small))]),
    );
    let r = run(&b, &a);
    assert_eq!(ops(&r), ["extract-callable"], "{}", show(&r));
    assert_explained(&r);
    assert_never_exact(&r);
    let s = step(&r, "extract-callable");
    assert!(
        s.evidence
            .iter()
            .any(|e| e.provenance == Some(model_core::Provenance::Frontend)),
        "{}",
        show(&r)
    );
    let r = run(&a, &b);
    assert_eq!(ops(&r), ["inline-callable"], "{}", show(&r));
    assert_explained(&r);
}

// ---- extract / inline type ----

const JAVA_O_BEFORE: &str = "package p;\npublic class O {\n    private int f1;\n    private int f2;\n    int sum() { return f1 + f2 + 1; }\n    int diff() { return f1 - f2 - 1; }\n    int keep() { return 7; }\n}\n";
const JAVA_O_AFTER: &str = "package p;\npublic class O {\n    private T t;\n    int keep() { return 7; }\n}\nclass T {\n    private int f1;\n    private int f2;\n    int sum() { return f1 + f2 + 1; }\n    int diff() { return f1 - f2 - 1; }\n}\n";

#[test]
fn java_extract_class_and_inline_class() {
    let (b, a) = (
        fp_model(&[("src/O.java", JAVA_O_BEFORE)]),
        fp_model(&[("src/O.java", JAVA_O_AFTER)]),
    );
    let r = run(&b, &a);
    assert_eq!(ops(&r), ["extract-type"], "{}", show(&r));
    assert_explained(&r);
    assert_never_exact(&r);
    let s = step(&r, "extract-type");
    assert_eq!(s.confidence, Confidence::Likely);
    assert_eq!(role(s, "from"), ["model java . . p/O#"]);
    assert_eq!(role(s, "extracted"), ["model java . . p/T#"]);
    assert_eq!(role(s, "moved").len(), 4);
    assert_eq!(s.aliases["fowler2"], ["Extract Class"]);
    assert_eq!(s.aliases["refactoringminer"], ["Extract Class"]);
    assert!(
        s.evidence
            .iter()
            .any(|e| e.kind == "reference_to_extracted_type"),
        "{}",
        show(&r)
    );
    assert_eq!(s.preserves_behaviour, Tri::Unknown);

    let r = run(&a, &b);
    assert_eq!(ops(&r), ["inline-type"], "{}", show(&r));
    assert_explained(&r);
    let s = step(&r, "inline-type");
    assert_eq!(role(s, "inlined"), ["model java . . p/T#"]);
    assert_eq!(s.aliases["fowler2"], ["Inline Class"]);
    assert_eq!(s.aliases["refactoringminer"], ["Merge Class"]);
}

#[test]
fn java_extract_subclass_is_named_as_such() {
    let before = JAVA_O_BEFORE;
    let after = "package p;\npublic class O {\n    int keep() { return 7; }\n}\nclass T extends O {\n    private int f1;\n    private int f2;\n    int sum() { return f1 + f2 + 1; }\n    int diff() { return f1 - f2 - 1; }\n}\n";
    let r = run(
        &fp_model(&[("src/O.java", before)]),
        &fp_model(&[("src/O.java", after)]),
    );
    let s = step(&r, "extract-type");
    assert_eq!(s.aliases["refactoringminer"], ["Extract Subclass"]);
    assert_eq!(s.aliases["fowler2"], ["Extract Class"]);
    assert_eq!(s.confidence, Confidence::Likely);
}

#[test]
fn typescript_extract_class() {
    let before = "export class O {\n  f1 = 1;\n  f2 = 2;\n  sum() { return this.f1 + this.f2 + 1; }\n  diff() { return this.f1 - this.f2 - 1; }\n  keep() { return 7; }\n}\n";
    let after = "export class O {\n  t: T = new T();\n  keep() { return 7; }\n}\nexport class T {\n  f1 = 1;\n  f2 = 2;\n  sum() { return this.f1 + this.f2 + 1; }\n  diff() { return this.f1 - this.f2 - 1; }\n}\n";
    let (b, a) = (
        fp_model(&[("src/o.ts", before)]),
        fp_model(&[("src/o.ts", after)]),
    );
    let r = run(&b, &a);
    assert_eq!(ops(&r), ["extract-type"], "{}", show(&r));
    assert_explained(&r);
    assert_never_exact(&r);
    let r = run(&a, &b);
    assert_eq!(ops(&r), ["inline-type"], "{}", show(&r));
    assert_explained(&r);
}

#[test]
fn python_extract_class() {
    let before = "class O:\n    def sum(self, a, b):\n        return a + b + 1\n\n    def diff(self, a, b):\n        return a - b - 1\n\n    def keep(self):\n        return 7\n";
    let after = "class T:\n    def sum(self, a, b):\n        return a + b + 1\n\n    def diff(self, a, b):\n        return a - b - 1\n\n\nclass O:\n    t: T\n\n    def keep(self):\n        return 7\n";
    let (b, a) = (
        fp_model(&[("pkg/o.py", before)]),
        fp_model(&[("pkg/o.py", after)]),
    );
    let r = run(&b, &a);
    assert_eq!(ops(&r), ["extract-type"], "{}", show(&r));
    assert_explained(&r);
    assert_never_exact(&r);
    let r = run(&a, &b);
    assert_eq!(ops(&r), ["inline-type"], "{}", show(&r));
    assert_explained(&r);
}

// ---- encapsulate field, introduce parameter object ----

#[test]
fn java_encapsulate_field() {
    let before = "package p;\npublic class A {\n    public int count;\n    void inc() { count = count + 1; }\n    int twice() { return count * 2; }\n}\n";
    let after = "package p;\npublic class A {\n    private int count;\n    public int getCount() { return count; }\n    public void setCount(int c) { count = c; }\n    void inc() { setCount(getCount() + 1); }\n    int twice() { return getCount() * 2; }\n}\n";
    let (b, a) = (
        fp_model(&[("src/A.java", before)]),
        fp_model(&[("src/A.java", after)]),
    );
    let r = run(&b, &a);
    assert_eq!(ops(&r), ["encapsulate-field"], "{}", show(&r));
    assert_explained(&r);
    assert_never_exact(&r);
    let s = step(&r, "encapsulate-field");
    assert_eq!(s.confidence, Confidence::Likely);
    assert_eq!(role(s, "field"), ["model java . . p/A#count."]);
    assert_eq!(role(s, "accessors").len(), 2);
    let items = |kind: &str| {
        let e = s.evidence.iter().find(|e| e.kind == kind).expect(kind);
        assert_eq!(e.detail["basis"], "site_flags");
        e.items.clone()
    };
    assert_eq!(
        items("accessor_getters"),
        ["model java . . p/A#getCount()."]
    );
    assert_eq!(
        items("accessor_setters"),
        ["model java . . p/A#setCount()."]
    );
    assert_eq!(
        s.aliases["fowler2"],
        ["Encapsulate Variable", "Encapsulate Field"]
    );
    assert_eq!(s.aliases["refactoringminer"], ["Encapsulate Attribute"]);
    assert_eq!(s.aliases["opdyke"], ["abstract access to member variable"]);
}

#[test]
fn java_two_getters_are_not_a_getter_and_setter_pair() {
    let before = "package p;\npublic class A {\n    public int count;\n    void keep() { }\n}\n";
    let after = "package p;\npublic class A {\n    private int count;\n    public int getCount() { return count; }\n    public int peekCount() { return count; }\n    void keep() { }\n}\n";
    let r = run(
        &fp_model(&[("src/A.java", before)]),
        &fp_model(&[("src/A.java", after)]),
    );
    let found: Vec<_> = r
        .steps
        .iter()
        .filter(|s| s.operator.as_str() == "encapsulate-field")
        .collect();
    assert_eq!(found.len(), 1, "{}", show(&r));
    for s in found {
        assert_eq!(s.confidence, Confidence::Low, "{}", show(&r));
        assert!(s.evidence.iter().any(|e| e.kind == "accessor_getters"));
        assert!(!s.evidence.iter().any(|e| e.kind == "accessor_setters"));
    }
}

#[test]
fn java_a_new_reader_of_a_field_is_not_an_encapsulation() {
    let before =
        "package p;\npublic class A {\n    int count;\n    void inc() { count = count + 1; }\n}\n";
    let after = "package p;\npublic class A {\n    int count;\n    void inc() { count = count + 1; }\n    int twice() { return count * 2; }\n}\n";
    let r = run(
        &fp_model(&[("src/A.java", before)]),
        &fp_model(&[("src/A.java", after)]),
    );
    // Nothing moved into it and nobody calls it: at most a low step.
    for s in r
        .steps
        .iter()
        .filter(|s| s.operator.as_str() == "encapsulate-field")
    {
        assert_eq!(s.confidence, Confidence::Low, "{}", show(&r));
    }
}

#[test]
fn java_introduce_parameter_object() {
    let before = "package p;\npublic class A {\n    int area(int w, int h, int d) { return w * h * d; }\n    int keep(int x) { return x; }\n}\n";
    let after = "package p;\npublic class A {\n    int area(Dims p) { return p.w * p.h * p.d; }\n    int keep(int x) { return x; }\n}\nclass Dims {\n    int w;\n    int h;\n    int d;\n}\n";
    let (b, a) = (
        fp_model(&[("src/A.java", before)]),
        fp_model(&[("src/A.java", after)]),
    );
    let r = run(&b, &a);
    assert_eq!(ops(&r), ["introduce-parameter-object"], "{}", show(&r));
    assert_explained(&r);
    assert_never_exact(&r);
    let s = step(&r, "introduce-parameter-object");
    assert_eq!(s.confidence, Confidence::Likely);
    assert_eq!(role(s, "object"), ["model java . . p/Dims#"]);
    assert_eq!(role(s, "removed").len(), 3);
    assert_eq!(s.aliases["fowler2"], ["Introduce Parameter Object"]);
    // It explains what change-signature would, and more.
    assert_eq!(count(&r, "change-signature"), 0);
}

#[test]
fn python_introduce_parameter_object() {
    let before = "class A:\n    def area(self, w, h, d):\n        return w * h * d\n";
    let after = "class Dims:\n    w: int\n    h: int\n    d: int\n\n\nclass A:\n    def area(self, p: Dims):\n        return p.w * p.h * p.d\n";
    let (b, a) = (
        fp_model(&[("pkg/a.py", before)]),
        fp_model(&[("pkg/a.py", after)]),
    );
    let r = run(&b, &a);
    assert_eq!(ops(&r), ["introduce-parameter-object"], "{}", show(&r));
    assert_explained(&r);
    assert_never_exact(&r);
    assert_eq!(count(&r, "change-signature"), 0);
}

// ---- the engine does not let a member step hide an edit of its owner ----

fn residual_changed(r: &Report) -> Vec<(String, Vec<String>)> {
    r.residual
        .entities_changed
        .iter()
        .map(|c| (c.before.clone(), c.facets.clone()))
        .collect()
}

#[test]
fn a_moved_method_does_not_explain_an_edit_of_another_method_of_its_owner() {
    let java = |a: &str, b: &str| format!("package p;\nclass A {{ {a} }}\nclass B {{ {b} }}\n");
    let m = "int m(int x) { return x + 1 + 2; }";
    let before = fp_model(&[(
        "src/A.java",
        &java(&format!("{m} int other() {{ return 5; }}"), "void z() { }"),
    )]);
    let after = fp_model(&[(
        "src/A.java",
        &java(
            "int other() { return 5 + 9 + 11; }",
            &format!("void z() {{ }} {m}"),
        ),
    )]);
    let r = run(&before, &after);
    assert_eq!(ops(&r), ["move-member"], "{}", show(&r));
    let changed = residual_changed(&r);
    assert!(
        changed
            .iter()
            .any(|(k, f)| k == "model java . . p/A#other()." && f == &["fingerprint"]),
        "{changed:?}"
    );
}

#[test]
fn a_moved_method_does_not_explain_an_edit_of_the_owners_own_body() {
    let java = |a: &str, b: &str| format!("package p;\nclass A {{ {a} }}\nclass B {{ {b} }}\n");
    let m = "int m(int x) { return x + 1 + 2; }";
    // The owner also gains a field initialiser: its own tokens changed.
    let before = fp_model(&[(
        "src/A.java",
        &java(
            &format!("int z; {m} int k() {{ return 5; }}"),
            "void y() { }",
        ),
    )]);
    let after = fp_model(&[(
        "src/A.java",
        &java(
            "int z = 5 + 6; int k() { return 5; }",
            &format!("void y() {{ }} {m}"),
        ),
    )]);
    let r = run(&before, &after);
    assert_eq!(ops(&r), ["move-member"], "{}", show(&r));
    let changed = residual_changed(&r);
    assert_eq!(
        changed,
        [(
            "model java . . p/A#".to_string(),
            vec!["fingerprint".to_string()]
        )],
        "{}",
        show(&r)
    );
    // The same move alone leaves the owner explained.
    let clean = fp_model(&[(
        "src/A.java",
        &java(
            "int z; int k() { return 5; }",
            &format!("void y() {{ }} {m}"),
        ),
    )]);
    let base = fp_model(&[(
        "src/A.java",
        &java(
            &format!("int z; {m} int k() {{ return 5; }}"),
            "void y() { }",
        ),
    )]);
    let r = run(&base, &clean);
    assert_eq!(ops(&r), ["move-member"], "{}", show(&r));
    assert_explained(&r);
}

#[test]
fn spans_never_cover_the_owners_other_lines() {
    let class = |name: &str, body: &str| {
        format!(
            "Class {{\n\t#name : '{name}',\n\t#superclass : 'Object',\n\t#package : 'P'\n}}\n\n{body}"
        )
    };
    let size = "{ #category : 'x' }\n%C% >> size [\n\t^ 1 + 2\n]\n";
    let other = "{ #category : 'x' }\nFoo >> other [\n\t^ 5\n]\n";
    let go_b = "{ #category : 'x' }\nFoo >> go [\n\t^ Foo new size\n]\n";
    let go_a = "{ #category : 'x' }\nFoo >> go [\n\t^ Bar new size\n]\n";
    let other_a = "{ #category : 'x' }\nFoo >> other [\n\t^ 5 + 6 + 7\n]\n";
    let before = pharo_fp_model(&[
        (
            "src/P/Foo.class.st",
            &class(
                "Foo",
                &format!("{}\n{other}\n{go_b}", size.replace("%C%", "Foo")),
            ),
        ),
        ("src/P/Bar.class.st", &class("Bar", "")),
    ]);
    let after = pharo_fp_model(&[
        (
            "src/P/Foo.class.st",
            &class("Foo", &format!("{other_a}\n{go_a}")),
        ),
        (
            "src/P/Bar.class.st",
            &class("Bar", &size.replace("%C%", "Bar")),
        ),
    ]);
    let r = run(&before, &after);
    let _ = step(&r, "move-member");
    // Whatever its confidence, no span reaches the lines of `other` (the
    // unrelated edit) in the owner's file.
    let foo = &r.spans.get("src/P/Foo.class.st");
    if let Some(sp) = foo {
        let m = after_range(&before, "Foo#other");
        for (s, e) in &sp.before {
            assert!(!(*s <= m.1 && m.0 <= *e), "{sp:?} covers `other` {m:?}");
        }
    }
}

fn after_range(m: &Model, name: &str) -> (u32, u32) {
    let e = m
        .entities()
        .find(|e| e.key().contains(name))
        .expect("entity");
    let r = e.range().expect("range");
    (r.start_line, r.end_line)
}

// ---- negatives ----

#[test]
fn a_helper_no_shrunk_method_calls_is_not_an_extraction() {
    let big = fp_model(&[("src/A.java", &java_class(JAVA_BIG))]);
    // `total` lost code (deleted) and a similar-sized helper appeared that
    // nobody calls.
    let after = java_class(
        "int total(int a, int b) {\n        int s = a * 2;\n        System.out.println(s);\n        return s;\n    }\n    int scale(int a, int b) {\n        int s = a * 2;\n        s = s + b * 3;\n        s = s - a / 4;\n        return s;\n    }",
    );
    let r = run(&big, &fp_model(&[("src/A.java", &after)]));
    assert_eq!(count(&r, "extract-callable"), 0, "{}", show(&r));
    assert!(tier2(&r).is_empty(), "{}", show(&r));
    assert!(
        r.residual
            .entities_added
            .iter()
            .any(|e| e.key.ends_with("A#scale().")),
        "{}",
        show(&r)
    );
}

#[test]
fn a_called_helper_that_does_not_fit_the_shrink_is_not_an_extraction() {
    let before = java_class(
        "int total(int a) {\n        int s = a * 2;\n        s = s + 1;\n        return s;\n    }",
    );
    // `total` shrank a little and now calls a helper ten times its size.
    let after = java_class(
        "int total(int a) {\n        return help(a);\n    }\n    int help(int a) {\n        int s = a * 2;\n        s = s + a * 3;\n        s = s + a * 4;\n        s = s + a * 5;\n        s = s + a * 6;\n        s = s + a * 7;\n        s = s + a * 8;\n        s = s + a * 9;\n        s = s + a * 10;\n        s = s + a * 11;\n        s = s + a * 12;\n        s = s + a * 13;\n        s = s + a * 14;\n        return s;\n    }",
    );
    let r = run(
        &fp_model(&[("src/A.java", &before)]),
        &fp_model(&[("src/A.java", &after)]),
    );
    assert_eq!(count(&r, "extract-callable"), 0, "{}", show(&r));
}

#[test]
fn a_method_that_shrank_because_code_was_deleted_is_not_an_extraction() {
    let after =
        java_class("int total(int a, int b) {\n        int s = a * 2;\n        return s;\n    }");
    let r = run(
        &fp_model(&[("src/A.java", &java_class(JAVA_BIG))]),
        &fp_model(&[("src/A.java", &after)]),
    );
    assert!(tier2(&r).is_empty(), "{}", show(&r));
    assert!(
        residual_changed(&r)
            .iter()
            .any(|(k, _)| k == "model java . . p/A#total()."),
        "{}",
        show(&r)
    );
}

#[test]
fn an_unrelated_removed_method_is_not_an_inline() {
    // `scale` is deleted and nobody grew: dead code removal.
    let before = java_class(JAVA_EXTRACTED);
    let after = java_class(
        "int total(int a, int b) {\n        int s = scale(a, b);\n        System.out.println(s);\n        return s;\n    }",
    );
    let r = run(
        &fp_model(&[("src/A.java", &before)]),
        &fp_model(&[("src/A.java", &after)]),
    );
    assert_eq!(count(&r, "inline-callable"), 0, "{}", show(&r));
}

#[test]
fn without_fingerprints_tier_two_is_not_looked_for_and_never_exact() {
    let (b, a) = (
        ts_model(&[("src/A.java", &java_class(JAVA_BIG))]),
        ts_model(&[("src/A.java", &java_class(JAVA_EXTRACTED))]),
    );
    let r = run(&b, &a);
    for s in tier2(&r) {
        assert!(s.confidence <= Confidence::Low, "{}", show(&r));
    }
    for op in [
        "extract-callable",
        "inline-callable",
        "extract-and-move-callable",
        "move-and-inline-callable",
        "extract-type",
        "inline-type",
        "encapsulate-field",
        "introduce-parameter-object",
    ] {
        let gap = r
            .not_looked_for
            .iter()
            .find(|n| n.op.as_str() == op && n.reason.contains("fingerprints"));
        assert!(gap.is_some(), "{op}: {:?}", r.not_looked_for);
    }
    // Class extraction without fingerprints: members line up by name only.
    let r = run(
        &ts_model(&[("src/O.java", JAVA_O_BEFORE)]),
        &ts_model(&[("src/O.java", JAVA_O_AFTER)]),
    );
    for s in tier2(&r) {
        assert!(s.confidence <= Confidence::Low, "{}", show(&r));
    }
    // With fingerprints on, nothing is listed as missing them.
    let r = run(
        &fp_model(&[("src/O.java", JAVA_O_BEFORE)]),
        &fp_model(&[("src/O.java", JAVA_O_AFTER)]),
    );
    assert!(
        r.not_looked_for
            .iter()
            .all(|n| !n.reason.contains("fingerprints")),
        "{:?}",
        r.not_looked_for
    );
}

#[test]
fn tier_two_output_is_deterministic() {
    let (b, a) = (
        fp_model(&[("src/O.java", JAVA_O_BEFORE)]),
        fp_model(&[("src/O.java", JAVA_O_AFTER)]),
    );
    let first = show(&run(&b, &a));
    for _ in 0..3 {
        assert_eq!(show(&run(&b, &a)), first);
    }
}

#[test]
fn several_extractions_from_one_source() {
    let before = java_class(
        "int total(int a, int b) {\n        int s = a * 2;\n        s = s + b * 3;\n        s = s - a / 4;\n        int t = b * 5;\n        t = t + a * 6;\n        t = t - b / 7;\n        return s + t;\n    }",
    );
    let after = java_class(
        "int total(int a, int b) {\n        int s = first(a, b);\n        int t = second(a, b);\n        return s + t;\n    }\n    int first(int a, int b) {\n        int s = a * 2;\n        s = s + b * 3;\n        s = s - a / 4;\n        return s;\n    }\n    int second(int a, int b) {\n        int t = b * 5;\n        t = t + a * 6;\n        t = t - b / 7;\n        return t;\n    }",
    );
    let r = run(
        &fp_model(&[("src/A.java", &before)]),
        &fp_model(&[("src/A.java", &after)]),
    );
    assert_eq!(count(&r, "extract-callable"), 2, "{}", show(&r));
    assert_explained(&r);
}

// ---- partial extraction inside a branch ----

#[test]
fn typescript_extract_of_part_of_an_if_body() {
    let ts = |body: &str| format!("export class A {{\n{body}\n}}\n");
    let before = "  total(n: number) {\n    let s = 0;\n    for (let i = 0; i < n; i++) {\n      if (i > 0) {\n        s += i * 2;\n      }\n    }\n    console.log(s);\n    return s;\n  }";
    let after = "  total(n: number) {\n    let s = 0;\n    for (let i = 0; i < n; i++) {\n      if (i > 0) {\n        s += this.weight(i);\n      }\n    }\n    console.log(s);\n    return s;\n  }\n  weight(i: number) {\n    return i * 2;\n  }";
    let (b, a) = (
        fp_model(&[("src/a.ts", &ts(before))]),
        fp_model(&[("src/a.ts", &ts(after))]),
    );
    let r = run(&b, &a);
    assert_eq!(ops(&r), ["extract-callable"], "{}", show(&r));
    assert_explained(&r);
    let r = run(&a, &b);
    assert_eq!(ops(&r), ["inline-callable"], "{}", show(&r));
    assert_explained(&r);
}

#[test]
fn java_extract_of_part_of_an_if_body() {
    let before = java_class(
        "int total(int n) {\n        int s = 0;\n        for (int i = 0; i < n; i++) {\n            if (i > 0) {\n                s += i * 2;\n            }\n        }\n        System.out.println(s);\n        return s;\n    }",
    );
    let after = java_class(
        "int total(int n) {\n        int s = 0;\n        for (int i = 0; i < n; i++) {\n            if (i > 0) {\n                s += weight(i);\n            }\n        }\n        System.out.println(s);\n        return s;\n    }\n    int weight(int i) {\n        return i * 2;\n    }",
    );
    let r = run(
        &fp_model(&[("src/A.java", &before)]),
        &fp_model(&[("src/A.java", &after)]),
    );
    assert_eq!(ops(&r), ["extract-callable"], "{}", show(&r));
    assert_explained(&r);
}

// ---- a new type in a new file ----

#[test]
fn typescript_extract_class_into_a_new_file_covers_the_file() {
    let before = "export class O {\n  f1 = 1;\n  f2 = 2;\n  sum() { return this.f1 + this.f2 + 1; }\n  diff() { return this.f1 - this.f2 - 1; }\n  keep() { return 7; }\n}\n";
    let after_o = "import { T } from './t';\nexport class O {\n  t: T = new T();\n  keep() { return 7; }\n}\n";
    let after_t = "export class T {\n  f1 = 1;\n  f2 = 2;\n  sum() { return this.f1 + this.f2 + 1; }\n  diff() { return this.f1 - this.f2 - 1; }\n}\n";
    let (b, a) = (
        fp_model(&[("src/o.ts", before)]),
        fp_model(&[("src/o.ts", after_o), ("src/t.ts", after_t)]),
    );
    let r = run(&b, &a);
    assert_eq!(ops(&r), ["extract-type"], "{}", show(&r));
    assert_explained(&r);
    let r = run(&a, &b);
    assert_eq!(ops(&r), ["inline-type"], "{}", show(&r));
    assert_explained(&r);
}

#[test]
fn java_extract_class_into_a_new_file_covers_the_file() {
    let after_o =
        "package p;\npublic class O {\n    private T t;\n    int keep() { return 7; }\n}\n";
    let after_t = "package p;\nclass T {\n    private int f1;\n    private int f2;\n    int sum() { return f1 + f2 + 1; }\n    int diff() { return f1 - f2 - 1; }\n}\n";
    let (b, a) = (
        fp_model(&[("src/O.java", JAVA_O_BEFORE)]),
        fp_model(&[("src/O.java", after_o), ("src/T.java", after_t)]),
    );
    let r = run(&b, &a);
    assert_eq!(ops(&r), ["extract-type"], "{}", show(&r));
    assert_explained(&r);
    let r = run(&a, &b);
    assert_eq!(ops(&r), ["inline-type"], "{}", show(&r));
    assert_explained(&r);
}

#[test]
fn a_new_file_with_unexplained_content_stays_in_the_residual() {
    let before = "export class O {\n  keep() { return 7; }\n}\n";
    let (b, a) = (
        fp_model(&[("src/o.ts", before)]),
        fp_model(&[
            ("src/o.ts", before),
            ("src/t.ts", "export class T {\n  fresh() { return 1; }\n}\n"),
        ]),
    );
    let r = run(&b, &a);
    assert!(
        r.residual
            .entities_added
            .iter()
            .any(|e| e.key.contains("t.ts")),
        "{}",
        show(&r)
    );
}
