//! Synthetic models built with `ModelBuilder`; nothing is read from disk
//! except the sources of this crate (language-neutrality check).

use std::collections::BTreeMap;

use model_core::{
    EntityKind, LanguageId, Model, ModelBuilder, Provenance, Range, RelationKind, Value,
};
use model_diff::{Basis, Coverage, DiffOptions, Facet, Facts, KeyRules, Neighbourhood, diff};

#[derive(Clone)]
struct Ent {
    key: &'static str,
    kind: EntityKind,
    name: &'static str,
    lang: &'static str,
    parent: Option<&'static str>,
    line: u32,
    props: Vec<(&'static str, Value)>,
}

fn ent(
    key: &'static str,
    kind: EntityKind,
    name: &'static str,
    lang: &'static str,
    parent: Option<&'static str>,
    line: u32,
) -> Ent {
    Ent {
        key,
        kind,
        name,
        lang,
        parent,
        line,
        props: Vec::new(),
    }
}

impl Ent {
    fn prop(mut self, k: &'static str, v: impl Into<Value>) -> Ent {
        self.props.push((k, v.into()));
        self
    }
}

type Rel = (&'static str, &'static str, RelationKind, Provenance);

fn build(ents: &[Ent], rels: &[Rel]) -> Model {
    let mut b = ModelBuilder::new();
    for e in ents {
        let id = b.entity(e.key, e.kind, e.name);
        b.set_language(id, &LanguageId::new(e.lang));
        b.set_source(
            id,
            "src/f",
            Range::new(e.line, 0, e.line + 1, 0),
            Some(Range::new(e.line, 1, e.line, 2)),
        );
        for (k, v) in &e.props {
            b.set_prop(id, k, v.clone());
        }
    }
    for e in ents {
        if let (Some(p), Some(id)) = (e.parent, b.get(e.key)) {
            let parent = b.get(p);
            b.set_parent(id, parent);
        }
    }
    for (from, to, kind, prov) in rels {
        let (Some(f), Some(t)) = (b.get(from), b.get(to)) else {
            continue;
        };
        b.relate(kind, f, t, *prov);
    }
    b.build()
}

fn rules(lang: &str, r: KeyRules) -> DiffOptions {
    DiffOptions {
        rules: BTreeMap::from([(lang.to_string(), r)]),
        default: KeyRules::default(),
    }
}

fn ordinal() -> KeyRules {
    KeyRules {
        ordinal: true,
        ..KeyRules::default()
    }
}

const A: &str = "model java . . a/A#";
const M0: &str = "model java . . a/A#m().";
const M1: &str = "model java . . a/A#m(+1).";
const M2: &str = "model java . . a/A#m(+2).";

#[test]
fn unchanged_keys_match_and_report_changed_props_only() {
    let before = build(
        &[
            ent(A, EntityKind::Class, "A", "java", None, 0),
            ent(M0, EntityKind::Method, "m", "java", Some(A), 1),
        ],
        &[],
    );
    let after = build(
        &[
            ent(A, EntityKind::Class, "A", "java", None, 0),
            ent(M0, EntityKind::Method, "m", "java", Some(A), 1).prop("annotations", "Test"),
        ],
        &[],
    );
    let d = diff(&before, &after, &DiffOptions::default());
    assert_eq!(d.matching.pairs.len(), 2);
    assert!(d.matching.pairs.iter().all(|p| p.basis == Basis::ExactKey));
    assert!(d.matching.added.is_empty() && d.matching.removed.is_empty());
    assert_eq!(d.delta.changed.len(), 1);
    assert_eq!(d.delta.changed[0].facets, [Facet::Props]);
    assert_eq!(d.delta.changed[0].props, ["annotations"]);
}

fn overload_models() -> (Model, Model) {
    let p = |k: &'static str, n: &'static str, p: &'static str, line| {
        ent(k, EntityKind::Variable, n, "java", Some(p), line)
    };
    let before = build(
        &[
            ent(A, EntityKind::Class, "A", "java", None, 0),
            ent(M0, EntityKind::Method, "m", "java", Some(A), 1),
            p("model java . . a/A#m().(x)", "x", M0, 1),
            ent(M1, EntityKind::Method, "m", "java", Some(A), 5),
            p("model java . . a/A#m(+1).(s)", "s", M1, 5),
        ],
        &[],
    );
    // m(long y) is inserted first: m(int x) becomes m(+1), m(String s) m(+2).
    let after = build(
        &[
            ent(A, EntityKind::Class, "A", "java", None, 0),
            ent(M0, EntityKind::Method, "m", "java", Some(A), 1),
            p("model java . . a/A#m().(y)", "y", M0, 1),
            ent(M1, EntityKind::Method, "m", "java", Some(A), 5),
            p("model java . . a/A#m(+1).(x)", "x", M1, 5),
            ent(M2, EntityKind::Method, "m", "java", Some(A), 9),
            p("model java . . a/A#m(+2).(s)", "s", M2, 9),
        ],
        &[],
    );
    (before, after)
}

