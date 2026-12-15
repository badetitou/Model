//! Extract a type from another and inline one into another, shared by
//! `extract-type` and `inline-type` (design §3.4): a type receives at least
//! two members from one matched type, which now refers to it (or the inverse).
//!
//! Members are paired by name and body fingerprint among the unmatched
//! entities; the pairs are relocations like a move-member step's, so their
//! edits and the references that follow come from the same code. A step is
//! never `exact`: nothing proves the rest of the types did not change.

use std::collections::{BTreeMap, BTreeSet};

use model_core::{Provenance, RelationKind};
use model_diff::Facts;

use super::cx::{DetectCx, descendants};
use super::members::{
    self, Body, Mem, PairView, Relocation, ancestor_fingerprints, new_entity, worst_body,
};
use super::tier2::weakest;
use super::types::{
    Binding, Candidate, Check, Confidence, Edit, Evidence, Explained, OperatorId, RoleClass,
    RoleSpec, Side,
};

/// Members a type must receive for the step to be reported.
const MIN_MEMBERS: usize = 2;

/// Relation kinds that make one type refer to another.
const REFERS: [RelationKind; 4] = [
    RelationKind::DeclaredType,
    RelationKind::References,
    RelationKind::Calls,
    RelationKind::Accesses,
];

pub static EXTRACT_ROLES: [RoleSpec; 6] = [
    RoleSpec {
        name: "from",
        side: Side::Before,
        accepts: RoleClass::Type,
        many: false,
    },
    RoleSpec {
        name: "from_after",
        side: Side::After,
        accepts: RoleClass::Type,
        many: false,
    },
    RoleSpec {
        name: "extracted",
        side: Side::After,
        accepts: RoleClass::Type,
        many: false,
    },
    RoleSpec {
        name: "moved",
        side: Side::Before,
        accepts: RoleClass::Callable,
        many: true,
    },
    RoleSpec {
        name: "moved_to",
        side: Side::After,
        accepts: RoleClass::Callable,
        many: true,
    },
    RoleSpec {
        name: "links",
        side: Side::After,
        accepts: RoleClass::Variable,
        many: true,
    },
];

pub static INLINE_ROLES: [RoleSpec; 6] = [
    RoleSpec {
        name: "inlined",
        side: Side::Before,
        accepts: RoleClass::Type,
        many: false,
    },
    RoleSpec {
        name: "into",
        side: Side::Before,
        accepts: RoleClass::Type,
        many: false,
    },
    RoleSpec {
        name: "into_after",
        side: Side::After,
        accepts: RoleClass::Type,
        many: false,
    },
    RoleSpec {
        name: "moved",
        side: Side::Before,
        accepts: RoleClass::Callable,
        many: true,
    },
    RoleSpec {
        name: "moved_to",
        side: Side::After,
        accepts: RoleClass::Callable,
        many: true,
    },
    RoleSpec {
        name: "links",
        side: Side::Before,
        accepts: RoleClass::Variable,
        many: true,
    },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dir {
    Extract,
    Inline,
}

impl Dir {
    /// The role of the type that appears (extract) or disappears (inline).
    fn other(self) -> &'static str {
        match self {
            Dir::Extract => "extracted",
            Dir::Inline => "inlined",
        }
    }
    fn owner(self) -> &'static str {
        match self {
            Dir::Extract => "from",
            Dir::Inline => "into",
        }
    }
    fn owner_after(self) -> &'static str {
        match self {
            Dir::Extract => "from_after",
            Dir::Inline => "into_after",
        }
    }
}

#[derive(Debug, Clone)]
struct Carried {
    b: Mem,
    a: Mem,
    body: Body,
}

/// Members of unmatched `from_b` (before) that reappear in unmatched or
/// matched `to_a` (after), by name and class, when the name is unique on both
/// sides and the pair is plausible.
fn carried(cx: &DetectCx<'_>, from_b: &str, to_a: &str) -> Vec<Carried> {
    let before: Vec<Mem> = members::unmatched(cx, Side::Before)
        .into_iter()
        .filter(|m| m.owner == from_b)
        .collect();
    let after: Vec<Mem> = members::unmatched(cx, Side::After)
        .into_iter()
        .filter(|m| m.owner == to_a)
        .collect();
    let mut out = Vec::new();
    for b in &before {
        let same = |m: &&Mem| m.name == b.name && m.class == b.class;
        let (mut bs, mut as_) = (before.iter().filter(same), after.iter().filter(same));
        let (Some(_), None, Some(a), None) = (bs.next(), bs.next(), as_.next(), as_.next()) else {
            continue;
        };
        let Some(view) = PairView::new(cx, &b.key, &a.key) else {
            continue;
        };
        if view.plausible() {
            out.push(Carried {
                b: b.clone(),
                a: a.clone(),
                body: view.body,
            });
        }
    }
    out.sort_by(|x, y| x.b.key.cmp(&y.b.key));
    out
}

