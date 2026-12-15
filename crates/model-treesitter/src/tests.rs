use model_core::{
    BRANCHES_PROP, EntityKind as K, Model, ModelBuilder, Provenance, Range, RelationKind as R,
    Value,
};

use crate::{
    ExtractOptions, ExtractStats, Extractor, Fragment, FragmentSet, compile, extract_sources,
    grammars,
};

fn model(sources: &[(&str, &str)]) -> (Model, ExtractStats) {
    let mut b = ModelBuilder::new();
    let st = extract_sources(&mut b, sources, &ExtractOptions::default()).unwrap();
    (b.build(), st)
}

/// `(from name, to key, sites)` of the relations of `kind`, sorted.
fn edges(m: &Model, kind: R) -> Vec<(String, String, usize)> {
    let mut v: Vec<_> = m
        .relations()
        .filter(|r| r.kind() == &kind)
        .map(|r| {
            (
                r.from().name().to_string(),
                r.to().key().to_string(),
                r.sites().len(),
            )
        })
        .collect();
    v.sort();
    v
}

#[test]
fn every_query_compiles() {
    for g in grammars() {
        let c = compile(g).unwrap();
        assert!(!c.roles.is_empty(), "{}", g.language);
    }
}

const JAVA_A: &str = r#"package com.acme.app;

import java.util.List;
import java.util.*;
import static java.util.Collections.sort;
import com.acme.core.Base;

@Service
public class A extends Base implements Runnable, Comparable<A> {
    @Autowired
    private Repo repo, other;

    public A() { this(1); }
    A(int x) { }

    @Override
    public void run() {
        helper();
        helper(1);
        List<String> l = new java.util.ArrayList<>();
        new Inner();
    }

    private void helper() { run(); }
    private void helper(int x) { }

    static class Inner { }
}
"#;

const JAVA_BASE: &str = r#"package com.acme.core;

public abstract class Base {
    enum Mode { ON, OFF }
}

interface Repo extends java.io.Serializable { }
"#;

#[test]
fn java_entities_keys_and_nesting() {
    let (m, st) = model(&[("src/A.java", JAVA_A), ("src/Base.java", JAVA_BASE)]);
    assert_eq!(st.files_with_errors, 0);
    let key = |k: &str| format!("model java . . {k}");
    let a = m.by_key(&key("com/acme/app/A#")).unwrap();
    assert_eq!((a.kind(), a.file()), (K::Class, Some("src/A.java")));
    // The extent starts at the annotations.
    assert_eq!(a.range().map(|r| r.start_line), Some(7));
    assert_eq!(a.name_range(), Some(Range::new(8, 13, 8, 14)));
    let up: Vec<_> = a.ancestors().map(|e| (e.kind(), e.name())).collect();
    assert_eq!(
        up,
        [
            (K::Namespace, "app"),
            (K::Namespace, "acme"),
            (K::Namespace, "com")
        ]
    );
    let children: Vec<_> = a
        .children()
        .map(|e| {
            e.key()
                .trim_start_matches(&key("com/acme/app/A#"))
                .to_string()
        })
        .collect();
    assert_eq!(
        children,
        [
            "Service:",
            "repo.",
            "other.",
            "`<init>`().",
            "`<init>`(+1).",
            "run().",
            "helper().",
            "helper(+1).",
            "Inner#"
        ]
    );
    let ctor = m.by_key(&key("com/acme/app/A#`<init>`().")).unwrap();
    assert_eq!((ctor.kind(), ctor.name()), (K::Constructor, "A"));
    let mode = m.by_key(&key("com/acme/core/Base#Mode#OFF.")).unwrap();
    assert_eq!(mode.kind(), K::Constant);
    // Files are roots for declared namespaces.
    let file = m.by_key(&key("src/`A.java`/")).unwrap();
    assert_eq!((file.kind(), file.parent()), (K::File, None));
    assert_eq!(m.languages(), [model_core::LanguageId::new("java")]);
}

#[test]
fn java_props() {
    let (m, _) = model(&[("src/A.java", JAVA_A)]);
    let ann = |k: &str| {
        m.by_key(&format!("model java . . com/acme/app/{k}"))
            .unwrap()
            .props()
            .get("annotations")
            .cloned()
    };
    assert_eq!(ann("A#"), Some(Value::List(vec!["Service".into()])));
    assert_eq!(ann("A#run()."), Some(Value::List(vec!["Override".into()])));
    assert_eq!(ann("A#repo."), Some(Value::List(vec!["Autowired".into()])));
    assert_eq!(ann("A#helper()."), None);
}

#[test]
fn java_relations_resolved_by_name() {
    let (m, st) = model(&[("src/A.java", JAVA_A), ("src/Base.java", JAVA_BASE)]);
    let key = |k: &str| format!("model java . . {k}");
    assert_eq!(
        edges(&m, R::Inherits),
        [("A".into(), key("com/acme/core/Base#"), 1)]
    );
    assert_eq!(
        edges(&m, R::Implements),
        [
            ("A".into(), key("Comparable#"), 1),
            ("A".into(), key("Runnable#"), 1),
            ("Repo".into(), key("java/io/Serializable#"), 1),
        ]
    );
    // Single-type imports only (not `.*`, not static), from the file.
    assert_eq!(
        edges(&m, R::Imports),
        [
            ("A.java".into(), key("com/acme/core/Base#"), 1),
            ("A.java".into(), key("java/util/List#"), 1),
        ]
    );
    // Overloads share a name: the first declared wins, sites are kept.
    assert_eq!(
        edges(&m, R::Calls),
        [
            ("helper".into(), key("com/acme/app/A#run()."), 1),
            ("run".into(), key("com/acme/app/A#helper()."), 2),
        ]
    );
    assert_eq!(
        edges(&m, R::References),
        [
            ("run".into(), key("com/acme/app/A#Inner#"), 1),
            ("run".into(), key("java/util/ArrayList#"), 1),
        ]
    );
    let list = m.by_key(&key("java/util/List#")).unwrap();
    assert!(list.external());
    assert_eq!(
        list.parent().map(|p| (p.name(), p.external())),
        Some(("util", true))
    );
    assert!(
        m.relations()
            .all(|r| r.provenance() == Provenance::TreeSitter)
    );
    assert_eq!(st.unresolved, 0, "{st:?}");
    // The `this(1)` call is an explicit_constructor_invocation, not a method call.
    assert_eq!(st.calls, 3);
}