#[test]
fn overload_insertion_breaks_aliases_and_adds_only_the_new_overload() {
    let (before, after) = overload_models();
    let d = diff(&before, &after, &rules("java", ordinal()));
    let pair = |b: &str| {
        d.matching
            .pairs
            .iter()
            .find(|p| p.before == b)
            .map(|p| p.after.as_str())
    };
    assert_eq!(pair(M0), Some(M1));
    assert_eq!(pair(M1), Some(M2));
    assert_eq!(
        pair("model java . . a/A#m().(x)"),
        Some("model java . . a/A#m(+1).(x)")
    );
    assert_eq!(d.matching.added, [M0, "model java . . a/A#m().(y)"]);
    assert!(d.matching.removed.is_empty());
    let broken: Vec<_> = d
        .matching
        .aliases_broken
        .iter()
        .map(|a| (a.key.as_str(), a.reason.as_str(), a.rematched.as_deref()))
        .collect();
    assert_eq!(
        broken,
        [
            (M0, "parameters differ", Some(M1)),
            (M1, "parameters differ", Some(M2)),
        ]
    );
    // Without the ordinal rule the keys are different groups: the exact-key
    // diff says `m(+2)` is new and `m()`, `m(+1)` are the old methods.
    let naive = diff(&before, &after, &DiffOptions::default());
    assert!(naive.matching.aliases_broken.is_empty());
    assert_eq!(naive.matching.added.len(), 4);
}

#[test]
fn impl_blocks_swapped_follow_their_props_and_members_follow_their_block() {
    let f = "model rust . . src/`lib.rs`/";
    let i0 = "model rust . . src/`lib.rs`/P:";
    let i1 = "model rust . . src/`lib.rs`/P+1:";
    let m0 = "model rust . . src/`lib.rs`/P:clone().";
    let m1 = "model rust . . src/`lib.rs`/P+1:clone().";
    let side = |first: &'static str, second: &'static str| {
        build(
            &[
                ent(f, EntityKind::File, "lib.rs", "rust", None, 0),
                ent(i0, EntityKind::Class, "P", "rust", Some(f), 1).prop("rust.self_type", first),
                ent(m0, EntityKind::Method, "clone", "rust", Some(i0), 2),
                ent(i1, EntityKind::Class, "P+1", "rust", Some(f), 5)
                    .prop("rust.self_type", second),
                ent(m1, EntityKind::Method, "clone", "rust", Some(i1), 6),
            ],
            &[],
        )
    };
    let d = diff(&side("A", "B"), &side("B", "A"), &rules("rust", ordinal()));
    let pair = |b: &str| {
        d.matching
            .pairs
            .iter()
            .find(|p| p.before == b)
            .map(|p| (p.after.as_str(), p.basis))
    };
    assert_eq!(pair(i0), Some((i1, Basis::GroupAssigned)));
    assert_eq!(pair(i1), Some((i0, Basis::GroupAssigned)));
    assert_eq!(pair(m0).map(|p| p.0), Some(m1));
    assert_eq!(pair(m1).map(|p| p.0), Some(m0));
    assert!(d.matching.added.is_empty() && d.matching.removed.is_empty());
    let keys: Vec<_> = d
        .matching
        .aliases_broken
        .iter()
        .map(|a| a.key.as_str())
        .collect();
    let mut expected = vec![i0, m0, i1, m1];
    expected.sort();
    assert_eq!(keys, expected);
    // Parents moved with their blocks: no parent facet.
    assert!(
        d.delta
            .changed
            .iter()
            .all(|c| !c.facets.contains(&Facet::Parent))
    );
}

