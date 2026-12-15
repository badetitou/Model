use serde_json::Value;

use crate::Engine;

fn run(engine: &Engine, query: &str) -> Value {
    let request = serde_json::json!({ "query": query }).to_string();
    serde_json::from_str(&engine.execute(&request).unwrap()).unwrap()
}

fn engine() -> Engine {
    let mut e = Engine::new();
    e.add_file(
        "src/Greeter.java",
        "package demo;\npublic class Greeter {\n  public String hello() { return helper(); }\n  private String helper() { return \"hi\"; }\n}\n",
    );
    e.add_file(
        "src/app.ts",
        "export class App { run(): void { this.stop(); } stop(): void {} }\n",
    );
    e.add_file("README.md", "# ignored");
    e.build().unwrap();
    e
}

#[test]
fn indexes_in_memory_sources_and_answers_graphql() {
    let e = engine();
    let json = run(&e, "{ classes { nodes { name } } }");
    assert!(json["errors"].is_null(), "{json}");
    let names: Vec<&str> = json["data"]["classes"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"Greeter"), "{names:?}");
    assert!(names.contains(&"App"), "{names:?}");
}

#[test]
fn reports_a_query_error_in_the_response() {
    let json = run(&engine(), "{ nope }");
    assert!(json["errors"].is_array());
}

#[test]
fn refuses_before_build_and_on_bad_json() {
    assert!(Engine::new().execute("{}").is_err());
    assert!(engine().execute("nope").is_err());
}

fn java(body: &str) -> Vec<(String, String)> {
    vec![(
        "src/Greeter.java".to_string(),
        format!("package demo;\npublic class Greeter {{\n{body}\n}}\n"),
    )]
}

#[test]
fn diffs_two_file_sets_in_memory() {
    let before = java("  public String hello() { return \"hi\"; }");
    let after =
        java("  public String hello() { return \"hi\"; }\n  public int extra() { return 1; }");
    let json: Value = serde_json::from_str(&Engine::diff(&before, &after, 100).unwrap()).unwrap();
    assert_eq!(json["schema"], "model.diff/1", "{json}");
    assert!(json.to_string().contains("extra"), "{json}");
}

#[test]
fn diff_options_carry_labels_and_limit() {
    let before = java("  public String hello() { return \"hi\"; }");
    let after = java("  public int extra() { return 1; }");
    let options = r#"{"limit":1,"before_label":"v1","after_label":"v2"}"#;
    let json: Value =
        serde_json::from_str(&Engine::diff_with(&before, &after, options).unwrap()).unwrap();
    assert_eq!(json["before"]["label"], "v1", "{json}");
    assert_eq!(json["after"]["label"], "v2", "{json}");
    // Empty options are the defaults; bad options are an error.
    assert!(Engine::diff_with(&before, &after, "").is_ok());
    assert!(Engine::diff_with(&before, &after, "nope").is_err());
}

#[test]
fn detects_refactorings_between_two_file_sets() {
    let before = java("  public String hello() { return \"hi\" + \"there\"; }");
    let after = java("  public String greet() { return \"hi\" + \"there\"; }");
    let json: Value =
        serde_json::from_str(&Engine::refactorings(&before, &after, "").unwrap()).unwrap();
    assert_eq!(json["schema"], "model.refactor/1", "{json}");
    assert!(json.to_string().contains("greet"), "{json}");

    let limited = r#"{"op":["rename"],"min_confidence":"low","limit":5}"#;
    assert!(Engine::refactorings(&before, &after, limited).is_ok());
    assert!(Engine::refactorings(&before, &after, r#"{"op":["nope"]}"#).is_err());
    assert!(Engine::refactorings(&before, &after, r#"{"min_confidence":"x"}"#).is_err());
    assert!(Engine::refactorings(&before, &after, "nope").is_err());
}
