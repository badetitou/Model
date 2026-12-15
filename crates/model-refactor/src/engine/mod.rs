//! The detection engine (design §6.2): container-first fixpoint, candidate
//! blocking and scoring by the operators, greedy coverage, dependency order,
//! validation on an overlay and replay.

pub mod apply;
mod coverage;
mod order;
mod overlay;
mod rematch;
mod replay;
pub mod report;

use std::collections::{BTreeMap, BTreeSet};

use model_core::{Model, Provenance};
use model_diff::{Coverage, Diff, Facts};

pub use overlay::Overlay;
pub use report::{NotLookedFor, Report, Residual, Spans, Step, StepRole};

use coverage::{Claims, Scored};
use replay::ReplayEnv;

use crate::ops::{
    Binding, Candidate, Check, Confidence, DetectCx, Edit, Evidence, Explained, MatchState,
    Operator, OperatorId, Phase, Plugin, RoleClass, Side, SideIndex, Tri, builtin, catalogue,
};
use crate::profile::Profiles;

/// Rounds of the container fixpoint (and of each later phase), a safety bound.
const MAX_ROUNDS: usize = 16;
/// Default work allowed to pruning by replay and per-step preconditions:
/// each costs one overlay per step, itself proportional to the initial delta,
/// so the work is `steps * (delta items + steps)`. The same models and
/// options always give the same verdict (it never reads a clock).
const VALIDATE_BUDGET: usize = 8_000_000;
/// Alternatives reported per kept step.
const MAX_ALTERNATIVES: usize = 8;

/// Knobs of a detection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    /// Operator ids to run; `None` runs every operator.
    pub enabled: Option<BTreeSet<String>>,
    /// Candidates below this confidence are dropped.
    pub min_confidence: Confidence,
    /// Candidates kept per operator and round; `0` means no limit.
    pub limit: usize,
    /// Work, in steps times delta items, up to which steps are pruned by
    /// replay and checked one by one on an overlay; above it the report
    /// states the limit. `0` never validates.
    pub validation_budget: usize,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            enabled: None,
            min_confidence: Confidence::Low,
            limit: 0,
            validation_budget: VALIDATE_BUDGET,
        }
    }
}

impl Options {
    /// Options from the user-facing knobs shared by the CLI, MCP, FFI and
    /// wasm: operator ids (empty = all) and `exact|likely|low` (`None` =
    /// low). The error is a message.
    pub fn from_args(ops: &[String], min_confidence: Option<&str>) -> Result<Options, String> {
        let mut enabled = BTreeSet::new();
        for id in ops {
            if !crate::ops::builtin_ids().iter().any(|o| o.as_str() == id) {
                return Err(format!("unknown operator {id:?}"));
            }
            enabled.insert(id.clone());
        }
        let min_confidence = match min_confidence {
            None | Some("low") => Confidence::Low,
            Some("likely") => Confidence::Likely,
            Some("exact") => Confidence::Exact,
            Some(other) => {
                return Err(format!(
                    "min_confidence must be exact|likely|low, not {other:?}"
                ));
            }
        };
        Ok(Options {
            enabled: (!enabled.is_empty()).then_some(enabled),
            min_confidence,
            ..Options::default()
        })
    }
}

pub struct Engine {
    profiles: Profiles,
    plugins: Vec<Box<dyn Plugin>>,
    options: Options,
}

struct Registered {
    source: String,
    plugin: Option<usize>,
    op: Box<dyn Operator>,
}

struct Accepted {
    op: usize,
    source: String,
    candidate: Candidate,
    explained: Explained,
    edits: Vec<Edit>,
    components: Vec<OperatorId>,
    behaviour: (Tri, String),
    class: Option<RoleClass>,
    alternatives: Vec<Evidence>,
    alternatives_total: usize,
}

impl Engine {
    pub fn new(profiles: Profiles) -> Engine {
        Engine {
            profiles,
            plugins: Vec::new(),
            options: Options::default(),
        }
    }

    pub fn with_plugin(mut self, plugin: Box<dyn Plugin>) -> Engine {
        self.plugins.push(plugin);
        self
    }

