#![allow(dead_code)]
//! Shared helpers: profiles from the language crates' data files and models
//! built from in-memory sources.

pub mod rm;

use model_core::{Model, ModelBuilder};
use model_refactor::{Engine, Profiles, Report};
use model_treesitter::{ExtractOptions, extract_sources};

/// Every bundled profile, as the language crates expose them.
pub fn profile_sources() -> Vec<&'static str> {
    let mut all: Vec<&'static str> = model_treesitter::refactor_profiles()
        .iter()
        .map(|(_, json)| *json)
        .collect();
    all.push(model_lang_pharo::REFACTOR_PROFILE);
    all
}

pub fn profiles() -> Profiles {
    Profiles::from_json_strs(&profile_sources()).expect("profiles")
}

pub fn engine() -> Engine {
    Engine::new(profiles())
}

pub fn ts_model(sources: &[(&str, &str)]) -> Model {
    let mut b = ModelBuilder::new();
    extract_sources(&mut b, sources, &ExtractOptions::default()).expect("extract");
    b.build()
}

/// A model from in-memory sources, with body fingerprints.
pub fn fp_model(sources: &[(&str, &str)]) -> Model {
    let mut b = ModelBuilder::new();
    let opts = ExtractOptions {
        fingerprints: true,
        ..ExtractOptions::default()
    };
    extract_sources(&mut b, sources, &opts).expect("extract");
    b.build()
}

/// A Tonel model from in-memory sources, with body fingerprints.
pub fn pharo_fp_model(sources: &[(&str, &str)]) -> Model {
    let mut b = ModelBuilder::new();
    let files: Vec<(String, String)> = sources
        .iter()
        .map(|(p, s)| (p.to_string(), s.to_string()))
        .collect();
    let mut warnings = Vec::new();
    let opts = model_lang_pharo::PharoOptions { fingerprints: true };
    model_lang_pharo::extract_sources_with(&mut b, &files, &opts, &mut warnings);
    b.build()
}

pub fn pharo_model(sources: &[(&str, &str)]) -> Model {
    let mut b = ModelBuilder::new();
    let files: Vec<(String, String)> = sources
        .iter()
        .map(|(p, s)| (p.to_string(), s.to_string()))
        .collect();
    let mut warnings = Vec::new();
    model_lang_pharo::extract_sources(&mut b, &files, &mut warnings);
    b.build()
}

pub fn ops(report: &Report) -> Vec<String> {
    report
        .steps
        .iter()
        .map(|s| {
            s.op.iter()
                .map(|o| o.as_str())
                .collect::<Vec<_>>()
                .join("+")
        })
        .collect()
}
