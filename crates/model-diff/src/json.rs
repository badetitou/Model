//! The `model.diff/1` document (design §4.1).

use serde_json::{Value, json};

use crate::delta::{EntityInfo, RelationDelta};
use crate::{Diff, SideInfo};

/// Value of the `schema` field.
pub const SCHEMA: &str = "model.diff/1";

fn list(total: usize, limit: usize, items: impl Iterator<Item = Value>) -> Value {
    let items: Vec<Value> = if limit == 0 {
        items.collect()
    } else {
        items.take(limit).collect()
    };
    json!({ "shown": items.len(), "total": total, "items": items })
}

fn side(s: &SideInfo) -> Value {
    json!({
        "label": s.label,
        "languages": s.languages,
        "provenance": s.provenance,
    })
}

fn entity(e: &EntityInfo) -> Value {
    json!({ "key": e.key, "kind": e.kind, "file": e.file, "range": e.range })
}

fn relation(r: &RelationDelta) -> Value {
    json!({
        "from": r.from,
        "kind": r.kind.as_str(),
        "to": r.to,
        "provenance": r.provenance,
        "sites": r.sites.len(),
    })
}

impl Diff {
    /// The `model.diff/1` document. Lists are `{shown, total, items}` cut at
    /// `limit` (`0`: no limit), ordered by key. `matched.renamed_key` is cut
    /// the same way, its full size is `renamed_key_total`.
    pub fn to_json(&self, limit: usize) -> Value {
        let m = &self.matching;
        let d = &self.delta;
        let renamed: Vec<_> = m.pairs.iter().filter(|p| p.before != p.after).collect();
        let cut = |n: usize| if limit == 0 { n } else { n.min(limit) };
        json!({
            "schema": SCHEMA,
            "before": side(&self.before),
            "after": side(&self.after),
            "normalisation": self.normalisation,
            "matched": {
                "total": m.pairs.len(),
                "renamed_key_total": renamed.len(),
                "renamed_key": renamed.iter().take(cut(renamed.len())).map(|p| json!({
                    "before": p.before,
                    "after": p.after,
                    "basis": p.basis.as_str(),
                })).collect::<Vec<_>>(),
            },
            "aliases_broken": m.aliases_broken.iter().map(|a| json!({
                "key": a.key,
                "reason": a.reason,
                "rematched": a.rematched,
            })).collect::<Vec<_>>(),
            "entities": {
                "added": list(d.added.len(), limit, d.added.iter().map(entity)),
                "removed": list(d.removed.len(), limit, d.removed.iter().map(entity)),
                "changed": list(d.changed.len(), limit, d.changed.iter().map(|c| json!({
                    "before": c.before,
                    "after": c.after,
                    "facets": c.facets.iter().map(|f| f.as_str()).collect::<Vec<_>>(),
                }))),
                "shifted": { "total": d.shifted.len() },
            },
            "relations": {
                "added": list(d.relations_added.len(), limit, d.relations_added.iter().map(relation)),
                "removed": list(d.relations_removed.len(), limit, d.relations_removed.iter().map(relation)),
            },
        })
    }
}
