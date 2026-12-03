//! What `model-analysis` finds in a model, as GraphQL.
//!
//! Two shapes, by what the result is about:
//!
//! - **facts of an entity** (`inDegree`, `outDegree`, `isUnused`, `inCycle`) are fields of the
//!   `Entity` interface: derived data, read like any other field (see `ENTITY_SPECS`);
//! - **results about the whole model** live under `Query.analysis`: `metrics`, `cycles`, the
//!   `unused` entities as a connection, and the `mostConnected` ones;
//! - **any registered analysis** is listed by `Query.analyses` and run by
//!   `Query.runAnalysis(name, args)`, as JSON in and out (`explain`, `path`, `impact`...).
//!
//! The model is frozen, so the typed analyses run once, the first time a query needs one
//! (`Computed`), with the default options of `model-analysis`; the registry runs on every call
//! with the arguments it is given. Nothing here mutates the model.

use async_graphql::dynamic::{Field, FieldFuture, FieldValue, InputValue, Object, TypeRef};
use async_graphql::{Error, Value};
use model_analysis::{
    Analysis, CodeMetrics, CodeMetricsOptions, CommunitiesAnalysis, CommunityOptions, Cycle,
    CycleOptions, Cycles, Degree, DegreeOptions, Degrees, InterfaceCalls, Metrics, Neighborhood,
    NeighborhoodOptions, PathOptions, PathQuery, PropagateOptions, Propagation, Side, Unused,
    UnusedOptions, run as run_analysis,
};
use model_core::{EntityId, Model, Provenance, RelationKind};
use serde_json::{Map, Value as Json, json};

use crate::schema::{Item, Out, arg_int, arg_kind, page, page_size, shared, val};

/// `mostConnected` without `first`.
const DEFAULT_TOP: usize = 10;

/// The analyses of one model.
pub(crate) struct Computed {
    degrees: Degrees,
    /// By `EntityId::index()`.
    unused: Vec<bool>,
    unused_ids: Vec<EntityId>,
    in_cycle: Vec<bool>,
    cycles: Cycles,
    /// Positions in `cycles.components`, biggest component first.
    cycles_by_size: Vec<usize>,
    metrics: Metrics,
    /// Entities by decreasing total degree.
    ranked: Vec<EntityId>,
}

impl Computed {
    pub(crate) fn of(model: &Model) -> Self {
        let degrees = run_analysis(&Degree::default(), model).unwrap_or_else(|_| Degrees {
            incoming: vec![0; model.entity_count()],
            outgoing: vec![0; model.entity_count()],
        });
        let unused_ids = run_analysis(&Unused::default(), model).unwrap_or_default();
        let mut unused = vec![false; model.entity_count()];
        for id in &unused_ids {
            unused[id.index()] = true;
        }
        let cycles = run_analysis(&Cycle::default(), model).unwrap_or_default();
        let mut in_cycle = vec![false; model.entity_count()];
        for id in cycles.components.iter().flatten() {
            in_cycle[id.index()] = true;
        }
        let mut cycles_by_size: Vec<usize> = (0..cycles.components.len()).collect();
        cycles_by_size.sort_by_key(|i| std::cmp::Reverse(cycles.components[*i].len()));
        let ranked = degrees.ranked().into_iter().map(|(id, _)| id).collect();
        Computed {
            degrees,
            unused,
            unused_ids,
            in_cycle,
            cycles,
            cycles_by_size,
            metrics: run_analysis(&Metrics::default(), model).unwrap_or_default(),
            ranked,
        }
    }

    pub(crate) fn in_degree(&self, id: EntityId) -> usize {
        self.degrees.in_degree(id)
    }

    pub(crate) fn out_degree(&self, id: EntityId) -> usize {
        self.degrees.out_degree(id)
    }

    pub(crate) fn is_unused(&self, id: EntityId) -> bool {
        self.unused.get(id.index()).copied().unwrap_or(false)
    }

    /// Components of at least `min_size` entities, biggest first (positions in `cycles.components`).
    fn big_cycles(&self, min_size: usize) -> impl Iterator<Item = usize> + '_ {
        self.cycles_by_size
            .iter()
            .copied()
            .take_while(move |i| self.cycles.components[*i].len() >= min_size)
    }

    pub(crate) fn in_cycle(&self, id: EntityId) -> bool {
        self.in_cycle.get(id.index()).copied().unwrap_or(false)
    }
}

/// Payload of a `Cycle`: the position of the component in `Computed::cycles`.
#[derive(Clone, Copy)]
struct CycleAt(usize);

fn json_value(v: impl serde::Serialize) -> Result<Value, Error> {
    Value::from_json(serde_json::to_value(v).map_err(|e| Error::new(e.to_string()))?)
        .map_err(|e| Error::new(e.to_string()))
}

fn count(name: &str, desc: &str, f: fn(&Metrics) -> usize) -> Field {
    Field::new(name, TypeRef::named_nn(TypeRef::INT), move |ctx| {
        let r = shared(&ctx).map(|sh| Some(FieldValue::value(f(&sh.computed().metrics) as u32)));
        FieldFuture::new(async move { r })
    })
    .description(desc.to_string())
}

