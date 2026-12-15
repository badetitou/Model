//! Copy a frozen [`Model`] into a builder while dropping entities and
//! rewriting keys and parents: what a what-if application of a refactoring
//! needs (design `docs/refactoring-detection.md` §6.4). `ModelBuilder` itself
//! stays removal-free; this is an additive constructor.

use std::collections::HashMap;
use std::fmt;

use crate::builder::ModelBuilder;
use crate::entity::{EntityId, EntityKind};
use crate::metamodel::KindId;
use crate::model::{EntityRef, Model, RelationRef};

/// What to change while copying. Callbacks see entities of the *source* model.
pub struct Rewrite<'a> {
    /// Removed entities; their relations and sites go with them.
    pub drop: &'a dyn Fn(EntityRef<'_>) -> bool,
    /// New key of an entity, `None` = unchanged.
    pub key: &'a dyn Fn(EntityRef<'_>) -> Option<String>,
    /// New parent, by its key in the *result*: `None` = unchanged,
    /// `Some(None)` = no parent, `Some(Some(key))` = that entity.
    pub parent: &'a dyn Fn(EntityRef<'_>) -> Option<Option<String>>,
    /// Relations to remove besides those of dropped entities.
    pub drop_relation: Option<&'a dyn Fn(RelationRef<'_>) -> bool>,
}

impl<'a> Rewrite<'a> {
    pub fn new(
        drop: &'a dyn Fn(EntityRef<'_>) -> bool,
        key: &'a dyn Fn(EntityRef<'_>) -> Option<String>,
        parent: &'a dyn Fn(EntityRef<'_>) -> Option<Option<String>>,
    ) -> Rewrite<'a> {
        Rewrite {
            drop,
            key,
            parent,
            drop_relation: None,
        }
    }

    pub fn with_drop_relation(mut self, f: &'a dyn Fn(RelationRef<'_>) -> bool) -> Rewrite<'a> {
        self.drop_relation = Some(f);
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RewriteError {
    /// Two kept entities end up with the same key.
    KeyCollision {
        key: String,
        first: String,
        second: String,
    },
    /// A kept entity whose parent was dropped and that was not reparented.
    DroppedParent { entity: String, parent: String },
    /// A reparent to a key no kept entity has.
    UnknownParent { entity: String, parent: String },
}

impl fmt::Display for RewriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RewriteError::KeyCollision { key, first, second } => {
                write!(f, "key {key:?} given to both {first:?} and {second:?}")
            }
            RewriteError::DroppedParent { entity, parent } => {
                write!(f, "{entity:?} is kept but its parent {parent:?} is dropped")
            }
            RewriteError::UnknownParent { entity, parent } => {
                write!(f, "{entity:?} is reparented to unknown {parent:?}")
            }
        }
    }
}

impl std::error::Error for RewriteError {}

