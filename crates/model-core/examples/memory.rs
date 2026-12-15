//! Synthetic model of a large codebase, to measure the in-memory cost of
//! keeping every occurrence: `cargo run --release -p model-core --example memory`.

use std::time::Instant;

use model_core::{
    EntityKind, Fingerprinter, LanguageId, Model, ModelBuilder, Provenance, Range, RelationKind,
};

const TYPES: u32 = 20_000;
const METHODS_PER_TYPE: u32 = 10;
const CALLS_PER_METHOD: u32 = 25;

/// Four fingerprint props (`src.fp`, `src.fpn`, `src.sim`, `src.tokens`)
/// of a pseudo-body, distinct per entity.
fn fingerprint(b: &mut ModelBuilder, id: model_core::EntityId, n: u32) {
    let mut f = Fingerprinter::new();
    for t in 0..20 + n % 50 {
        f.push(&format!("tok{}", (n + t) % 97), t % 3 == 0);
    }
    f.finish().set_props(b.props_mut(id));
}

/// Heap bytes per entity of the model built with and without fingerprints.
fn fingerprint_cost() {
    let with = |fp: bool| -> (Model, usize) {
        let (m, _) = synthetic(fp);
        let n = m.entity_count();
        (m, n)
    };
    let (plain, n) = with(false);
    let (printed, _) = with(true);
    let (a, b) = (plain.memory().heap_bytes, printed.memory().heap_bytes);
    println!(
        "fingerprints: {n} entities; without {a} B ({:.1} B/entity), with {b} B ({:.1} B/entity), +{:.1} B per entity, +{:.1} B per fingerprinted entity ({:.1}%)",
        a as f64 / n as f64,
        b as f64 / n as f64,
        (b - a) as f64 / n as f64,
        (b - a) as f64 / f64::from(TYPES * (1 + METHODS_PER_TYPE)),
        100.0 * (b - a) as f64 / a as f64
    );
}

fn main() {
    let t = Instant::now();
    let (m, built) = synthetic(false);
    let s = m.memory();
    report(&m, &s, built, t);
    fingerprint_cost();
}

fn synthetic(fp: bool) -> (Model, std::time::Duration) {
    let t = Instant::now();
    let java = LanguageId::new("java");
    let mut b = ModelBuilder::new();
    let mut methods = Vec::new();
    for t in 0..TYPES {
        let pkg_key = format!("model java . . com/acme/p{}/", t % 200);
        let pkg = b.entity(&pkg_key, EntityKind::Namespace, &format!("p{}", t % 200));
        let ty_key = format!("{pkg_key}Type{t}#");
        let ty = b.entity(&ty_key, EntityKind::Class, &format!("Type{t}"));
        b.set_parent(ty, Some(pkg));
        b.set_language(ty, &java);
        if fp {
            fingerprint(&mut b, ty, t);
        }
        let file = format!("src/main/java/com/acme/p{}/Type{t}.java", t % 200);
        b.set_source(
            ty,
            &file,
            Range::new(2, 0, 400, 1),
            Some(Range::new(2, 13, 2, 20)),
        );
        for m in 0..METHODS_PER_TYPE {
            let id = b.entity(
                &format!("{ty_key}m{m}()."),
                EntityKind::Method,
                &format!("m{m}"),
            );
            b.set_parent(id, Some(ty));
            b.set_language(id, &java);
            if fp {
                fingerprint(&mut b, id, t * METHODS_PER_TYPE + m);
            }
            let line = 10 + m * 30;
            b.set_source(
                id,
                &file,
                Range::new(line, 2, line + 28, 3),
                Some(Range::new(line, 14, line, 16)),
            );
            methods.push((id, line));
        }
    }
    let n = methods.len() as u64;
    let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
    for &(from, line) in &methods {
        for c in 0..CALLS_PER_METHOD {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let to = methods[(seed % n) as usize].0;
            let site = Range::new(line + 1 + c, 8, line + 1 + c, 30);
            b.occurrence(&RelationKind::Calls, from, to, Provenance::Scip, site);
        }
    }
    let built = t.elapsed();
    (b.build(), built)
}

fn report(m: &Model, s: &model_core::MemoryStats, built: std::time::Duration, t: Instant) {
    println!("{s:#?}");
    println!(
        "build {:?} + freeze {:?}; {:.1} MiB, {:.1} bytes/site (all included)",
        built,
        t.elapsed() - built,
        s.heap_bytes as f64 / (1024.0 * 1024.0),
        s.heap_bytes as f64 / s.sites as f64
    );
    let mib = |n: usize| n as f64 / (1024.0 * 1024.0);
    let json = serde_json::to_vec(&m).unwrap_or_default();
    let t = Instant::now();
    let from_json: Option<model_core::Model> = serde_json::from_slice(&json).ok();
    println!("JSON: {:.1} MiB, load {:?}", mib(json.len()), t.elapsed());
    drop((json, from_json));
    let mut bin = Vec::new();
    let t = Instant::now();
    if m.write_binary(&mut bin).is_ok() {
        let written = t.elapsed();
        let t = Instant::now();
        let back = model_core::Model::read_binary(&bin[..]);
        println!(
            "binary: {:.1} MiB, write {written:?}, load {:?} ({})",
            mib(bin.len()),
            t.elapsed(),
            if back.is_ok() { "ok" } else { "failed" }
        );
    }
}
