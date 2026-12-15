//! The `wasm-bindgen` face of [`Engine`]: the contract fluid loads (see its
//! `docs/guides/browser-analysis.md`).

use wasm_bindgen::prelude::*;

use crate::Engine;

fn js(e: anyhow::Error) -> JsError {
    JsError::new(&format!("{e:#}"))
}

/// `[["path", "text"], ...]` as sent by JS.
fn files(json: &str) -> Result<Vec<(String, String)>, JsError> {
    serde_json::from_str(json)
        .map_err(|e| JsError::new(&format!("expected a JSON array of [path, content]: {e}")))
}

/// `model.diff/1` between two file sets, each a JSON array of `[path, content]` pairs.
/// `limit` caps every list (`0` = all).
#[wasm_bindgen]
pub fn diff(before_json: &str, after_json: &str, limit: usize) -> Result<String, JsError> {
    Engine::diff(&files(before_json)?, &files(after_json)?, limit).map_err(js)
}

/// [`diff`] with options: empty or `{ "limit": n, "before_label": s, "after_label": s }`.
#[wasm_bindgen]
pub fn diff_with(
    before_json: &str,
    after_json: &str,
    options_json: &str,
) -> Result<String, JsError> {
    Engine::diff_with(&files(before_json)?, &files(after_json)?, options_json).map_err(js)
}

/// `model.refactor/1` between two file sets (JSON arrays of `[path, content]` pairs).
/// `options_json`: empty or `{ "op": [..], "min_confidence": "exact|likely|low", "limit": n, "before_label": s, "after_label": s }`.
#[wasm_bindgen]
pub fn refactorings(
    before_json: &str,
    after_json: &str,
    options_json: &str,
) -> Result<String, JsError> {
    Engine::refactorings(&files(before_json)?, &files(after_json)?, options_json).map_err(js)
}

/// `new ModelSession()`, `add_file(path, content)` for each file, `build()`, then `execute(json)`.
#[wasm_bindgen]
pub struct ModelSession(Engine);

#[wasm_bindgen]
impl ModelSession {
    #[wasm_bindgen(constructor)]
    pub fn new() -> ModelSession {
        ModelSession(Engine::new())
    }

    pub fn add_file(&mut self, path: String, content: String) {
        self.0.add_file(path, content);
    }

    pub fn build(&mut self) -> Result<(), JsError> {
        self.0.build().map_err(js)
    }

    /// Warnings of `build`, one per line.
    pub fn warnings(&self) -> String {
        self.0.warnings().join("\n")
    }

    pub fn execute(&self, request_json: &str) -> Result<String, JsError> {
        self.0.execute(request_json).map_err(js)
    }
}

impl Default for ModelSession {
    fn default() -> Self {
        Self::new()
    }
}
