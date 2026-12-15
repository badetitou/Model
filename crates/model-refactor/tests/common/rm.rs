#![allow(dead_code)]
//! Differential harness against RefactoringMiner (design §7.2). Test-only: it
//! reads RM's JSON (`commits[].refactorings[]`), maps RM type names to
//! operator ids through the catalogue's `refactoringminer` aliases, pairs each
//! RM refactoring with a `model.refactor/1` step by operator and overlapping
//! file/line locations on both sides, and tallies precision and recall per
//! operator and per confidence level.
//!
//! Shared by `tests/rm_harness.rs` and `examples/rm_compare.rs` (which
//! includes this file with `#[path]`): nothing here is part of the library.

use std::collections::{BTreeMap, BTreeSet};

use model_refactor::ops::{Catalogue, Confidence, OperatorId, Side, catalogue};
use model_refactor::{Report, Step};
use serde::Deserialize;
use serde_json::{Value, json};

// ---- RefactoringMiner's JSON ----

/// One code location of an RM refactoring (1-based inclusive lines).
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Location {
    pub file_path: String,
    pub start_line: u32,
    pub end_line: u32,
    #[serde(default)]
    pub code_element_type: String,
    #[serde(default)]
    pub code_element: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RmRefactoring {
    pub commit: String,
    pub kind: String,
    pub description: String,
    pub left: Vec<Location>,
    pub right: Vec<Location>,
}

#[derive(Deserialize)]
struct RawFile {
    commits: Vec<RawCommit>,
}

#[derive(Deserialize)]
struct RawCommit {
    #[serde(default)]
    sha1: String,
    #[serde(default)]
    refactorings: Vec<RawRefactoring>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawRefactoring {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    left_side_locations: Vec<Location>,
    #[serde(default)]
    right_side_locations: Vec<Location>,
}

/// Every refactoring of an RM output, in file order, with its commit id.
/// A commit without refactorings is not listed here: see [`commits`].
pub fn parse(json: &str) -> Result<Vec<RmRefactoring>, String> {
    let file: RawFile = serde_json::from_str(json).map_err(|e| format!("RM json: {e}"))?;
    Ok(file
        .commits
        .into_iter()
        .flat_map(|c| {
            let sha = c.sha1;
            c.refactorings.into_iter().map(move |r| RmRefactoring {
                commit: sha.clone(),
                kind: r.kind,
                description: r.description,
                left: r.left_side_locations,
                right: r.right_side_locations,
            })
        })
        .collect())
}

/// The commit ids of an RM output, with or without refactorings.
pub fn commits(json: &str) -> Result<Vec<String>, String> {
    let file: RawFile = serde_json::from_str(json).map_err(|e| format!("RM json: {e}"))?;
    Ok(file.commits.into_iter().map(|c| c.sha1).collect())
}

// ---- RM type -> operator ids ----

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mapping {
    /// Our operators that detect it (a name can be an alias of several).
    Looked(Vec<OperatorId>),
    /// Reported as "not looked for": no alias, or only operators that are
    /// not implemented.
    NotLookedFor(String),
}

fn norm(name: &str) -> String {
    name.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// RM type name (normalised) -> (operator, implemented), from the catalogue.
pub fn alias_table() -> BTreeMap<String, Vec<(OperatorId, bool)>> {
    let mut t: BTreeMap<String, Vec<(OperatorId, bool)>> = BTreeMap::new();
    for e in catalogue() {
        for a in e.aliases {
            if a.catalogue == Catalogue::RefactoringMiner {
                let v = t.entry(norm(a.name)).or_default();
                if !v.iter().any(|(id, _)| *id == e.id) {
                    v.push((e.id, e.implemented));
                }
            }
        }
    }
    t
}

pub fn map_type(table: &BTreeMap<String, Vec<(OperatorId, bool)>>, kind: &str) -> Mapping {
    match table.get(&norm(kind)) {
        None => Mapping::NotLookedFor("no refactoringminer alias in the catalogue".into()),
        Some(ops) => {
            let ids: Vec<OperatorId> = ops.iter().filter(|(_, i)| *i).map(|(id, _)| *id).collect();
            if ids.is_empty() {
                Mapping::NotLookedFor("operator not implemented".into())
            } else {
                Mapping::Looked(ids)
            }
        }
    }
}

// ---- matching ----

fn path(p: &str) -> &str {
    p.trim_start_matches("./")
}

/// 1-based inclusive line span of a model range (0-based, end exclusive).
fn span(r: &model_core::Range) -> (u32, u32) {
    let end = if r.end_col == 0 && r.end_line > r.start_line {
        r.end_line
    } else {
        r.end_line + 1
    };
    (r.start_line + 1, end)
}

/// Whether a step role sits on `loc`: same file and, when the role has a
/// range, overlapping lines (a file-level role matches on the file alone).
fn role_hits(s: &Step, sides: &[Side], loc: &Location) -> bool {
    s.roles.iter().any(|r| {
        sides.contains(&r.side)
            && r.file.as_deref().map(path) == Some(path(&loc.file_path))
            && r.range.as_ref().is_none_or(|rg| {
                let (a, b) = span(rg);
                a <= loc.end_line && loc.start_line <= b
            })
    })
}

/// A step answers an RM refactoring when its operator is one of `ops` and
/// every non-empty side of the RM refactoring has a location a role overlaps.
pub fn step_matches(step: &Step, ops: &[OperatorId], rm: &RmRefactoring) -> bool {
    if !(ops.contains(&step.operator) || step.op.iter().any(|o| ops.contains(o))) {
        return false;
    }
    let side = |locs: &[Location], sides: &[Side]| {
        locs.is_empty() || locs.iter().any(|l| role_hits(step, sides, l))
    };
    (!rm.left.is_empty() || !rm.right.is_empty())
        && side(&rm.left, &[Side::Before, Side::Both])
        && side(&rm.right, &[Side::After, Side::Both])
}

// ---- comparison ----

const LEVELS: [Confidence; 3] = [Confidence::Exact, Confidence::Likely, Confidence::Low];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Counts {
    /// Our steps whose operator RM can name.
    pub steps: usize,
    pub true_positive: usize,
    pub false_positive: usize,
    /// RM refactorings we look for.
    pub expected: usize,
    pub recalled: usize,
}

impl Counts {
    pub fn precision(&self) -> Option<f64> {
        (self.steps > 0).then(|| self.true_positive as f64 / self.steps as f64)
    }
    pub fn recall(&self) -> Option<f64> {
        (self.expected > 0).then(|| self.recalled as f64 / self.expected as f64)
    }
}

/// Accumulated over commits.
#[derive(Debug, Clone, Default)]
pub struct Comparison {
    pub commits: usize,
    pub skipped_commits: Vec<String>,
    /// operator -> counts (steps by their own confidence; recall any level).
    pub per_operator: BTreeMap<String, Counts>,
    /// confidence -> counts: precision of the steps at that level; recall of
    /// the RM refactorings found at that level or above.
    pub per_confidence: BTreeMap<&'static str, Counts>,
    /// operator x confidence: steps and true positives at exactly that level.
    pub per_operator_confidence: BTreeMap<(String, &'static str), Counts>,
    pub false_positives: Vec<Value>,
    pub false_negatives: Vec<Value>,
    /// RM type -> (count, reason): not looked for.
    pub not_looked_for: BTreeMap<String, (usize, String)>,
    /// Steps of operators with no RM alias: no verdict possible.
    pub unjudged_steps: BTreeMap<String, usize>,
    /// The `exact` ones among them (move-file, change-supertype, ...): no
    /// verdict, but exact is where a wrong step hurts, so they are listed.
    pub unjudged_exact: BTreeMap<String, usize>,
}

impl Comparison {
    /// `exact` steps RM does not confirm: the target is zero.
    pub fn exact_wrong(&self) -> usize {
        self.per_confidence
            .get("exact")
            .map_or(0, |c| c.false_positive)
    }

    /// Compares one commit's RM refactorings with the report of its model pair.
    pub fn add(&mut self, commit: &str, rm: &[RmRefactoring], report: &Report) {
        self.commits += 1;
        let table = alias_table();
        let judged: BTreeSet<OperatorId> = table
            .values()
            .flatten()
            .filter(|(_, i)| *i)
            .map(|(id, _)| *id)
            .collect();
        let mine: Vec<&RmRefactoring> = rm.iter().filter(|r| r.commit == commit).collect();

        // RM side: recall.
        let mut confirmed: BTreeSet<&str> = BTreeSet::new();
        for r in &mine {
            let ops = match map_type(&table, &r.kind) {
                Mapping::Looked(ops) => ops,
                Mapping::NotLookedFor(why) => {
                    let e = self.not_looked_for.entry(r.kind.clone()).or_default();
                    e.0 += 1;
                    e.1 = why;
                    continue;
                }
            };
            let hits: Vec<&Step> = report
                .steps
                .iter()
                .filter(|s| step_matches(s, &ops, r))
                .collect();
            let best = hits.iter().map(|s| s.confidence).max();
            let op = hits
                .first()
                .map_or(ops[0], |s| {
                    ops.iter()
                        .copied()
                        .find(|o| s.operator == *o || s.op.contains(o))
                        .unwrap_or(ops[0])
                })
                .as_str()
                .to_string();
            self.per_operator.entry(op.clone()).or_default().expected += 1;
            for l in LEVELS {
                let c = self.per_confidence.entry(l.as_str()).or_default();
                c.expected += 1;
                if best.is_some_and(|b| b >= l) {
                    c.recalled += 1;
                }
            }
            for s in &hits {
                confirmed.insert(&s.id);
            }
            if best.is_some() {
                self.per_operator.entry(op).or_default().recalled += 1;
            } else {
                self.false_negatives.push(json!({
                    "commit": commit,
                    "type": r.kind,
                    "operators": ops.iter().map(|o| o.as_str()).collect::<Vec<_>>(),
                    "description": r.description,
                    "left": r.left.iter().map(loc_json).collect::<Vec<_>>(),
                    "right": r.right.iter().map(loc_json).collect::<Vec<_>>(),
                }));
            }
        }

        // Our side: precision.
        for s in &report.steps {
            let op = s.operator.as_str().to_string();
            if !(judged.contains(&s.operator) || s.op.iter().any(|o| judged.contains(o))) {
                if s.confidence == model_refactor::ops::Confidence::Exact {
                    *self.unjudged_exact.entry(op.clone()).or_default() += 1;
                }
                *self.unjudged_steps.entry(op).or_default() += 1;
                continue;
            }
            let ok = confirmed.contains(s.id.as_str());
            let level = s.confidence.as_str();
            for c in [
                self.per_operator.entry(op.clone()).or_default(),
                self.per_confidence.entry(level).or_default(),
                self.per_operator_confidence
                    .entry((op.clone(), level))
                    .or_default(),
            ] {
                c.steps += 1;
                if ok {
                    c.true_positive += 1;
                } else {
                    c.false_positive += 1;
                }
            }
            if !ok {
                self.false_positives.push(json!({
                    "commit": commit,
                    "step": s.id,
                    "operator": op,
                    "confidence": level,
                    "roles": s.roles.iter().map(|r| json!({
                        "name": r.name,
                        "side": format!("{:?}", r.side).to_lowercase(),
                        "key": r.key,
                        "file": r.file,
                        "range": r.range.as_ref().map(|g| [g.start_line, g.start_col, g.end_line, g.end_col]),
                    })).collect::<Vec<_>>(),
                }));
            }
        }
    }

    pub fn to_json(&self) -> Value {
        let counts = |c: &Counts| {
            json!({
                "steps": c.steps, "true_positive": c.true_positive,
                "false_positive": c.false_positive,
                "precision": c.precision(),
                "expected": c.expected, "recalled": c.recalled, "recall": c.recall(),
            })
        };
        json!({
            "schema": "model.refactor.rm-compare/1",
            "commits": self.commits,
            "skipped_commits": self.skipped_commits,
            "exact_wrong": self.exact_wrong(),
            "per_operator": self.per_operator.iter().map(|(k, c)| (k.clone(), counts(c))).collect::<BTreeMap<_, _>>(),
            "per_confidence": self.per_confidence.iter().map(|(k, c)| (k.to_string(), counts(c))).collect::<BTreeMap<_, _>>(),
            "per_operator_confidence": self.per_operator_confidence.iter()
                .map(|((o, l), c)| (format!("{o}/{l}"), counts(c))).collect::<BTreeMap<_, _>>(),
            "not_looked_for": self.not_looked_for.iter()
                .map(|(k, (n, why))| (k.clone(), json!({ "count": n, "reason": why }))).collect::<BTreeMap<_, _>>(),
            "unjudged_steps": self.unjudged_steps,
            "unjudged_exact_steps": self.unjudged_exact,
            "false_positives": self.false_positives,
            "false_negatives": self.false_negatives,
        })
    }

    pub fn to_markdown(&self) -> String {
        let pct = |v: Option<f64>| v.map_or("-".to_string(), |v| format!("{:.1} %", v * 100.0));
        let mut out = format!(
            "{} commits compared, {} skipped (no model pair). Exact wrong: {}.\n\n",
            self.commits,
            self.skipped_commits.len(),
            self.exact_wrong()
        );
        if !self.unjudged_exact.is_empty() {
            out.push_str(&format!(
                "Exact steps with no RM verdict (to check by hand): {:?}.\n\n",
                self.unjudged_exact
            ));
        }
        out.push_str("| Operator | Steps | TP | FP | Precision | RM expected | Recalled | Recall |\n|---|---|---|---|---|---|---|---|\n");
        for (k, c) in &self.per_operator {
            out.push_str(&format!(
                "| {k} | {} | {} | {} | {} | {} | {} | {} |\n",
                c.steps,
                c.true_positive,
                c.false_positive,
                pct(c.precision()),
                c.expected,
                c.recalled,
                pct(c.recall())
            ));
        }
        out.push_str("\n| Confidence | Steps | TP | FP | Precision | RM expected | Recalled (at or above) | Recall |\n|---|---|---|---|---|---|---|---|\n");
        for l in LEVELS {
            let c = self
                .per_confidence
                .get(l.as_str())
                .cloned()
                .unwrap_or_default();
            out.push_str(&format!(
                "| {} | {} | {} | {} | {} | {} | {} | {} |\n",
                l.as_str(),
                c.steps,
                c.true_positive,
                c.false_positive,
                pct(c.precision()),
                c.expected,
                c.recalled,
                pct(c.recall())
            ));
        }
        out.push_str(
            "\n| Operator / confidence | Steps | TP | FP | Precision |\n|---|---|---|---|---|\n",
        );
        for ((o, l), c) in &self.per_operator_confidence {
            out.push_str(&format!(
                "| {o} / {l} | {} | {} | {} | {} |\n",
                c.steps,
                c.true_positive,
                c.false_positive,
                pct(c.precision())
            ));
        }
        if !self.not_looked_for.is_empty() {
            out.push_str(
                "\nRM types not looked for:\n\n| RM type | Count | Reason |\n|---|---|---|\n",
            );
            for (k, (n, why)) in &self.not_looked_for {
                out.push_str(&format!("| {k} | {n} | {why} |\n"));
            }
        }
        out.push_str(&format!(
            "\nFalse positives: {}. False negatives: {} (listed in the JSON).\n",
            self.false_positives.len(),
            self.false_negatives.len()
        ));
        out
    }
}

fn loc_json(l: &Location) -> Value {
    json!({ "file": l.file_path, "start_line": l.start_line, "end_line": l.end_line,
            "element_type": l.code_element_type, "element": l.code_element })
}