fn is_type(cx: &DetectCx<'_>, facts: &dyn Facts, key: &str) -> bool {
    facts
        .entity(key)
        .is_some_and(|e| !e.external && cx.role_class(&e) == RoleClass::Type)
}

/// `root` and everything under it.
fn subtree(facts: &dyn Facts, root: &str) -> BTreeSet<String> {
    std::iter::once(root.to_string())
        .chain(descendants(facts, root))
        .collect()
}

/// What ties the two types together, on one side's facts: relations from
/// inside `owner` to inside `other`, the members of `owner` that exist only
/// for that (`added_or_removed` holds the unmatched ones) and the weakest
/// provenance.
struct Tie {
    links: Vec<String>,
    provenance: Option<Provenance>,
    /// `(from, kind, to)` of relations from a matched entity of `owner`.
    from_matched: Vec<(String, RelationKind, String)>,
}

fn tie(
    facts: &dyn Facts,
    owner: &str,
    other: &str,
    unmatched: &BTreeSet<String>,
    carried: &BTreeSet<String>,
) -> Tie {
    let outside = subtree(facts, other);
    let inside: BTreeSet<String> = subtree(facts, owner)
        .into_iter()
        .filter(|k| !outside.contains(k))
        .collect();
    let mut links = BTreeSet::new();
    let mut from_matched = Vec::new();
    let mut provs = Vec::new();
    for to in &outside {
        for r in facts
            .incoming(to, None)
            .filter(|r| REFERS.contains(r.kind))
            .collect::<Vec<_>>()
        {
            if !inside.contains(r.other) || carried.contains(r.other) {
                continue;
            }
            provs.push(r.provenance);
            if r.other == owner {
                continue;
            }
            // The member of the owner that holds the reference.
            let mut holder = r.other.to_string();
            while let Some(p) = facts
                .entity(&holder)
                .and_then(|e| e.parent.map(String::from))
            {
                if p == owner {
                    break;
                }
                holder = p;
            }
            if unmatched.contains(&holder) {
                links.insert(holder);
            } else if holder != owner {
                from_matched.push((r.other.to_string(), r.kind.clone(), to.clone()));
            }
        }
    }
    from_matched.sort_by(|x, y| (&x.0, x.1.as_str(), &x.2).cmp(&(&y.0, y.1.as_str(), &y.2)));
    from_matched.dedup();
    Tie {
        links: links.into_iter().collect(),
        provenance: weakest(provs.into_iter()),
        from_matched,
    }
}

struct Split {
    dir: Dir,
    owner_b: String,
    owner_a: String,
    other: String,
    carried: Vec<Carried>,
    tie: Tie,
    /// The new type inherits the old one (extract subclass).
    subtype: bool,
}