fn breakdown(name: &str, desc: &str, f: fn(&Metrics) -> Result<Value, Error>) -> Field {
    Field::new(name, TypeRef::named_nn("JSON"), move |ctx| {
        let r = shared(&ctx)
            .and_then(|sh| f(&sh.computed().metrics).map(|v| Some(FieldValue::value(v))));
        FieldFuture::new(async move { r })
    })
    .description(desc.to_string())
}

fn metrics_object() -> Object {
    Object::new("Metrics")
        .description("Size and shape of the model.")
        .field(count("entities", "Entities.", |m| m.entities))
        .field(count("relations", "Relations.", |m| m.relations))
        .field(count(
            "sites",
            "Occurrence sites, repeated ones included.",
            |m| m.sites,
        ))
        .field(count(
            "externalEntities",
            "Entities modelling other projects.",
            |m| m.external_entities,
        ))
        .field(count("files", "Distinct source files.", |m| m.files))
        .field(breakdown(
            "entitiesByKind",
            "Entity count by archetype, as a JSON object.",
            |m| json_value(&m.entities_by_kind),
        ))
        .field(breakdown(
            "relationsByKind",
            "Relation count by kind, as a JSON object.",
            |m| json_value(&m.relations_by_kind),
        ))
        .field(breakdown(
            "relationsByProvenance",
            "Relation count by provenance, as a JSON object.",
            |m| json_value(&m.relations_by_provenance),
        ))
        .field(breakdown(
            "entitiesByLanguage",
            "Entity count by language id, as a JSON object.",
            |m| json_value(&m.entities_by_language),
        ))
}

fn cycle_object() -> Object {
    Object::new("Cycle")
        .description("A strongly connected component of the dependency graph.")
        .field(Field::new("size", TypeRef::named_nn(TypeRef::INT), |ctx| {
            let r = (|| -> Out<'_> {
                let sh = shared(&ctx)?;
                let CycleAt(i) = *ctx.parent_value.try_downcast_ref::<CycleAt>()?;
                val(sh.computed().cycles.components[i].len() as u32)
            })();
            FieldFuture::new(async move { r })
        }))
        .field(
            Field::new("entities", TypeRef::named_nn_list_nn("Entity"), |ctx| {
                let r = (|| -> Out<'_> {
                    let sh = shared(&ctx)?;
                    let CycleAt(i) = *ctx.parent_value.try_downcast_ref::<CycleAt>()?;
                    let n = page_size(arg_int(&ctx, "first")?)?;
                    Ok(Some(FieldValue::list(
                        sh.computed().cycles.components[i]
                            .iter()
                            .take(n)
                            .map(|id| sh.entity(*id)),
                    )))
                })();
                FieldFuture::new(async move { r })
            })
            .argument(InputValue::new("first", TypeRef::named(TypeRef::INT))),
        )
}

fn min_size() -> InputValue {
    InputValue::new("minSize", TypeRef::named(TypeRef::INT))
}

/// `minSize` (default 1): `2` leaves out the components that are one entity calling itself.
fn min_size_of(ctx: &async_graphql::dynamic::ResolverContext<'_>) -> Result<usize, Error> {
    Ok(arg_int(ctx, "minSize")?.map_or(1, |n| n.max(1) as usize))
}

fn cycles_object() -> Object {
    Object::new("Cycles")
        .description("Dependency cycles over calls and references.")
        .field(
            Field::new("count", TypeRef::named_nn(TypeRef::INT), |ctx| {
                let r = (|| -> Out<'_> {
                    let n = min_size_of(&ctx)?;
                    val(shared(&ctx)?.computed().big_cycles(n).count() as u32)
                })();
                FieldFuture::new(async move { r })
            })
            .description("Number of components with at least `minSize` entities.")
            .argument(min_size()),
        )
        .field(
            Field::new("cyclicEntities", TypeRef::named_nn(TypeRef::INT), |ctx| {
                let r = (|| -> Out<'_> {
                    let n = min_size_of(&ctx)?;
                    let sh = shared(&ctx)?;
                    let c = sh.computed();
                    val(c
                        .big_cycles(n)
                        .map(|i| c.cycles.components[i].len())
                        .sum::<usize>() as u32)
                })();
                FieldFuture::new(async move { r })
            })
            .description("Entities in components of at least `minSize` entities.")
            .argument(min_size()),
        )
        .field(
            Field::new("components", TypeRef::named_nn_list_nn("Cycle"), |ctx| {
                let r = (|| -> Out<'_> {
                    let sh = shared(&ctx)?;
                    let n = page_size(arg_int(&ctx, "first")?)?;
                    let size = min_size_of(&ctx)?;
                    Ok(Some(FieldValue::list(
                        sh.computed()
                            .big_cycles(size)
                            .take(n)
                            .map(|i| FieldValue::owned_any(CycleAt(i))),
                    )))
                })();
                FieldFuture::new(async move { r })
            })
            .description("The components, biggest first.")
            .argument(min_size())
            .argument(InputValue::new("first", TypeRef::named(TypeRef::INT))),
        )
}

