//! Entity matching on normalised keys (design §6.1, steps 1 to 3).

use std::collections::{HashMap, HashSet};

use model_core::{Descriptor, EntityRef, Model, Props, SymbolKey, Value};

use crate::rules::{DiffOptions, KeyRules};

/// Why a pair was matched.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Basis {
    /// The keys are equal.
    ExactKey,
    /// The keys differ only by scheme and package (a version bump...).
    SameDescriptors,
    /// The only member of its group on each side, after normalisation.
    NormalisedKey,
    /// One of several members of a group, assigned by parameters, props,
    /// fingerprint, then declaration order.
    GroupAssigned,
}

impl Basis {
    pub fn as_str(self) -> &'static str {
        match self {
            Basis::ExactKey => "exact_key",
            Basis::SameDescriptors => "same_descriptors",
            Basis::NormalisedKey => "normalised_key",
            Basis::GroupAssigned => "group_assigned",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pair {
    pub before: String,
    pub after: String,
    pub basis: Basis,
}

/// A key present on both sides that no longer denotes the same entity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AliasBroken {
    /// The key, on the before side.
    pub key: String,
    pub reason: String,
    /// Key (after side) of the entity this `before` entity was matched with.
    pub rematched: Option<String>,
}

/// Pairs of entities (keys on their own side) and what is left over. Every
/// list is sorted by key.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Matching {
    pub pairs: Vec<Pair>,
    /// Before keys with no counterpart.
    pub removed: Vec<String>,
    /// After keys with no counterpart.
    pub added: Vec<String>,
    pub aliases_broken: Vec<AliasBroken>,
}

struct Node<'m> {
    e: EntityRef<'m>,
    rank: usize,
}

type Groups<'m> = HashMap<String, Vec<Node<'m>>>;

fn referenced(e: EntityRef<'_>) -> bool {
    e.outgoing().len() > 0 || e.incoming().len() > 0
}

fn groups<'m>(model: &'m Model, opts: &DiffOptions) -> Groups<'m> {
    let mut out: Groups<'m> = HashMap::new();
    for e in model.entities() {
        let rules = opts.rules_for(e.language().map(|l| l.as_str()));
        if rules.ignores(e.kind_name()) || (e.external() && !referenced(e)) {
            continue;
        }
        let key = format!(
            "{}\u{0}{}",
            e.language().map_or("", |l| l.as_str()),
            rules.group_key(e.key())
        );
        out.entry(key).or_default().push(Node { e, rank: 0 });
    }
    for nodes in out.values_mut() {
        nodes.sort_by(|a, b| declaration(a.e).cmp(&declaration(b.e)));
        for (i, n) in nodes.iter_mut().enumerate() {
            n.rank = i;
        }
    }
    out
}

fn declaration(e: EntityRef<'_>) -> (Option<&str>, Option<model_core::Range>, &str) {
    (e.file(), e.range(), e.key())
}

/// Names of the parameter entities among the children, in declaration order.
fn parameters(e: EntityRef<'_>) -> Vec<String> {
    let mut found: Vec<(Option<model_core::Range>, String)> = e
        .children()
        .filter_map(
            |c| match SymbolKey::parse(c.key()).ok()?.descriptors().last() {
                Some(Descriptor::Parameter(n)) => Some((c.range(), n.clone())),
                _ => None,
            },
        )
        .collect();
    found.sort();
    found.into_iter().map(|(_, n)| n).collect()
}

/// Declared types of the parameter entities, in declaration order: the
/// target keys of their `DeclaredType` relations. Overloads that share
/// parameter names are told apart by them.
fn parameter_types(e: EntityRef<'_>) -> Vec<Vec<String>> {
    let mut found: Vec<(Option<model_core::Range>, Vec<String>)> = e
        .children()
        .filter(|c| {
            matches!(
                SymbolKey::parse(c.key())
                    .ok()
                    .as_ref()
                    .and_then(|k| k.descriptors().last()),
                Some(Descriptor::Parameter(_))
            )
        })
        .map(|c| {
            let mut types: Vec<String> = c
                .outgoing()
                .filter(|r| *r.kind() == model_core::RelationKind::DeclaredType)
                .map(|r| r.to().key().to_string())
                .collect();
            types.sort();
            (c.range(), types)
        })
        .collect();
    found.sort();
    found.into_iter().map(|(_, t)| t).collect()
}

/// Props without the fingerprint family, which has its own comparison.
fn identity_props(p: &Props) -> impl Iterator<Item = (&String, &Value)> {
    p.iter().filter(|(k, _)| !k.starts_with("src."))
}

fn props_equal(a: &Props, b: &Props) -> bool {
    identity_props(a).eq(identity_props(b))
}

fn fingerprint_differs(a: &Props, b: &Props) -> bool {
    matches!((a.get("src.fp"), b.get("src.fp")), (Some(x), Some(y)) if x != y)
}

/// Lexicographic cost of pairing two members of a group.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Cost {
    /// 1 unless the parents are matched to each other (checked first, so a
    /// container assignment decides its members).
    parent: u8,
    parameters: u8,
    parameter_types: u8,
    props: u8,
    fingerprint: u8,
    order: usize,
}

struct Member<'m> {
    key: &'m str,
    parameters: Vec<String>,
    parameter_types: Vec<Vec<String>>,
    e: EntityRef<'m>,
    rank: usize,
}

fn members<'m>(nodes: &[Node<'m>]) -> Vec<Member<'m>> {
    nodes
        .iter()
        .map(|n| Member {
            key: n.e.key(),
            parameters: parameters(n.e),
            parameter_types: parameter_types(n.e),
            e: n.e,
            rank: n.rank,
        })
        .collect()
}