fn candidates(cx: &DetectCx<'_>, dir: Dir) -> Vec<Split> {
    let (unmatched_other, facts_other): (&BTreeSet<String>, &dyn Facts) = match dir {
        Dir::Extract => (&cx.state.unmatched_after, cx.after),
        Dir::Inline => (&cx.state.unmatched_before, cx.before),
    };
    let before = members::unmatched(cx, Side::Before);
    let after = members::unmatched(cx, Side::After);
    let (owned, others): (&Vec<Mem>, &Vec<Mem>) = match dir {
        Dir::Extract => (&after, &before),
        Dir::Inline => (&before, &after),
    };
    // Members of the appearing / disappearing type, by owner.
    let mut by_owner: BTreeMap<&str, Vec<&Mem>> = BTreeMap::new();
    for m in owned {
        by_owner.entry(m.owner.as_str()).or_default().push(m);
    }
    let mut named: BTreeMap<(RoleClass, &str), Vec<&Mem>> = BTreeMap::new();
    for m in others {
        named.entry((m.class, m.name.as_str())).or_default().push(m);
    }
    let mut out = Vec::new();
    for (t, ms) in by_owner {
        if ms.len() < MIN_MEMBERS || !unmatched_other.contains(t) || !is_type(cx, facts_other, t) {
            continue;
        }
        // The matched type the members come from (or go to).
        let mut owners: BTreeSet<&str> = BTreeSet::new();
        for m in &ms {
            for o in named.get(&(m.class, m.name.as_str())).into_iter().flatten() {
                owners.insert(o.owner.as_str());
            }
        }
        for o in owners {
            let (owner_b, owner_a, other) = match dir {
                Dir::Extract => {
                    let Some(oa) = cx.state.pairs.get(o) else {
                        continue;
                    };
                    (o.to_string(), oa.clone(), t.to_string())
                }
                Dir::Inline => {
                    let Some(ob) = cx.state.reverse.get(o) else {
                        continue;
                    };
                    (ob.clone(), o.to_string(), t.to_string())
                }
            };
            let matched_owner = match dir {
                Dir::Extract => is_type(cx, cx.before, &owner_b),
                Dir::Inline => is_type(cx, cx.after, &owner_a),
            };
            if !matched_owner {
                continue;
            }
            let pairs = match dir {
                Dir::Extract => carried(cx, &owner_b, &other),
                Dir::Inline => carried(cx, &other, &owner_a),
            };
            if pairs.len() < MIN_MEMBERS {
                continue;
            }
            let moved: BTreeSet<String> = pairs
                .iter()
                .flat_map(|c| match dir {
                    Dir::Extract => subtree(cx.before, &c.b.key),
                    Dir::Inline => subtree(cx.before, &c.b.key),
                })
                .collect();
            let tie = match dir {
                Dir::Extract => tie(
                    cx.after,
                    &owner_a,
                    &other,
                    &cx.state.unmatched_after,
                    &BTreeSet::new(),
                ),
                Dir::Inline => tie(
                    cx.before,
                    &owner_b,
                    &other,
                    &cx.state.unmatched_before,
                    &moved,
                ),
            };
            let subtype = dir == Dir::Extract
                && cx.after.outgoing(&other, None).any(|r| {
                    matches!(r.kind, RelationKind::Inherits | RelationKind::Implements)
                        && r.other == owner_a
                });
            out.push(Split {
                dir,
                owner_b,
                owner_a,
                other,
                carried: pairs,
                tie,
                subtype,
            });
        }
    }
    out.sort_by(|a, b| (&a.other, &a.owner_b).cmp(&(&b.other, &b.owner_b)));
    out
}

pub fn detect(cx: &DetectCx<'_>, op: OperatorId, dir: Dir) -> Vec<Candidate> {
    candidates(cx, dir)
        .into_iter()
        .map(|s| {
            // Fields have no body: only callables vouch for the content.
            let body = worst_body(
                s.carried
                    .iter()
                    .filter(|c| c.b.class == RoleClass::Callable)
                    .map(|c| c.body),
            )
            .filter(|_| s.carried.iter().any(|c| c.b.class == RoleClass::Callable));
            let linked = !s.tie.links.is_empty() || s.tie.provenance.is_some();
            let mut evidence = vec![Evidence::counted(
                "members_moved",
                s.carried.len(),
                s.carried.len(),
            )];
            if let Some(e) = body.and_then(Body::evidence) {
                evidence.push(e);
            }
            if linked {
                let mut e = Evidence::counted(
                    match dir {
                        Dir::Extract => "reference_to_extracted_type",
                        Dir::Inline => "reference_to_inlined_type",
                    },
                    s.tie.links.len().max(1),
                    s.tie.links.len().max(1),
                );
                if let Some(p) = s.tie.provenance {
                    e = e.with_provenance(p);
                }
                evidence.push(e);
            }
            if s.subtype {
                evidence.push(Evidence::new("extracted_type_inherits_source"));
            }
            let bodies_ok = matches!(body, Some(Body::Equal | Body::Normalised));
            let (confidence, score) = if bodies_ok && (linked || s.subtype) {
                (Confidence::Likely, 0.7)
            } else {
                (Confidence::Low, 0.4)
            };
            let moved: Vec<String> = s.carried.iter().map(|c| c.b.key.clone()).collect();
            let moved_to: Vec<String> = s.carried.iter().map(|c| c.a.key.clone()).collect();
            let binding = match s.dir {
                Dir::Extract => Binding::new()
                    .with_shared("from", Side::Before, s.owner_b.clone())
                    .with_shared("from_after", Side::After, s.owner_a.clone())
                    .with("extracted", Side::After, s.other.clone()),
                Dir::Inline => Binding::new()
                    .with("inlined", Side::Before, s.other.clone())
                    .with_shared("into", Side::Before, s.owner_b.clone())
                    .with_shared("into_after", Side::After, s.owner_a.clone()),
            }
            .with_many("moved", Side::Before, moved)
            .with_many("moved_to", Side::After, moved_to);
            let binding = if s.tie.links.is_empty() {
                binding
            } else {
                binding.with_many(
                    "links",
                    if dir == Dir::Extract {
                        Side::After
                    } else {
                        Side::Before
                    },
                    s.tie.links.clone(),
                )
            };
            Candidate {
                operator: op,
                binding,
                evidence,
                score,
                confidence,
                approximate: true,
            }
            .normalise()
        })
        .collect()
}