#[test]
fn package_version_bump_is_matched_by_descriptors() {
    let k1 = "rust-analyzer cargo c 0.1.0 m/f().";
    let k2 = "rust-analyzer cargo c 0.2.0 m/f().";
    let before = build(&[ent(k1, EntityKind::Function, "f", "rust", None, 0)], &[]);
    let after = build(&[ent(k2, EntityKind::Function, "f", "rust", None, 0)], &[]);
    let d = diff(&before, &after, &DiffOptions::default());
    assert_eq!(d.matching.pairs.len(), 1);
    assert_eq!(d.matching.pairs[0].basis, Basis::SameDescriptors);
    assert!(d.delta.changed.is_empty() && d.delta.shifted.is_empty());
    // With the package kept in the key, it is a removal and an addition.
    let strict = rules(
        "rust",
        KeyRules {
            ignore_package: false,
            ..KeyRules::default()
        },
    );
    let d = diff(&before, &after, &strict);
    assert_eq!((d.matching.removed.len(), d.matching.added.len()), (1, 1));
}

#[test]
fn a_range_only_change_is_shifted_not_changed() {
    let mk = |line| {
        build(
            &[
                ent(A, EntityKind::Class, "A", "java", None, 0),
                ent(M0, EntityKind::Method, "m", "java", Some(A), line),
            ],
            &[],
        )
    };
    let d = diff(&mk(1), &mk(4), &DiffOptions::default());
    assert!(d.delta.changed.is_empty());
    assert_eq!(d.delta.shifted.len(), 1);
    assert_eq!(d.delta.shifted[0].before, M0);
    assert_eq!(d.to_json(10)["entities"]["shifted"]["total"], 1);
}

#[test]
fn facets_report_kind_name_parent_and_fingerprint() {
    let a2 = "model java . . a/B#";
    let before = build(
        &[
            ent(A, EntityKind::Class, "A", "java", None, 0),
            ent(a2, EntityKind::Class, "B", "java", None, 9),
            ent(M0, EntityKind::Method, "m", "java", Some(A), 1).prop("src.fp", 1i64),
        ],
        &[],
    );
    let after = build(
        &[
            ent(A, EntityKind::Class, "A", "java", None, 0),
            ent(a2, EntityKind::Class, "B", "java", None, 9),
            ent(M0, EntityKind::Function, "m2", "java", Some(a2), 1).prop("src.fp", 2i64),
        ],
        &[],
    );
    let d = diff(&before, &after, &DiffOptions::default());
    assert_eq!(
        d.delta.changed[0].facets,
        [Facet::Kind, Facet::Parent, Facet::Name, Facet::Fingerprint]
    );
}

#[test]
fn relations_are_compared_provenance_merged_and_through_the_matching() {
    let a = "model java . . a/A#a().";
    let b = "model java . . a/B#b().";
    let c = "model java . . a/C#c().";
    let calls = RelationKind::Calls;
    let ents = |extra: bool| {
        let mut v = vec![
            ent(a, EntityKind::Method, "a", "java", None, 0),
            ent(b, EntityKind::Method, "b", "java", None, 2),
            ent(c, EntityKind::Method, "c", "java", None, 4),
        ];
        if extra {
            v.reverse();
        }
        v
    };
    let before = build(
        &ents(false),
        &[
            (a, b, calls.clone(), Provenance::TreeSitter),
            (a, c, calls.clone(), Provenance::TreeSitter),
        ],
    );
    let after = build(
        &ents(true),
        &[
            (a, b, calls.clone(), Provenance::Scip),
            (a, b, calls.clone(), Provenance::TreeSitter),
            (c, a, calls.clone(), Provenance::Frontend),
        ],
    );
    let d = diff(&before, &after, &DiffOptions::default());
    assert_eq!(d.delta.relations_removed.len(), 1);
    assert_eq!(
        (
            d.delta.relations_removed[0].from.as_str(),
            d.delta.relations_removed[0].to.as_str()
        ),
        (a, c)
    );
    assert_eq!(d.delta.relations_added.len(), 1);
    assert_eq!(d.delta.relations_added[0].provenance, Provenance::Frontend);

    // The merge keeps the strongest provenance.
    let only_scip = build(&ents(false), &[(a, b, calls.clone(), Provenance::Scip)]);
    let both = build(
        &ents(false),
        &[
            (a, b, calls.clone(), Provenance::Scip),
            (a, b, calls.clone(), Provenance::TreeSitter),
        ],
    );
    let none = build(&ents(false), &[]);
    let d = diff(&none, &both, &DiffOptions::default());
    assert_eq!(d.delta.relations_added.len(), 1);
    assert_eq!(d.delta.relations_added[0].provenance, Provenance::Scip);
    assert!(
        diff(&only_scip, &both, &DiffOptions::default())
            .delta
            .relations_added
            .is_empty()
    );

    // A rename of both ends leaves the relation unchanged.
    let b2 = "model java . . a/B2#b().";
    let renamed_pkg = build(
        &[
            ent(a, EntityKind::Method, "a", "java", None, 0),
            ent(b2, EntityKind::Method, "b", "java", None, 2),
        ],
        &[(a, b2, calls.clone(), Provenance::Scip)],
    );
    let d = diff(&only_scip, &renamed_pkg, &DiffOptions::default());
    // `b` and `b2` are different descriptors, so they are not matched: the
    // relation is removed and added, never silently equal.
    assert_eq!(d.delta.relations_added.len(), 1);
    assert_eq!(d.delta.relations_removed.len(), 1);
}