fn analysis_object() -> Object {
    Object::new("Analysis")
        .description("Results about the whole model, computed on first use with the default options of model-analysis.")
        .field(Field::new("metrics", TypeRef::named_nn("Metrics"), |_| {
            FieldFuture::new(async move { Ok(Some(FieldValue::owned_any(()))) })
        }))
        .field(Field::new("cycles", TypeRef::named_nn("Cycles"), |_| {
            FieldFuture::new(async move { Ok(Some(FieldValue::owned_any(()))) })
        }))
        .field(
            Field::new("unused", TypeRef::named_nn("EntityConnection"), |ctx| {
                let r = (|| -> Out<'_> {
                    let sh = shared(&ctx)?;
                    let kind = arg_kind(&ctx, "kind")?;
                    page(
                        &ctx,
                        sh.computed()
                            .unused_ids
                            .iter()
                            .filter(|id| {
                                kind.is_none_or(|k| sh.model.entity(**id).is_some_and(|e| e.kind() == k))
                            })
                            .map(|id| Item::Entity(*id)),
                    )
                })();
                FieldFuture::new(async move { r })
            })
            .description("Isolated entities: no call, reference or implementation in or out (candidate dead code).")
            .argument(InputValue::new("kind", TypeRef::named("EntityKind")))
            .argument(InputValue::new("first", TypeRef::named(TypeRef::INT)))
            .argument(InputValue::new("after", TypeRef::named(TypeRef::STRING))),
        )
        .field(
            Field::new("mostConnected", TypeRef::named_nn_list_nn("Entity"), |ctx| {
                let r = (|| -> Out<'_> {
                    let sh = shared(&ctx)?;
                    let kind = arg_kind(&ctx, "kind")?;
                    let n = match arg_int(&ctx, "first")? {
                        None => DEFAULT_TOP,
                        Some(_) => page_size(arg_int(&ctx, "first")?)?,
                    };
                    Ok(Some(FieldValue::list(
                        sh.computed()
                            .ranked
                            .iter()
                            .filter_map(|id| sh.model.entity(*id))
                            .filter(|e| !e.external() && kind.is_none_or(|k| e.kind() == k))
                            .take(n)
                            .map(|e| sh.entity(e.id())),
                    )))
                })();
                FieldFuture::new(async move { r })
            })
            .description("Entities with the highest fan-in plus fan-out, project code only (default 10).")
            .argument(InputValue::new("kind", TypeRef::named("EntityKind")))
            .argument(InputValue::new("first", TypeRef::named(TypeRef::INT))),
        )
}

/// The object types of the analysis namespace.
pub(crate) fn objects() -> Vec<Object> {
    vec![
        analysis_object(),
        metrics_object(),
        cycles_object(),
        cycle_object(),
        definitions_object(),
        argument_object(),
    ]
}

/// `Query.analysis`.
pub(crate) fn root_field() -> Field {
    Field::new("analysis", TypeRef::named_nn("Analysis"), |_| {
        FieldFuture::new(async move { Ok(Some(FieldValue::owned_any(()))) })
    })
    .description(
        "Analyses of the whole model: metrics, cycles, unused entities, most connected entities. \
         `Query.analyses` lists the registered analyses and `Query.runAnalysis` runs one by name.",
    )
}

// ---- registry ---------------------------------------------------------

/// One accepted JSON argument of a registered analysis.
#[derive(Clone, Copy)]
struct AnalysisArgument {
    name: &'static str,
    description: &'static str,
    required: bool,
}

/// A registered analysis: its name, what it computes, its JSON arguments, and
/// the function that runs it.
struct AnalysisDef {
    name: &'static str,
    description: &'static str,
    result: &'static str,
    arguments: &'static [AnalysisArgument],
    run: fn(&Model, &Map<String, Json>) -> Res<Json>,
}

type Res<T> = std::result::Result<T, Error>;

const KINDS: AnalysisArgument = AnalysisArgument {
    name: "kinds",
    description: "Relation kinds to follow, as an array or comma-separated string \
                  (`calls`, `references`, `implements`...). Omit or pass `[]` for the \
                  analysis default.",
    required: false,
};
const PROVENANCE: AnalysisArgument = AnalysisArgument {
    name: "provenance",
    description: "Only relations of one provenance: `tree_sitter`, `scip`, `frontend` or `derived`.",
    required: false,
};
const LIMIT: AnalysisArgument = AnalysisArgument {
    name: "limit",
    description: "Maximum number of rows returned; `0` means no limit.",
    required: false,
};
const WEIGHTED: AnalysisArgument = AnalysisArgument {
    name: "weighted",
    description: "Count occurrence sites instead of relations (default `false`).",
    required: false,
};
const MIN_SIZE: AnalysisArgument = AnalysisArgument {
    name: "minSize",
    description: "Ignore cycles smaller than this (default `1`).",
    required: false,
};
const MAX_PASSES: AnalysisArgument = AnalysisArgument {
    name: "maxPasses",
    description: "Maximum local-moving passes per community level (default `20`).",
    required: false,
};
const RESOLUTION: AnalysisArgument = AnalysisArgument {
    name: "resolution",
    description: "Modularity resolution; `1.0` is the usual value (default `1.0`).",
    required: false,
};
const MEMBER_LIMIT: AnalysisArgument = AnalysisArgument {
    name: "memberLimit",
    description: "Maximum members listed per community; `0` means no limit (default `50`).",
    required: false,
};
const ENTITY: AnalysisArgument = AnalysisArgument {
    name: "entity",
    description: "Stable key of the entity to explain.",
    required: true,
};
const FROM: AnalysisArgument = AnalysisArgument {
    name: "from",
    description: "Stable key of the start entity.",
    required: true,
};
const TO: AnalysisArgument = AnalysisArgument {
    name: "to",
    description: "Stable key of the end entity.",
    required: true,
};
const SEEDS: AnalysisArgument = AnalysisArgument {
    name: "seeds",
    description: "Stable keys of the seed entities (a JSON array of strings).",
    required: true,
};
const DIRECTION: AnalysisArgument = AnalysisArgument {
    name: "direction",
    description: "Walk `callers`, `callees` or `both` (the default).",
    required: false,
};
const DEPTH: AnalysisArgument = AnalysisArgument {
    name: "depth",
    description: "Maximum hops; omit or `0` for no cap.",
    required: false,
};

