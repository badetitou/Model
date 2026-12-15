//! A read-only view of a model by key: what matching and detection read.
//!
//! [`Facts`] is implemented by a whole [`Model`] and by [`Neighbourhood`], an
//! owned, serialisable slice of a model (seeds, their ancestors and children,
//! and the relations within some hops) that a client can ship instead of two
//! full models.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use model_core::{EntityKind, Model, Props, Provenance, Range, RelationKind, SiteFlags};
use serde::{Deserialize, Serialize};

use crate::error::Result;

/// What a [`Facts`] view holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Coverage {
    /// Every entity and relation of the model.
    Whole,
    /// Entities near some seeds; relations up to `hops` away from them.
    Neighbourhood { hops: u32 },
}

/// The facts of one entity.
#[derive(Debug, Clone, PartialEq)]
pub struct EntityFacts<'a> {
    pub key: &'a str,
    pub kind: EntityKind,
    pub kind_name: &'a str,
    pub name: &'a str,
    pub parent: Option<&'a str>,
    pub language: Option<&'a str>,
    pub external: bool,
    pub file: Option<&'a str>,
    pub range: Option<Range>,
    pub name_range: Option<Range>,
    pub props: &'a Props,
}

/// One relation seen from an entity: `other` is the end that is not it.
#[derive(Debug, Clone, PartialEq)]
pub struct RelFacts<'a> {
    pub kind: &'a RelationKind,
    pub other: &'a str,
    pub provenance: Provenance,
    /// Every occurrence site; the site count is `sites.len()`.
    pub sites: &'a [Range],
    /// Flags of each site (read, write, receiver), same order as `sites`;
    /// empty when the view holds none (relations a step adds).
    pub flags: &'a [SiteFlags],
}

/// Read-only view of a model by entity key.
pub trait Facts {
    fn entity(&self, key: &str) -> Option<EntityFacts<'_>>;
    /// Keys of every entity the view holds, in key order for a
    /// [`Neighbourhood`], in id order for a [`Model`].
    fn keys(&self) -> Box<dyn Iterator<Item = &str> + '_>;
    fn children(&self, key: &str) -> Box<dyn Iterator<Item = &str> + '_>;
    fn outgoing(
        &self,
        key: &str,
        kind: Option<&RelationKind>,
    ) -> Box<dyn Iterator<Item = RelFacts<'_>> + '_>;
    fn incoming(
        &self,
        key: &str,
        kind: Option<&RelationKind>,
    ) -> Box<dyn Iterator<Item = RelFacts<'_>> + '_>;
    fn coverage(&self) -> Coverage;
}