    /// Checks the operator ids the profiles name against the catalogue and
    /// the operators of the registered plug-ins. Profiles built with
    /// [`Profiles::from_json_strs_deferred`] may mention plug-in operators:
    /// attach the plug-ins with [`with_plugin`](Self::with_plugin), then
    /// validate (done once; [`run`](Self::run) does not repeat it).
    pub fn validate(&self) -> model_refactor_ops::Result<()> {
        let ids: Vec<&'static str> = self
            .plugins
            .iter()
            .flat_map(|p| p.operators())
            .map(|o| o.id().as_str())
            .collect();
        self.profiles.check_operators(&ids)
    }

    pub fn with_options(mut self, options: Options) -> Engine {
        self.options = options;
        self
    }

    pub fn profiles(&self) -> &Profiles {
        &self.profiles
    }

    /// Diffs two models with the profiles' key rules and detects.
    pub fn run(&self, before: &Model, after: &Model) -> Report {
        let diff = model_diff::diff(before, after, &self.profiles.to_diff_options());
        self.detect(before, after, &diff)
    }

    fn registered(&self) -> Vec<Registered> {
        let mut all: Vec<Registered> = builtin()
            .into_iter()
            .map(|op| Registered {
                source: "builtin".to_string(),
                plugin: None,
                op,
            })
            .collect();
        for (i, p) in self.plugins.iter().enumerate() {
            for op in p.operators() {
                all.push(Registered {
                    source: p.id().to_string(),
                    plugin: Some(i),
                    op,
                });
            }
        }
        all.retain(|r| {
            self.options
                .enabled
                .as_ref()
                .is_none_or(|s| s.contains(r.op.id().as_str()))
        });
        all
    }

    /// Whether the plug-in `index` applies to the language of the candidate's
    /// first bound before entity.
    fn applies(&self, plugin: Option<usize>, cx: &DetectCx<'_>, c: &Candidate) -> bool {
        let Some(i) = plugin else { return true };
        let langs = self.plugins[i].languages();
        if langs.is_empty() {
            return true;
        }
        c.binding
            .keys()
            .filter(|(s, _)| *s != Side::After)
            .find_map(|(_, k)| cx.before.entity(k))
            .and_then(|e| e.language)
            .is_some_and(|l| langs.contains(&l))
    }

    /// Whether the profile of the candidate's language lets the operator run.
    fn enabled_for(&self, cx: &DetectCx<'_>, op: OperatorId, c: &Candidate) -> bool {
        let language = c
            .binding
            .keys()
            .filter(|(s, _)| *s != Side::After)
            .find_map(|(_, k)| cx.before.entity(k))
            .or_else(|| c.binding.keys().find_map(|(_, k)| cx.after.entity(k)))
            .and_then(|e| e.language);
        self.profiles.get(language).operator_enabled(op.as_str())
    }

    fn review(&self, cx: &DetectCx<'_>, c: &mut Candidate) {
        for (i, p) in self.plugins.iter().enumerate() {
            if !self.applies(Some(i), cx, c) {
                continue;
            }
            let n = c.evidence.len();
            p.review(cx, c);
            for e in c.evidence.iter_mut().skip(n) {
                e.source = p.id().to_string();
            }
        }
        *c = c.clone().normalise();
    }