#[test]
fn relations_can_be_left_to_scip() {
    let mut b = ModelBuilder::new();
    let opts = ExtractOptions {
        relations: false,
        ..ExtractOptions::default()
    };
    let st = extract_sources(&mut b, &[("src/A.java", JAVA_A)], &opts).unwrap();
    assert_eq!((st.calls, st.references, st.imports), (0, 0, 0));
    let m = b.build();
    assert_eq!(m.relation_count(), 0);
    assert!(m.entities().all(|e| !e.external()));
}

const TS_SERVICE: &str = r#"import { Injectable } from '@angular/core';
import { Base } from './base';

@Injectable({ providedIn: 'root' })
export class UserService extends Base implements OnInit {
  @Input() name: string;
  private count = 0;

  constructor(private http: HttpClient) { super(); }

  ngOnInit(): void { this.load(); helper(); }

  load(): void { this.http.get('/u'); }
}

export interface User { id: number; greet(): string; }
export type Id = string;
export enum Role { Admin, User }
export const helper = () => new UserService(null);
function local() { return 1; }
"#;

#[test]
fn typescript_entities_under_their_file() {
    let (m, st) = model(&[("src/app/user.service.ts", TS_SERVICE)]);
    assert_eq!(st.files_with_errors, 0);
    let key = |k: &str| format!("model typescript . . src/app/`user.service.ts`/{k}");
    let file = m
        .by_key("model typescript . . src/app/`user.service.ts`/")
        .unwrap();
    assert_eq!(file.kind(), K::File);
    let up: Vec<_> = file.ancestors().map(|e| e.name()).collect();
    assert_eq!(up, ["app", "src"]);
    let tops: Vec<_> = file.children().map(|e| (e.kind(), e.name())).collect();
    assert_eq!(
        tops,
        [
            (K::Class, "UserService"),
            (K::Interface, "User"),
            (K::TypeAlias, "Id"),
            (K::Enum, "Role"),
            (K::Function, "helper"),
            (K::Function, "local"),
        ]
    );
    let svc = m.by_key(&key("UserService#")).unwrap();
    let members: Vec<_> = svc.children().map(|e| (e.kind(), e.name())).collect();
    assert_eq!(
        members,
        [
            (K::Field, "name"),
            (K::Field, "count"),
            (K::Constructor, "constructor"),
            (K::Method, "ngOnInit"),
            (K::Method, "load"),
        ]
    );
    assert!(m.by_key(&key("UserService#`<constructor>`().")).is_some());
    assert_eq!(
        m.by_key(&key("User#greet().")).map(|e| e.kind()),
        Some(K::Method)
    );
    assert_eq!(
        m.by_key(&key("User#id.")).map(|e| e.kind()),
        Some(K::Property)
    );
    assert_eq!(
        svc.props().get("decorators"),
        Some(&Value::List(vec!["Injectable".into()]))
    );
    assert_eq!(
        m.by_key(&key("UserService#name."))
            .unwrap()
            .props()
            .get("decorators"),
        Some(&Value::List(vec!["Input".into()]))
    );
}

#[test]
fn typescript_declared_types_of_fields_and_parameters() {
    let src = "export class Svc {\n  state$: BehaviorSubject<User>;\n  constructor(private http: HttpClient, other?: Other) {}\n}\nexport class Other {}\nexport class User {}\n";
    let (m, _) = model(&[("a.ts", src)]);
    let targets = |from: &str| -> Vec<String> {
        edges(&m, R::DeclaredType)
            .into_iter()
            .filter(|e| e.0 == from)
            .map(|e| e.1.rsplit(['/', ' ']).next().unwrap_or("").to_string())
            .collect()
    };
    assert_eq!(
        targets("state$"),
        ["BehaviorSubject#", "User#"].map(String::from)
    );
    assert_eq!(
        targets("constructor"),
        ["HttpClient#", "Other#"].map(String::from)
    );
}

#[test]
fn typescript_relations() {
    let (m, st) = model(&[("src/app/user.service.ts", TS_SERVICE)]);
    let ts = |k: &str| format!("model typescript . . {k}");
    let local = |k: &str| ts(&format!("src/app/`user.service.ts`/{k}"));
    assert_eq!(
        edges(&m, R::Inherits),
        [("UserService".into(), ts("Base#"), 1)]
    );
    assert_eq!(
        edges(&m, R::Implements),
        [("UserService".into(), ts("OnInit#"), 1)]
    );
    assert_eq!(
        edges(&m, R::Calls),
        [
            ("ngOnInit".into(), local("UserService#load()."), 1),
            ("ngOnInit".into(), local("helper()."), 1),
        ]
    );
    assert_eq!(
        edges(&m, R::References),
        [("helper".into(), local("UserService#"), 1)]
    );
    // `this.http.get` and the decorator calls have no target (`super()` is
    // not an identifier call).
    assert_eq!(st.unresolved, 3, "{st:?}");
}

#[test]
fn python_with_the_grammars_own_tags_query() {
    let src = "class Greeter:\n    def hello(self):\n        return self.name()\n\n    def name(self):\n        return 'x'\n\ndef main():\n    Greeter().hello()\n\nVERSION = 1\n";
    let (m, _) = model(&[("pkg/greet.py", src)]);
    let key = |k: &str| format!("model python . . pkg/`greet.py`/{k}");
    assert_eq!(m.by_key(&key("Greeter#")).map(|e| e.kind()), Some(K::Class));
    // A function directly in a class is a method.
    assert_eq!(
        m.by_key(&key("Greeter#hello().")).map(|e| e.kind()),
        Some(K::Method)
    );
    assert_eq!(
        m.by_key(&key("main().")).map(|e| e.kind()),
        Some(K::Function)
    );
    assert_eq!(
        m.by_key(&key("VERSION.")).map(|e| e.kind()),
        Some(K::Constant)
    );
    let calls = edges(&m, R::Calls);
    assert_eq!(
        calls,
        [
            ("hello".into(), key("Greeter#name()."), 1),
            ("main".into(), key("Greeter#hello()."), 1),
        ]
    );
}