const NO_ARGUMENTS: &[AnalysisArgument] = &[];

static DEFINITIONS: &[AnalysisDef] = &[
    AnalysisDef {
        name: "metrics",
        description: "Counts of entities, relations, sites, files, kinds, provenances and languages.",
        result: "An object with the model's counts and breakdowns.",
        arguments: NO_ARGUMENTS,
        run: run_metrics,
    },
    AnalysisDef {
        name: "code-metrics",
        description: "Lines of code and cyclomatic complexity, model-wide, by file/language and ranked.",
        result: "Totals, `byFile`, `byLanguage` and the `top` most complex entities.",
        arguments: &[LIMIT],
        run: run_code_metrics,
    },
    AnalysisDef {
        name: "cycles",
        description: "Strongly connected components of the dependency graph.",
        result: "`components` (biggest first), each with its size and entities.",
        arguments: &[KINDS, MIN_SIZE],
        run: run_cycles,
    },
    AnalysisDef {
        name: "unused",
        description: "Isolated entities: no use in or out, external and source-less entities excluded.",
        result: "`count` and the `entities`, capped by `limit`.",
        arguments: &[KINDS, LIMIT],
        run: run_unused,
    },
    AnalysisDef {
        name: "degrees",
        description: "Fan-in and fan-out per entity, ranked by total degree.",
        result: "`ranked`, each row with its entity and `in`, `out`, `total` counts.",
        arguments: &[KINDS, PROVENANCE, WEIGHTED, LIMIT],
        run: run_degrees,
    },
    AnalysisDef {
        name: "communities",
        description: "Deterministic Louvain-like partition of the relation graph.",
        result: "`modularity` and `groups`, each with its label, size and members.",
        arguments: &[
            KINDS,
            PROVENANCE,
            MAX_PASSES,
            RESOLUTION,
            LIMIT,
            MEMBER_LIMIT,
        ],
        run: run_communities,
    },
    AnalysisDef {
        name: "explain",
        description: "The immediate incoming and outgoing relations of one entity.",
        result: "`inDegree`, `outDegree` and the aggregated `neighbors` with their sites.",
        arguments: &[ENTITY, KINDS, PROVENANCE, LIMIT],
        run: run_explain,
    },
    AnalysisDef {
        name: "path",
        description: "Shortest dependency path between two entities.",
        result: "`found`, `nodes` and the `hops` between them.",
        arguments: &[FROM, TO, KINDS, PROVENANCE, DIRECTION, DEPTH],
        run: run_path,
    },
    AnalysisDef {
        name: "impact",
        description: "Shortest distance from seed entities, walking callers, callees or both.",
        result: "`count` and the reached `entities` with their distance.",
        arguments: &[SEEDS, KINDS, DIRECTION, DEPTH, LIMIT],
        run: run_impact,
    },
    AnalysisDef {
        name: "interface-calls",
        description: "Calls to interface methods propagated to their implementations.",
        result: "The derived relations, with the original call sites.",
        arguments: NO_ARGUMENTS,
        run: run_interface_calls,
    },
];

fn definition(name: &str) -> Option<&'static AnalysisDef> {
    DEFINITIONS.iter().find(|d| d.name == name)
}

/// Runs a registered analysis by name. `args` is the query's JSON argument
/// object; unknown keys and missing required arguments are errors.
pub(crate) fn run(name: &str, model: &Model, args: Option<Json>) -> Res<Json> {
    let def = definition(name).ok_or_else(|| {
        let known: Vec<&str> = DEFINITIONS.iter().map(|d| d.name).collect();
        Error::new(format!(
            "unknown analysis {name:?}; known analyses: {}",
            known.join(", ")
        ))
    })?;
    let empty = Map::new();
    let map = match args.as_ref() {
        None | Some(Json::Null) => &empty,
        Some(Json::Object(map)) => map,
        Some(_) => return Err(Error::new("`args` must be a JSON object")),
    };
    for key in map.keys() {
        if !def.arguments.iter().any(|a| a.name == key) {
            let accepted: Vec<&str> = def.arguments.iter().map(|a| a.name).collect();
            return Err(Error::new(format!(
                "unknown argument `{key}` for analysis `{}`; accepted arguments: {}",
                def.name,
                if accepted.is_empty() {
                    "none".to_string()
                } else {
                    accepted.join(", ")
                }
            )));
        }
    }
    for argument in def.arguments {
        if argument.required && !map.contains_key(argument.name) {
            return Err(Error::new(format!(
                "analysis `{}` needs the argument `{}`",
                def.name, argument.name
            )));
        }
    }
    (def.run)(model, map)
}