pub fn precondition(state: &dyn Facts, b: &Binding, dir: Dir) -> Check {
    let (Some(t), Some(o)) = (b.first(dir.other()), b.first(dir.owner())) else {
        return Check::Unchecked("binding has no types");
    };
    let mut failed = Vec::new();
    for k in b.get("moved") {
        if state.entity(k).is_none() {
            failed.push(format!("member `{k}` does not exist"));
        }
    }
    if state.entity(o).is_none() {
        failed.push(format!("type `{o}` does not exist"));
    }
    match dir {
        Dir::Extract if state.entity(t).is_some() => {
            failed.push(format!("type `{t}` already exists"));
        }
        Dir::Inline if state.entity(t).is_none() => {
            failed.push(format!("type `{t}` does not exist"));
        }
        _ => {}
    }
    if failed.is_empty() {
        Check::Held
    } else {
        Check::Failed(failed)
    }
}

pub fn postcondition(after: &dyn Facts, b: &Binding, dir: Dir) -> Check {
    let Some(t) = b.first(dir.other()) else {
        return Check::Unchecked("binding has no type");
    };
    let mut failed = Vec::new();
    let holder = match dir {
        Dir::Extract => Some(t),
        Dir::Inline => b.first(dir.owner_after()),
    };
    for k in b.get("moved_to") {
        match after.entity(k) {
            None => failed.push(format!("member `{k}` does not exist")),
            Some(e) if holder.is_some() && e.parent != holder => {
                failed.push(format!(
                    "member `{k}` is not under `{}`",
                    holder.unwrap_or("")
                ));
            }
            Some(_) => {}
        }
    }
    match dir {
        Dir::Extract if after.entity(t).is_none() => {
            failed.push(format!("type `{t}` does not exist"));
        }
        Dir::Inline if after.entity(t).is_some() => {
            failed.push(format!("type `{t}` still exists"));
        }
        _ => {}
    }
    if failed.is_empty() {
        Check::Held
    } else {
        Check::Failed(failed)
    }
}

fn relocations(b: &Binding) -> Vec<Relocation> {
    b.get("moved")
        .iter()
        .zip(b.get("moved_to"))
        .map(|(s, t)| Relocation {
            sources: vec![s.clone()],
            targets: vec![t.clone()],
        })
        .collect()
}

/// The entities of the appearing (after) or disappearing (before) type that
/// no carried member covers.
fn leftovers(cx: &DetectCx<'_>, b: &Binding, dir: Dir) -> Vec<String> {
    let Some(t) = b.first(dir.other()) else {
        return Vec::new();
    };
    let (facts, unmatched, covered): (&dyn Facts, &BTreeSet<String>, &[String]) = match dir {
        Dir::Extract => (cx.after, &cx.state.unmatched_after, b.get("moved_to")),
        Dir::Inline => (cx.before, &cx.state.unmatched_before, b.get("moved")),
    };
    let links = b.get("links");
    subtree(facts, t)
        .into_iter()
        .filter(|k| k != t && unmatched.contains(k))
        .filter(|k| !covered.iter().any(|c| k.starts_with(c.as_str())))
        .filter(|k| !links.iter().any(|l| k.starts_with(l.as_str())))
        .collect()
}

/// The link members and what is under them.
fn link_subtrees(cx: &DetectCx<'_>, b: &Binding, dir: Dir) -> Vec<String> {
    let facts: &dyn Facts = match dir {
        Dir::Extract => cx.after,
        Dir::Inline => cx.before,
    };
    b.get("links")
        .iter()
        .flat_map(|l| subtree(facts, l))
        .collect()
}

/// Relations from matched entities of the owner into the extracted type:
/// new edges the rekey of the moved members does not retarget.
fn delegations(cx: &DetectCx<'_>, b: &Binding) -> Vec<(String, RelationKind, String)> {
    let (Some(t), Some(oa)) = (b.first("extracted"), b.first("from_after")) else {
        return Vec::new();
    };
    let carried: BTreeSet<String> = b.get("moved_to").iter().cloned().collect();
    let t = tie(cx.after, oa, t, &cx.state.unmatched_after, &carried);
    t.from_matched
        .into_iter()
        .filter(|(from, kind, to)| {
            // New in the delta, and from a matched entity.
            cx.state.reverse.contains_key(from)
                && cx
                    .diff
                    .delta
                    .relations_added
                    .iter()
                    .any(|r| &r.from == from && &r.kind == kind && &r.to == to)
        })
        .collect()
}