fn cost(b: &Member<'_>, a: &Member<'_>, matched: &HashMap<String, String>) -> Cost {
    let parent = match (b.e.parent(), a.e.parent()) {
        (None, None) => 0,
        (Some(bp), Some(ap)) => {
            u8::from(matched.get(bp.key()).map(String::as_str) != Some(ap.key()))
        }
        _ => 1,
    };
    Cost {
        parent,
        parameters: u8::from(b.parameters != a.parameters),
        parameter_types: u8::from(b.parameter_types != a.parameter_types),
        props: u8::from(!props_equal(b.e.props(), a.e.props())),
        fingerprint: u8::from(fingerprint_differs(b.e.props(), a.e.props())),
        order: b.rank.abs_diff(a.rank),
    }
}

fn reason(c: Cost) -> &'static str {
    if c.parent != 0 {
        "parent differs"
    } else if c.parameters != 0 {
        "parameters differ"
    } else if c.parameter_types != 0 {
        "parameter types differ"
    } else if c.props != 0 {
        "props differ"
    } else if c.fingerprint != 0 {
        "fingerprint differs"
    } else {
        "declaration order"
    }
}

pub(crate) fn match_models(before: &Model, after: &Model, opts: &DiffOptions) -> Matching {
    let mut left = groups(before, opts);
    let mut right = groups(after, opts);
    let descriptors_only = KeyRules::default();

    let mut pairs: Vec<Pair> = Vec::new();
    let mut removed: Vec<String> = Vec::new();
    let mut added: Vec<String> = Vec::new();
    let mut aliases: Vec<AliasBroken> = Vec::new();

    // Outer groups first: their pairs decide the assignment of their members.
    let mut group_keys: Vec<(usize, String)> = left
        .iter()
        .filter(|(k, _)| right.contains_key(*k))
        .map(|(k, nodes)| (nodes[0].e.ancestors().count(), k.clone()))
        .collect();
    group_keys.sort();
    let mut matched: HashMap<String, String> = HashMap::new();
    for (_, gk) in group_keys {
        let (Some(l), Some(r)) = (left.remove(&gk), right.remove(&gk)) else {
            continue;
        };
        let single = l.len() == 1 && r.len() == 1;
        let (lm, rm) = if single {
            (Vec::new(), Vec::new())
        } else {
            (members(&l), members(&r))
        };
        let mut assigned: Vec<(&str, &str)> = Vec::new();
        if single {
            assigned.push((l[0].e.key(), r[0].e.key()));
        } else {
            let mut all: Vec<(Cost, usize, usize)> = Vec::with_capacity(lm.len() * rm.len());
            for (i, b) in lm.iter().enumerate() {
                for (j, a) in rm.iter().enumerate() {
                    all.push((cost(b, a, &matched), i, j));
                }
            }
            all.sort_by(|x, y| {
                x.0.cmp(&y.0)
                    .then_with(|| lm[x.1].key.cmp(lm[y.1].key))
                    .then_with(|| rm[x.2].key.cmp(rm[y.2].key))
            });
            let mut used_b = vec![false; lm.len()];
            let mut used_a = vec![false; rm.len()];
            for (_, i, j) in all {
                if !used_b[i] && !used_a[j] {
                    used_b[i] = true;
                    used_a[j] = true;
                    assigned.push((lm[i].key, rm[j].key));
                }
            }
            // Exact-key twins the assignment separated.
            let by_key: HashMap<&str, &Member<'_>> = rm.iter().map(|m| (m.key, m)).collect();
            let partner: HashMap<&str, &str> = assigned.iter().copied().collect();
            for b in &lm {
                let Some(twin) = by_key.get(b.key) else {
                    continue;
                };
                let rematched = partner.get(b.key).copied();
                if rematched != Some(twin.key) {
                    aliases.push(AliasBroken {
                        key: b.key.to_string(),
                        reason: reason(cost(b, twin, &matched)).to_string(),
                        rematched: rematched.map(String::from),
                    });
                }
            }
        }
        let paired_b: HashSet<&str> = assigned.iter().map(|(b, _)| *b).collect();
        let paired_a: HashSet<&str> = assigned.iter().map(|(_, a)| *a).collect();
        removed.extend(
            l.iter()
                .map(|n| n.e.key())
                .filter(|k| !paired_b.contains(k))
                .map(String::from),
        );
        added.extend(
            r.iter()
                .map(|n| n.e.key())
                .filter(|k| !paired_a.contains(k))
                .map(String::from),
        );
        for (b, a) in assigned {
            let basis = if b == a {
                Basis::ExactKey
            } else if !single {
                Basis::GroupAssigned
            } else if descriptors_only.group_key(b) == descriptors_only.group_key(a) {
                Basis::SameDescriptors
            } else {
                Basis::NormalisedKey
            };
            matched.insert(b.to_string(), a.to_string());
            pairs.push(Pair {
                before: b.to_string(),
                after: a.to_string(),
                basis,
            });
        }
    }
    removed.extend(left.values().flatten().map(|n| n.e.key().to_string()));
    added.extend(right.values().flatten().map(|n| n.e.key().to_string()));

    pairs.sort_by(|x, y| x.before.cmp(&y.before));
    removed.sort();
    added.sort();
    aliases.sort_by(|x, y| x.key.cmp(&y.key));
    Matching {
        pairs,
        removed,
        added,
        aliases_broken: aliases,
    }
}