// ---- argument parsing -------------------------------------------------

fn get<'a>(args: &'a Map<String, Json>, name: &str) -> Option<&'a Json> {
    args.get(name).filter(|v| !v.is_null())
}

fn string_arg<'a>(args: &'a Map<String, Json>, name: &str) -> Res<Option<&'a str>> {
    match get(args, name) {
        None => Ok(None),
        Some(Json::String(s)) => Ok(Some(s)),
        Some(_) => Err(Error::new(format!("`{name}` must be a string"))),
    }
}

fn required_string<'a>(args: &'a Map<String, Json>, name: &str) -> Res<&'a str> {
    string_arg(args, name)?.ok_or_else(|| Error::new(format!("missing argument `{name}`")))
}

fn usize_arg(args: &Map<String, Json>, name: &str) -> Res<Option<usize>> {
    match get(args, name) {
        None => Ok(None),
        Some(v) => {
            let n = v
                .as_u64()
                .ok_or_else(|| Error::new(format!("`{name}` must be a non-negative integer")))?;
            usize::try_from(n)
                .map(Some)
                .map_err(|_| Error::new(format!("`{name}` is too large")))
        }
    }
}

fn f64_arg(args: &Map<String, Json>, name: &str) -> Res<Option<f64>> {
    match get(args, name) {
        None => Ok(None),
        Some(v) => v
            .as_f64()
            .map(Some)
            .ok_or_else(|| Error::new(format!("`{name}` must be a number"))),
    }
}

fn bool_arg(args: &Map<String, Json>, name: &str) -> Res<Option<bool>> {
    match get(args, name) {
        None => Ok(None),
        Some(v) => v
            .as_bool()
            .map(Some)
            .ok_or_else(|| Error::new(format!("`{name}` must be a boolean"))),
    }
}

fn strings_arg(args: &Map<String, Json>, name: &str) -> Res<Option<Vec<String>>> {
    match get(args, name) {
        None => Ok(None),
        Some(Json::String(s)) => Ok(Some(
            s.split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect(),
        )),
        Some(Json::Array(items)) => items
            .iter()
            .map(|v| {
                v.as_str()
                    .map(str::to_string)
                    .ok_or_else(|| Error::new(format!("`{name}` must contain strings")))
            })
            .collect::<Res<Vec<_>>>()
            .map(Some),
        Some(_) => Err(Error::new(format!(
            "`{name}` must be an array of strings or a comma-separated string"
        ))),
    }
}

/// Relation kind filter; an omitted or empty list means the analysis default.
fn kinds_arg(args: &Map<String, Json>) -> Res<Option<Vec<RelationKind>>> {
    Ok(strings_arg(args, "kinds")?
        .filter(|kinds| !kinds.is_empty())
        .map(|kinds| {
            kinds
                .into_iter()
                .map(|k| RelationKind::from_name(&k))
                .collect()
        }))
}

fn provenance_arg(args: &Map<String, Json>) -> Res<Option<Provenance>> {
    match string_arg(args, "provenance")? {
        None => Ok(None),
        Some(name) => Ok(Some(match name.to_ascii_lowercase().as_str() {
            "tree_sitter" | "tree-sitter" | "treesitter" => Provenance::TreeSitter,
            "scip" => Provenance::Scip,
            "frontend" => Provenance::Frontend,
            "derived" => Provenance::Derived,
            other => {
                return Err(Error::new(format!(
                    "unknown provenance {other:?}; expected tree_sitter, scip, frontend or derived"
                )));
            }
        })),
    }
}

fn direction_arg(args: &Map<String, Json>) -> Res<model_analysis::Direction> {
    match string_arg(args, "direction")? {
        None => Ok(model_analysis::Direction::Both),
        Some(name) => match name.to_ascii_lowercase().as_str() {
            "callers" => Ok(model_analysis::Direction::Callers),
            "callees" => Ok(model_analysis::Direction::Callees),
            "both" => Ok(model_analysis::Direction::Both),
            other => Err(Error::new(format!(
                "unknown direction {other:?}; expected callers, callees or both"
            ))),
        },
    }
}

/// `0` (like an omitted value) means no cap.
fn depth_arg(args: &Map<String, Json>) -> Res<Option<usize>> {
    Ok(usize_arg(args, "depth")?.filter(|&n| n > 0))
}

/// A row limit; `0` means no limit, as in `model-cli` and `model-mcp`.
fn capped(args: &Map<String, Json>, name: &str, default: usize) -> Res<usize> {
    Ok(match usize_arg(args, name)? {
        None => default,
        Some(0) => usize::MAX,
        Some(n) => n,
    })
}