#[test]
fn broken_sources_are_still_extracted() {
    let (m, st) = model(&[("A.java", "class A { void m() { int x = ; } }")]);
    assert_eq!(st.files_with_errors, 1);
    assert!(m.by_key("model java . . A#m().").is_some());
}

#[test]
fn deterministic() {
    let json = |m: &Model| {
        let mut s = String::new();
        for e in m.entities() {
            s.push_str(&format!("{:?}{:?}{:?}\n", e, e.parent(), e.range()));
        }
        for r in m.relations() {
            s.push_str(&format!("{r:?}\n"));
        }
        s
    };
    let srcs = [
        ("src/A.java", JAVA_A),
        ("src/Base.java", JAVA_BASE),
        ("x/u.ts", TS_SERVICE),
    ];
    assert_eq!(json(&model(&srcs).0), json(&model(&srcs).0));
}

#[test]
fn java_fine_kinds() {
    let src = r#"package p;
record Point(int x, int y) { }
@interface Marker { }
enum Mode { ON, OFF }
class C { }
"#;
    let (m, _) = model(&[("src/p/X.java", src)]);
    let kinds = |name: &str| {
        let e = m.entities().find(|e| e.name() == name).unwrap();
        (e.kind(), e.kind_name().to_string())
    };
    assert_eq!(kinds("Point"), (K::Class, "record".into()));
    assert_eq!(kinds("Marker"), (K::Interface, "annotation_type".into()));
    assert_eq!(kinds("ON"), (K::Constant, "enum_constant".into()));
    assert_eq!(kinds("Mode"), (K::Enum, "enum".into()));
    assert_eq!(kinds("C"), (K::Class, "class".into()));
    assert_eq!(m.of_kind(K::Class).count(), 2);
}

#[test]
fn java_inner_entities() {
    let src = r#"package p;
/** Doc. */
@Entity
class Box<T extends Number> {
    <U> void put(@Valid String s, int... rest) {
        // note
        int a = 1, b = 2;
        Runnable r = () -> { int a = 3; };
        java.util.function.Function<String, String> f = x -> x;
        for (String e : rest2) { }
        try { } catch (Exception ex) { }
    }
    void put(int s) { }
}
"#;
    let (m, _) = model(&[("src/p/Box.java", src)]);
    let keys: Vec<(String, String)> = m
        .entities()
        .filter(|e| {
            !matches!(
                e.kind_name(),
                "namespace" | "file" | "class" | "method" | "constructor"
            )
        })
        .map(|e| {
            let k = e.key().to_string();
            (
                e.kind_name().to_string(),
                k.splitn(5, ' ').last().unwrap().to_string(),
            )
        })
        .collect();
    let has = |kind: &str, key: &str| {
        assert!(
            keys.iter().any(|(k, s)| k == kind && s == key),
            "{kind} {key} missing in {keys:#?}"
        )
    };
    has("type_parameter", "p/Box#[T]");
    has("type_parameter", "p/Box#put().[U]");
    has("parameter", "p/Box#put().(s)");
    has("parameter", "p/Box#put().(rest)");
    has("parameter", "p/Box#put().(x)");
    has("parameter", "p/Box#put().(ex)");
    has("parameter", "p/Box#put(+1).(s)");
    has("local_variable", "p/Box#put().a.");
    has("local_variable", "p/Box#put().b.");
    has("local_variable", "p/Box#put().a+1.");
    has("local_variable", "p/Box#put().r.");
    has("local_variable", "p/Box#put().e.");
    has("annotation", "p/Box#Entity:");
    has("annotation", "p/Box#put().(s)Valid:");
    assert_eq!(keys.iter().filter(|(k, _)| k == "comment").count(), 2);
    let e = m.entities().find(|e| e.name() == "// note").unwrap();
    assert_eq!(e.parent().unwrap().name(), "put");
    assert_eq!(e.kind(), K::Variable);
}

fn json(sources: &[(&str, &str)], set: &FragmentSet) -> String {
    let _ = sources;
    let mut b = ModelBuilder::new();
    set.compose(&mut b, true);
    serde_json::to_string(&b.build()).unwrap()
}

fn fragments(sources: &[(&str, &str)]) -> FragmentSet {
    let ex = Extractor::new(&ExtractOptions::default()).unwrap();
    sources
        .iter()
        .filter_map(|(p, s)| ex.fragment(p, s.as_bytes()).unwrap())
        .collect()
}

const JAVA_B: &str = "package com.acme.app;\nclass B { void run() { new A().go(); } }";
const JAVA_B2: &str =
    "package com.acme.app;\nclass B { void run() { new A().go(); } void extra() {} }";

#[test]
fn fragments_round_trip_and_compose_to_the_direct_model() {
    let sources = [("a/A.java", JAVA_A), ("b/B.java", JAVA_B)];
    let (direct, _) = model(&sources);
    let set = fragments(&sources);
    let wire: Vec<Fragment> = set
        .iter()
        .map(|f| serde_json::from_str(&serde_json::to_string(f).unwrap()).unwrap())
        .collect();
    assert_eq!(wire, set.iter().cloned().collect::<Vec<_>>());
    let revived: FragmentSet = wire.into_iter().collect();
    assert_eq!(
        serde_json::to_string(&direct).unwrap(),
        json(&sources, &revived)
    );
}

#[test]
fn replacing_one_fragment_rebuilds_the_changed_project() {
    let before = [("a/A.java", JAVA_A), ("b/B.java", JAVA_B)];
    let after = [("a/A.java", JAVA_A), ("b/B.java", JAVA_B2)];
    let mut set = fragments(&before);
    let ex = Extractor::new(&ExtractOptions::default()).unwrap();
    set.insert(
        ex.fragment("b/B.java", JAVA_B2.as_bytes())
            .unwrap()
            .unwrap(),
    );
    let (direct, _) = model(&after);
    assert_eq!(serde_json::to_string(&direct).unwrap(), json(&after, &set));
    // Dropping a file's fragment removes its entities.
    set.remove("b/B.java");
    let (only_a, _) = model(&[("a/A.java", JAVA_A)]);
    assert_eq!(serde_json::to_string(&only_a).unwrap(), json(&after, &set));
}