pub fn explains(cx: &DetectCx<'_>, b: &Binding, dir: Dir) -> Explained {
    let mut e = Explained::default();
    let Some(t) = b.first(dir.other()) else {
        return e;
    };
    match dir {
        Dir::Extract => e.added(t),
        Dir::Inline => e.removed(t),
    }
    for k in leftovers(cx, b, dir)
        .into_iter()
        .chain(link_subtrees(cx, b, dir))
    {
        match dir {
            Dir::Extract => e.added(&k),
            Dir::Inline => e.removed(&k),
        }
    }
    for r in relocations(b) {
        let ex = r.explained(cx);
        e.items.extend(ex.items);
        e.shared.extend(ex.shared);
    }
    if dir == Dir::Extract {
        for (from, kind, to) in delegations(cx, b) {
            e.relation_added(&from, &kind, &to);
        }
    }
    let mut sink = Vec::new();
    owner_fingerprints(cx, b, dir, &mut e, &mut sink);
    e
}

/// The owner type's own tokens change with the members it gains or loses and
/// with the links; they are not an edit of its own body.
fn owner_fingerprints(
    cx: &DetectCx<'_>,
    b: &Binding,
    dir: Dir,
    ex: &mut Explained,
    edits: &mut Vec<Edit>,
) {
    let (Some(ob), Some(oa)) = (b.first(dir.owner()), b.first(dir.owner_after())) else {
        return;
    };
    let moved: BTreeSet<&str> = b
        .get("moved")
        .iter()
        .chain(b.get("moved_to"))
        .chain(b.get("links"))
        .map(String::as_str)
        .collect();
    ancestor_fingerprints(cx, ob, oa, &moved, ex, edits);
}

pub fn edits(cx: &DetectCx<'_>, b: &Binding, dir: Dir) -> Vec<Edit> {
    let mut edits = Vec::new();
    let Some(t) = b.first(dir.other()) else {
        return edits;
    };
    match dir {
        Dir::Extract => {
            for k in std::iter::once(t.to_string())
                .chain(leftovers(cx, b, dir))
                .chain(link_subtrees(cx, b, dir))
            {
                if let Some(entity) = new_entity(cx.after, &k) {
                    edits.push(Edit::Add { key: k, entity });
                }
            }
        }
        Dir::Inline => {
            for k in std::iter::once(t.to_string())
                .chain(leftovers(cx, b, dir))
                .chain(link_subtrees(cx, b, dir))
            {
                edits.push(Edit::Remove { key: k });
            }
        }
    }
    for r in relocations(b) {
        edits.extend(r.edits(cx));
    }
    if dir == Dir::Extract {
        for (from, kind, to) in delegations(cx, b) {
            let origin = cx.state.reverse.get(&from).cloned().unwrap_or(from);
            edits.push(Edit::AddRelation {
                from: origin,
                kind,
                to,
            });
        }
    }
    let mut sink = Explained::default();
    owner_fingerprints(cx, b, dir, &mut sink, &mut edits);
    edits
}

pub fn inverse(b: &Binding, dir: Dir, other_op: OperatorId) -> Option<(OperatorId, Binding)> {
    let t = b.first(dir.other())?;
    let (o, oa) = (b.first(dir.owner())?, b.first(dir.owner_after())?);
    let moved = b.get("moved").to_vec();
    let moved_to = b.get("moved_to").to_vec();
    let inv = match dir {
        Dir::Extract => Binding::new()
            .with("inlined", Side::Before, t)
            .with_shared("into", Side::Before, oa)
            .with_shared("into_after", Side::After, o),
        Dir::Inline => Binding::new()
            .with_shared("from", Side::Before, oa)
            .with_shared("from_after", Side::After, o)
            .with("extracted", Side::After, t),
    };
    Some((
        other_op,
        inv.with_many("moved", Side::Before, moved_to)
            .with_many("moved_to", Side::After, moved),
    ))
}

pub const EXTRACT_REASON: &str =
    "type extraction: the moved members are checked by fingerprint, the callers are not";
pub const INLINE_REASON: &str =
    "type inlining: the moved members are checked by fingerprint, the callers are not";