fn limit_arg(args: &Map<String, Json>, default: usize) -> Res<usize> {
    capped(args, "limit", default)
}

fn resolve_key(model: &Model, key: &str) -> Res<EntityId> {
    model
        .by_key(key)
        .map(|e| e.id())
        .ok_or_else(|| Error::new(format!("no entity with key {key:?}")))
}

// ---- result rows ------------------------------------------------------

fn json_of<T: serde::Serialize>(value: &T) -> Res<Json> {
    serde_json::to_value(value).map_err(|e| Error::new(e.to_string()))
}

fn analyze<A: Analysis>(analysis: &A, model: &Model) -> Res<A::Output> {
    run_analysis(analysis, model).map_err(|e| Error::new(format!("{e:#}")))
}

fn provenance_json(p: Provenance) -> Json {
    Json::String(
        match p {
            Provenance::TreeSitter => "tree_sitter",
            Provenance::Scip => "scip",
            Provenance::Frontend => "frontend",
            Provenance::Derived => "derived",
        }
        .to_string(),
    )
}

fn entity_json(model: &Model, id: EntityId) -> Json {
    match model.entity(id) {
        Some(e) => json!({
            "id": e.id().index(),
            "key": e.key(),
            "kind": e.kind_name(),
            "archetype": e.kind().as_str(),
            "name": e.name(),
            "file": e.file(),
        }),
        None => Json::Null,
    }
}

fn key_json(model: &Model, id: EntityId) -> Json {
    model
        .entity(id)
        .map_or(Json::Null, |e| Json::String(e.key().to_string()))
}

fn range_json(r: &model_core::Range) -> Json {
    json!({
        "startLine": r.start_line,
        "startCol": r.start_col,
        "endLine": r.end_line,
        "endCol": r.end_col,
    })
}

// ---- analyses ---------------------------------------------------------

fn run_metrics(model: &Model, _args: &Map<String, Json>) -> Res<Json> {
    json_of(&analyze(&Metrics::default(), model)?)
}

fn run_code_metrics(model: &Model, args: &Map<String, Json>) -> Res<Json> {
    let limit = limit_arg(args, 10)?;
    let report = analyze(
        &CodeMetrics {
            options: CodeMetricsOptions { limit },
        },
        model,
    )?;
    json_of(&report)
}

fn run_cycles(model: &Model, args: &Map<String, Json>) -> Res<Json> {
    let mut options = CycleOptions::default();
    if let Some(kinds) = kinds_arg(args)? {
        options.kinds = Some(kinds);
    }
    let min_size = usize_arg(args, "minSize")?.unwrap_or(1).max(1);
    let cycles = analyze(&Cycle { options }, model)?;
    let kept: Vec<&Vec<EntityId>> = cycles
        .components
        .iter()
        .filter(|component| component.len() >= min_size)
        .collect();
    let components: Vec<Json> = kept
        .iter()
        .map(|component| {
            json!({
                "size": component.len(),
                "entities": component
                    .iter()
                    .map(|id| entity_json(model, *id))
                    .collect::<Vec<_>>(),
            })
        })
        .collect();
    let cyclic_entities: usize = kept.iter().map(|component| component.len()).sum();
    Ok(json!({
        "count": components.len(),
        "cyclicEntities": cyclic_entities,
        "components": components,
        "selfLoops": cycles
            .self_loops
            .iter()
            .map(|id| entity_json(model, *id))
            .collect::<Vec<_>>(),
    }))
}

fn run_unused(model: &Model, args: &Map<String, Json>) -> Res<Json> {
    let mut options = UnusedOptions::default();
    if let Some(kinds) = kinds_arg(args)? {
        options.kinds = kinds;
    }
    let ids = analyze(&Unused { options }, model)?;
    let count = ids.len();
    let entities: Vec<Json> = ids
        .iter()
        .take(limit_arg(args, 50)?)
        .map(|id| entity_json(model, *id))
        .collect();
    Ok(json!({
        "count": count,
        "returned": entities.len(),
        "entities": entities,
    }))
}

fn run_degrees(model: &Model, args: &Map<String, Json>) -> Res<Json> {
    let options = DegreeOptions {
        kinds: kinds_arg(args)?,
        provenance: provenance_arg(args)?,
        weighted: bool_arg(args, "weighted")?.unwrap_or(false),
    };
    let degrees = analyze(&Degree { options }, model)?;
    let ranked = degrees.ranked();
    let rows: Vec<Json> = ranked
        .iter()
        .take(limit_arg(args, 50)?)
        .map(|(id, total)| {
            json!({
                "entity": entity_json(model, *id),
                "in": degrees.in_degree(*id),
                "out": degrees.out_degree(*id),
                "total": total,
            })
        })
        .collect();
    Ok(json!({
        "count": ranked.len(),
        "ranked": rows,
    }))
}