#[test]
fn version_bump_keeps_relations_equal() {
    let f = |v: &str| format!("rust-analyzer cargo c {v} m/f().");
    let g = |v: &str| format!("rust-analyzer cargo c {v} m/g().");
    let mk = |v: &str| {
        let (fk, gk) = (f(v), g(v));
        let mut b = ModelBuilder::new();
        let x = b.entity(&fk, EntityKind::Function, "f");
        let y = b.entity(&gk, EntityKind::Function, "g");
        b.relate(&RelationKind::Calls, x, y, Provenance::Scip);
        b.build()
    };
    let d = diff(&mk("0.1.0"), &mk("0.2.0"), &DiffOptions::default());
    assert!(d.delta.relations_added.is_empty() && d.delta.relations_removed.is_empty());
}

#[test]
fn ignored_kinds_and_unreferenced_externals_are_not_reported() {
    let note = "model java . . a/A#L6C2:";
    let ext = "semanticdb maven jdk 17 java/util/List#";
    let before = build(&[ent(A, EntityKind::Class, "A", "java", None, 0)], &[]);
    let mut b = ModelBuilder::new();
    let a = b.entity(A, EntityKind::Class, "A");
    b.set_language(a, &LanguageId::new("java"));
    let n = b.define_kind("comment", EntityKind::Variable, Default::default(), None);
    let c = b.entity_of_kind(note, n, "c");
    b.set_language(c, &LanguageId::new("java"));
    let e = b.entity(ext, EntityKind::Interface, "List");
    b.set_external(e, true);
    let after = b.build();
    let opts = rules(
        "java",
        KeyRules {
            ignore_kinds: vec!["comment".into()],
            ..KeyRules::default()
        },
    );
    let d = diff(&before, &after, &opts);
    assert!(d.matching.added.is_empty(), "{:?}", d.matching.added);
    assert_eq!(d.normalisation, ["package", "ignored_kinds"]);
    // Not ignored: the comment is added.
    let d = diff(&before, &after, &DiffOptions::default());
    assert_eq!(d.matching.added, [note]);
}

#[test]
fn impl_generics_are_dropped_when_asked() {
    let k = |g: &str| format!("rust-analyzer cargo c 0.1.0 m/impl#[`E{g}`]new().");
    let mk = |g: &str| build_one(&k(g));
    let opts = rules(
        "rust",
        KeyRules {
            normalise_impl_generics: true,
            ..KeyRules::default()
        },
    );
    let d = diff(&mk("<'m>"), &mk("<'a, T>"), &opts);
    assert_eq!(d.matching.pairs.len(), 1);
    assert_eq!(d.matching.pairs[0].basis, Basis::NormalisedKey);
    let d = diff(&mk("<'m>"), &mk("<'a, T>"), &DiffOptions::default());
    assert_eq!(d.matching.pairs.len(), 0);
}

fn build_one(key: &str) -> Model {
    let mut b = ModelBuilder::new();
    let id = b.entity(key, EntityKind::Method, "new");
    b.set_language(id, &LanguageId::new("rust"));
    b.build()
}