#[test]
fn fragment_tag_follows_the_grammar() {
    let ex = Extractor::new(&ExtractOptions::default()).unwrap();
    let (j, t) = (ex.tag("A.java").unwrap(), ex.tag("a.ts").unwrap());
    assert_ne!(j, t);
    assert_eq!(ex.tag("A.java").unwrap(), j);
    assert!(ex.tag("notes.txt").is_none());
}

#[test]
fn java_declared_types_accesses_throws_overrides() {
    let (m, st) = model(&[
        ("p/I.java", "package p;\ninterface I { void run(); }\n"),
        ("p/E.java", "package p;\nclass E extends Exception {}\n"),
        (
            "p/A.java",
            r#"package p;
class A implements I {
    private int count;
    private E err, other;
    public void run() throws E {
        int n = count;
        this.count = n;
        count += 1;
        n++;
        helper(err);
        err.toString();
    }
    E helper(E e) { E tmp = e; return tmp; }
}
"#,
        ),
    ]);
    let key = |s: &str| format!("model java . . p/{s}");
    assert_eq!(
        edges(&m, R::DeclaredType),
        [
            ("e".into(), key("E#"), 1),
            ("err".into(), key("E#"), 1),
            ("helper".into(), key("E#"), 1),
            ("other".into(), key("E#"), 1),
            ("tmp".into(), key("E#"), 1),
        ]
    );
    assert_eq!(edges(&m, R::Throws), [("run".into(), key("E#"), 1)]);
    assert_eq!(
        edges(&m, R::Overrides),
        [("run".into(), key("I#run()."), 0)]
    );
    // `count`: read (n = count), write (this.count =), read+write (+=).
    let acc: Vec<_> = m
        .relations()
        .filter(|r| r.kind() == &R::Accesses && r.to().name() == "count")
        .collect();
    assert_eq!(acc.len(), 1);
    assert_eq!(acc[0].provenance(), Provenance::TreeSitter);
    let mut flags: Vec<u8> = acc[0].site_flags().iter().map(|f| f.0).collect();
    flags.sort();
    assert_eq!(flags, [1, 2, 3]);
    // `n`: a local, written by n++ (read+write) and read in `this.count = n`.
    let n = m
        .relations()
        .find(|r| r.kind() == &R::Accesses && r.to().name() == "n")
        .unwrap();
    assert_eq!(n.to().kind_name(), "local_variable");
    assert_eq!(n.sites().len(), 2);
    // `err` is read as an argument and as a receiver.
    let err = m
        .relations()
        .find(|r| r.kind() == &R::Accesses && r.to().name() == "err")
        .unwrap();
    let mut f: Vec<u8> = err.site_flags().iter().map(|f| f.0).collect();
    f.sort();
    assert_eq!(f, [1, 5]);
    assert!(
        st.accesses >= 8 && st.overrides == 1 && st.throws == 1,
        "{st:?}"
    );
}

fn kind_of(m: &Model, key: &str) -> (String, K, Option<String>) {
    let e = m.by_key(key).unwrap_or_else(|| panic!("no {key}"));
    (
        e.kind_name().to_string(),
        e.kind(),
        e.kind_info().and_then(|k| k.fm3.clone()),
    )
}

#[test]
fn kinds_file_is_valid_and_traits_exist() {
    let kinds = crate::facts::kinds();
    assert!(kinds.len() >= 14, "kinds.json did not parse");
    for k in kinds {
        for t in &k.traits {
            assert!(
                model_traits::trait_def(t).is_some(),
                "{}: trait {t}",
                k.name
            );
        }
    }
}

#[test]
fn kinds_declare_unique_graphql_concepts() {
    let mut types = std::collections::HashSet::new();
    let mut roots = std::collections::HashSet::new();
    for k in crate::facts::kinds() {
        let (Some(t), Some(r)) = (&k.graphql_type, &k.graphql_root) else {
            assert!(
                k.graphql_type.is_none() && k.graphql_root.is_none(),
                "{}: a concept needs both names",
                k.name
            );
            continue;
        };
        assert!(t.starts_with(|c: char| c.is_ascii_uppercase()), "{t}");
        assert!(r.starts_with(|c: char| c.is_ascii_lowercase()), "{r}");
        assert!(types.insert(t.clone()), "duplicate type {t}");
        assert!(roots.insert(r.clone()), "duplicate root {r}");
    }
    assert!(types.len() >= 15);
}

#[test]
fn extracted_kinds_carry_their_concept_names() {
    let (m, _) = model(&[(
        "src/A.java",
        "package p;\nclass A { void m(int x) { } }\nrecord R(int a) { }\n",
    )]);
    let concept = |name: &str| {
        let id = m.metamodel().find(name).expect(name);
        let k = m.metamodel().get(id).unwrap();
        (k.graphql_type.clone(), k.graphql_root.clone())
    };
    assert_eq!(
        concept("parameter"),
        (Some("Parameter".into()), Some("parameters".into()))
    );
    assert_eq!(
        concept("record"),
        (Some("Record".into()), Some("records".into()))
    );
}

#[test]
fn declare_kinds_defines_every_kind_with_its_concept() {
    let mut b = model_core::ModelBuilder::new();
    crate::declare_kinds(&mut b);
    let m = b.build();
    let named = m
        .metamodel()
        .iter()
        .filter(|(_, k)| k.graphql_type.is_some())
        .count();
    assert_eq!(named, crate::facts::kinds().len());
}