fn run_communities(model: &Model, args: &Map<String, Json>) -> Res<Json> {
    let options = CommunityOptions {
        kinds: kinds_arg(args)?,
        provenance: provenance_arg(args)?,
        max_passes: usize_arg(args, "maxPasses")?.unwrap_or(20),
        resolution: f64_arg(args, "resolution")?.unwrap_or(1.0),
    };
    let communities = analyze(&CommunitiesAnalysis { options }, model)?;
    let member_limit = capped(args, "memberLimit", 50)?;
    let groups: Vec<Json> = communities
        .groups
        .iter()
        .take(limit_arg(args, 10)?)
        .map(|group| {
            json!({
                "id": group.id,
                "label": group.label,
                "size": group.size,
                "internalWeight": group.internal_weight,
                "degree": group.degree,
                "members": group.members
                    .iter()
                    .take(member_limit)
                    .map(|id| entity_json(model, *id))
                    .collect::<Vec<_>>(),
            })
        })
        .collect();
    Ok(json!({
        "modularity": communities.modularity,
        "count": communities.groups.len(),
        "groups": groups,
    }))
}

fn run_explain(model: &Model, args: &Map<String, Json>) -> Res<Json> {
    let entity = resolve_key(model, required_string(args, "entity")?)?;
    let options = NeighborhoodOptions {
        kinds: kinds_arg(args)?,
        provenance: provenance_arg(args)?,
        limit: Some(limit_arg(args, 20)?),
    };
    let explanation = analyze(&Neighborhood { entity, options }, model)?;
    let neighbors: Vec<Json> = explanation
        .neighbors
        .iter()
        .map(|neighbor| {
            json!({
                "entity": entity_json(model, neighbor.entity),
                "side": match neighbor.side {
                    Side::Incoming => "incoming",
                    Side::Outgoing => "outgoing",
                },
                "kind": neighbor.kind.as_str(),
                "provenance": provenance_json(neighbor.provenance),
                "weight": neighbor.weight,
                "sites": neighbor.sites
                    .iter()
                    .map(|site| json!({
                        "file": site.file,
                        "line": site.line,
                        "flags": site.flags,
                    }))
                    .collect::<Vec<_>>(),
            })
        })
        .collect();
    Ok(json!({
        "entity": entity_json(model, explanation.entity),
        "inDegree": explanation.in_degree,
        "outDegree": explanation.out_degree,
        "neighbors": neighbors,
    }))
}

fn run_path(model: &Model, args: &Map<String, Json>) -> Res<Json> {
    let from = resolve_key(model, required_string(args, "from")?)?;
    let to = resolve_key(model, required_string(args, "to")?)?;
    let mut options = PathOptions::default();
    if let Some(kinds) = kinds_arg(args)? {
        options.kinds = Some(kinds);
    }
    options.provenance = provenance_arg(args)?;
    options.max_depth = depth_arg(args)?;
    options.direction = direction_arg(args)?;
    let found = analyze(&PathQuery { from, to, options }, model)?;
    let mut out = json!({
        "from": key_json(model, from),
        "to": key_json(model, to),
        "found": found.is_some(),
        "nodes": [],
        "hops": [],
    });
    if let Some(path) = found {
        out["nodes"] = Json::Array(
            path.nodes
                .iter()
                .map(|id| entity_json(model, *id))
                .collect(),
        );
        out["hops"] = Json::Array(
            path.hops
                .iter()
                .map(|hop| {
                    json!({
                        "from": key_json(model, hop.from),
                        "to": key_json(model, hop.to),
                        "kind": hop.kind.as_str(),
                        "provenance": provenance_json(hop.provenance),
                        "file": hop.file,
                        "line": hop.line,
                    })
                })
                .collect(),
        );
    }
    Ok(out)
}

fn run_impact(model: &Model, args: &Map<String, Json>) -> Res<Json> {
    let keys = strings_arg(args, "seeds")?.ok_or_else(|| Error::new("missing argument `seeds`"))?;
    if keys.is_empty() {
        return Err(Error::new("`seeds` must not be empty"));
    }
    let seeds: Vec<EntityId> = keys
        .iter()
        .map(|key| resolve_key(model, key))
        .collect::<Res<Vec<_>>>()?;
    let mut options = PropagateOptions::default();
    if let Some(kinds) = kinds_arg(args)? {
        options.kinds = kinds;
    }
    options.direction = direction_arg(args)?;
    options.max_depth = depth_arg(args)?;
    let impact = analyze(&Propagation { seeds, options }, model)?;
    let mut reached: Vec<(EntityId, usize)> = impact.reached().collect();
    reached.sort_by_key(|(id, distance)| (*distance, *id));
    let count = reached.len();
    let rows: Vec<Json> = reached
        .iter()
        .take(limit_arg(args, 50)?)
        .map(|(id, distance)| {
            json!({
                "entity": entity_json(model, *id),
                "distance": distance,
            })
        })
        .collect();
    Ok(json!({
        "count": count,
        "reached": rows,
    }))
}

fn run_interface_calls(model: &Model, _args: &Map<String, Json>) -> Res<Json> {
    let derived = analyze(&InterfaceCalls, model)?;
    let relations: Vec<Json> = derived
        .iter()
        .map(|relation| {
            json!({
                "kind": relation.kind.as_str(),
                "from": entity_json(model, relation.from),
                "to": entity_json(model, relation.to),
                "sites": relation.sites.iter().map(range_json).collect::<Vec<_>>(),
            })
        })
        .collect();
    Ok(json!({
        "count": derived.len(),
        "relations": relations,
    }))
}

