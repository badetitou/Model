//! An overlay [`Facts`]: `before` plus the edits of some steps, without
//! rebuilding a model. Preconditions are checked on it and replay compares it
//! with `after`.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use model_core::{EntityKind, Props, Provenance, Range, RelationKind};
use model_diff::{Coverage, EntityFacts, Facts, RelFacts};

use crate::ops::{Edit, SideIndex, rewrite_with};

#[derive(Debug, Clone)]
struct OvEntity {
    key: String,
    kind: EntityKind,
    kind_name: String,
    name: String,
    parent: Option<String>,
    language: Option<String>,
    external: bool,
    file: Option<String>,
    range: Option<Range>,
    name_range: Option<Range>,
    props: Props,
    /// The key in `base` this entity comes from, when it exists there.
    orig: Option<String>,
}

pub struct Overlay<'a> {
    base: &'a dyn Facts,
    rewrites: Vec<(String, String)>,
    /// Entities that differ from `base`, by their key in the overlay.
    owned: BTreeMap<String, OvEntity>,
    /// Keys of `base` that are shadowed (rekeyed or removed).
    hidden: BTreeSet<String>,
    /// Original key -> key in the overlay, for rekeyed entities and for
    /// retargeted references.
    moved: HashMap<String, String>,
    /// Children added to a parent by moves and additions.
    extra_children: BTreeMap<String, Vec<String>>,
    /// Relations the edits create, by overlay key of their start / end.
    extra_out: BTreeMap<String, Vec<(RelationKind, String)>>,
    extra_in: BTreeMap<String, Vec<(RelationKind, String)>>,
    /// Relations the edits delete: original `(from, kind, to)`.
    removed_rels: BTreeSet<(String, String, String)>,
}

fn descendants_of(facts: &dyn Facts, key: &str) -> Vec<String> {
    crate::ops::cx::descendants(facts, key)
}

