//! Real application (design §6.4): replay the edits of selected steps on the
//! `before` model and return the rewritten model, so a client can see the
//! impact of a refactoring (`model-analysis` impact, queries...).
//!
//! Edits use the same keys as replay: `before` keys for what exists in the
//! model, `after` keys for what is produced. Container prefix rewrites become
//! key rewrites through [`ModelBuilder::from_model_rewritten`]; renames,
//! property and file changes are patched on the copy.
//!
//! Created entities (`Edit::Add`) carry the `after` kind, language, file, range
//! and props of the step. Bodies are not rewritten: facts derived from them
//! on existing entities (fingerprints, complexity of the extracting caller)
//! keep their `before` values, so a diff against `after` may still report a
//! changed `props` facet there.
//!
//! Not applied: `RetargetRelations` (no operator emits it; reported as an
//! error) and `SetFileOf` to no file (ignored).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use model_core::{
    Descriptor, EntityKind, EntityRef, KindId, LanguageId, Model, ModelBuilder, Provenance, Range,
    RelationKind, RelationRef, Rewrite, SymbolKey,
};

use super::report::Step;
use crate::ops::{Edit, rewrite_with};
use model_refactor_ops::{Error, Result};

/// The model after the edits of `steps`, in the order given.
pub fn apply(model: &Model, steps: &[Step]) -> Result<Model> {
    let edits: Vec<Edit> = steps.iter().flat_map(|s| s.edits.iter().cloned()).collect();
    apply_edits(model, &edits)
}

