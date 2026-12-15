//! The `model.refactor/1` document (design §4.2).

use serde_json::{Map, Value, json};

use crate::engine::report::{Report, ResidualChange, ResidualEntity, ResidualRelation, Step};
use crate::ops::{Check, Evidence, Side};

/// Value of the `schema` field.
pub const SCHEMA: &str = "model.refactor/1";

fn cut(n: usize, limit: usize) -> usize {
    if limit == 0 { n } else { n.min(limit) }
}

fn list(total: usize, limit: usize, items: impl Iterator<Item = Value>) -> Value {
    let items: Vec<Value> = items.take(cut(total, limit)).collect();
    json!({ "shown": items.len(), "total": total, "items": items })
}

fn range(r: &Option<model_core::Range>) -> Value {
    match r {
        Some(r) => json!([r.start_line, r.start_col, r.end_line, r.end_col]),
        None => Value::Null,
    }
}

fn check(c: &Check) -> Value {
    match c {
        Check::Held => json!("held"),
        Check::Failed(reasons) => json!({ "status": "failed", "reasons": reasons }),
        Check::Unchecked(why) => json!({ "status": "unchecked", "reason": why }),
    }
}

fn evidence(e: &Evidence, limit: usize) -> Value {
    let mut m = Map::new();
    m.insert("kind".into(), json!(e.kind));
    m.insert("source".into(), json!(e.source));
    if let Some((shown, total)) = e.counted {
        m.insert("shown".into(), json!(shown));
        m.insert("total".into(), json!(total));
    }
    if let Some(v) = e.value {
        m.insert("value".into(), json!(v));
    }
    if let Some(p) = e.provenance {
        m.insert("provenance".into(), json!(p));
    }
    if !e.items.is_empty() {
        let shown = cut(e.items.len(), limit);
        m.insert("items".into(), json!(&e.items[..shown]));
        m.insert("items_shown".into(), json!(shown));
        m.insert("items_total".into(), json!(e.items.len()));
    }
    for (k, v) in &e.detail {
        m.insert(k.clone(), json!(v));
    }
    Value::Object(m)
}

fn step(s: &Step, limit: usize) -> Value {
    let mut roles = Map::new();
    for r in &s.roles {
        let side = match r.side {
            Side::Before => "before",
            Side::After => "after",
            Side::Both => "both",
        };
        let v = json!({ "side": side, "key": r.key, "file": r.file, "range": range(&r.range) });
        match roles.get_mut(&r.name) {
            Some(Value::Array(a)) => a.push(v),
            Some(old) => {
                let first = old.take();
                *old = json!([first, v]);
            }
            None => {
                roles.insert(r.name.clone(), v);
            }
        }
    }
    let aliases: Map<String, Value> = s
        .aliases
        .iter()
        .map(|(k, v)| ((*k).to_string(), json!(v)))
        .collect();
    json!({
        "id": s.id,
        "op": s.op.iter().map(|o| o.as_str()).collect::<Vec<_>>(),
        "aliases": aliases,
        "tier": s.tier as u8,
        "roles": roles,
        "confidence": s.confidence.as_str(),
        "approximate": s.approximate,
        "score": s.score,
        "evidence": s.evidence.iter().map(|e| evidence(e, limit)).collect::<Vec<_>>(),
        "explains": { "entities": s.explains_entities, "relations": s.explains_relations },
        "depends_on": s.depends_on,
        "edits": s.edits,
        "preconditions": check(&s.preconditions),
        "postconditions": check(&s.postconditions),
        "preserves_behaviour": s.preserves_behaviour.as_str(),
        "behaviour_reason": s.behaviour_reason,
        "source": s.source,
    })
}

fn entity(e: &ResidualEntity) -> Value {
    json!({ "key": e.key, "kind": e.kind, "file": e.file, "range": range(&e.range) })
}

fn changed(c: &ResidualChange) -> Value {
    json!({ "before": c.before, "after": c.after, "facets": c.facets })
}

fn relation(r: &ResidualRelation) -> Value {
    json!({ "from": r.from, "kind": r.kind, "to": r.to })
}

impl Report {
    /// The `model.refactor/1` document. Every list that can be cut is
    /// `{shown, total, items}`; `limit == 0` shows everything. Ordering is
    /// deterministic: identical inputs give byte-identical JSON.
    pub fn to_json(&self, limit: usize) -> Value {
        let res = &self.residual;
        let spans: Map<String, Value> = self
            .spans
            .iter()
            .map(|(file, s)| {
                let mut m = Map::new();
                if !s.before.is_empty() {
                    m.insert(
                        "before".into(),
                        json!(s.before.iter().map(|(a, b)| [a, b]).collect::<Vec<_>>()),
                    );
                }
                if !s.after.is_empty() {
                    m.insert(
                        "after".into(),
                        json!(s.after.iter().map(|(a, b)| [a, b]).collect::<Vec<_>>()),
                    );
                }
                (file.clone(), Value::Object(m))
            })
            .collect();
        json!({
            "schema": SCHEMA,
            "before": { "label": self.before_label },
            "after": { "label": self.after_label },
            "engine": { "version": self.engine_version, "profiles": self.profiles },
            "scope": self.scope,
            "steps": list(self.steps.len(), limit, self.steps.iter().map(|s| step(s, limit))),
            "residual": {
                "entities_added": list(res.entities_added.len(), limit, res.entities_added.iter().map(entity)),
                "entities_removed": list(res.entities_removed.len(), limit, res.entities_removed.iter().map(entity)),
                "entities_changed": list(res.entities_changed.len(), limit, res.entities_changed.iter().map(changed)),
                "relations_added": list(res.relations_added.len(), limit, res.relations_added.iter().map(relation)),
                "relations_removed": list(res.relations_removed.len(), limit, res.relations_removed.iter().map(relation)),
            },
            "coverage": { "explained": self.explained, "total": self.total },
            "not_looked_for": self.not_looked_for.iter().map(|n| json!({
                "op": n.op.as_str(),
                "languages": n.languages,
                "reason": n.reason,
            })).collect::<Vec<_>>(),
            "limits": self.limits,
            "spans": spans,
        })
    }
}