fn sample_with_order(reverse: bool) -> (Model, Model) {
    let (b0, a0) = {
        let (before, after) = overload_models();
        (before, after)
    };
    if !reverse {
        return (b0, a0);
    }
    // The same content, entities and relations created in reverse order.
    let rebuild = |m: &Model| {
        let mut b = ModelBuilder::new();
        let mut es: Vec<_> = m.entities().collect();
        es.reverse();
        for e in &es {
            let id = b.entity(e.key(), e.kind(), e.name());
            if let Some(l) = e.language() {
                b.set_language(id, l);
            }
            if let (Some(f), Some(r)) = (e.file(), e.range()) {
                b.set_source(id, f, r, e.name_range());
            }
        }
        for e in &es {
            if let (Some(p), Some(id)) = (e.parent(), b.get(e.key())) {
                let parent = b.get(p.key());
                b.set_parent(id, parent);
            }
        }
        b.build()
    };
    (rebuild(&b0), rebuild(&a0))
}

#[test]
fn output_does_not_depend_on_build_order() {
    let opts = rules("java", ordinal());
    let (b1, a1) = sample_with_order(false);
    let (b2, a2) = sample_with_order(true);
    let j1 = diff(&b1, &a1, &opts).to_json(0);
    let j2 = diff(&b2, &a2, &opts).to_json(0);
    assert_eq!(j1.to_string(), j2.to_string());
}

#[test]
fn json_has_the_documented_shape_and_truncates() {
    let (before, after) = overload_models();
    let d = diff(&before, &after, &rules("java", ordinal())).with_labels(Some("a1".into()), None);
    let j = d.to_json(1);
    assert_eq!(j["schema"], "model.diff/1");
    assert_eq!(j["before"]["label"], "a1");
    assert!(j["after"]["label"].is_null());
    assert_eq!(j["before"]["languages"][0], "java");
    assert_eq!(j["normalisation"][0], "package");
    assert_eq!(j["matched"]["total"], 5);
    assert_eq!(
        j["matched"]["renamed_key"].as_array().map(Vec::len),
        Some(1)
    );
    assert_eq!(j["matched"]["renamed_key_total"], 4);
    assert_eq!(j["entities"]["added"]["total"], 2);
    assert_eq!(j["entities"]["added"]["shown"], 1);
    assert_eq!(j["entities"]["added"]["items"][0]["kind"], "method");
    assert_eq!(j["entities"]["removed"]["total"], 0);
    assert_eq!(j["aliases_broken"][0]["reason"], "parameters differ");
    assert_eq!(j["relations"]["added"]["total"], 0);
    let full = d.to_json(0);
    assert_eq!(full["entities"]["added"]["shown"], 2);
}

#[test]
fn neighbourhood_round_trips_and_answers_like_the_model_on_its_seeds() {
    let a = "model java . . a/A#a().";
    let b = "model java . . a/B#b().";
    let c = "model java . . a/C#c().";
    let kids = "model java . . a/A#a().(p)";
    let model = build(
        &[
            ent(
                "model java . . a/",
                EntityKind::Namespace,
                "a",
                "java",
                None,
                0,
            ),
            ent(
                A,
                EntityKind::Class,
                "A",
                "java",
                Some("model java . . a/"),
                0,
            ),
            ent(a, EntityKind::Method, "a", "java", Some(A), 1).prop("annotations", "Test"),
            ent(kids, EntityKind::Variable, "p", "java", Some(a), 1),
            ent(b, EntityKind::Method, "b", "java", None, 5),
            ent(c, EntityKind::Method, "c", "java", None, 8),
        ],
        &[
            (a, b, RelationKind::Calls, Provenance::Scip),
            (b, c, RelationKind::Calls, Provenance::TreeSitter),
            (c, a, RelationKind::References, Provenance::Frontend),
        ],
    );
    let n = Neighbourhood::extract(&model, &[a, "missing"], 1);
    assert_eq!(n.coverage(), Coverage::Neighbourhood { hops: 1 });
    assert_eq!(Facts::coverage(&model), Coverage::Whole);
    let json = n.to_json_string().expect("serialise");
    let back = Neighbourhood::from_json_str(&json).expect("parse");
    assert_eq!(back, n);

    for view in [&n as &dyn Facts, &back as &dyn Facts] {
        let (m, v): (&dyn Facts, &dyn Facts) = (&model, view);
        assert_eq!(m.entity(a), v.entity(a));
        let mut kc: Vec<_> = m.children(a).collect();
        let mut vc: Vec<_> = v.children(a).collect();
        kc.sort();
        vc.sort();
        assert_eq!(kc, vc);
        let norm = |it: Box<dyn Iterator<Item = model_diff::RelFacts<'_>> + '_>| {
            let mut x: Vec<_> = it
                .map(|r| {
                    (
                        r.kind.as_str().to_string(),
                        r.other.to_string(),
                        r.provenance,
                        r.sites.to_vec(),
                    )
                })
                .collect();
            x.sort();
            x
        };
        assert_eq!(norm(m.outgoing(a, None)), norm(v.outgoing(a, None)));
        assert_eq!(norm(m.incoming(a, None)), norm(v.incoming(a, None)));
        assert_eq!(
            norm(m.outgoing(a, Some(&RelationKind::Calls))),
            norm(v.outgoing(a, Some(&RelationKind::Calls)))
        );
        // Ancestors are held; unrelated entities are not.
        assert!(v.entity(A).is_some() && v.entity("model java . . a/").is_some());
        assert!(v.entity("missing").is_none());
    }
    // Zero hops: no relations.
    let flat = Neighbourhood::extract(&model, &[a], 0);
    assert_eq!(flat.outgoing(a, None).count(), 0);
    // Keys come back in key order.
    let keys: Vec<_> = n.keys().collect();
    let mut sorted = keys.clone();
    sorted.sort();
    assert_eq!(keys, sorted);
}