// ---- discovery fields -------------------------------------------------

#[derive(Clone, Copy)]
struct DefAt(usize);

#[derive(Clone, Copy)]
struct ArgAt(usize, usize);

/// `Query.analyses`: the registered analyses.
pub(crate) fn definitions_field() -> Field {
    Field::new(
        "analyses",
        TypeRef::named_nn_list_nn("AnalysisDefinition"),
        |_| {
            FieldFuture::new(async move {
                Ok(Some(FieldValue::list(
                    DEFINITIONS
                        .iter()
                        .enumerate()
                        .map(|(i, _)| FieldValue::owned_any(DefAt(i))),
                )))
            })
        },
    )
    .description("The registered analyses: name, description, result and accepted JSON arguments.")
}

/// `Query.runAnalysis(name, args)`: runs one registered analysis.
pub(crate) fn run_field() -> Field {
    Field::new("runAnalysis", TypeRef::named_nn("JSON"), |ctx| {
        let r = (|| -> Out<'_> {
            let sh = shared(&ctx)?;
            let name = ctx.args.try_get("name")?.string()?.to_string();
            let args = match ctx.args.get("args") {
                Some(v) if !v.is_null() => Some(v.deserialize::<Json>()?),
                _ => None,
            };
            let result = run(&name, &sh.model, args)?;
            val(Value::from_json(result).map_err(|e| Error::new(e.to_string()))?)
        })();
        FieldFuture::new(async move { r })
    })
    .description(
        "Run a registered analysis by name; `args` is its JSON argument object. \
         `Query.analyses` lists the names and their arguments.",
    )
    .argument(InputValue::new("name", TypeRef::named_nn(TypeRef::STRING)))
    .argument(
        InputValue::new("args", TypeRef::named("JSON"))
            .description("Arguments, as described by the analysis's `arguments`."),
    )
}

fn definitions_object() -> Object {
    Object::new("AnalysisDefinition")
        .description("A registered analysis: what it computes and the JSON arguments it accepts.")
        .field(Field::new(
            "name",
            TypeRef::named_nn(TypeRef::STRING),
            |ctx| {
                let r = (|| -> Out<'_> {
                    let DefAt(i) = *ctx.parent_value.try_downcast_ref::<DefAt>()?;
                    val(DEFINITIONS[i].name)
                })();
                FieldFuture::new(async move { r })
            },
        ))
        .field(Field::new(
            "description",
            TypeRef::named_nn(TypeRef::STRING),
            |ctx| {
                let r = (|| -> Out<'_> {
                    let DefAt(i) = *ctx.parent_value.try_downcast_ref::<DefAt>()?;
                    val(DEFINITIONS[i].description)
                })();
                FieldFuture::new(async move { r })
            },
        ))
        .field(Field::new(
            "result",
            TypeRef::named_nn(TypeRef::STRING),
            |ctx| {
                let r = (|| -> Out<'_> {
                    let DefAt(i) = *ctx.parent_value.try_downcast_ref::<DefAt>()?;
                    val(DEFINITIONS[i].result)
                })();
                FieldFuture::new(async move { r })
            },
        ))
        .field(
            Field::new(
                "arguments",
                TypeRef::named_nn_list_nn("AnalysisArgument"),
                |ctx| {
                    let r = (|| -> Out<'_> {
                        let DefAt(i) = *ctx.parent_value.try_downcast_ref::<DefAt>()?;
                        Ok(Some(FieldValue::list(
                            DEFINITIONS[i]
                                .arguments
                                .iter()
                                .enumerate()
                                .map(|(j, _)| FieldValue::owned_any(ArgAt(i, j))),
                        )))
                    })();
                    FieldFuture::new(async move { r })
                },
            )
            .description("Accepted JSON arguments."),
        )
}

fn argument_object() -> Object {
    Object::new("AnalysisArgument")
        .description("One JSON argument accepted by a registered analysis.")
        .field(Field::new(
            "name",
            TypeRef::named_nn(TypeRef::STRING),
            |ctx| {
                let r = (|| -> Out<'_> {
                    let ArgAt(i, j) = *ctx.parent_value.try_downcast_ref::<ArgAt>()?;
                    val(DEFINITIONS[i].arguments[j].name)
                })();
                FieldFuture::new(async move { r })
            },
        ))
        .field(Field::new(
            "description",
            TypeRef::named_nn(TypeRef::STRING),
            |ctx| {
                let r = (|| -> Out<'_> {
                    let ArgAt(i, j) = *ctx.parent_value.try_downcast_ref::<ArgAt>()?;
                    val(DEFINITIONS[i].arguments[j].description)
                })();
                FieldFuture::new(async move { r })
            },
        ))
        .field(Field::new(
            "required",
            TypeRef::named_nn(TypeRef::BOOLEAN),
            |ctx| {
                let r = (|| -> Out<'_> {
                    let ArgAt(i, j) = *ctx.parent_value.try_downcast_ref::<ArgAt>()?;
                    val(DEFINITIONS[i].arguments[j].required)
                })();
                FieldFuture::new(async move { r })
            },
        ))
}