impl<'a> Overlay<'a> {
    pub fn new(base: &'a dyn Facts, edits: &[Edit], index: &SideIndex) -> Overlay<'a> {
        let rewrites: Vec<(String, String)> = edits
            .iter()
            .filter_map(|e| match e {
                Edit::RekeyPrefix { from, to } => Some((from.clone(), to.clone())),
                _ => None,
            })
            .collect();
        let mut names: HashMap<&str, &str> = HashMap::new();
        let mut parents: HashMap<&str, Option<&str>> = HashMap::new();
        let mut files: HashMap<&str, &str> = HashMap::new();
        let mut file_of: HashMap<&str, &Option<String>> = HashMap::new();
        let mut props: BTreeMap<&str, Vec<(&str, &Option<model_core::Value>)>> = BTreeMap::new();
        let mut removed: BTreeSet<&str> = BTreeSet::new();
        let mut retarget: Vec<(&str, &str)> = Vec::new();
        for e in edits {
            match e {
                Edit::SetName { key, name } => {
                    names.insert(key, name);
                }
                Edit::Reparent { key, new_parent } => {
                    parents.insert(key, new_parent.as_deref());
                }
                Edit::SetFile { from, to } => {
                    files.insert(from, to);
                }
                Edit::SetFileOf { key, file } => {
                    file_of.insert(key, file);
                }
                Edit::SetProp { key, prop, value } => {
                    props.entry(key).or_default().push((prop, value));
                }
                Edit::Remove { key } => {
                    removed.insert(key);
                }
                Edit::RetargetRelations { from, to } => retarget.push((from, to)),
                Edit::RekeyPrefix { .. }
                | Edit::Add { .. }
                | Edit::AddRelation { .. }
                | Edit::RemoveRelation { .. } => {}
            }
        }

        let mut ov = Overlay {
            base,
            rewrites,
            owned: BTreeMap::new(),
            hidden: BTreeSet::new(),
            moved: HashMap::new(),
            extra_children: BTreeMap::new(),
            extra_out: BTreeMap::new(),
            extra_in: BTreeMap::new(),
            removed_rels: BTreeSet::new(),
        };

        // Entities to materialise: rekeyed subtrees, patched, refiled.
        let mut orig_keys: BTreeSet<String> = BTreeSet::new();
        for (from, _) in &ov.rewrites {
            if base.entity(from).is_some() {
                orig_keys.insert(from.clone());
                orig_keys.extend(descendants_of(base, from));
            }
        }
        for k in names
            .keys()
            .chain(parents.keys())
            .chain(props.keys())
            .chain(file_of.keys())
        {
            if base.entity(k).is_some() {
                orig_keys.insert((*k).to_string());
            }
        }
        for from in files.keys() {
            if let Some(v) = index.by_file.get(*from) {
                orig_keys.extend(v.iter().cloned());
            }
        }
        for k in &orig_keys {
            if removed.contains(k.as_str()) {
                continue;
            }
            let Some(f) = base.entity(k) else { continue };
            let new_key = rewrite_with(&ov.rewrites, k);
            let parent = match parents.get(k.as_str()) {
                Some(p) => p.map(String::from),
                None => f.parent.map(|p| rewrite_with(&ov.rewrites, p)),
            };
            let file = match file_of.get(k.as_str()) {
                Some(f) => (*f).clone(),
                None => f.file.map(|x| {
                    files
                        .get(x)
                        .map_or_else(|| x.to_string(), |t| (*t).to_string())
                }),
            };
            let mut p = f.props.clone();
            if let Some(list) = props.get(k.as_str()) {
                for (name, value) in list {
                    match value {
                        Some(v) => {
                            p.insert((*name).to_string(), v.clone());
                        }
                        None => {
                            p.remove(*name);
                        }
                    }
                }
            }
            let ent = OvEntity {
                key: new_key.clone(),
                kind: f.kind,
                kind_name: f.kind_name.to_string(),
                name: names
                    .get(k.as_str())
                    .map_or_else(|| f.name.to_string(), |n| (*n).to_string()),
                parent,
                language: f.language.map(String::from),
                external: f.external,
                file,
                range: f.range,
                name_range: f.name_range,
                props: p,
                orig: Some(k.clone()),
            };
            if new_key != *k {
                ov.hidden.insert(k.clone());
                ov.moved.insert(k.clone(), new_key.clone());
            }
            ov.owned.insert(new_key, ent);
        }
        for k in removed {
            ov.hidden.insert(k.to_string());
            ov.owned.remove(k);
        }
        for e in edits {
            if let Edit::Add { key, entity } = e {
                ov.owned.insert(
                    key.clone(),
                    OvEntity {
                        key: key.clone(),
                        kind: entity.kind,
                        kind_name: entity.kind_name.clone(),
                        name: entity.name.clone(),
                        parent: entity.parent.clone(),
                        language: None,
                        external: false,
                        file: entity.file.clone(),
                        range: None,
                        name_range: None,
                        props: Props::new(),
                        orig: None,
                    },
                );
            }
        }
        for (from, to) in retarget {
            ov.moved
                .entry(from.to_string())
                .or_insert_with(|| to.to_string());
        }
        // Children that arrive under a parent: moved, added or reparented.
        let arrivals: Vec<(String, String)> = ov
            .owned
            .values()
            .filter_map(|o| {
                let parent = o.parent.clone()?;
                let in_place = o.orig.as_deref() == Some(o.key.as_str())
                    && base.entity(&o.key).and_then(|f| f.parent.map(String::from)) == o.parent;
                (!in_place).then(|| (parent, o.key.clone()))
            })
            .collect();
        for (p, k) in arrivals {
            ov.extra_children.entry(p).or_default().push(k);
        }
        for v in ov.extra_children.values_mut() {
            v.sort();
            v.dedup();
        }
        for e in edits {
            match e {
                Edit::AddRelation { from, kind, to } => {
                    let (f, t) = (ov.resolve(from), ov.resolve(to));
                    ov.extra_out
                        .entry(f.clone())
                        .or_default()
                        .push((kind.clone(), t.clone()));
                    ov.extra_in.entry(t).or_default().push((kind.clone(), f));
                }
                Edit::RemoveRelation { from, kind, to } => {
                    ov.removed_rels
                        .insert((from.clone(), kind.as_str().to_string(), to.clone()));
                }
                _ => {}
            }
        }
        ov
    }

    /// Overlay key of an entity named by an edit: an original `before` key is
    /// rewritten, any other key is already an overlay key.
    fn resolve(&self, key: &str) -> String {
        if self.base.entity(key).is_some() {
            self.rewrite(key)
        } else {
            key.to_string()
        }
    }

    /// Key in the overlay of an original `before` key.
    pub fn rewrite(&self, key: &str) -> String {
        rewrite_with(&self.rewrites, key)
    }

    fn map<'s>(&'s self, other: &'s str) -> &'s str {
        match self.moved.get(other) {
            Some(n) => n.as_str(),
            None => other,
        }
    }

    fn orig_of<'s>(&'s self, key: &'s str) -> Option<&'s str> {
        match self.owned.get(key) {
            Some(o) => o.orig.as_deref(),
            None if self.hidden.contains(key) => None,
            None => self.base.entity(key).map(|_| key),
        }
    }
}

fn facts_of(o: &OvEntity) -> EntityFacts<'_> {
    EntityFacts {
        key: &o.key,
        kind: o.kind,
        kind_name: &o.kind_name,
        name: &o.name,
        parent: o.parent.as_deref(),
        language: o.language.as_deref(),
        external: o.external,
        file: o.file.as_deref(),
        range: o.range,
        name_range: o.name_range,
        props: &o.props,
    }
}