#[test]
fn typescript_kinds_are_fine_kinds_with_traits() {
    let src = "export interface Shape { area(): number }\ntype Id = string;\nnamespace N { export const x = 1 }\nabstract class Base {}\nclass A extends Base implements Shape { area() { return 1 } }\nconst f = () => 1;\nenum E { A }\n";
    let (m, _) = model(&[("src/a.ts", src)]);
    let key = |k: &str| format!("model typescript . . src/`a.ts`/{k}");
    let fm3 = |c: &str| Some(format!("Famix-TypeScript-Entities.{c}"));
    assert_eq!(
        kind_of(&m, &key("Shape#")),
        ("ts.interface".into(), K::Interface, fm3("Interface"))
    );
    assert_eq!(
        kind_of(&m, &key("Id#")),
        ("ts.type_alias".into(), K::TypeAlias, fm3("Alias"))
    );
    assert_eq!(kind_of(&m, &key("Base#")).0, "ts.abstract_class");
    assert_eq!(kind_of(&m, &key("f().")).0, "ts.arrow_function");
    assert_eq!(kind_of(&m, &key("A#")), ("class".into(), K::Class, None));
    assert_eq!(kind_of(&m, &key("E#")).0, "enum");
    assert_eq!(
        kind_of(&m, "model typescript . . src/`a.ts`/"),
        ("ts.module".into(), K::File, fm3("Module"))
    );
    // Archetype queries still see the fine kinds.
    assert_eq!(m.of_kind(K::Interface).count(), 1);
    let members = model_traits::mask(&["WithMembers", "WithInheritances"]);
    let mut names: Vec<_> = m.of_trait(members).map(|e| e.name().to_string()).collect();
    names.sort();
    // Plain classes and enums carry them through their archetype kind too.
    assert_eq!(names, ["A", "Base", "E", "Shape"]);
}

#[test]
fn python_modules_parameters_and_superclasses() {
    let src = "class A(B, m.C, metaclass=M):\n    def f(self, x, y=1, *a):\n        return x\n";
    let (m, _) = model(&[("pkg/a.py", src), ("pkg/b.py", "class B: pass\n")]);
    let key = |k: &str| format!("model python . . pkg/`a.py`/{k}");
    assert_eq!(
        kind_of(&m, "model python . . pkg/`a.py`/").0,
        "python.module"
    );
    assert_eq!(kind_of(&m, &key("A#f().(x)")).0, "parameter");
    assert_eq!(kind_of(&m, &key("A#f().(y)")).0, "parameter");
    assert!(m.by_key(&key("A#f().(self)")).is_none());
    let sup: Vec<_> = edges(&m, R::Inherits).into_iter().map(|e| e.1).collect();
    assert!(sup.iter().any(|k| k.ends_with("`b.py`/B#")), "{sup:?}");
    assert_eq!(sup.len(), 2, "{sup:?}");
    let mods = model_traits::mask(&["Named", "WithMembers"]);
    assert!(
        m.by_key("model python . . pkg/`a.py`/")
            .unwrap()
            .has_trait(mods)
    );
}

#[test]
fn archetype_traits_file_is_valid() {
    for (kind, names) in crate::facts::archetype_traits() {
        assert!(
            K::ALL.iter().any(|a| a.as_str() == kind),
            "{kind} is not an archetype"
        );
        for t in names {
            assert!(model_traits::trait_def(t).is_some(), "{kind}: trait {t}");
        }
    }
    assert!(!crate::facts::archetype_traits().is_empty());
}

#[test]
fn java_entities_carry_traits() {
    let src = "package app;\n@interface Tag {}\nrecord P(int x) {}\ninterface I {}\nenum E { A }\npublic class C<T> extends Object implements I {\n  private int f;\n  C(int a) {}\n  // note\n  @Tag public void m(String p) throws Exception { int l = 0; }\n}\n";
    let (m, _) = model(&[("app/C.java", src)]);
    let has = |name: &str, ts: &[&str]| {
        let e = m
            .entities()
            .find(|e| e.name() == name)
            .unwrap_or_else(|| panic!("no entity {name}"));
        e.has_trait(model_traits::mask(ts))
    };
    assert!(has(
        "C",
        &["Named", "WithMembers", "WithInheritances", "Modifiers"]
    ));
    assert!(has("I", &["WithMembers"]));
    assert!(has("E", &["WithMembers"]));
    assert!(has("P", &["WithMembers", "WithInheritances"]));
    assert!(has("Tag", &["WithMembers"]));
    assert!(has("m", &["Invocation", "Access", "Typed", "Exceptions"]));
    assert!(has("f", &["Typed", "Modifiers"]));
    assert!(has("p", &["Typed"]));
    assert!(has("l", &["Typed"]));
    assert!(has("A", &["Named"]));
    assert!(!has("f", &["WithMembers"]));
    // Queries by trait.
    let with_members = model_traits::mask(&["WithMembers"]);
    let names: Vec<_> = m.of_trait(with_members).map(|e| e.name()).collect();
    for n in ["app", "C", "I", "E", "P", "Tag"] {
        assert!(names.contains(&n), "{n} missing from {names:?}");
    }
    let exceptions = model_traits::mask(&["Exceptions"]);
    assert!(
        m.of_trait(exceptions)
            .all(|e| e.kind() == K::Method || e.kind() == K::Constructor)
    );
    assert!(m.of_trait(exceptions).any(|e| e.name() == "m"));
}

const PY_RICH: &str = r#"import os, a.b as c
from x.y import Z as W
from . import rel

class Base:
    pass

@dataclass
class Item(Base):
    count: int = 0
    tag: Base
    LIMIT = 3

    class Meta:
        ordering = 1

    def __init__(self, a: Base, *rest, **kw) -> None:
        pass

    @property
    def size(self) -> Base:
        return 1

    @size.setter
    def size(self, v):
        pass

    @staticmethod
    @app.route("/x")
    async def go(self):
        pass

def helper():
    pass
"#;