#[test]
fn rules_and_options_round_trip_through_json() {
    let opts = DiffOptions::from_json_str(
        r#"{"rules":{"x":{"ordinal":true,"ignore_kinds":["comment"]}},"default":{"ignore_package":false}}"#,
    )
    .expect("options");
    assert!(opts.rules["x"].ordinal && opts.rules["x"].ignore_package);
    assert!(!opts.default.ignore_package);
    let back =
        DiffOptions::from_json_str(&serde_json::to_string(&opts).expect("json")).expect("back");
    assert_eq!(back, opts);
    assert_eq!(
        DiffOptions::from_json_str("{").map_err(|e| e.code()),
        Err("diff.json")
    );
}

#[test]
fn sources_name_no_language() {
    fn words(text: &str) -> Vec<String> {
        text.split(|c: char| !c.is_ascii_alphanumeric())
            .map(str::to_ascii_lowercase)
            .collect()
    }
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut checked = 0;
    for entry in std::fs::read_dir(&src).expect("src dir") {
        let path = entry.expect("entry").path();
        let text = std::fs::read_to_string(&path).expect("read source");
        // Unit tests of the moved exact-key delta are exempt.
        let code = text.split("#[cfg(test)]").next().unwrap_or_default();
        for w in words(code) {
            assert!(
                !["java", "typescript", "python", "pharo", "rust"].contains(&w.as_str()),
                "{} names a language: {w}",
                path.display()
            );
        }
        checked += 1;
    }
    assert!(checked >= 8);
}

#[test]
fn site_flags_are_exposed_by_the_model_and_survive_the_neighbourhood() {
    use model_core::SiteFlags;
    let (m, f) = ("model java . . a/A#set().", "model java . . a/A#f.");
    let mut b = ModelBuilder::new();
    let me = b.entity(m, EntityKind::Method, "set");
    let fe = b.entity(f, EntityKind::Variable, "f");
    b.occurrence_flagged(
        &RelationKind::Accesses,
        me,
        fe,
        Provenance::TreeSitter,
        Range::new(1, 0, 1, 1),
        SiteFlags::WRITE,
    );
    b.occurrence_flagged(
        &RelationKind::Accesses,
        me,
        fe,
        Provenance::TreeSitter,
        Range::new(2, 0, 2, 1),
        SiteFlags::READ,
    );
    let model = b.build();
    let n = Neighbourhood::extract(&model, &[m], 1);
    let back = Neighbourhood::from_json_str(&n.to_json_string().expect("ser")).expect("de");
    for view in [&model as &dyn Facts, &n as &dyn Facts, &back as &dyn Facts] {
        let r = view
            .outgoing(m, Some(&RelationKind::Accesses))
            .next()
            .expect("access");
        assert_eq!(r.flags, [SiteFlags::WRITE, SiteFlags::READ]);
        assert_eq!(r.flags.len(), r.sites.len());
        let i = view
            .incoming(f, Some(&RelationKind::Accesses))
            .next()
            .expect("incoming");
        assert_eq!(i.flags, [SiteFlags::WRITE, SiteFlags::READ]);
    }
}