impl Facts for Overlay<'_> {
    fn entity(&self, key: &str) -> Option<EntityFacts<'_>> {
        if let Some(o) = self.owned.get(key) {
            return Some(facts_of(o));
        }
        if self.hidden.contains(key) {
            return None;
        }
        // A base entity whose parent was rekeyed keeps its key only when it
        // is not under a rewritten prefix, so it is not hidden: pass through.
        self.base.entity(key)
    }

    fn keys(&self) -> Box<dyn Iterator<Item = &str> + '_> {
        Box::new(
            self.base
                .keys()
                .filter(|k| !self.hidden.contains(*k) && !self.owned.contains_key(*k))
                .chain(self.owned.keys().map(String::as_str)),
        )
    }

    fn children(&self, key: &str) -> Box<dyn Iterator<Item = &str> + '_> {
        let own: Box<dyn Iterator<Item = &str> + '_> = if self.orig_of(key) == Some(key) {
            let key = key.to_string();
            Box::new(
                self.base
                    .children(&key)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .filter(move |c| {
                        !self.hidden.contains(*c)
                            && self
                                .owned
                                .get(*c)
                                .is_none_or(|o| o.parent.as_deref() == Some(key.as_str()))
                    }),
            )
        } else {
            Box::new(std::iter::empty())
        };
        let extra = self
            .extra_children
            .get(key)
            .into_iter()
            .flatten()
            .map(String::as_str);
        Box::new(own.chain(extra))
    }

    fn outgoing(
        &self,
        key: &str,
        kind: Option<&RelationKind>,
    ) -> Box<dyn Iterator<Item = RelFacts<'_>> + '_> {
        let base: Vec<RelFacts<'_>> = match self.orig_of(key).map(String::from) {
            Some(orig) => self
                .base
                .outgoing(&orig, kind)
                .filter(|r| {
                    !self.removed_rels.contains(&(
                        orig.clone(),
                        r.kind.as_str().to_string(),
                        r.other.to_string(),
                    ))
                })
                .map(|r| RelFacts {
                    other: self.map(r.other),
                    ..r
                })
                .collect(),
            None => Vec::new(),
        };
        let kind = kind.cloned();
        let extra = self
            .extra_out
            .get(key)
            .into_iter()
            .flatten()
            .filter(move |(k, _)| kind.as_ref().is_none_or(|x| x == k))
            .map(|(k, o)| RelFacts {
                kind: k,
                other: o.as_str(),
                provenance: Provenance::Derived,
                sites: &[],
                flags: &[],
            });
        Box::new(base.into_iter().chain(extra))
    }

    fn incoming(
        &self,
        key: &str,
        kind: Option<&RelationKind>,
    ) -> Box<dyn Iterator<Item = RelFacts<'_>> + '_> {
        let base: Vec<RelFacts<'_>> = match self.orig_of(key).map(String::from) {
            Some(orig) => self
                .base
                .incoming(&orig, kind)
                .filter(|r| {
                    !self.removed_rels.contains(&(
                        r.other.to_string(),
                        r.kind.as_str().to_string(),
                        orig.clone(),
                    ))
                })
                .map(|r| RelFacts {
                    other: self.map(r.other),
                    ..r
                })
                .collect(),
            None => Vec::new(),
        };
        let kind = kind.cloned();
        let extra = self
            .extra_in
            .get(key)
            .into_iter()
            .flatten()
            .filter(move |(k, _)| kind.as_ref().is_none_or(|x| x == k))
            .map(|(k, o)| RelFacts {
                kind: k,
                other: o.as_str(),
                provenance: Provenance::Derived,
                sites: &[],
                flags: &[],
            });
        Box::new(base.into_iter().chain(extra))
    }

    fn coverage(&self) -> Coverage {
        self.base.coverage()
    }
}