#[test]
fn python_imports_decorators_fields_properties_async() {
    let (m, _) = model(&[("pkg/rich.py", PY_RICH)]);
    let key = |k: &str| format!("model python . . pkg/`rich.py`/{k}");
    let kind = |k: &str| kind_of(&m, &key(k)).1;
    assert_eq!(kind("Item#"), K::Class);
    assert_eq!(kind("Item#Meta#"), K::Class);
    assert_eq!(kind("Item#Meta#ordering."), K::Field);
    assert_eq!(kind("Item#count."), K::Field);
    assert_eq!(kind("Item#tag."), K::Field);
    assert_eq!(kind("Item#LIMIT."), K::Field);
    assert_eq!(kind("Item#__init__()."), K::Constructor);
    // Getter and setter are one property key.
    assert_eq!(kind("Item#size."), K::Property);
    assert_eq!(kind("Item#go()."), K::Method);
    assert_eq!(kind("helper()."), K::Function);
    assert_eq!(kind("Item#__init__().(rest)"), K::Variable);
    assert_eq!(kind("Item#__init__().(kw)"), K::Variable);
    let go = m.by_key(&key("Item#go().")).unwrap();
    assert_eq!(
        go.props().get("decorators"),
        Some(&Value::List(vec![
            Value::Str("staticmethod".into()),
            Value::Str("app.route".into())
        ]))
    );
    assert_eq!(
        go.props().get("modifiers"),
        Some(&Value::List(vec![Value::Str("async".into())]))
    );
    let item = m.by_key(&key("Item#")).unwrap();
    assert_eq!(
        item.props().get("decorators"),
        Some(&Value::List(vec![Value::Str("dataclass".into())]))
    );
    // Imports are props of the file and `Imports` relations to modules.
    let file = m.by_key("model python . . pkg/`rich.py`/").unwrap();
    let Some(Value::List(imports)) = file.props().get("imports") else {
        panic!("no imports prop");
    };
    assert_eq!(imports.len(), 3, "{imports:?}");
    let mods: Vec<_> = edges(&m, R::Imports).into_iter().map(|e| e.1).collect();
    assert!(mods.iter().any(|k| k.ends_with("a/b#")), "{mods:?}");
    assert!(mods.iter().any(|k| k.ends_with("x/y#")), "{mods:?}");
    // Declared types of project types only (`int`, `None` are builtins).
    let typed: Vec<_> = edges(&m, R::DeclaredType)
        .into_iter()
        .map(|e| (e.0, e.1.rsplit('/').next().unwrap_or("").to_string()))
        .collect();
    for who in ["a", "tag", "size"] {
        assert!(
            typed.contains(&(who.to_string(), "Base#".to_string())),
            "{who}: {typed:?}"
        );
    }
    assert_eq!(typed.len(), 3, "{typed:?}");
}

#[test]
fn branch_facts_are_counted_on_methods() {
    for (path, source, count) in [
        (
            "A.java",
            "class A { int f(boolean x, boolean y) { if (x && y) return 1; return 2; } }",
            2,
        ),
        (
            "a.ts",
            "export function f(x: boolean, y: boolean): number { if (x && y) return 1; return 0; }",
            2,
        ),
        (
            "a.py",
            "def f(x, y):\n    if x and y:\n        return 1\n    return 0\n",
            2,
        ),
    ] {
        let (m, _) = model(&[(path, source)]);
        let f = m
            .entities()
            .find(|e| e.name() == "f")
            .unwrap_or_else(|| panic!("no f in {path}"));
        assert_eq!(
            f.props().get(BRANCHES_PROP),
            Some(&Value::Int(count)),
            "{path}: {:?}",
            f.props()
        );
    }
}

/// A 20,000-term string concatenation (as the OpenJDK's
/// `DeepStringConcat.java`) is a 20,000-deep tree: with unbounded in-progress
/// matches the query is quadratic (minutes); with `match_limit` it is
/// immediate and the declarations are still found.
#[test]
fn match_limit_keeps_deep_expressions_fast() {
    let concat = vec!["\"a\""; 20_000].join("+");
    let src = format!(
        "class Deep {{\n  static final String X = {concat};\n  void m() {{ int y = 1; }}\n}}\n"
    );
    let opts = ExtractOptions {
        match_limit: Some(1024),
        ..ExtractOptions::default()
    };
    let start = std::time::Instant::now();
    let mut b = ModelBuilder::new();
    extract_sources(&mut b, &[("Deep.java", &src)], &opts).unwrap();
    let m = b.build();
    assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
    let mut names: Vec<&str> = m
        .entities()
        .filter(|e| !e.external() && matches!(e.kind(), K::Class | K::Field | K::Method))
        .map(|e| e.name())
        .collect();
    names.sort_unstable();
    assert_eq!(names, ["Deep", "X", "m"]);
}

/// Unbounded by default: a limit is the caller's choice, it may drop
/// matches. Here one in-progress match is not enough for the accesses of a
/// nested expression, which the default reads in full.
#[test]
fn match_limit_is_off_by_default_and_changes_the_cache_tag() {
    assert_eq!(ExtractOptions::default().match_limit, None);
    let src = "class C { int a, b, c; int m() { return a + (b + (c + a)); } }";
    let accesses = |limit: Option<u32>| {
        let opts = ExtractOptions {
            match_limit: limit,
            ..ExtractOptions::default()
        };
        let mut b = ModelBuilder::new();
        extract_sources(&mut b, &[("C.java", src)], &opts)
            .unwrap()
            .accesses
    };
    assert_eq!(accesses(None), 4);
    assert!(accesses(Some(1)) < accesses(None));
    let tag = |limit: Option<u32>| {
        Extractor::new(&ExtractOptions {
            match_limit: limit,
            ..ExtractOptions::default()
        })
        .unwrap()
        .tag("C.java")
        .unwrap()
    };
    assert_ne!(tag(None), tag(Some(1024)));
    assert!(tag(Some(1024)).ends_with("-m1024"));
}

const RUST_LIB: &str = r#"use std::fmt;
use crate::shapes::{Shape, Circle as Round};

pub struct Point { x: i32, y: i32 }

pub enum Mode { On, Off }

pub trait Draw: fmt::Debug {
    fn draw(&self);
}

impl Point {
    pub fn new(x: i32, y: i32) -> Self { Point { x, y } }
    pub fn len(&self) -> i32 { if self.x > 0 && self.y > 0 { self.x } else { helper(self.y) } }
}

impl Draw for Point {
    fn draw(&self) { self.len(); helper(1); }
}

fn helper(n: i32) -> i32 { match n { 0 => 1, _ => n } }

mod inner {
    pub fn deep() { super::helper(2); }
}
"#;

const RUST_SHAPES: &str = r#"pub trait Shape {}
pub struct Circle;
impl Shape for Circle {}
"#;

