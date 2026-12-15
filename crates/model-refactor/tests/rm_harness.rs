//! The RefactoringMiner differential harness (`tests/common/rm.rs`) on a
//! small synthetic RM JSON and models built in memory.

mod common;

use common::rm::{self, Comparison, Mapping};
use common::*;
use model_refactor::Report;

const BEFORE: &str = "export class SessionStore {
  load(id: string) { const v = this.get(id); if (!v) { return null; } return v.trim(); }
  get(id: string) { return localStorage.getItem(id); }
  total(items: number[]) { let s = 0; for (const i of items) { if (i > 0) { s += i * 2; } } return s; }
}
";

fn after() -> String {
    BEFORE
        .replace("get(id: string)", "fetch(id: string)")
        .replace("this.get(id)", "this.fetch(id)")
}

fn report() -> Report {
    engine().run(
        &fp_model(&[("src/a/store.ts", BEFORE)]),
        &fp_model(&[("src/a/store.ts", &after())]),
    )
}

fn rm_json(extra: &str) -> String {
    format!(
        r#"{{"commits":[{{"repository":"r","sha1":"abc123","url":"u","refactorings":[
{{"type":"Rename Method","description":"Rename Method get to fetch",
 "leftSideLocations":[{{"filePath":"src/a/store.ts","startLine":3,"endLine":3,"startColumn":3,"endColumn":60,"codeElementType":"METHOD_DECLARATION","description":"original","codeElement":"get(id: string)"}}],
 "rightSideLocations":[{{"filePath":"src/a/store.ts","startLine":3,"endLine":3,"startColumn":3,"endColumn":60,"codeElementType":"METHOD_DECLARATION","description":"renamed","codeElement":"fetch(id: string)"}}]}},
{{"type":"Extract Variable","description":"x","leftSideLocations":[],"rightSideLocations":[]}}{extra}
]}},{{"sha1":"nopairs","refactorings":[]}}]}}"#
    )
}

#[test]
fn parses_commits_and_refactorings() {
    let json = rm_json("");
    let all = rm::parse(&json).expect("parse");
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].commit, "abc123");
    assert_eq!(all[0].kind, "Rename Method");
    assert_eq!(all[0].left[0].file_path, "src/a/store.ts");
    assert_eq!(all[0].right[0].code_element, "fetch(id: string)");
    assert_eq!(rm::commits(&json).expect("commits"), ["abc123", "nopairs"]);
    assert!(rm::parse("{").is_err());
}

#[test]
fn types_map_through_the_alias_table() {
    let t = rm::alias_table();
    assert_eq!(
        rm::map_type(&t, "Rename Method"),
        Mapping::Looked(vec![model_refactor::ops::OperatorId("rename")])
    );
    assert!(matches!(
        rm::map_type(&t, "Frobnicate Everything"),
        Mapping::NotLookedFor(_)
    ));
}

#[test]
fn a_matching_rename_is_a_true_positive_and_recalled() {
    let r = report();
    let all = rm::parse(&rm_json("")).expect("parse");
    let mut c = Comparison::default();
    c.add("abc123", &all, &r);
    let rename = &c.per_operator["rename"];
    assert_eq!(
        (rename.steps, rename.true_positive),
        (1, 1),
        "{}",
        c.to_markdown()
    );
    assert_eq!((rename.expected, rename.recalled), (1, 1));
    assert!(c.false_positives.is_empty() && c.false_negatives.is_empty());
    assert_eq!(c.exact_wrong(), 0);
    let level = r.steps[0].confidence.as_str();
    assert_eq!(c.per_confidence[level].true_positive, 1);
    // Extract Variable has no implemented operator: reported, not counted.
    assert_eq!(c.not_looked_for["Extract Variable"].0, 1);
    assert!(c.to_markdown().contains("| rename |"));
    assert_eq!(c.to_json()["per_operator"]["rename"]["precision"], 1.0);
}

#[test]
fn a_step_elsewhere_is_a_false_positive_and_the_rm_one_a_false_negative() {
    let r = report();
    let json = rm_json("").replace(
        "\"startLine\":3,\"endLine\":3",
        "\"startLine\":40,\"endLine\":41",
    );
    let all = rm::parse(&json).expect("parse");
    let mut c = Comparison::default();
    c.add("abc123", &all, &r);
    let rename = &c.per_operator["rename"];
    assert_eq!((rename.true_positive, rename.false_positive), (0, 1));
    assert_eq!((rename.expected, rename.recalled), (1, 0));
    assert_eq!(c.false_positives.len(), 1);
    assert_eq!(c.false_negatives.len(), 1);
    assert_eq!(c.false_negatives[0]["type"], "Rename Method");
}

#[test]
fn another_file_or_operator_does_not_match() {
    let r = report();
    let json = rm_json("").replace("src/a/store.ts", "src/other.ts");
    let mut c = Comparison::default();
    c.add("abc123", &rm::parse(&json).expect("parse"), &r);
    assert_eq!(c.per_operator["rename"].true_positive, 0);
    let json = rm_json("").replace("Rename Method", "Move Method");
    let mut c = Comparison::default();
    c.add("abc123", &rm::parse(&json).expect("parse"), &r);
    assert_eq!(c.per_operator["rename"].true_positive, 0);
}

#[test]
fn a_commit_without_steps_misses_everything() {
    let m = fp_model(&[("src/a/store.ts", BEFORE)]);
    let r = engine().run(&m, &m);
    let mut c = Comparison::default();
    c.add("abc123", &rm::parse(&rm_json("")).expect("parse"), &r);
    assert_eq!(c.per_operator["rename"].recalled, 0);
    assert_eq!(c.false_negatives.len(), 1);
    assert_eq!(c.per_confidence["low"].recalled, 0);
}