impl ModelBuilder {
    /// Copies `model` like [`ModelBuilder::from_model`], without the dropped
    /// entities and with keys and parents rewritten; ids are compacted.
    /// Relations (and their sites) keep their provenance and flags; those of
    /// dropped entities are dropped. Fails on a key collision or on a kept
    /// entity whose parent was dropped.
    pub fn from_model_rewritten(
        model: &Model,
        rw: &Rewrite<'_>,
    ) -> Result<ModelBuilder, RewriteError> {
        let mut keys: Vec<Option<String>> = Vec::with_capacity(model.entity_count());
        let mut owner: HashMap<String, EntityId> = HashMap::new();
        for e in model.entities() {
            if (rw.drop)(e) {
                keys.push(None);
                continue;
            }
            let key = (rw.key)(e).unwrap_or_else(|| e.key().to_string());
            if let Some(&prev) = owner.get(&key) {
                let first = model
                    .entity(prev)
                    .map_or_else(String::new, |p| p.key().to_string());
                return Err(RewriteError::KeyCollision {
                    key,
                    first,
                    second: e.key().to_string(),
                });
            }
            owner.insert(key.clone(), e.id());
            keys.push(Some(key));
        }

        let mut b = ModelBuilder::new();
        for (i, (_, k)) in model.metamodel().iter().enumerate() {
            let id = if i < EntityKind::ALL.len() {
                // The archetypes' default kinds exist: carry their facts over.
                let id = KindId::of(k.archetype);
                b.set_kind_traits(id, k.traits);
                id
            } else {
                b.define_kind(&k.name, k.archetype, k.traits, k.fm3.as_deref())
            };
            b.set_kind_concept(id, k.graphql_type.as_deref(), k.graphql_root.as_deref());
        }
        let mut new_id: Vec<Option<EntityId>> = vec![None; model.entity_count()];
        for e in model.entities() {
            let Some(key) = &keys[e.id().index()] else {
                continue;
            };
            let id = b.entity_of_kind(key, e.kind_id(), e.name());
            new_id[e.id().index()] = Some(id);
            if let Some(l) = e.language() {
                b.set_language(id, l);
            }
            b.set_external(id, e.external());
            if let (Some(f), Some(r)) = (e.file(), e.range()) {
                b.set_source(id, f, r, e.name_range());
            }
            if !e.props().is_empty() {
                *b.props_mut(id) = e.props().clone();
            }
        }
        for e in model.entities() {
            let Some(id) = new_id[e.id().index()] else {
                continue;
            };
            let parent = match (rw.parent)(e) {
                Some(None) => None,
                Some(Some(k)) => match owner.get(&k) {
                    Some(old) => new_id[old.index()],
                    None => {
                        return Err(RewriteError::UnknownParent {
                            entity: e.key().to_string(),
                            parent: k,
                        });
                    }
                },
                None => match e.parent() {
                    Some(p) => match new_id[p.id().index()] {
                        Some(n) => Some(n),
                        None => {
                            return Err(RewriteError::DroppedParent {
                                entity: e.key().to_string(),
                                parent: p.key().to_string(),
                            });
                        }
                    },
                    None => None,
                },
            };
            b.set_parent(id, parent);
        }
        for r in model.relations() {
            let (Some(from), Some(to)) =
                (new_id[r.from().id().index()], new_id[r.to().id().index()])
            else {
                continue;
            };
            if rw.drop_relation.is_some_and(|f| f(r)) {
                continue;
            }
            if r.sites().is_empty() {
                b.relate(r.kind(), from, to, r.provenance());
            }
            for (i, &site) in r.sites().iter().enumerate() {
                let flags = r.site_flags().get(i).copied().unwrap_or_default();
                b.occurrence_flagged(r.kind(), from, to, r.provenance(), site, flags);
            }
        }
        Ok(b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::relation::{Provenance, RelationKind};
    use crate::source::Range;

    fn no_drop(_: EntityRef<'_>) -> bool {
        false
    }
    fn same_key(_: EntityRef<'_>) -> Option<String> {
        None
    }
    fn same_parent(_: EntityRef<'_>) -> Option<Option<String>> {
        None
    }

    /// pkg/ > A# > m(), pkg/ > B#; B calls A.m at a site.
    fn sample() -> Model {
        let mut b = ModelBuilder::new();
        let p = b.entity("p/", EntityKind::Namespace, "p");
        let a = b.entity("p/A#", EntityKind::Class, "A");
        let m = b.entity("p/A#m().", EntityKind::Method, "m");
        let c = b.entity("p/B#", EntityKind::Class, "B");
        b.set_parent(a, Some(p));
        b.set_parent(m, Some(a));
        b.set_parent(c, Some(p));
        b.set_prop(m, "k", 3_i64);
        let site = Range {
            start_line: 4,
            start_col: 1,
            end_line: 4,
            end_col: 5,
        };
        b.occurrence_flagged(
            &RelationKind::Calls,
            c,
            m,
            Provenance::Frontend,
            site,
            SiteFlags::READ,
        );
        b.relate(&RelationKind::Inherits, c, a, Provenance::Frontend);
        b.build()
    }
    use crate::relation::SiteFlags;

    #[test]
    fn identity_keeps_everything() {
        let m = sample();
        let rw = Rewrite::new(&no_drop, &same_key, &same_parent);
        let out = ModelBuilder::from_model_rewritten(&m, &rw).unwrap().build();
        assert_eq!(out.entity_count(), m.entity_count());
        assert_eq!(out.relation_count(), m.relation_count());
        assert_eq!(out.site_count(), m.site_count());
        let call = out
            .by_key("p/B#")
            .unwrap()
            .outgoing()
            .find(|r| r.kind() == &RelationKind::Calls)
            .unwrap();
        assert_eq!(call.site_flags(), &[SiteFlags::READ]);
        assert_eq!(
            out.by_key("p/A#m().").unwrap().props().get("k"),
            m.by_key("p/A#m().").unwrap().props().get("k")
        );
    }

    #[test]
    fn prefix_rewrite_of_a_subtree_keeps_relations() {
        let m = sample();
        let key = |e: EntityRef<'_>| {
            e.key()
                .strip_prefix("p/A#")
                .map(|rest| format!("q/A#{rest}"))
        };
        let rw = Rewrite::new(&no_drop, &key, &same_parent);
        let out = ModelBuilder::from_model_rewritten(&m, &rw).unwrap().build();
        assert!(out.by_key("p/A#").is_none() && out.by_key("p/A#m().").is_none());
        let moved = out.by_key("q/A#m().").unwrap();
        assert_eq!(moved.parent().unwrap().key(), "q/A#");
        // Parent entity unchanged: reparenting is explicit.
        assert_eq!(out.by_key("q/A#").unwrap().parent().unwrap().key(), "p/");
        let callers: Vec<_> = moved.incoming().map(|r| r.from().key()).collect();
        assert_eq!(callers, ["p/B#"]);
        assert_eq!(moved.incoming().next().unwrap().sites().len(), 1);
        assert_eq!(out.relation_count(), 2);
    }

    #[test]
    fn reparent_by_key() {
        let m = sample();
        let key = |e: EntityRef<'_>| (e.key() == "p/B#").then(|| "q/B#".to_string());
        let parent = |e: EntityRef<'_>| (e.key() == "p/B#").then(|| Some("p/A#".to_string()));
        let rw = Rewrite::new(&no_drop, &key, &parent);
        let out = ModelBuilder::from_model_rewritten(&m, &rw).unwrap().build();
        assert_eq!(out.by_key("q/B#").unwrap().parent().unwrap().key(), "p/A#");
        let none = |e: EntityRef<'_>| (e.key() == "p/B#").then_some(None);
        let rw = Rewrite::new(&no_drop, &same_key, &none);
        let out = ModelBuilder::from_model_rewritten(&m, &rw).unwrap().build();
        assert!(out.by_key("p/B#").unwrap().parent().is_none());
        let bad = |e: EntityRef<'_>| (e.key() == "p/B#").then(|| Some("zz".to_string()));
        let rw = Rewrite::new(&no_drop, &same_key, &bad);
        assert!(matches!(
            ModelBuilder::from_model_rewritten(&m, &rw),
            Err(RewriteError::UnknownParent { .. })
        ));
    }

    #[test]
    fn collisions_are_errors() {
        let m = sample();
        let key = |e: EntityRef<'_>| (e.key() == "p/B#").then(|| "p/A#".to_string());
        let rw = Rewrite::new(&no_drop, &key, &same_parent);
        assert!(matches!(
            ModelBuilder::from_model_rewritten(&m, &rw),
            Err(RewriteError::KeyCollision { .. })
        ));
        // A swap is not a collision.
        let swap = |e: EntityRef<'_>| match e.key() {
            "p/A#" => Some("p/B#".to_string()),
            "p/B#" => Some("p/A#".to_string()),
            _ => None,
        };
        let rw = Rewrite::new(&no_drop, &swap, &same_parent);
        assert!(ModelBuilder::from_model_rewritten(&m, &rw).is_ok());
    }