/// The model after `edits`.
pub fn apply_edits(model: &Model, edits: &[Edit]) -> Result<Model> {
    let mut rewrites: Vec<(String, String)> = Vec::new();
    let mut removed: BTreeSet<&str> = BTreeSet::new();
    let mut reparent: BTreeMap<&str, Option<&str>> = BTreeMap::new();
    let mut added: BTreeSet<&str> = BTreeSet::new();
    let mut dropped_rel: BTreeSet<(&str, &str, &str)> = BTreeSet::new();
    for e in edits {
        match e {
            Edit::RekeyPrefix { from, to } => rewrites.push((from.clone(), to.clone())),
            Edit::Remove { key } => {
                removed.insert(key);
            }
            Edit::Reparent { key, new_parent } => {
                reparent.insert(key, new_parent.as_deref());
            }
            Edit::Add { key, .. } => {
                added.insert(key);
            }
            Edit::RemoveRelation { from, kind, to } => {
                dropped_rel.insert((from, kind.as_str(), to));
            }
            Edit::RetargetRelations { from, to } => {
                return Err(Error::Apply(format!(
                    "retargeting relations ({from} -> {to}) is not supported"
                )));
            }
            _ => {}
        }
    }
    let final_key = |k: &str| rewrite_with(&rewrites, k);

    // A removed entity leaves its children to the entity that now holds its
    // (rewritten) key, an addition or a rekeyed sibling; without one they go
    // with it, unless reparented.
    let final_keys: HashSet<String> = model
        .entities()
        .filter(|e| !removed.contains(e.key()))
        .map(|e| final_key(e.key()))
        .chain(added.iter().map(|k| (*k).to_string()))
        .collect();
    let mut dropped: HashMap<&str, bool> = HashMap::new();
    let mut redirect: BTreeMap<&str, String> = BTreeMap::new();
    for e in model.entities() {
        let mut gone = false;
        let mut cur = e;
        loop {
            if removed.contains(cur.key()) {
                gone = true;
                break;
            }
            match cur.parent() {
                Some(p) if !reparent.contains_key(cur.key()) => {
                    if removed.contains(p.key()) {
                        let t = final_key(p.key());
                        if final_keys.contains(&t) {
                            redirect.insert(cur.key(), t);
                            break;
                        }
                        gone = true;
                        break;
                    }
                    cur = p;
                }
                _ => break,
            }
        }
        dropped.insert(e.key(), gone);
    }

    // Parents that do not exist yet (added entities, or containers the move
    // creates) are fixed after the copy.
    let mut effective: BTreeMap<&str, Option<String>> = BTreeMap::new();
    for (&k, &p) in &reparent {
        effective.insert(k, p.map(String::from));
    }
    for (&k, t) in &redirect {
        effective.entry(k).or_insert_with(|| Some(t.clone()));
    }
    let mut deferred: Vec<(String, String, &str)> = Vec::new();
    let mut immediate: HashMap<&str, Option<String>> = HashMap::new();
    for (&k, p) in &effective {
        match p {
            Some(p) if !final_keys.contains(p.as_str()) || added.contains(p.as_str()) => {
                deferred.push((final_key(k), p.clone(), k));
                immediate.insert(k, None);
            }
            other => {
                immediate.insert(k, other.clone());
            }
        }
    }

    let drop = |e: EntityRef<'_>| dropped.get(e.key()).copied().unwrap_or(false);
    let key = |e: EntityRef<'_>| {
        let k = final_key(e.key());
        (k != e.key()).then_some(k)
    };
    let parent = |e: EntityRef<'_>| immediate.get(e.key()).cloned();
    let drop_relation = |r: RelationRef<'_>| {
        dropped_rel.contains(&(r.from().key(), r.kind().as_str(), r.to().key()))
    };
    let rw = Rewrite::new(&drop, &key, &parent).with_drop_relation(&drop_relation);
    let mut b =
        ModelBuilder::from_model_rewritten(model, &rw).map_err(|e| Error::Apply(e.to_string()))?;

    // Additions.
    for e in edits {
        let Edit::Add { key, entity } = e else {
            continue;
        };
        if b.get(key).is_some() {
            return Err(Error::Apply(format!("added entity {key:?} already exists")));
        }
        let kind = match b.metamodel().find(&entity.kind_name) {
            Some(k) => k,
            None if entity.kind_name.is_empty() => KindId::of(entity.kind),
            None => b.define_kind(&entity.kind_name, entity.kind, Default::default(), None),
        };
        let id = b.entity_of_kind(key, kind, &entity.name);
        // An entity that replaces a removed one under the same key keeps its
        // facts that the edit does not state.
        let old = removed
            .iter()
            .filter_map(|r| model.by_key(r))
            .find(|r| final_key(r.key()) == *key);
        if let Some(o) = old {
            if let Some(l) = o.language() {
                b.set_language(id, l);
            }
            b.set_external(id, o.external());
            if !o.props().is_empty() {
                *b.props_mut(id) = o.props().clone();
            }
        }
        // The step's own facts win over the replaced entity's.
        if let Some(l) = &entity.language {
            b.set_language(id, &LanguageId::new(l));
        }
        if entity.external {
            b.set_external(id, true);
        }
        if !entity.props.is_empty() {
            b.props_mut(id).extend(entity.props.clone());
        }
        if let Some(f) = entity.file.as_deref().or(old.and_then(|o| o.file())) {
            let (r, n) = match entity.range {
                Some(r) => (r, entity.name_range),
                None => old.map_or((Range::default(), None), |o| {
                    (o.range().unwrap_or_default(), o.name_range())
                }),
            };
            b.set_source(id, f, r, n);
        }
    }
    for e in edits {
        let Edit::Add { key, entity } = e else {
            continue;
        };
        if let (Some(p), Some(id)) = (&entity.parent, b.get(key)) {
            let template = removed
                .iter()
                .find(|r| final_key(r) == *key)
                .copied()
                .unwrap_or(key);
            let pid = match b.get(p) {
                Some(pid) => pid,
                None => container(&mut b, model, p, template).ok_or_else(|| {
                    Error::Apply(format!("parent {p:?} of added {key:?} is unknown"))
                })?,
            };
            b.set_parent(id, Some(pid));
        }
    }
    for (k, p, orig) in deferred {
        let Some(id) = b.get(&k) else { continue };
        let pid = match b.get(&p) {
            Some(pid) => pid,
            None => container(&mut b, model, &p, orig)
                .ok_or_else(|| Error::Apply(format!("parent {p:?} of {k:?} is unknown")))?,
        };
        b.set_parent(id, Some(pid));
    }

    // Patches, in edit order (the last wins).
    let lookup = |b: &ModelBuilder, k: &str| b.get(&final_key(k)).or_else(|| b.get(k));
    for e in edits {
        match e {
            Edit::SetName { key, name } => {
                if let Some(id) = lookup(&b, key) {
                    b.set_name(id, name);
                }
            }
            Edit::SetProp { key, prop, value } => {
                if let Some(id) = lookup(&b, key) {
                    match value {
                        Some(v) => b.set_prop(id, prop, v.clone()),
                        None => {
                            b.props_mut(id).remove(prop);
                        }
                    }
                }
            }
            Edit::SetFile { from, to } => {
                let ids: Vec<_> = b.ids().filter(|&i| b.file(i) == Some(from)).collect();
                for id in ids {
                    let (r, n) = (b.range(id).unwrap_or_default(), b.name_range(id));
                    b.set_source(id, to, r, n);
                }
            }
            Edit::SetFileOf {
                key,
                file: Some(file),
            } => {
                if let Some(id) = lookup(&b, key) {
                    let (r, n) = (b.range(id).unwrap_or_default(), b.name_range(id));
                    b.set_source(id, file, r, n);
                }
            }
            _ => {}
        }
    }

    // Relations created by the edits.
    for e in edits {
        let Edit::AddRelation { from, kind, to } = e else {
            continue;
        };
        let resolve = |k: &str| {
            if model.by_key(k).is_some() {
                b.get(&final_key(k))
            } else {
                b.get(k)
            }
        };
        let (Some(f), Some(t)) = (resolve(from), resolve(to)) else {
            return Err(Error::Apply(format!(
                "relation {from:?} -{}-> {to:?} names an unknown entity",
                kind.as_str()
            )));
        };
        let kind: &RelationKind = kind;
        b.relate(kind, f, t, Provenance::Derived);
    }
    let mut now = b.build();

    // Containers the edits emptied (the directory a file left) are gone in
    // any model built from sources.
    let had_children: HashSet<String> = model
        .entities()
        .filter(|e| e.kind() == EntityKind::Namespace && e.children().len() > 0)
        .map(|e| final_key(e.key()))
        .collect();
    // One pass: a parent empties once its children are all dropped, so the
    // cascade is computed on the model and the copy is done once.
    let mut empty: HashSet<String> = HashSet::new();
    loop {
        let before = empty.len();
        for e in now.entities() {
            if e.kind() == EntityKind::Namespace
                && had_children.contains(e.key())
                && !empty.contains(e.key())
                && e.children().all(|c| empty.contains(c.key()))
            {
                empty.insert(e.key().to_string());
            }
        }
        if empty.len() == before {
            break;
        }
    }
    if !empty.is_empty() {
        let drop = |e: EntityRef<'_>| empty.contains(e.key());
        let none_key = |_: EntityRef<'_>| None;
        let none_parent = |_: EntityRef<'_>| None;
        let rw = Rewrite::new(&drop, &none_key, &none_parent);
        now = ModelBuilder::from_model_rewritten(&now, &rw)
            .map_err(|e| Error::Apply(e.to_string()))?
            .build();
    }
    Ok(now)
}