#[test]
fn rust_entities_keys_and_relations() {
    let (m, st) = model(&[("src/lib.rs", RUST_LIB), ("src/shapes.rs", RUST_SHAPES)]);
    assert_eq!(st.files_with_errors, 0);
    let key = |k: &str| format!("model rust . . src/`lib.rs`/{k}");
    let kind_of = |k: &str| m.by_key(&key(k)).map(|e| e.kind());
    assert_eq!(kind_of("Point#"), Some(K::Struct));
    assert_eq!(kind_of("Mode#"), Some(K::Enum));
    assert_eq!(kind_of("Draw#"), Some(K::Trait));
    assert_eq!(kind_of("helper()."), Some(K::Function));
    assert_eq!(kind_of("inner/"), Some(K::Namespace));
    assert_eq!(kind_of("Point#x."), Some(K::Field));
    assert_eq!(kind_of("Mode#On."), Some(K::Constant));
    // `impl` blocks: containers keyed apart from their type, holding methods.
    let impl_ = m.by_key(&key("Point:")).expect("inherent impl");
    assert_eq!(impl_.kind(), K::Class);
    let methods: Vec<_> = impl_.children().map(|e| e.name().to_string()).collect();
    assert_eq!(methods, ["new", "len"]);
    assert!(
        impl_.children().all(|c| c.kind() == K::Method),
        "functions in an impl are methods"
    );
    let trait_impl = m.by_key(&key("Point+1:")).expect("trait impl");
    let implemented: Vec<_> = trait_impl
        .outgoing()
        .filter(|r| r.kind() == &R::Implements)
        .map(|r| r.to().key().to_string())
        .collect();
    assert_eq!(implemented, [key("Draw#")]);
    // Calls: by name, the enclosing impl first, else the only candidate.
    let calls = |from: &str| -> Vec<String> {
        m.by_key(&key(from))
            .unwrap()
            .outgoing()
            .filter(|r| r.kind() == &R::Calls)
            .map(|r| r.to().name().to_string())
            .collect()
    };
    assert_eq!(calls("Point+1:draw()."), ["len", "helper"]);
    assert_eq!(calls("inner/deep()."), ["helper"]);
    // Supertraits and imports of project types.
    let draw = m.by_key(&key("Draw#")).unwrap();
    assert!(draw.outgoing().any(|r| r.kind() == &R::Inherits));
    let file = m.by_key("model rust . . src/`lib.rs`/").unwrap();
    let imported: Vec<_> = file
        .outgoing()
        .filter(|r| r.kind() == &R::Imports)
        .map(|r| r.to().key().to_string())
        .collect();
    for name in ["Shape", "Circle"] {
        let wanted = format!("model rust . . src/`shapes.rs`/{name}#");
        assert!(imported.contains(&wanted), "{imported:?}");
    }
    // Cyclomatic complexity of `len`: if + && = 2 decision points.
    let len = m.by_key(&key("Point:len().")).unwrap();
    assert_eq!(
        len.props().get(model_core::BRANCHES_PROP),
        Some(&model_core::Value::Int(2))
    );
}

// ---- body fingerprints ----

fn fp_model(path: &str, src: &str, on: bool) -> Model {
    let opts = ExtractOptions {
        fingerprints: on,
        ..ExtractOptions::default()
    };
    let mut b = ModelBuilder::new();
    extract_sources(&mut b, &[(path, src)], &opts).unwrap();
    b.build()
}

const FP_KEYS: [&str; 4] = [
    model_core::FINGERPRINT_PROP,
    model_core::FINGERPRINT_NORM_PROP,
    model_core::SIMHASH_PROP,
    model_core::TOKENS_PROP,
];

/// The four `src.*` values of the entity `name` (`None` = prop missing).
fn fp_of(m: &Model, name: &str) -> Option<[i64; 4]> {
    let e = m.entities().find(|e| e.name() == name)?;
    let mut out = [0; 4];
    for (o, k) in out.iter_mut().zip(FP_KEYS) {
        match e.props().get(k) {
            Some(Value::Int(v)) => *o = *v,
            _ => return None,
        }
    }
    Some(out)
}

/// Per language: path, template (`@M@` method name, `@V@` local, `@C@` room
/// for a comment), comment text, and the source with the tail of `calc`
/// extracted into `finish`.
const FP_CASES: [(&str, &str, &str, &str); 4] = [
    (
        "A.java",
        "class A {\n  int @M@(int x) {\n    @C@int @V@ = x + 1;\n    @V@ = @V@ * 2;\n    if (@V@ > 10) { @V@ = @V@ - 3; }\n    return @V@ + helper(x);\n  }\n  int helper(int y) { return y; }\n}\n",
        "// note\n    /* more */ ",
        "class A {\n  int calc(int x) {\n    int total = x + 1;\n    total = total * 2;\n    return finish(total, x);\n  }\n  int finish(int total, int x) {\n    if (total > 10) { total = total - 3; }\n    return total + helper(x);\n  }\n  int helper(int y) { return y; }\n}\n",
    ),
    (
        "a.ts",
        "class A {\n  @M@(x: number): number {\n    @C@let @V@ = x + 1;\n    @V@ = @V@ * 2;\n    if (@V@ > 10) { @V@ = @V@ - 3; }\n    return @V@ + this.helper(x);\n  }\n  helper(y: number): number { return y; }\n}\n",
        "// note\n    /* more */ ",
        "class A {\n  calc(x: number): number {\n    let total = x + 1;\n    total = total * 2;\n    return this.finish(total, x);\n  }\n  finish(total: number, x: number): number {\n    if (total > 10) { total = total - 3; }\n    return total + this.helper(x);\n  }\n  helper(y: number): number { return y; }\n}\n",
    ),
    (
        "a.py",
        "class A:\n    def @M@(self, x):\n        @C@@V@ = x + 1\n        @V@ = @V@ * 2\n        if @V@ > 10:\n            @V@ = @V@ - 3\n        return @V@ + self.helper(x)\n\n    def helper(self, y):\n        return y\n",
        "# note\n        ",
        "class A:\n    def calc(self, x):\n        total = x + 1\n        total = total * 2\n        return self.finish(total, x)\n\n    def finish(self, total, x):\n        if total > 10:\n            total = total - 3\n        return total + self.helper(x)\n\n    def helper(self, y):\n        return y\n",
    ),
    (
        "a.rs",
        "struct A;\nimpl A {\n    fn @M@(&self, x: i32) -> i32 {\n        @C@let mut @V@ = x + 1;\n        @V@ = @V@ * 2;\n        if @V@ > 10 { @V@ = @V@ - 3; }\n        @V@ + self.helper(x)\n    }\n    fn helper(&self, y: i32) -> i32 { y }\n}\n",
        "// note\n        /* more */ ",
        "struct A;\nimpl A {\n    fn calc(&self, x: i32) -> i32 {\n        let mut total = x + 1;\n        total = total * 2;\n        self.finish(total, x)\n    }\n    fn finish(&self, total: i32, x: i32) -> i32 {\n        let mut total = total;\n        if total > 10 { total = total - 3; }\n        total + self.helper(x)\n    }\n    fn helper(&self, y: i32) -> i32 { y }\n}\n",
    ),
];

