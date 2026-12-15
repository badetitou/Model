//! Exact-key delta between two models: what an incremental build reports.
//! Entities are matched by key, so a rename or a move is a removal plus an
//! addition; see [`crate::diff`] for the matching delta.

use std::collections::HashMap;

use model_core::{EntityRef, Model, Provenance, Range, RelationKind, RelationRef, SiteFlags};

/// Stable symbol keys, not model-local numeric IDs. Modified means an entity's
/// own facts changed; changes to its edges are reported separately.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EntityChanges {
    pub added: Vec<String>,
    pub removed: Vec<String>,
    pub modified: Vec<String>,
}

/// A relation identified independently of model-local IDs, with its sites.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelationChange {
    pub from: String,
    pub to: String,
    pub kind: RelationKind,
    pub provenance: Provenance,
    pub sites: Vec<Range>,
    pub site_flags: Vec<SiteFlags>,
}

impl From<RelationRef<'_>> for RelationChange {
    fn from(r: RelationRef<'_>) -> Self {
        Self {
            from: r.from().key().into(),
            to: r.to().key().into(),
            kind: r.kind().clone(),
            provenance: r.provenance(),
            sites: r.sites().to_vec(),
            site_flags: r.site_flags().to_vec(),
        }
    }
}

/// Facts changed since the preceding successful update. Removed relations
/// carry their old sites; added/modified relations carry their new sites.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModelChanges {
    pub entities: EntityChanges,
    pub relations_added: Vec<RelationChange>,
    pub relations_removed: Vec<RelationChange>,
    pub relations_modified: Vec<RelationChange>,
}

impl ModelChanges {
    pub fn is_empty(&self) -> bool {
        self.entities.added.is_empty()
            && self.entities.removed.is_empty()
            && self.entities.modified.is_empty()
            && self.relations_added.is_empty()
            && self.relations_removed.is_empty()
            && self.relations_modified.is_empty()
    }
}

fn same_entity(a: EntityRef<'_>, b: EntityRef<'_>) -> bool {
    a.kind() == b.kind()
        && a.kind_info() == b.kind_info()
        && a.name() == b.name()
        && a.language() == b.language()
        && a.external() == b.external()
        && a.file() == b.file()
        && a.range() == b.range()
        && a.name_range() == b.name_range()
        && a.props() == b.props()
        && a.parent().map(|e| e.key()) == b.parent().map(|e| e.key())
}

pub fn changes(old: &Model, new: &Model) -> ModelChanges {
    let mut changes = ModelChanges::default();
    let mut before: HashMap<_, _> = old.entities().map(|e| (e.key(), e)).collect();
    for e in new.entities() {
        match before.remove(e.key()) {
            None => changes.entities.added.push(e.key().into()),
            Some(old) if !same_entity(old, e) => {
                changes.entities.modified.push(e.key().into());
            }
            _ => {}
        }
    }
    changes.entities.removed = before.into_keys().map(String::from).collect();
    changes.entities.added.sort();
    changes.entities.modified.sort();
    changes.entities.removed.sort();

    fn identity(r: RelationRef<'_>) -> (&str, &RelationKind, &str, Provenance) {
        (r.from().key(), r.kind(), r.to().key(), r.provenance())
    }
    let mut before: HashMap<_, _> = old.relations().map(|r| (identity(r), r)).collect();
    for r in new.relations() {
        match before.remove(&identity(r)) {
            None => changes.relations_added.push(r.into()),
            Some(old) if old.sites() != r.sites() || old.site_flags() != r.site_flags() => {
                changes.relations_modified.push(r.into());
            }
            _ => {}
        }
    }
    changes.relations_removed = before.into_values().map(RelationChange::from).collect();
    fn order(r: &RelationChange) -> (&str, &str, bool, &str, Provenance) {
        (
            &r.from,
            r.kind.as_str(),
            matches!(r.kind, RelationKind::Other(_)),
            &r.to,
            r.provenance,
        )
    }
    for relations in [
        &mut changes.relations_added,
        &mut changes.relations_removed,
        &mut changes.relations_modified,
    ] {
        relations.sort_by(|a, b| order(a).cmp(&order(b)));
    }
    changes
}

#[cfg(test)]
mod tests {
    use super::*;
    use model_core::{EntityKind, LanguageId, ModelBuilder};

    fn sample(shift_ids: bool, line: u32, flags: SiteFlags) -> Model {
        let mut b = ModelBuilder::new();
        if shift_ids {
            b.entity("extra", EntityKind::Class, "Extra");
        }
        let a = b.entity("a", EntityKind::Method, "a");
        let c = b.entity("c", EntityKind::Variable, "c");
        b.set_language(a, &LanguageId::new("java"));
        b.set_source(a, "A.java", Range::new(0, 0, 10, 0), None);
        b.occurrence_flagged(
            &RelationKind::Accesses,
            a,
            c,
            Provenance::Scip,
            Range::new(line, 0, line, 1),
            flags,
        );
        b.build()
    }

    #[test]
    fn deltas_ignore_numeric_ids_but_include_occurrence_sites_and_flags() {
        let old = sample(false, 2, SiteFlags::READ);
        let shifted = sample(true, 2, SiteFlags::READ);
        let d = changes(&old, &shifted);
        assert_eq!(d.entities.added, ["extra"]);
        assert!(d.entities.modified.is_empty());
        assert!(d.relations_added.is_empty());
        assert!(d.relations_removed.is_empty());
        assert!(d.relations_modified.is_empty());

        for new in [
            sample(false, 3, SiteFlags::READ),
            sample(false, 2, SiteFlags::WRITE),
        ] {
            let d = changes(&old, &new);
            assert!(d.entities.modified.is_empty());
            assert_eq!(d.relations_modified.len(), 1);
            assert_eq!(d.relations_modified[0].from, "a");
            assert_eq!(d.relations_modified[0].to, "c");
            let removed = changes(&new, &ModelBuilder::new().build());
            assert_eq!(removed.entities.removed, ["a", "c"]);
            assert_eq!(removed.relations_removed.len(), 1);
        }
    }
}
