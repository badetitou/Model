//! The primitive delta over a matching (design §6.1, step 4).

use std::collections::{HashMap, HashSet};

use model_core::{EntityRef, Model, Provenance, Range, RelationKind};

use crate::matching::{Matching, Pair};

/// One aspect of an entity that changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Facet {
    Kind,
    Parent,
    Name,
    /// Moved to another file (the range is ignored).
    File,
    /// Props other than the fingerprint family (`src.*`).
    Props,
    /// `src.*` props present on both sides differ.
    Fingerprint,
}

impl Facet {
    pub fn as_str(self) -> &'static str {
        match self {
            Facet::Kind => "kind",
            Facet::Parent => "parent",
            Facet::Name => "name",
            Facet::File => "file",
            Facet::Props => "props",
            Facet::Fingerprint => "fingerprint",
        }
    }
}

/// A matched pair with at least one changed facet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Changed {
    pub before: String,
    pub after: String,
    pub facets: Vec<Facet>,
    /// Names of the props that changed, sorted (non-fingerprint props).
    pub props: Vec<String>,
}

/// A relation, keys on the side it was found on (after for added, before for
/// removed), with the strongest provenance asserted for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelationDelta {
    pub from: String,
    pub kind: RelationKind,
    pub to: String,
    pub provenance: Provenance,
    pub sites: Vec<Range>,
}

/// An entity that is only on one side, as found there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntityInfo {
    pub key: String,
    /// Fine kind name.
    pub kind: String,
    pub file: Option<String>,
    pub range: Option<Range>,
}

impl EntityInfo {
    fn of(model: &Model, key: &str) -> EntityInfo {
        match model.by_key(key) {
            Some(e) => EntityInfo {
                key: key.to_string(),
                kind: e.kind_name().to_string(),
                file: e.file().map(String::from),
                range: e.range(),
            },
            None => EntityInfo {
                key: key.to_string(),
                kind: String::new(),
                file: None,
                range: None,
            },
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Delta {
    /// Unmatched entities of the after side.
    pub added: Vec<EntityInfo>,
    /// Unmatched entities of the before side.
    pub removed: Vec<EntityInfo>,
    pub changed: Vec<Changed>,
    /// Matched pairs whose only change is a range.
    pub shifted: Vec<Pair>,
    pub relations_added: Vec<RelationDelta>,
    pub relations_removed: Vec<RelationDelta>,
}

fn strength(p: Provenance) -> u8 {
    match p {
        Provenance::Scip => 3,
        Provenance::Frontend => 2,
        Provenance::TreeSitter => 1,
        Provenance::Derived => 0,
    }
}

fn is_fingerprint(key: &str) -> bool {
    key.starts_with("src.")
}

fn facets(
    b: EntityRef<'_>,
    a: EntityRef<'_>,
    to_after: &HashMap<&str, &str>,
) -> (Vec<Facet>, Vec<String>) {
    let mut out = Vec::new();
    if b.kind_name() != a.kind_name() {
        out.push(Facet::Kind);
    }
    let parent_changed = match (b.parent(), a.parent()) {
        (None, None) => false,
        (Some(bp), Some(ap)) => to_after.get(bp.key()) != Some(&ap.key()),
        _ => true,
    };
    if parent_changed {
        out.push(Facet::Parent);
    }
    if b.name() != a.name() {
        out.push(Facet::Name);
    }
    if b.file() != a.file() {
        out.push(Facet::File);
    }
    let (bp, ap) = (b.props(), a.props());
    let mut props: Vec<String> = bp
        .keys()
        .chain(ap.keys())
        .filter(|k| !is_fingerprint(k) && bp.get(*k) != ap.get(*k))
        .cloned()
        .collect();
    props.sort();
    props.dedup();
    if !props.is_empty() {
        out.push(Facet::Props);
    }
    if bp
        .iter()
        .any(|(k, v)| is_fingerprint(k) && ap.get(k).is_some_and(|w| w != v))
    {
        out.push(Facet::Fingerprint);
    }
    (out, props)
}

/// Endpoint of a relation in the matched space: the after key when the entity
/// is matched, otherwise the key itself, flagged as unmatched.
type Endpoint = (bool, String);
type Identity = (Endpoint, String, Endpoint);

fn relations(
    model: &Model,
    endpoint: impl Fn(&str) -> Endpoint,
) -> HashMap<Identity, RelationDelta> {
    let mut out: HashMap<Identity, RelationDelta> = HashMap::new();
    for r in model.relations() {
        let (from, to) = (r.from().key(), r.to().key());
        let id = (endpoint(from), r.kind().as_str().to_string(), endpoint(to));
        let item = RelationDelta {
            from: from.to_string(),
            kind: r.kind().clone(),
            to: to.to_string(),
            provenance: r.provenance(),
            sites: r.sites().to_vec(),
        };
        match out.get(&id) {
            Some(old) if strength(old.provenance) >= strength(item.provenance) => {}
            _ => {
                out.insert(id, item);
            }
        }
    }
    out
}

fn order(r: &RelationDelta) -> (&str, &str, &str, Provenance) {
    (&r.from, r.kind.as_str(), &r.to, r.provenance)
}

pub(crate) fn compute(before: &Model, after: &Model, matching: &Matching) -> Delta {
    let to_after: HashMap<&str, &str> = matching
        .pairs
        .iter()
        .map(|p| (p.before.as_str(), p.after.as_str()))
        .collect();
    let matched_after: HashSet<&str> = to_after.values().copied().collect();

    let mut delta = Delta {
        added: matching
            .added
            .iter()
            .map(|k| EntityInfo::of(after, k))
            .collect(),
        removed: matching
            .removed
            .iter()
            .map(|k| EntityInfo::of(before, k))
            .collect(),
        ..Delta::default()
    };
    for p in &matching.pairs {
        let (Some(b), Some(a)) = (before.by_key(&p.before), after.by_key(&p.after)) else {
            continue;
        };
        let (facets, props) = facets(b, a, &to_after);
        if !facets.is_empty() {
            delta.changed.push(Changed {
                before: p.before.clone(),
                after: p.after.clone(),
                facets,
                props,
            });
        } else if b.range() != a.range() || b.name_range() != a.name_range() {
            delta.shifted.push(p.clone());
        }
    }

    let left = relations(before, |k| match to_after.get(k) {
        Some(a) => (false, (*a).to_string()),
        None => (true, k.to_string()),
    });
    let right = relations(after, |k| (!matched_after.contains(k), k.to_string()));
    delta.relations_removed = left
        .iter()
        .filter(|(id, _)| !right.contains_key(*id))
        .map(|(_, r)| r.clone())
        .collect();
    delta.relations_added = right
        .into_iter()
        .filter(|(id, _)| !left.contains_key(id))
        .map(|(_, r)| r)
        .collect();

    delta.changed.sort_by(|x, y| x.before.cmp(&y.before));
    delta.shifted.sort_by(|x, y| x.before.cmp(&y.before));
    delta
        .relations_added
        .sort_by(|x, y| order(x).cmp(&order(y)));
    delta
        .relations_removed
        .sort_by(|x, y| order(x).cmp(&order(y)));
    delta
}