impl Facts for Model {
    fn entity(&self, key: &str) -> Option<EntityFacts<'_>> {
        let e = self.by_key(key)?;
        Some(EntityFacts {
            key: e.key(),
            kind: e.kind(),
            kind_name: e.kind_name(),
            name: e.name(),
            parent: e.parent().map(|p| p.key()),
            language: e.language().map(|l| l.as_str()),
            external: e.external(),
            file: e.file(),
            range: e.range(),
            name_range: e.name_range(),
            props: e.props(),
        })
    }

    fn keys(&self) -> Box<dyn Iterator<Item = &str> + '_> {
        Box::new(self.entities().map(|e| e.key()))
    }

    fn children(&self, key: &str) -> Box<dyn Iterator<Item = &str> + '_> {
        match self.by_key(key) {
            Some(e) => Box::new(e.children().map(|c| c.key())),
            None => Box::new(std::iter::empty()),
        }
    }

    fn outgoing(
        &self,
        key: &str,
        kind: Option<&RelationKind>,
    ) -> Box<dyn Iterator<Item = RelFacts<'_>> + '_> {
        let kind = kind.cloned();
        match self.by_key(key) {
            Some(e) => Box::new(
                e.outgoing()
                    .filter(move |r| kind.as_ref().is_none_or(|k| k == r.kind()))
                    .map(|r| RelFacts {
                        kind: r.kind(),
                        other: r.to().key(),
                        provenance: r.provenance(),
                        sites: r.sites(),
                        flags: r.site_flags(),
                    }),
            ),
            None => Box::new(std::iter::empty()),
        }
    }

    fn incoming(
        &self,
        key: &str,
        kind: Option<&RelationKind>,
    ) -> Box<dyn Iterator<Item = RelFacts<'_>> + '_> {
        let kind = kind.cloned();
        match self.by_key(key) {
            Some(e) => Box::new(
                e.incoming()
                    .filter(move |r| kind.as_ref().is_none_or(|k| k == r.kind()))
                    .map(|r| RelFacts {
                        kind: r.kind(),
                        other: r.from().key(),
                        provenance: r.provenance(),
                        sites: r.sites(),
                        flags: r.site_flags(),
                    }),
            ),
            None => Box::new(std::iter::empty()),
        }
    }

    fn coverage(&self) -> Coverage {
        Coverage::Whole
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct EntityData {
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
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct RelData {
    kind: RelationKind,
    other: String,
    provenance: Provenance,
    sites: Vec<Range>,
    #[serde(default)]
    flags: Vec<SiteFlags>,
}

/// An owned slice of a model: the seed entities, their ancestors up to the
/// root, their children, and the relations within `hops` of the seeds (each
/// relation indexed from both of its ends). Entities reached only through a
/// relation are held, but their own children and other relations are not.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Neighbourhood {
    hops: u32,
    entities: BTreeMap<String, EntityData>,
    children: BTreeMap<String, Vec<String>>,
    outgoing: BTreeMap<String, Vec<RelData>>,
    incoming: BTreeMap<String, Vec<RelData>>,
}

impl Neighbourhood {
    /// Extracts the neighbourhood of `seeds` (keys absent from `model` are
    /// skipped). With `hops == 0` no relation is held.
    pub fn extract<S: AsRef<str>>(model: &Model, seeds: &[S], hops: u32) -> Neighbourhood {
        let mut entities: BTreeMap<String, EntityData> = BTreeMap::new();
        let mut children: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut outgoing: BTreeMap<String, Vec<RelData>> = BTreeMap::new();
        let mut incoming: BTreeMap<String, Vec<RelData>> = BTreeMap::new();

        fn add(model: &Model, entities: &mut BTreeMap<String, EntityData>, key: &str) {
            if !entities.contains_key(key)
                && let Some(f) = Facts::entity(model, key)
            {
                entities.insert(key.to_string(), EntityData::from(&f));
            }
        }

        let seeds: BTreeSet<&str> = seeds
            .iter()
            .map(|s| s.as_ref())
            .filter(|k| model.by_key(k).is_some())
            .collect();
        for &key in &seeds {
            add(model, &mut entities, key);
            if let Some(e) = model.by_key(key) {
                for a in e.ancestors() {
                    add(model, &mut entities, a.key());
                }
                let mut kids: Vec<String> = e.children().map(|c| c.key().to_string()).collect();
                kids.sort();
                for k in &kids {
                    add(model, &mut entities, k);
                }
                children.insert(key.to_string(), kids);
            }
        }
        // Ancestors know their children among the held entities only.
        let held: Vec<String> = entities.keys().cloned().collect();
        for key in &held {
            if let Some(p) = entities.get(key).and_then(|d| d.parent.clone())
                && entities.contains_key(&p)
                && !seeds.contains(p.as_str())
            {
                let list = children.entry(p).or_default();
                if !list.contains(key) {
                    list.push(key.clone());
                }
            }
        }
        for list in children.values_mut() {
            list.sort();
        }

        // Breadth-first over relations, both directions, `hops` deep.
        let mut distance: HashMap<String, u32> =
            seeds.iter().map(|s| (s.to_string(), 0u32)).collect();
        let mut frontier: Vec<String> = seeds.iter().map(|s| s.to_string()).collect();
        let mut seen_relations: BTreeSet<u32> = BTreeSet::new();
        for depth in 0..hops {
            let mut next: BTreeSet<String> = BTreeSet::new();
            for key in &frontier {
                let Some(e) = model.by_key(key) else { continue };
                for r in e.outgoing().chain(e.incoming()) {
                    if !seen_relations.insert(r.id().index() as u32) {
                        continue;
                    }
                    let (from, to) = (r.from().key(), r.to().key());
                    let data = |other: &str| RelData {
                        kind: r.kind().clone(),
                        other: other.to_string(),
                        provenance: r.provenance(),
                        sites: r.sites().to_vec(),
                        flags: r.site_flags().to_vec(),
                    };
                    outgoing.entry(from.to_string()).or_default().push(data(to));
                    incoming.entry(to.to_string()).or_default().push(data(from));
                    for end in [from, to] {
                        add(model, &mut entities, end);
                        if !distance.contains_key(end) {
                            distance.insert(end.to_string(), depth + 1);
                            next.insert(end.to_string());
                        }
                    }
                }
            }
            frontier = next.into_iter().collect();
        }
        for list in outgoing.values_mut().chain(incoming.values_mut()) {
            list.sort_by(|a, b| {
                (a.kind.as_str(), &a.other, a.provenance).cmp(&(
                    b.kind.as_str(),
                    &b.other,
                    b.provenance,
                ))
            });
        }
        Neighbourhood {
            hops,
            entities,
            children,
            outgoing,
            incoming,
        }
    }

    pub fn hops(&self) -> u32 {
        self.hops
    }

    pub fn to_json_string(&self) -> Result<String> {
        Ok(serde_json::to_string(self)?)
    }

    pub fn from_json_str(s: &str) -> Result<Neighbourhood> {
        Ok(serde_json::from_str(s)?)
    }
}

impl From<&EntityFacts<'_>> for EntityData {
    fn from(f: &EntityFacts<'_>) -> Self {
        EntityData {
            kind: f.kind,
            kind_name: f.kind_name.to_string(),
            name: f.name.to_string(),
            parent: f.parent.map(String::from),
            language: f.language.map(String::from),
            external: f.external,
            file: f.file.map(String::from),
            range: f.range,
            name_range: f.name_range,
            props: f.props.clone(),
        }
    }
}

