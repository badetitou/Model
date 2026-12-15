//! A container renamed together with one of its members: the container is
//! matched on the fraction of children that agree (by descriptor or by
//! fingerprint), then the member phase finds what is left inside it.

mod common;

use common::*;
use model_refactor::Report;

fn show(r: &Report) -> String {
    format!("{:?}\nresidual: {}\n", ops(r), r.to_json(0)["residual"])
}

fn count(r: &Report, op: &str) -> usize {
    ops(r).iter().filter(|o| o.as_str() == op).count()
}

const TS_BEFORE: &str = "export class SessionStore {
  load(id: string) { const v = this.get(id); if (!v) { return null; } return v.trim(); }
  get(id: string) { return localStorage.getItem(id); }
  total(items: number[]) { let s = 0; for (const i of items) { if (i > 0) { s += i * 2; } } return s; }
}
";

fn ts_both() -> String {
    TS_BEFORE
        .replace("SessionStore", "SessionRepo")
        .replace("get(id: string)", "fetch(id: string)")
        .replace("this.get(id)", "this.fetch(id)")
}

#[test]
fn ts_type_rename_alone() {
    let a = TS_BEFORE.replace("SessionStore", "SessionRepo");
    let r = engine().run(
        &fp_model(&[("src/a/store.ts", TS_BEFORE)]),
        &fp_model(&[("src/a/store.ts", &a)]),
    );
    assert_eq!(ops(&r), ["rename"], "{}", show(&r));
}

#[test]
fn ts_method_rename_alone() {
    let a = TS_BEFORE
        .replace("get(id: string)", "fetch(id: string)")
        .replace("this.get(id)", "this.fetch(id)");
    let r = engine().run(
        &fp_model(&[("src/a/store.ts", TS_BEFORE)]),
        &fp_model(&[("src/a/store.ts", &a)]),
    );
    assert_eq!(ops(&r), ["rename"], "{}", show(&r));
}

#[test]
fn ts_class_and_method_renamed_together() {
    let r = engine().run(
        &fp_model(&[("src/a/store.ts", TS_BEFORE)]),
        &fp_model(&[("src/a/store.ts", &ts_both())]),
    );
    assert_eq!(ops(&r), ["rename", "rename"], "{}", show(&r));
    assert!(r.residual.is_empty(), "{}", show(&r));
    assert_eq!(
        r.steps[1].depends_on,
        vec![r.steps[0].id.clone()],
        "{}",
        show(&r)
    );
}

#[test]
fn ts_file_moved_and_class_renamed() {
    let a = TS_BEFORE.replace("SessionStore", "SessionRepo");
    let r = engine().run(
        &fp_model(&[("src/a/store.ts", TS_BEFORE)]),
        &fp_model(&[("src/b/store.ts", &a)]),
    );
    assert_eq!(ops(&r), ["move-file", "rename"], "{}", show(&r));
    assert!(r.residual.is_empty(), "{}", show(&r));
}

#[test]
fn ts_file_moved_class_and_method_renamed_and_extraction() {
    let a = ts_both().replace("if (i > 0) { s += i * 2; }", "s += this.weight(i);");
    let a = a.replace(
        "  total(",
        "  weight(i: number) { if (i > 0) { return i * 2; } return 0; }\n  total(",
    );
    let r = engine().run(
        &fp_model(&[("src/a/store.ts", TS_BEFORE)]),
        &fp_model(&[("src/b/store.ts", &a)]),
    );
    let o = ops(&r);
    for want in ["move-file", "rename", "extract-callable"] {
        assert!(o.iter().any(|x| x == want), "missing {want}: {}", show(&r));
    }
    assert_eq!(count(&r, "rename"), 2, "{}", show(&r));
    assert!(!o.iter().any(|x| x.contains("move-type")), "{}", show(&r));
    let again = engine().run(
        &fp_model(&[("src/a/store.ts", TS_BEFORE)]),
        &fp_model(&[("src/b/store.ts", &a)]),
    );
    assert_eq!(r.to_json(0), again.to_json(0), "deterministic");
    assert!(r.residual.items() <= 3, "{}", show(&r));
}

#[test]
fn java_class_and_method_renamed_together() {
    let b = "package p;\nclass Store {\n  String load(String id) { String v = get(id); if (v == null) { return null; } return v.trim(); }\n  String get(String id) { return System.getProperty(id); }\n  int total(int[] xs) { int s = 0; for (int i : xs) { if (i > 0) { s += i * 2; } } return s; }\n}\n";
    let a = b
        .replace("Store", "Repo")
        .replace("get(", "fetch(")
        .replace("System.fetchProperty", "System.getProperty");
    let r = engine().run(
        &fp_model(&[("src/p/Store.java", b)]),
        &fp_model(&[("src/p/Store.java", &a)]),
    );
    assert_eq!(count(&r, "rename"), 2, "{}", show(&r));
    assert!(r.residual.is_empty(), "{}", show(&r));
}

#[test]
fn python_class_and_method_renamed_together() {
    let b = "class Store:\n    def load(self, id):\n        v = self.get(id)\n        if not v:\n            return None\n        return v.strip()\n    def get(self, id):\n        return cache.lookup(id)\n    def total(self, xs):\n        s = 0\n        for i in xs:\n            if i > 0:\n                s += i * 2\n        return s\n";
    let a = b
        .replace("Store", "Repo")
        .replace("def get(", "def fetch(")
        .replace("self.get(", "self.fetch(");
    let r = engine().run(
        &fp_model(&[("pkg/s.py", b)]),
        &fp_model(&[("pkg/s.py", &a)]),
    );
    assert_eq!(count(&r, "rename"), 2, "{}", show(&r));
    assert!(r.residual.is_empty(), "{}", show(&r));
}