/// The container `key` a move creates (a directory, a package): it and the
/// missing ancestors named by its descriptors are created as namespaces, in
/// the kind and language of the container `moved` leaves.
fn container(
    b: &mut ModelBuilder,
    model: &Model,
    key: &str,
    moved: &str,
) -> Option<model_core::EntityId> {
    if let Some(id) = b.get(key) {
        return Some(id);
    }
    let SymbolKey::Global {
        scheme,
        package,
        descriptors,
    } = SymbolKey::parse(key).ok()?
    else {
        return None;
    };
    let last = descriptors.last()?;
    if !matches!(last, Descriptor::Namespace(_)) {
        return None;
    }
    let old_parent = model.by_key(moved).and_then(|e| e.parent());
    let kind = old_parent
        .filter(|p| p.kind() == EntityKind::Namespace)
        .map_or(KindId::of(EntityKind::Namespace), |p| p.kind_id());
    let language = old_parent.and_then(|p| p.language().cloned());
    let parent = if descriptors.len() > 1 {
        let up = SymbolKey::Global {
            scheme,
            package,
            descriptors: descriptors[..descriptors.len() - 1].to_vec(),
        };
        container(b, model, &up.to_string(), moved)
    } else {
        None
    };
    let id = b.entity_of_kind(key, kind, last.name());
    if let Some(l) = &language {
        b.set_language(id, l);
    }
    b.set_parent(id, parent);
    Some(id)
}