    #[test]
    fn dropped_parent_is_an_error_and_drops_relations() {
        let m = sample();
        let drop_a = |e: EntityRef<'_>| e.key() == "p/A#";
        let rw = Rewrite::new(&drop_a, &same_key, &same_parent);
        assert_eq!(
            ModelBuilder::from_model_rewritten(&m, &rw).err(),
            Some(RewriteError::DroppedParent {
                entity: "p/A#m().".into(),
                parent: "p/A#".into()
            })
        );
        let drop_both = |e: EntityRef<'_>| e.key().starts_with("p/A#");
        let rw = Rewrite::new(&drop_both, &same_key, &same_parent);
        let out = ModelBuilder::from_model_rewritten(&m, &rw).unwrap().build();
        assert_eq!(out.entity_count(), 2);
        assert_eq!(out.relation_count(), 0);
        assert_eq!(out.site_count(), 0);
        // Ids are compacted.
        assert!(out.entity(EntityId(1)).is_some() && out.entity(EntityId(2)).is_none());
    }

    #[test]
    fn drop_relation_filter() {
        let m = sample();
        let no_calls = |r: RelationRef<'_>| r.kind() == &RelationKind::Calls;
        let rw = Rewrite::new(&no_drop, &same_key, &same_parent).with_drop_relation(&no_calls);
        let out = ModelBuilder::from_model_rewritten(&m, &rw).unwrap().build();
        assert_eq!(out.relation_count(), 1);
    }

    #[test]
    fn set_name_renames_without_rekey() {
        let m = sample();
        let mut b = ModelBuilder::from_model(&m);
        let id = b.get("p/A#").unwrap();
        b.set_name(id, "Z");
        assert_eq!(b.build().by_key("p/A#").unwrap().name(), "Z");
    }
}