fn fp_render(tpl: &str, method: &str, var: &str, comment: &str) -> String {
    tpl.replace("@M@", method)
        .replace("@V@", var)
        .replace("@C@", comment)
}

#[test]
fn fingerprints_are_off_by_default() {
    assert!(!ExtractOptions::default().fingerprints);
    for (path, tpl, _, _) in FP_CASES {
        let src = fp_render(tpl, "calc", "total", "");
        let m = fp_model(path, &src, false);
        assert!(
            m.entities()
                .all(|e| FP_KEYS.iter().all(|k| !e.props().contains_key(*k))),
            "{path}"
        );
        // The same model as before the option existed.
        let mut b = ModelBuilder::new();
        extract_sources(&mut b, &[(path, &src)], &ExtractOptions::default()).unwrap();
        assert_eq!(b.build().entities().count(), m.entities().count());
    }
}

#[test]
fn fingerprints_on_methods_and_types() {
    for (path, tpl, _, _) in FP_CASES {
        let m = fp_model(path, &fp_render(tpl, "calc", "total", ""), true);
        for name in ["calc", "helper", "A"] {
            let fp = fp_of(&m, name).unwrap_or_else(|| panic!("{path}: no fingerprint on {name}"));
            assert!(fp[3] > 0, "{path} {name}");
        }
        // The type spans its methods (Rust's `A` is the empty struct; its
        // `impl` block is the container).
        if !path.ends_with(".rs") {
            assert!(fp_of(&m, "A").unwrap()[3] > fp_of(&m, "calc").unwrap()[3]);
        }
    }
}

#[test]
fn renaming_a_method_keeps_its_fingerprints() {
    for (path, tpl, _, _) in FP_CASES {
        let a = fp_model(path, &fp_render(tpl, "calc", "total", ""), true);
        let b = fp_model(path, &fp_render(tpl, "compute", "total", ""), true);
        assert_eq!(fp_of(&a, "calc"), fp_of(&b, "compute"), "{path}");
        assert!(fp_of(&a, "calc").is_some());
    }
}

#[test]
fn renaming_a_local_keeps_only_the_normalised_fingerprint() {
    for (path, tpl, _, _) in FP_CASES {
        let a = fp_of(
            &fp_model(path, &fp_render(tpl, "calc", "total", ""), true),
            "calc",
        )
        .unwrap();
        let b = fp_of(
            &fp_model(path, &fp_render(tpl, "calc", "sum", ""), true),
            "calc",
        )
        .unwrap();
        assert_ne!(a[0], b[0], "{path}: fp");
        assert_eq!(a[1], b[1], "{path}: fpn");
        assert_eq!(a[3], b[3], "{path}: tokens");
    }
}

#[test]
fn comments_change_no_fingerprint() {
    for (path, tpl, comment, _) in FP_CASES {
        let a = fp_model(path, &fp_render(tpl, "calc", "total", ""), true);
        let b = fp_model(path, &fp_render(tpl, "calc", "total", comment), true);
        for name in ["calc", "A"] {
            assert_eq!(fp_of(&a, name), fp_of(&b, name), "{path} {name}");
        }
    }
}

#[test]
fn an_extracted_method_is_smaller_and_close_in_simhash() {
    for (path, tpl, _, extracted) in FP_CASES {
        let old = fp_model(path, &fp_render(tpl, "calc", "total", ""), true);
        let new = fp_model(path, extracted, true);
        let (old_calc, new_calc, finish) = (
            fp_of(&old, "calc").unwrap(),
            fp_of(&new, "calc").unwrap(),
            fp_of(&new, "finish").unwrap(),
        );
        assert!(finish[3] < old_calc[3], "{path}");
        assert!(new_calc[3] < old_calc[3], "{path}");
        let dist = |a: i64, b: i64| (a ^ b).count_ones();
        assert!(dist(old_calc[2], new_calc[2]) < 32, "{path}");
    }
}

#[test]
fn fingerprints_change_the_cache_tag_and_are_kept_in_fragments() {
    let tag = |on: bool| {
        Extractor::new(&ExtractOptions {
            fingerprints: on,
            ..ExtractOptions::default()
        })
        .unwrap()
        .tag("A.java")
        .unwrap()
    };
    assert_ne!(tag(false), tag(true));
    let ex = |on: bool| {
        Extractor::new(&ExtractOptions {
            fingerprints: on,
            ..ExtractOptions::default()
        })
        .unwrap()
    };
    let src = fp_render(FP_CASES[0].1, "calc", "total", "");
    let frag = ex(true)
        .fragment("A.java", src.as_bytes())
        .unwrap()
        .unwrap();
    // A fragment round-trips through serde with its fingerprints.
    let back: Fragment = serde_json::from_str(&serde_json::to_string(&frag).unwrap()).unwrap();
    assert_eq!(back, frag);
    let mut b = ModelBuilder::new();
    FragmentSet::from_iter([back]).compose(&mut b, true);
    assert!(fp_of(&b.build(), "calc").is_some());
    // Without fingerprints the fragment serialises without the field.
    let plain = ex(false)
        .fragment("A.java", src.as_bytes())
        .unwrap()
        .unwrap();
    assert!(
        !serde_json::to_string(&plain)
            .unwrap()
            .contains("fingerprints")
    );
}