fn rel_facts<'a>(
    list: Option<&'a Vec<RelData>>,
    kind: Option<&RelationKind>,
) -> Box<dyn Iterator<Item = RelFacts<'a>> + 'a> {
    let kind = kind.cloned();
    Box::new(
        list.into_iter()
            .flatten()
            .filter(move |r| kind.as_ref().is_none_or(|k| *k == r.kind))
            .map(|r| RelFacts {
                kind: &r.kind,
                other: &r.other,
                provenance: r.provenance,
                sites: &r.sites,
                flags: &r.flags,
            }),
    )
}

impl Facts for Neighbourhood {
    fn entity(&self, key: &str) -> Option<EntityFacts<'_>> {
        let (k, d) = self.entities.get_key_value(key)?;
        Some(EntityFacts {
            key: k,
            kind: d.kind,
            kind_name: &d.kind_name,
            name: &d.name,
            parent: d.parent.as_deref(),
            language: d.language.as_deref(),
            external: d.external,
            file: d.file.as_deref(),
            range: d.range,
            name_range: d.name_range,
            props: &d.props,
        })
    }

    fn keys(&self) -> Box<dyn Iterator<Item = &str> + '_> {
        Box::new(self.entities.keys().map(String::as_str))
    }

    fn children(&self, key: &str) -> Box<dyn Iterator<Item = &str> + '_> {
        Box::new(
            self.children
                .get(key)
                .into_iter()
                .flatten()
                .map(String::as_str),
        )
    }

    fn outgoing(
        &self,
        key: &str,
        kind: Option<&RelationKind>,
    ) -> Box<dyn Iterator<Item = RelFacts<'_>> + '_> {
        rel_facts(self.outgoing.get(key), kind)
    }

    fn incoming(
        &self,
        key: &str,
        kind: Option<&RelationKind>,
    ) -> Box<dyn Iterator<Item = RelFacts<'_>> + '_> {
        rel_facts(self.incoming.get(key), kind)
    }

    fn coverage(&self) -> Coverage {
        Coverage::Neighbourhood { hops: self.hops }
    }
}