    /// Detects the refactorings that explain `after` given `before`.
    pub fn detect(&self, before: &dyn Facts, after: &dyn Facts, diff: &Diff) -> Report {
        let ops = self.registered();
        let before_index = SideIndex::build(before);
        let after_index = SideIndex::build(after);
        let mut state = MatchState::from_matching(&diff.matching);
        let mut accepted: Vec<Accepted> = Vec::new();
        let mut claims = Claims::default();
        let mut truncated = false;

        for phase in [Phase::Container, Phase::Member, Phase::Content] {
            for _ in 0..MAX_ROUNDS {
                let mut picked: Vec<Accepted> = Vec::new();
                {
                    let cx = DetectCx::new(
                        before,
                        after,
                        diff,
                        &self.profiles,
                        &state,
                        &before_index,
                        &after_index,
                    );
                    let mut scored: Vec<Scored> = Vec::new();
                    for (oi, reg) in ops
                        .iter()
                        .enumerate()
                        .filter(|(_, r)| r.op.phase() == phase)
                    {
                        let mut cs = reg.op.detect(&cx);
                        cs.sort_by(|a, b| {
                            let ka: Vec<_> = a.binding.keys().collect();
                            let kb: Vec<_> = b.binding.keys().collect();
                            ka.cmp(&kb)
                        });
                        if self.options.limit > 0 && cs.len() > self.options.limit {
                            cs.truncate(self.options.limit);
                            truncated = true;
                        }
                        for c in cs {
                            if !self.applies(reg.plugin, &cx, &c)
                                || !self.enabled_for(&cx, reg.op.id(), &c)
                            {
                                continue;
                            }
                            let mut c = c.normalise();
                            self.review(&cx, &mut c);
                            if c.confidence < self.options.min_confidence {
                                continue;
                            }
                            let explained = reg.op.explains(&cx, &c.binding);
                            if explained.is_empty() {
                                continue;
                            }
                            let components = reg.op.components(&cx, &c.binding);
                            scored.push(Scored {
                                op: oi,
                                source: reg.source.clone(),
                                tier: reg.op.tier(),
                                candidate: c,
                                explained,
                                components,
                            });
                        }
                    }
                    coverage::sort(&mut scored);
                    // Container-first: what lies under a container that this
                    // round renames or moves waits for the next round, where
                    // the rewrite and the re-match tell what is left of it
                    // (a type under a moved file is not a move of its own).
                    let outer: Vec<String> = if phase == Phase::Container {
                        let mut sim = claims.clone();
                        let mut from = Vec::new();
                        for s in &scored {
                            if sim.conflict(s).is_some() {
                                continue;
                            }
                            sim.take(s, accepted.len());
                            if s.candidate.confidence < Confidence::Likely {
                                continue;
                            }
                            for e in ops[s.op].op.edits(&cx, &s.candidate.binding) {
                                if let Edit::RekeyPrefix { from: f, to } = e
                                    && f != to
                                {
                                    from.push(f);
                                }
                            }
                        }
                        from
                    } else {
                        Vec::new()
                    };
                    for s in scored {
                        match claims.conflict(&s) {
                            Some(j) => {
                                let target = if j >= accepted.len() {
                                    picked.get_mut(j - accepted.len())
                                } else {
                                    accepted.get_mut(j)
                                };
                                if let Some(t) = target
                                    // A low step leaves its entities unmatched, so a
                                    // later round proposes it again: not an alternative.
                                    && !(t.candidate.operator == s.candidate.operator
                                        && t.candidate.binding == s.candidate.binding)
                                {
                                    t.alternatives_total += 1;
                                    if t.alternatives.len() < MAX_ALTERNATIVES {
                                        t.alternatives.push(alternative(&s));
                                    }
                                }
                            }
                            None => {
                                if let Some(src) = s.candidate.binding.first("source")
                                    && outer
                                        .iter()
                                        .any(|p| src.len() > p.len() && src.starts_with(p.as_str()))
                                {
                                    continue;
                                }
                                let index = accepted.len() + picked.len();
                                claims.take(&s, index);
                                let reg = &ops[s.op];
                                let b = &s.candidate.binding;
                                let edits = reg.op.edits(&cx, b);
                                let behaviour = reg.op.preserves_behaviour(&cx, b);
                                let class = b
                                    .keys()
                                    .find(|(side, _)| *side != Side::After)
                                    .and_then(|(_, k)| before.entity(k))
                                    .map(|e| cx.role_class(&e));
                                picked.push(Accepted {
                                    op: s.op,
                                    source: s.source,
                                    edits,
                                    behaviour,
                                    class,
                                    candidate: s.candidate,
                                    explained: s.explained,
                                    components: s.components,
                                    alternatives: Vec::new(),
                                    alternatives_total: 0,
                                });
                            }
                        }
                    }
                }
                if picked.is_empty() {
                    break;
                }
                // Steps of at least `likely` confidence re-match descendants.
                let mut prefixes = Vec::new();
                for a in picked
                    .iter()
                    .filter(|a| a.candidate.confidence >= Confidence::Likely)
                {
                    for e in &a.edits {
                        if let Edit::RekeyPrefix { from, to } = e {
                            state.rewrites.push((from.clone(), to.clone()));
                            prefixes.push(from.clone());
                        }
                    }
                    let b = &a.candidate.binding;
                    if let (Some(s), Some(t)) = (b.first("source"), b.first("target")) {
                        state.pair(s, t);
                    }
                }
                rematch::rematch(&mut state, before, after, &self.profiles, &prefixes);
                accepted.extend(picked);
            }
        }

        self.finish(
            before,
            after,
            diff,
            &ops,
            accepted,
            truncated,
            &before_index,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn finish(
        &self,
        before: &dyn Facts,
        after: &dyn Facts,
        diff: &Diff,
        ops: &[Registered],
        mut accepted: Vec<Accepted>,
        truncated: bool,
        before_index: &SideIndex,
    ) -> Report {
        let env = ReplayEnv::new(before, after, diff, &self.profiles, before_index);
        let all_edits = |skip: Option<usize>, list: &[Accepted]| -> Vec<Edit> {
            list.iter()
                .enumerate()
                .filter(|(i, _)| Some(*i) != skip)
                .flat_map(|(_, a)| a.edits.iter().cloned())
                .collect()
        };

        // Drop the steps that explain nothing.
        let mut skipped_validation = false;
        let work = accepted
            .len()
            .saturating_mul(env.total_items() + accepted.len());
        let validate = work <= self.options.validation_budget;
        if validate {
            let full = replay::residual(&env, &all_edits(None, &accepted)).items();
            let keep: Vec<bool> = (0..accepted.len())
                .map(|i| replay::residual(&env, &all_edits(Some(i), &accepted)).items() > full)
                .collect();
            let mut it = keep.into_iter();
            accepted.retain(|_| it.next().unwrap_or(true));
        } else {
            skipped_validation = true;
        }
        cover_files(before, after, diff, &self.profiles, &mut accepted);
        let residual = replay::residual(&env, &all_edits(None, &accepted));
        let total = env.total_items();
        let explained = total.saturating_sub(residual.items());

        // Order.
        let nodes: Vec<order::Node<'_>> = accepted
            .iter()
            .map(|a| order::Node {
                tier: ops[a.op].op.tier(),
                op: ops[a.op].op.id().as_str(),
                keys: a
                    .candidate
                    .binding
                    .keys()
                    .map(|(s, k)| (s, k.to_string()))
                    .collect(),
                edits: &a.edits,
            })
            .collect();
        let deps = order::dependencies(&nodes);
        let sequence = order::linearise(&nodes, &deps);
        let position: BTreeMap<usize, usize> =
            sequence.iter().enumerate().map(|(p, i)| (*i, p)).collect();
        let id_of = |i: usize| format!("s{}", position.get(&i).map_or(i, |p| p + 1));

        // Validation, in order.
        let mut steps = Vec::new();
        let mut earlier: Vec<Edit> = Vec::new();
        for &i in &sequence {
            let a = &accepted[i];
            let reg = &ops[a.op];
            let b = &a.candidate.binding;
            let pre = if !validate {
                Check::Unchecked("too many steps to check each on an overlay")
            } else {
                let ov = Overlay::new(before, &earlier, before_index);
                let translated = Binding {
                    roles: b
                        .roles
                        .iter()
                        .map(|r| crate::ops::BoundRole {
                            name: r.name,
                            side: r.side,
                            keys: r
                                .keys
                                .iter()
                                .map(|k| {
                                    if r.side == Side::After {
                                        k.clone()
                                    } else {
                                        ov.rewrite(k)
                                    }
                                })
                                .collect(),
                            shared: r.shared,
                        })
                        .collect(),
                };
                reg.op.precondition(&ov, &translated)
            };
            let post = reg.op.postcondition(after, b);
            earlier.extend(a.edits.iter().cloned());

            let mut confidence = a.candidate.confidence;
            if pre.failed() {
                confidence = confidence.min(Confidence::Low);
            }
            let mut evidence = a.candidate.evidence.clone();
            if a.alternatives_total > 0 {
                evidence.extend(a.alternatives.iter().cloned());
            }
            let (relations, _) = relation_count(diff, &a.explained);
            let mut aliases: BTreeMap<&'static str, Vec<&'static str>> = BTreeMap::new();
            for al in reg.op.aliases() {
                if al.when.is_some() && a.class.is_some() && al.when != a.class {
                    continue;
                }
                if !reg.op.alias_applies(al, before, after, b) {
                    continue;
                }
                let v = aliases.entry(al.catalogue.key()).or_default();
                if !v.contains(&al.name) {
                    v.push(al.name);
                }
            }
            let roles = b
                .roles
                .iter()
                .flat_map(|r| r.keys.iter().map(move |k| (r.name, r.side, k.clone())))
                .map(|(name, side, key)| {
                    let f = match side {
                        Side::After => after.entity(&key),
                        _ => before.entity(&key),
                    };
                    StepRole {
                        name: name.to_string(),
                        side,
                        file: f.as_ref().and_then(|f| f.file.map(String::from)),
                        range: f.as_ref().and_then(|f| f.range),
                        key,
                    }
                })
                .collect();
            steps.push(Step {
                id: id_of(i),
                op: a.components.clone(),
                operator: a.candidate.operator,
                aliases,
                tier: reg.op.tier(),
                roles,
                confidence,
                approximate: a.candidate.approximate || pre.failed(),
                score: a.candidate.score,
                evidence,
                explains_entities: a.explained.len(),
                explains_relations: relations,
                depends_on: deps[i].iter().map(|d| id_of(*d)).collect::<Vec<_>>(),
                edits: a.edits.clone(),
                preconditions: pre,
                postconditions: post,
                preserves_behaviour: a.behaviour.0,
                behaviour_reason: a.behaviour.1.clone(),
                source: a.source.clone(),
            });
        }
        for s in &mut steps {
            s.depends_on
                .sort_by_key(|d| d[1..].parse::<usize>().unwrap_or(0));
        }

        // Folding hides lines from a reviewer: it needs bodies known to be
        // token-identical, so without fingerprints nothing is folded.
        let fingerprints = has_fingerprints(before, after, diff);
        let spans = if fingerprints {
            spans_of(before, after, &steps, &accepted, &sequence)
        } else {
            BTreeMap::new()
        };
        let mut limits = vec![
            "tier 3 (intra-body) refactorings are never reported".to_string(),
            "preserves_behaviour is judged on model facts, never proven; unknown is the default"
                .to_string(),
        ];
        if !fingerprints && steps.iter().any(|s| s.confidence == Confidence::Exact) {
            limits.push(
                "no body fingerprints: exact steps are judged on structure alone and fold no spans"
                    .to_string(),
            );
        }
        if truncated {
            limits.push(format!(
                "candidates were cut at {} per operator and round",
                self.options.limit
            ));
        }
        if skipped_validation {
            limits.push(format!(
                "{} steps over a delta of {} items exceed the validation budget of {}: steps are not pruned by replay and preconditions are unchecked",
                steps.len(),
                env.total_items(),
                self.options.validation_budget
            ));
        }

        Report {
            before_label: diff.before.label.clone(),
            after_label: diff.after.label.clone(),
            engine_version: env!("CARGO_PKG_VERSION"),
            profiles: self
                .profiles
                .languages()
                .map(|p| (p.language.clone(), p.version))
                .collect(),
            scope: scope_of(before, after, diff),
            steps,
            residual,
            explained,
            total,
            not_looked_for: self.not_looked_for(ops, fingerprints),
            limits,
            spans,
        }
    }

    fn not_looked_for(&self, ops: &[Registered], fingerprints: bool) -> Vec<NotLookedFor> {
        let languages: Vec<String> = self
            .profiles
            .languages()
            .map(|p| p.language.clone())
            .collect();
        let running: BTreeSet<OperatorId> = ops.iter().map(|r| r.op.id()).collect();
        let entries = catalogue();
        let mut out: Vec<NotLookedFor> = entries
            .iter()
            .filter(|e| !running.contains(&e.id))
            .map(|e| NotLookedFor {
                op: e.id,
                languages: languages.clone(),
                reason: if e.implemented {
                    "disabled by options".to_string()
                } else {
                    "not implemented yet".to_string()
                },
            })
            .collect();
        // Operators that run but whose facts a language's profile lacks.
        let mut gaps: BTreeMap<(usize, &'static str), NotLookedFor> = BTreeMap::new();
        for r in ops {
            let id = r.op.id();
            let position = entries
                .iter()
                .position(|e| e.id == id)
                .unwrap_or(usize::MAX);
            for p in self.profiles.languages() {
                let Some(reason) = (!p.operator_enabled(id.as_str()))
                    .then_some("disabled by the language profile")
                    .or_else(|| r.op.not_looked_for(p))
                else {
                    continue;
                };
                let entry = gaps
                    .entry((position, reason))
                    .or_insert_with(|| NotLookedFor {
                        op: id,
                        languages: Vec::new(),
                        reason: reason.to_string(),
                    });
                if !entry.languages.contains(&p.language) {
                    entry.languages.push(p.language.clone());
                }
            }
        }
        out.extend(gaps.into_values());
        // Content operators find nothing without body fingerprints.
        if !fingerprints {
            for r in ops.iter().filter(|r| r.op.requires_fingerprints()) {
                out.push(NotLookedFor {
                    op: r.op.id(),
                    languages: languages.clone(),
                    reason: "no body fingerprints: build the models with fingerprints on"
                        .to_string(),
                });
            }
        }
        out
    }
}

/// Whether the changed entities carry body token counts: the models were
/// built with fingerprints. Fields and parameters never have them, so one
/// callable or type of the delta is enough.
fn has_fingerprints(before: &dyn Facts, after: &dyn Facts, diff: &Diff) -> bool {
    let has = |facts: &dyn Facts, key: &str| {
        facts
            .entity(key)
            .is_some_and(|e| e.props.contains_key(crate::props::TOKENS))
    };
    diff.delta.added.iter().any(|e| has(after, &e.key))
        || diff.delta.removed.iter().any(|e| has(before, &e.key))
        || diff.delta.changed.iter().any(|c| has(before, &c.before))
}

/// An added (or removed) file whose every added (removed) content is
/// explained by steps is covered by the step that explains most of it: the
/// file exists only because code moved or was extracted into it (or inlined
/// out of it), so it is no residual of its own. The step says so as
/// `added_file` / `removed_file` evidence. A file with any unexplained content
/// (or content that is not new) is left to the residual.
fn cover_files(
    before: &dyn Facts,
    after: &dyn Facts,
    diff: &Diff,
    profiles: &Profiles,
    accepted: &mut [Accepted],
) {
    for added in [true, false] {
        let (facts, list) = if added {
            (after, &diff.delta.added)
        } else {
            (before, &diff.delta.removed)
        };
        let prefix = if added { "add" } else { "rm" };
        for info in list {
            let Some(file) = facts.entity(&info.key) else {
                continue;
            };
            let class =
                crate::ops::cx::role_class(profiles, file.language, file.kind, file.kind_name);
            if class != RoleClass::File {
                continue;
            }
            let Some(path) = info.file.as_deref() else {
                continue;
            };
            // What lives in the file: new (or removed) entities, and matched
            // ones that moved to (from) it, in the tree or by file only (a
            // a type need not be a child of its file).
            let mut content: Vec<(String, String)> = Vec::new();
            for e in list.iter().filter(|e| e.key != info.key) {
                if e.file.as_deref() == Some(path) {
                    content.push((e.key.clone(), format!("{prefix}:{}", e.key)));
                }
            }
            for c in &diff.delta.changed {
                let side_key = if added { &c.after } else { &c.before };
                if facts.entity(side_key).and_then(|e| e.file) == Some(path)
                    && c.facets.contains(&model_diff::Facet::File)
                {
                    content.push((side_key.clone(), format!("chg:{}:file", c.before)));
                }
            }
            for d in crate::ops::cx::descendants(facts, &info.key) {
                if !content.iter().any(|(k, _)| *k == d) {
                    content.push((d.clone(), format!("{prefix}:{d}")));
                }
            }
            if content.is_empty() {
                continue;
            }
            if content
                .iter()
                .any(|(_, item)| !accepted.iter().any(|a| a.explained.items.contains(item)))
            {
                continue;
            }
            let counts: Vec<usize> = accepted
                .iter()
                .map(|a| {
                    content
                        .iter()
                        .filter(|(_, item)| a.explained.items.contains(item))
                        .count()
                })
                .collect();
            let Some((best, _)) = counts
                .iter()
                .enumerate()
                .max_by_key(|(i, c)| (**c, usize::MAX - i))
            else {
                continue;
            };
            let a = &mut accepted[best];
            // A file the step rekeys (its own source or target) is not
            // removed or created again: that would undo the rekey.
            let rekeyed = a.edits.iter().any(|e| match e {
                Edit::RekeyPrefix { from, to } => {
                    info.key.starts_with(if added { to } else { from }.as_str())
                }
                _ => false,
            });
            if added {
                a.explained.added(&info.key);
                if !rekeyed && let Some(entity) = crate::ops::members::new_entity(after, &info.key)
                {
                    a.edits.push(Edit::Add {
                        key: info.key.clone(),
                        entity,
                    });
                }
            } else {
                a.explained.removed(&info.key);
                if !rekeyed {
                    a.edits.push(Edit::Remove {
                        key: info.key.clone(),
                    });
                }
            }
            a.candidate.evidence.push(
                Evidence::new(if added { "added_file" } else { "removed_file" })
                    .with_items(vec![info.key.clone()]),
            );
        }
    }
}

fn alternative(s: &Scored) -> Evidence {
    Evidence::new("alternative")
        .with_detail("op", s.candidate.operator.as_str())
        .with_detail("confidence", s.candidate.confidence.as_str())
        .with_items(
            s.candidate
                .binding
                .keys()
                .map(|(_, k)| k.to_string())
                .collect(),
        )
}

/// Relations of the initial delta that touch an entity the step explains.
fn relation_count(diff: &Diff, explained: &Explained) -> (usize, usize) {
    let removed: BTreeSet<&str> = explained
        .items
        .iter()
        .filter_map(|i| i.strip_prefix("rm:"))
        .collect();
    let added: BTreeSet<&str> = explained
        .items
        .iter()
        .filter_map(|i| i.strip_prefix("add:"))
        .collect();
    let named = explained.relation_items();
    let r = named
        + diff
            .delta
            .relations_removed
            .iter()
            .filter(|r| removed.contains(r.from.as_str()) || removed.contains(r.to.as_str()))
            .count()
        + diff
            .delta
            .relations_added
            .iter()
            .filter(|r| added.contains(r.from.as_str()) || added.contains(r.to.as_str()))
            .count();
    (r, removed.len() + added.len())
}

fn scope_of(before: &dyn Facts, after: &dyn Facts, diff: &Diff) -> String {
    let cov = match (before.coverage(), after.coverage()) {
        (Coverage::Whole, Coverage::Whole) => "whole models".to_string(),
        (Coverage::Neighbourhood { hops: a }, Coverage::Neighbourhood { hops: b }) => {
            format!("neighbourhoods, {} hop(s)", a.min(b))
        }
        (Coverage::Neighbourhood { hops }, _) | (_, Coverage::Neighbourhood { hops }) => {
            format!("one neighbourhood, {hops} hop(s)")
        }
    };
    let mut provenance: Vec<Provenance> = diff
        .before
        .provenance
        .iter()
        .chain(diff.after.provenance.iter())
        .copied()
        .collect();
    provenance.sort();
    provenance.dedup();
    let rel: Vec<&str> = provenance
        .iter()
        .map(|p| match p {
            Provenance::TreeSitter => "tree-sitter relations (name-matched)",
            Provenance::Scip => "scip relations (resolved)",
            Provenance::Frontend => "frontend relations",
            Provenance::Derived => "derived relations",
        })
        .collect();
    if rel.is_empty() {
        format!("{cov}, no relations")
    } else {
        format!("{cov}, {}", rel.join(", "))
    }
}

/// Line ranges per file and side fully explained by exact steps: the ranges
/// of every entity such a step explains.
fn spans_of(
    before: &dyn Facts,
    after: &dyn Facts,
    steps: &[Step],
    accepted: &[Accepted],
    sequence: &[usize],
) -> BTreeMap<String, Spans> {
    let mut raw: BTreeMap<(String, bool), Vec<(u32, u32)>> = BTreeMap::new();
    for (step, &i) in steps.iter().zip(sequence) {
        if step.confidence != Confidence::Exact {
            continue;
        }
        for item in &accepted[i].explained.items {
            let (is_after, key) = if let Some(k) = item.strip_prefix("add:") {
                (true, k)
            } else if let Some(k) = item.strip_prefix("rm:") {
                (false, k)
            } else {
                continue;
            };
            let facts = if is_after { after } else { before };
            let Some(e) = facts.entity(key) else { continue };
            let (Some(file), Some(r)) = (e.file, e.range) else {
                continue;
            };
            let end = if r.end_col == 0 && r.end_line > r.start_line {
                r.end_line - 1
            } else {
                r.end_line
            };
            raw.entry((file.to_string(), is_after))
                .or_default()
                .push((r.start_line, end));
        }
    }
    let mut out: BTreeMap<String, Spans> = BTreeMap::new();
    for ((file, is_after), mut v) in raw {
        v.sort();
        let mut merged: Vec<(u32, u32)> = Vec::new();
        for (s, e) in v {
            match merged.last_mut() {
                Some(l) if s <= l.1 + 1 => l.1 = l.1.max(e),
                _ => merged.push((s, e)),
            }
        }
        let spans = out.entry(file).or_default();
        if is_after {
            spans.after = merged;
        } else {
            spans.before = merged;
        }
    }
    out
}
