//! Shared analysis behind the member-level operators (renames, moves,
//! pull-ups and push-downs of callables and variables, signatures, supertypes
//! and the changes of props and declared types): which unmatched members
//! look alike, what their bodies and signatures say, how types relate and
//! what a step explains and edits. Everything reads the context; nothing is
//! language specific: roles and signatures come from the profiles.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use model_core::{EntityKind, Fingerprint, Provenance, RelationKind, Value};
use model_diff::{EntityFacts, Facts};

use super::behaviour::{self, RefStats};
use super::cx::{DetectCx, descendants};
use super::types::{
    Binding, Candidate, Check, Confidence, Edit, Evidence, Explained, NewEntity, OperatorId,
    RoleClass, Side,
};
use crate::profile::{FingerprintSpec, Profile, SignatureSource};
use crate::props;

/// Candidates tried per member (a safety valve on pathological blocks of
/// identical members).
const BLOCK_LIMIT: usize = 64;

/// SimHash similarity from which two bodies count as similar.
pub const SIMILAR: f64 = 0.8;

/// Relations of one kind-set: `(kind, other end, provenance)`.
pub type Relations = Vec<(RelationKind, String, Provenance)>;

/// A member (callable or variable) found among the unmatched entities.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mem {
    pub key: String,
    pub name: String,
    pub owner: String,
    pub class: RoleClass,
    pub kind_name: String,
}

pub fn int(v: Option<&Value>) -> Option<i64> {
    match v {
        Some(Value::Int(i)) => Some(*i),
        _ => None,
    }
}

fn round(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

/// What the fingerprints of two bodies say.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Body {
    /// Token-identical.
    Equal,
    /// Identical modulo identifier renamings.
    Normalised,
    /// Similar by SimHash.
    Similar(f64),
    /// Both fingerprinted, and nothing close.
    Different,
    /// At least one side has no fingerprint.
    Unknown,
}

impl Body {
    pub fn of(b: &EntityFacts<'_>, a: &EntityFacts<'_>) -> Body {
        let (Some(p), Some(q)) = (int(b.props.get(props::FP)), int(a.props.get(props::FP))) else {
            return Body::Unknown;
        };
        if p == q {
            return Body::Equal;
        }
        if let (Some(x), Some(y)) = (int(b.props.get(props::FPN)), int(a.props.get(props::FPN)))
            && x == y
        {
            return Body::Normalised;
        }
        if let (Some(x), Some(y)) = (int(b.props.get(props::SIM)), int(a.props.get(props::SIM))) {
            let s = 1.0 - f64::from(Fingerprint::distance(x as u64, y as u64)) / 64.0;
            if s >= SIMILAR {
                return Body::Similar(s);
            }
        }
        Body::Different
    }

    /// Ranking among bodies: a better body beats a worse one.
    pub fn tier(self) -> u8 {
        match self {
            Body::Equal => 3,
            Body::Normalised => 2,
            Body::Similar(_) => 1,
            Body::Different | Body::Unknown => 0,
        }
    }

    pub fn evidence(self) -> Option<Evidence> {
        match self {
            Body::Equal => Some(Evidence::counted("fingerprints_equal", 1, 1)),
            Body::Normalised => Some(Evidence::new("fingerprints_equal_modulo_names")),
            Body::Similar(s) => Some(Evidence::valued("fingerprint_similar", round(s))),
            Body::Different => Some(Evidence::new("fingerprints_differ")),
            Body::Unknown => None,
        }
    }
}

/// The confidence a body gives a candidate: `(confidence, approximate, score)`;
/// `None` when the bodies rule it out. `unknown` is what a missing
/// fingerprint is worth.
pub fn body_confidence(
    body: Body,
    unknown: Confidence,
    ambiguous: bool,
) -> Option<(Confidence, bool, f64)> {
    let (c, approx, score) = match body {
        Body::Equal => (Confidence::Likely, false, 0.95),
        Body::Normalised => (Confidence::Likely, true, 0.8),
        Body::Similar(_) => (Confidence::Low, true, 0.55),
        Body::Unknown => (unknown, true, 0.4),
        Body::Different => return None,
    };
    if ambiguous {
        return match body {
            Body::Equal | Body::Normalised => Some((Confidence::Low, true, score * 0.5)),
            _ => None,
        };
    }
    Some((c, approx, score))
}

/// Applies what resolved references say to a confidence: every reference of
/// the old entity reaching the new one lets an equal body be `exact`, a lost
/// reference caps it at `low`.
pub fn with_references(
    confidence: Confidence,
    body: Body,
    stats: &RefStats,
    ambiguous: bool,
    approximate: &mut bool,
) -> Confidence {
    if stats.strong_lost > 0 {
        return confidence.min(Confidence::Low);
    }
    if body == Body::Equal
        && !ambiguous
        && stats.strong_total > 0
        && confidence == Confidence::Likely
    {
        *approximate = false;
        return Confidence::Exact;
    }
    confidence
}

/// The number of parameters of a callable: parameter entities, or the
/// separators of its name when the profile reads the arity there; `None` when
/// the language has no signature fact.
pub fn arity(facts: &dyn Facts, profile: &Profile, e: &EntityFacts<'_>) -> Option<usize> {
    match &profile.signature.source {
        SignatureSource::Parameters => Some(params(facts, profile, e.key).len()),
        SignatureSource::ArityFromName(sep) => Some(e.name.matches(sep.as_str()).count()),
        SignatureSource::None => None,
    }
}

fn profile_of<'a>(cx: &'a DetectCx<'_>, e: &EntityFacts<'_>) -> &'a Profile {
    cx.profiles.get(e.language)
}

/// Members among the unmatched entities of a side: callables and variables
/// that are neither constructors, parameters, locals nor annotations, with
/// the entity that holds them.
pub fn unmatched(cx: &DetectCx<'_>, side: Side) -> Vec<Mem> {
    let (set, facts) = match side {
        Side::After => (&cx.state.unmatched_after, cx.after),
        _ => (&cx.state.unmatched_before, cx.before),
    };
    set.iter()
        .filter_map(|k| member(cx, facts, k))
        .collect::<Vec<_>>()
}

/// The member `key` is, when it is one.
pub fn member(cx: &DetectCx<'_>, facts: &dyn Facts, key: &str) -> Option<Mem> {
    let e = facts.entity(key)?;
    let owner = e.parent?;
    if e.external || e.kind == EntityKind::Constructor {
        return None;
    }
    let class = cx.role_class(&e);
    if !matches!(class, RoleClass::Callable | RoleClass::Variable) {
        return None;
    }
    let p = profile_of(cx, &e);
    let named = |kinds: &[String]| kinds.iter().any(|k| k == e.kind_name);
    if named(&p.roles.parameter) || named(&p.roles.local) || named(&p.roles.annotation) {
        return None;
    }
    Some(Mem {
        key: key.to_string(),
        name: e.name.to_string(),
        owner: owner.to_string(),
        class,
        kind_name: e.kind_name.to_string(),
    })
}

/// A parameter entity of a callable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Param {
    pub key: String,
    pub name: String,
}

/// The parameters of `callable`, in declaration order.
pub fn params(facts: &dyn Facts, profile: &Profile, callable: &str) -> Vec<Param> {
    let mut found: Vec<(Option<model_core::Range>, String, String)> = facts
        .children(callable)
        .filter_map(|k| {
            let e = facts.entity(k)?;
            profile
                .roles
                .parameter
                .iter()
                .any(|n| n == e.kind_name)
                .then(|| (e.range, k.to_string(), e.name.to_string()))
        })
        .collect();
    found.sort();
    found
        .into_iter()
        .map(|(_, key, name)| Param { key, name })
        .collect()
}

/// Where a pair's signatures agree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signature {
    /// Parameter entities with the same names.
    ParameterNames,
    /// Parameter entities, same count.
    ParameterCount,
    /// Same arity read from the name.
    Arity,
    /// The language states no signature.
    NoFact,
}

impl Signature {
    pub fn evidence(self) -> Option<Evidence> {
        match self {
            Signature::ParameterNames => Some(Evidence::new("parameters_equal")),
            Signature::ParameterCount => Some(Evidence::new("parameter_count_equal")),
            Signature::Arity => Some(Evidence::new("arity_equal")),
            Signature::NoFact => None,
        }
    }
}

/// The agreement of two callables' signatures; `None` when they disagree.
pub fn signature(cx: &DetectCx<'_>, b: &EntityFacts<'_>, a: &EntityFacts<'_>) -> Option<Signature> {
    let p = profile_of(cx, b);
    match &p.signature.source {
        SignatureSource::Parameters => {
            let (pb, pa) = (params(cx.before, p, b.key), params(cx.after, p, a.key));
            if pb.len() != pa.len() {
                return None;
            }
            let names = |v: &[Param]| v.iter().map(|x| x.name.clone()).collect::<Vec<_>>();
            Some(if names(&pb) == names(&pa) {
                Signature::ParameterNames
            } else {
                Signature::ParameterCount
            })
        }
        SignatureSource::ArityFromName(sep) => (b.name.matches(sep.as_str()).count()
            == a.name.matches(sep.as_str()).count())
        .then_some(Signature::Arity),
        SignatureSource::None => Some(Signature::NoFact),
    }
}

/// The declared types of an entity, with the provenance of the relation.
pub fn declared_types(facts: &dyn Facts, key: &str) -> Vec<(String, Provenance)> {
    let mut v: Vec<(String, Provenance)> = facts
        .outgoing(key, Some(&RelationKind::DeclaredType))
        .map(|r| (r.other.to_string(), r.provenance))
        .collect();
    v.sort();
    v
}

/// `Some(true)` when both entities declare the same types (under the
/// matching), `Some(false)` when they declare different ones, `None` when a
/// side declares nothing.
pub fn same_declared_types(cx: &DetectCx<'_>, b: &str, a: &str) -> Option<bool> {
    let (tb, ta) = (declared_types(cx.before, b), declared_types(cx.after, a));
    if tb.is_empty() || ta.is_empty() {
        return None;
    }
    let image = |t: &str| {
        cx.state
            .pairs
            .get(t)
            .cloned()
            .unwrap_or_else(|| cx.state.rewrite(t))
    };
    let left: BTreeSet<String> = tb.iter().map(|(t, _)| image(t)).collect();
    let right: BTreeSet<String> = ta.into_iter().map(|(t, _)| t).collect();
    Some(left == right)
}

/// Where a type sits in a hierarchy: the transitive supertypes of `key` with
/// the weakest provenance along the path.
pub fn supertypes(facts: &dyn Facts, key: &str) -> BTreeMap<String, Provenance> {
    fn rank(p: Provenance) -> u8 {
        match p {
            Provenance::Scip => 3,
            Provenance::Frontend => 2,
            Provenance::TreeSitter => 1,
            Provenance::Derived => 0,
        }
    }
    let mut out: BTreeMap<String, Provenance> = BTreeMap::new();
    let mut queue: VecDeque<(String, Option<Provenance>)> = VecDeque::new();
    queue.push_back((key.to_string(), None));
    while let Some((k, via)) = queue.pop_front() {
        for kind in [RelationKind::Inherits, RelationKind::Implements] {
            let next: Vec<(String, Provenance)> = facts
                .outgoing(&k, Some(&kind))
                .map(|r| (r.other.to_string(), r.provenance))
                .collect();
            for (to, p) in next {
                let weakest = match via {
                    Some(v) if rank(v) < rank(p) => v,
                    _ => p,
                };
                if to != key && !out.contains_key(&to) {
                    out.insert(to.clone(), weakest);
                    queue.push_back((to, Some(weakest)));
                }
            }
        }
    }
    out
}

/// `upper` is a supertype of `lower`, in `before` (both before keys) or in
/// `after` (both after keys); the provenance of the declaration says how
/// much to trust it.
pub fn related(
    cx: &DetectCx<'_>,
    upper: (Option<&str>, &str),
    lower: (Option<&str>, &str),
) -> Option<Provenance> {
    if let (Some(ub), Some(lb)) = (upper.0, lower.0)
        && let Some(p) = supertypes(cx.before, lb).get(ub)
    {
        return Some(*p);
    }
    supertypes(cx.after, lower.1).get(upper.1).copied()
}

/// The after key of the matched owner of before key `owner`.
pub fn image(cx: &DetectCx<'_>, key: &str) -> Option<String> {
    cx.state.pairs.get(key).cloned()
}

/// The unmatched descendants of `b` (before) and `a` (after) that sit at the
/// same relative path: they follow a step that rekeys `b` to `a`.
pub fn content_pairs(cx: &DetectCx<'_>, b: &str, a: &str) -> Vec<(String, String)> {
    let rel = |facts: &dyn Facts, set: &BTreeSet<String>, root: &str| -> BTreeMap<String, String> {
        let root_gk = facts
            .entity(root)
            .map(|e| cx.group_key(&e))
            .unwrap_or_default();
        descendants(facts, root)
            .into_iter()
            .filter(|k| set.contains(k))
            .filter_map(|k| {
                let gk = facts.entity(&k).map(|e| cx.group_key(&e))?;
                let r = gk.strip_prefix(root_gk.as_str()).unwrap_or(&gk).to_string();
                Some((r, k))
            })
            .collect()
    };
    let left = rel(cx.before, &cx.state.unmatched_before, b);
    let right = rel(cx.after, &cx.state.unmatched_after, a);
    left.into_iter()
        .filter_map(|(r, kb)| right.get(&r).map(|ka| (kb, ka.clone())))
        .collect()
}

/// The facts of an entity to add on replay.
pub fn new_entity(after: &dyn Facts, key: &str) -> Option<NewEntity> {
    let e = after.entity(key)?;
    Some(NewEntity {
        kind: e.kind,
        kind_name: e.kind_name.to_string(),
        name: e.name.to_string(),
        parent: e.parent.map(String::from),
        file: e.file.map(String::from),
        language: e.language.map(String::from),
        external: e.external,
        range: e.range,
        name_range: e.name_range,
        props: e.props.clone(),
    })
}

/// The body-fingerprint props of `after_key`, as edits of `before_key`.
pub(crate) fn fingerprint_edits(cx: &DetectCx<'_>, before_key: &str, after_key: &str) -> Vec<Edit> {
    let Some(a) = cx.after.entity(after_key) else {
        return Vec::new();
    };
    [props::FP, props::FPN, props::SIM, props::TOKENS]
        .into_iter()
        .map(|p| Edit::SetProp {
            key: before_key.to_string(),
            prop: p.to_string(),
            value: a.props.get(p).cloned(),
        })
        .collect()
}

/// Accounts for the body-fingerprint change of the matched pair
/// `(before, after)` itself: its tokens changed because the step changed its
/// declaration, so the change is not a residual.
pub fn own_fingerprint(
    cx: &DetectCx<'_>,
    before: &str,
    after: &str,
    ex: &mut Explained,
    edits: &mut Vec<Edit>,
) {
    let (Some(b), Some(a)) = (cx.before.entity(before), cx.after.entity(after)) else {
        return;
    };
    if let (Some(p), Some(q)) = (int(b.props.get(props::FP)), int(a.props.get(props::FP)))
        && p != q
    {
        ex.shared_fingerprint(before);
        edits.extend(fingerprint_edits(cx, before, after));
    }
}

/// Accounts for the call sites a step updated: a referrer of `before` that
/// now references `after`, whose body changed only by identifiers (the name
/// of the callee), is not a residual.
pub fn caller_fingerprints(
    cx: &DetectCx<'_>,
    before: &str,
    after: &str,
    ex: &mut Explained,
    edits: &mut Vec<Edit>,
) {
    for r in cx.before.incoming(before, None) {
        let Some(image) = cx.state.pairs.get(r.other) else {
            continue;
        };
        if !cx
            .after
            .incoming(after, Some(r.kind))
            .any(|x| x.other == image)
        {
            continue;
        }
        let (Some(be), Some(ae)) = (cx.before.entity(r.other), cx.after.entity(image)) else {
            continue;
        };
        if Body::of(&be, &ae) == Body::Normalised {
            // The caller and the types around it changed by that identifier.
            owner_fingerprints(cx, r.other, image, ex, edits);
        }
    }
}

/// The body token count of an entity (`src.tokens`).
pub fn tokens(e: &EntityFacts<'_>) -> Option<i64> {
    int(e.props.get(props::TOKENS))
}

/// Tokens of an entity that belong to itself and not to a child with a
/// token count: its header, its fields, its braces. A language's placeholder
/// for an empty body is not counted. `None` without counts.
fn overhead(facts: &dyn Facts, e: &EntityFacts<'_>, spec: &FingerprintSpec) -> Option<i64> {
    let mut rest = tokens(e)?;
    let mut members = 0;
    for c in facts.children(e.key) {
        if let Some(t) = facts.entity(c).as_ref().and_then(tokens) {
            rest -= t + i64::from(spec.name_tokens);
            members += 1;
        }
    }
    if members == 0 && e.kind != EntityKind::Method && e.kind != EntityKind::Function {
        rest -= i64::from(spec.empty_body_tokens);
    }
    Some(rest)
}

/// Whether the owner pair `(b, a)` changed in its own body although its own
/// token count did not: a literal, a keyword or an initializer swapped for
/// another of the same length. The hashes of an owner cannot be split into its
/// own part and its members', so this looks for the one case that is certain:
/// the owner's identifier-normalised fingerprint differs while its members
/// (the same ones on both sides, matched one to one) all kept theirs; what
/// changed is then not in a member that has a fingerprint. A member without a
/// fingerprint (a field) is part of the owner's own body here.
fn own_body_edited(
    cx: &DetectCx<'_>,
    b: &EntityFacts<'_>,
    a: &EntityFacts<'_>,
    moved: &BTreeSet<&str>,
) -> bool {
    let (Some(x), Some(y)) = (int(b.props.get(props::FPN)), int(a.props.get(props::FPN))) else {
        return false;
    };
    if x == y {
        return false;
    }
    // Members that left or joined the owner changed its hash by themselves.
    if cx.before.children(b.key).count() != cx.after.children(a.key).count() {
        return false;
    }
    // The members the step renames in place are its own business.
    let (kb, ka): (Vec<&str>, Vec<&str>) = (
        cx.before
            .children(b.key)
            .filter(|c| !moved.contains(c))
            .collect(),
        cx.after
            .children(a.key)
            .filter(|c| !moved.contains(c))
            .collect(),
    );
    if kb.len() != ka.len() {
        return false;
    }
    let after: BTreeSet<&str> = ka.iter().copied().collect();
    for c in kb {
        let Some(image) = cx.state.pairs.get(c) else {
            return false;
        };
        if !after.contains(image.as_str()) {
            return false;
        }
        let (Some(ce), Some(ie)) = (cx.before.entity(c), cx.after.entity(image)) else {
            return false;
        };
        let (fb, fa) = (int(ce.props.get(props::FPN)), int(ie.props.get(props::FPN)));
        if fb != fa {
            // A member's own change: the members may account for the owner's.
            return false;
        }
    }
    true
}

/// Whether the fingerprint change of the matched container pair `(b, a)` is
/// fully accounted for by its members: the tokens that are its own (what is
/// left once the members' tokens are removed) did not change. An edit to the
/// owner's own body (a field, a header, a class-level line) leaves the owner
/// in the residual. Members without a token count (fields) that the step
/// itself relocates (`moved`, before and after keys) are the one thing that
/// cannot be measured: they are taken as accounted.
pub fn accounted(
    cx: &DetectCx<'_>,
    b: &EntityFacts<'_>,
    a: &EntityFacts<'_>,
    moved: &BTreeSet<&str>,
    own_check: bool,
) -> bool {
    let spec = &cx.profiles.get(b.language).fingerprints;
    let (Some(x), Some(y)) = (overhead(cx.before, b, spec), overhead(cx.after, a, spec)) else {
        return true;
    };
    if x == y {
        // Same token count: an edit of the owner's own body of the same
        // length is hidden, unless the step itself changes what has no
        // fingerprint (`own_check` false, or a relocated field).
        let has_fp = |k: &&str| {
            [cx.before, cx.after]
                .iter()
                .filter_map(|f| f.entity(k))
                .any(|e| int(e.props.get(props::FP)).is_some())
        };
        return !(own_check && moved.iter().all(has_fp) && own_body_edited(cx, b, a, moved));
    }
    let unmeasured = |facts: &dyn Facts, key: &str| {
        facts
            .children(key)
            .any(|c| moved.contains(c) && facts.entity(c).as_ref().and_then(tokens).is_none())
    };
    unmeasured(cx.before, b.key) || unmeasured(cx.after, a.key)
}

/// Accounts for the fingerprint change of an entity of a step and of the
/// types around it: the entity itself changed with the step (its tokens
/// contain what the step changed), the entities above it only when their own
/// tokens did not change (see [`accounted`]).
pub fn owner_fingerprints(
    cx: &DetectCx<'_>,
    before_owner: &str,
    after_owner: &str,
    ex: &mut Explained,
    edits: &mut Vec<Edit>,
) {
    climb(
        cx,
        before_owner,
        after_owner,
        false,
        &BTreeSet::new(),
        ex,
        edits,
    );
}

/// Like [`owner_fingerprints`] for the owners of members a step relocates:
/// the owner too is only explained when its own tokens did not change.
/// `moved` are the relocated members' keys (before and after).
pub fn ancestor_fingerprints(
    cx: &DetectCx<'_>,
    before_owner: &str,
    after_owner: &str,
    moved: &BTreeSet<&str>,
    ex: &mut Explained,
    edits: &mut Vec<Edit>,
) {
    climb(cx, before_owner, after_owner, true, moved, ex, edits);
}

fn climb(
    cx: &DetectCx<'_>,
    before_owner: &str,
    after_owner: &str,
    guard_first: bool,
    moved: &BTreeSet<&str>,
    ex: &mut Explained,
    edits: &mut Vec<Edit>,
) {
    let (mut b, mut a) = (before_owner.to_string(), after_owner.to_string());
    // A step that starts at a member without a fingerprint (a field) may
    // have changed anything the owner holds without one.
    let mut own_check = false;
    for level in 0..16 {
        let (Some(be), Some(ae)) = (cx.before.entity(&b), cx.after.entity(&a)) else {
            return;
        };
        let has = |e: &EntityFacts<'_>| int(e.props.get(props::FP)).is_some();
        let (pb, pa) = (be.parent.map(String::from), ae.parent.map(String::from));
        if level == 0 {
            own_check = has(&be) && has(&ae);
        }
        match (has(&be), has(&ae)) {
            (true, true) => {
                if (level > 0 || guard_first) && !accounted(cx, &be, &ae, moved, own_check) {
                    // Its own tokens changed: left to the residual. What is
                    // above it holds the same change.
                    return;
                }
                own_fingerprint(cx, &b, &a, ex, edits);
            }
            // Members without a body: go up to what holds them.
            (false, false) => {}
            _ => return,
        }
        match (pb, pa) {
            (Some(x), Some(y)) if cx.state.pairs.get(&x) == Some(&y) => {
                b = x;
                a = y;
            }
            _ => return,
        }
    }
}

/// Props of a moved member that merely restate its owner (the owner's name,
/// the owner's package): they follow it.
fn follows_owner(
    b: &EntityFacts<'_>,
    a: &EntityFacts<'_>,
    new_owner: &EntityFacts<'_>,
    key: &str,
) -> bool {
    !key.starts_with("src.")
        && b.props.get(key) != a.props.get(key)
        && a.props.get(key).is_some_and(|v| {
            *v == Value::Str(new_owner.name.to_string()) || new_owner.props.get(key) == Some(v)
        })
}

/// A set of members that move, rename or change owner as one: `sources`
/// (before keys) become `targets` (after keys). The first pair is rekeyed;
/// further sources are removed (a member pulled up from several subtypes),
/// further targets added (a member pushed down to several).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Relocation {
    pub sources: Vec<String>,
    pub targets: Vec<String>,
}

impl Relocation {
    pub fn of(b: &Binding) -> Relocation {
        Relocation {
            sources: b.get("source").to_vec(),
            targets: b.get("target").to_vec(),
        }
    }

    /// The keys of the relocated members, before and after.
    fn moved(&self) -> BTreeSet<&str> {
        self.sources
            .iter()
            .chain(self.targets.iter())
            .map(String::as_str)
            .collect()
    }

    /// The delta items the relocation accounts for.
    pub fn explained(&self, cx: &DetectCx<'_>) -> Explained {
        let mut e = Explained::default();
        let (Some(s0), Some(t0)) = (self.sources.first(), self.targets.first()) else {
            return e;
        };
        let unmatched_b = |k: &str| cx.state.unmatched_before.contains(k);
        let unmatched_a = |k: &str| cx.state.unmatched_after.contains(k);
        if unmatched_b(s0) {
            e.removed(s0);
        }
        if unmatched_a(t0) {
            e.added(t0);
        }
        for (b, a) in content_pairs(cx, s0, t0) {
            e.removed(&b);
            e.added(&a);
        }
        let mut sink = Vec::new();
        caller_fingerprints(cx, s0, t0, &mut e, &mut sink);
        for s in self.sources.iter().skip(1) {
            if unmatched_b(s) {
                e.removed(s);
            }
            for d in descendants(cx.before, s) {
                if unmatched_b(&d) {
                    e.removed(&d);
                }
            }
        }
        for t in self.targets.iter().skip(1) {
            if unmatched_a(t) {
                e.added(t);
            }
            for d in descendants(cx.after, t) {
                if unmatched_a(&d) {
                    e.added(&d);
                }
            }
        }
        // The owners' bodies changed with their members.
        let moved = self.moved();
        for s in &self.sources {
            if let Some(owner) = cx.before.entity(s).and_then(|x| x.parent.map(String::from))
                && let Some(img) = image(cx, &owner)
            {
                let mut edits = Vec::new();
                ancestor_fingerprints(cx, &owner, &img, &moved, &mut e, &mut edits);
            }
        }
        for t in &self.targets {
            if let Some(owner) = cx.after.entity(t).and_then(|x| x.parent.map(String::from))
                && let Some(ob) = cx.state.reverse.get(&owner)
            {
                let mut edits = Vec::new();
                ancestor_fingerprints(cx, ob, &owner, &moved, &mut e, &mut edits);
            }
        }
        e
    }

    /// Rekey, rename and reparent the first pair; remove and add the rest.
    pub fn edits(&self, cx: &DetectCx<'_>) -> Vec<Edit> {
        let mut edits = Vec::new();
        let (Some(s0), Some(t0)) = (self.sources.first(), self.targets.first()) else {
            return edits;
        };
        edits.push(Edit::RekeyPrefix {
            from: s0.clone(),
            to: t0.clone(),
        });
        if let (Some(b), Some(a)) = (cx.before.entity(s0), cx.after.entity(t0)) {
            if b.name != a.name {
                edits.push(Edit::SetName {
                    key: s0.clone(),
                    name: a.name.to_string(),
                });
            }
            let old_owner = b.parent.and_then(|p| image(cx, p));
            if let Some(pa) = a.parent
                && old_owner.as_deref() != Some(pa)
            {
                edits.push(Edit::Reparent {
                    key: s0.clone(),
                    new_parent: Some(pa.to_string()),
                });
                if let Some(owner) = cx.after.entity(pa) {
                    let mut keys: BTreeSet<&String> = b.props.keys().collect();
                    keys.extend(a.props.keys());
                    for k in keys {
                        if follows_owner(&b, &a, &owner, k) {
                            edits.push(Edit::SetProp {
                                key: s0.clone(),
                                prop: k.clone(),
                                value: a.props.get(k).cloned(),
                            });
                        }
                    }
                }
            }
        }
        if let (Some(b), Some(a)) = (cx.before.entity(s0), cx.after.entity(t0))
            && b.file != a.file
        {
            for k in std::iter::once(s0.clone()).chain(descendants(cx.before, s0)) {
                if cx.before.entity(&k).is_some_and(|e| e.file == b.file) {
                    edits.push(Edit::SetFileOf {
                        key: k,
                        file: a.file.map(String::from),
                    });
                }
            }
        }
        for s in self.sources.iter().skip(1) {
            edits.push(Edit::Remove { key: s.clone() });
            edits.extend(
                descendants(cx.before, s)
                    .into_iter()
                    .map(|d| Edit::Remove { key: d }),
            );
        }
        for t in self.targets.iter().skip(1) {
            for k in std::iter::once(t.clone()).chain(descendants(cx.after, t)) {
                if let Some(entity) = new_entity(cx.after, &k) {
                    edits.push(Edit::Add { key: k, entity });
                }
            }
        }
        let mut sink = Explained::default();
        caller_fingerprints(cx, s0, t0, &mut sink, &mut edits);
        let moved = self.moved();
        for s in &self.sources {
            if let Some(owner) = cx.before.entity(s).and_then(|x| x.parent.map(String::from))
                && let Some(img) = image(cx, &owner)
            {
                ancestor_fingerprints(cx, &owner, &img, &moved, &mut sink, &mut edits);
            }
        }
        for t in &self.targets {
            if let Some(owner) = cx.after.entity(t).and_then(|x| x.parent.map(String::from))
                && let Some(ob) = cx.state.reverse.get(&owner)
            {
                ancestor_fingerprints(cx, ob, &owner, &moved, &mut sink, &mut edits);
            }
        }
        edits
    }

    /// The pairs whose references and fingerprints the verdict checks.
    pub fn pairs(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        if let (Some(s), Some(t)) = (self.sources.first(), self.targets.first()) {
            out.push((s.clone(), t.clone()));
        }
        out
    }

    /// Every source exists in the state and every target key is free there.
    pub fn precondition(&self, state: &dyn Facts, b: &Binding) -> Check {
        let mut failed = Vec::new();
        for s in &self.sources {
            if state.entity(s).is_none() {
                failed.push(format!("source `{s}` does not exist"));
            }
        }
        for t in &self.targets {
            if !self.sources.contains(t) && state.entity(t).is_some() {
                failed.push(format!("target `{t}` already exists"));
            }
        }
        if let Some(owner) = b.first("new_owner") {
            let origin = b.first("new_owner_origin");
            let exists =
                state.entity(owner).is_some() || origin.is_some_and(|o| state.entity(o).is_some());
            if !exists {
                failed.push(format!("new owner `{owner}` does not exist"));
            }
        }
        if self.sources.is_empty() || self.targets.is_empty() {
            return Check::Unchecked("binding has no source and target");
        }
        if failed.is_empty() {
            Check::Held
        } else {
            Check::Failed(failed)
        }
    }

    /// Every target exists in `after`, under the new owner when there is one.
    pub fn postcondition(&self, after: &dyn Facts, b: &Binding) -> Check {
        let mut failed = Vec::new();
        for t in &self.targets {
            match after.entity(t) {
                None => failed.push(format!("target `{t}` does not exist")),
                Some(e) => {
                    if let Some(owner) = b.first("new_owner")
                        && self.targets.len() == 1
                        && e.parent != Some(owner)
                    {
                        failed.push(format!("target `{t}` is not under `{owner}`"));
                    }
                }
            }
        }
        if failed.is_empty() {
            Check::Held
        } else {
            Check::Failed(failed)
        }
    }
}

/// The verdict of a relocation: references of the first pair must follow.
pub fn relocation_verdict(
    cx: &DetectCx<'_>,
    op: &str,
    r: &Relocation,
    modulo_names: bool,
) -> (super::types::Tri, String) {
    let pairs = r.pairs();
    if pairs.is_empty() {
        return (
            super::types::Tri::Unknown,
            "binding has no source and target".to_string(),
        );
    }
    behaviour::verdict(cx, op, &pairs, modulo_names)
}

/// How two members of the same kind may pair up.
pub struct PairView<'a> {
    pub before: EntityFacts<'a>,
    pub after: EntityFacts<'a>,
    pub body: Body,
    pub signature: Option<Signature>,
    pub types: Option<bool>,
}

impl<'a> PairView<'a> {
    pub fn new(cx: &DetectCx<'a>, b: &str, a: &str) -> Option<PairView<'a>> {
        let (be, ae) = (cx.before.entity(b)?, cx.after.entity(a)?);
        let (signature, types, body) = if cx.role_class(&be) == RoleClass::Callable {
            (signature(cx, &be, &ae), None, Body::of(&be, &ae))
        } else {
            (
                Some(Signature::NoFact),
                same_declared_types(cx, b, a),
                Body::of(&be, &ae),
            )
        };
        Some(PairView {
            before: be,
            after: ae,
            body,
            signature,
            types,
        })
    }

    /// Whether the pair can be the same member at all: same fine kind, the
    /// signatures and declared types do not disagree, the bodies are not
    /// known to differ.
    pub fn plausible(&self) -> bool {
        self.before.kind_name == self.after.kind_name
            && self.signature.is_some()
            && self.types != Some(false)
            && self.body != Body::Different
    }

    pub fn evidence(&self) -> Vec<Evidence> {
        let mut out = Vec::new();
        out.extend(self.body.evidence());
        out.extend(self.signature.and_then(Signature::evidence));
        if self.types == Some(true) {
            out.push(Evidence::new("declared_types_equal"));
        }
        out
    }
}

/// Ambiguity of a set of candidate pairs `(before, after, tier)`: a pair is
/// ambiguous when another pair shares an end with it and is at least as good.
pub fn ambiguous(pairs: &[(String, String, u8)]) -> Vec<bool> {
    pairs
        .iter()
        .enumerate()
        .map(|(i, (b, a, t))| {
            pairs.iter().enumerate().any(|(j, (b2, a2, t2))| {
                j != i && (b2 == b || a2 == a) && (b2 != b || a2 != a) && t2 >= t
            })
        })
        .collect()
}

/// The relations of a delta list (sorted by start) that start at `from`.
fn starting_at<'a>(
    list: &'a [model_diff::RelationDelta],
    from: &str,
) -> &'a [model_diff::RelationDelta] {
    let lo = list.partition_point(|r| r.from.as_str() < from);
    let hi = list.partition_point(|r| r.from.as_str() <= from);
    &list[lo..hi]
}

/// The relations between entities that exist on both sides that really
/// disappeared (`removed`: no counterpart after, under the matching) or
/// really appeared, of the kinds asked, starting at `from`.
pub fn lost_relations(cx: &DetectCx<'_>, from: &str, kinds: &[RelationKind]) -> Relations {
    let Some(img) = cx.state.pairs.get(from) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for r in starting_at(&cx.diff.delta.relations_removed, from) {
        if !kinds.contains(&r.kind) {
            continue;
        }
        let target = cx
            .state
            .pairs
            .get(&r.to)
            .cloned()
            .unwrap_or_else(|| cx.state.rewrite(&r.to));
        let kept = cx
            .after
            .outgoing(img, Some(&r.kind))
            .any(|x| x.other == target);
        if !kept && cx.before.entity(&r.to).is_some() {
            out.push((r.kind.clone(), r.to.clone(), r.provenance));
        }
    }
    out
}

/// See [`lost_relations`]: relations from the after entity `from` that are
/// new.
pub fn gained_relations(cx: &DetectCx<'_>, from: &str, kinds: &[RelationKind]) -> Relations {
    let Some(origin) = cx.state.reverse.get(from) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for r in starting_at(&cx.diff.delta.relations_added, from) {
        if !kinds.contains(&r.kind) {
            continue;
        }
        let existed = cx.state.reverse.get(&r.to).is_some_and(|t| {
            cx.before
                .outgoing(origin, Some(&r.kind))
                .any(|x| x.other == t.as_str())
        });
        if !existed && cx.after.entity(&r.to).is_some() {
            out.push((r.kind.clone(), r.to.clone(), r.provenance));
        }
    }
    out
}

/// The key an after entity has in the overlay: the before key of its match,
/// or itself when it is new.
pub fn overlay_key(cx: &DetectCx<'_>, after_key: &str) -> String {
    cx.state
        .reverse
        .get(after_key)
        .cloned()
        .unwrap_or_else(|| after_key.to_string())
}

/// What a relation change explains, and how replay applies it: the item, and
/// the edit that creates or deletes the relation.
pub fn relation_change(
    cx: &DetectCx<'_>,
    from_before: &str,
    from_after: &str,
    removed: &[(RelationKind, String, Provenance)],
    added: &[(RelationKind, String, Provenance)],
    ex: &mut Explained,
    edits: &mut Vec<Edit>,
) {
    for (kind, to, _) in removed {
        ex.relation_removed(from_before, kind, to);
        edits.push(Edit::RemoveRelation {
            from: from_before.to_string(),
            kind: kind.clone(),
            to: to.clone(),
        });
        external_end(cx, to, false, ex, edits);
    }
    for (kind, to, _) in added {
        ex.relation_added(from_after, kind, to);
        edits.push(Edit::AddRelation {
            from: from_before.to_string(),
            kind: kind.clone(),
            to: overlay_key(cx, to),
        });
        external_end(cx, to, true, ex, edits);
    }
}

/// An external entity that exists only as the end of relations the step
/// explains (an unresolved library type) appears or vanishes with them.
fn external_end(
    cx: &DetectCx<'_>,
    key: &str,
    added: bool,
    ex: &mut Explained,
    edits: &mut Vec<Edit>,
) {
    let (facts, unmatched) = if added {
        (cx.after, &cx.state.unmatched_after)
    } else {
        (cx.before, &cx.state.unmatched_before)
    };
    let Some(e) = facts.entity(key) else { return };
    if !e.external || !unmatched.contains(key) {
        return;
    }
    ex.shared_entity(key, added);
    if added {
        if let Some(entity) = new_entity(cx.after, key) {
            edits.push(Edit::Add {
                key: key.to_string(),
                entity,
            });
        }
    } else {
        edits.push(Edit::Remove {
            key: key.to_string(),
        });
    }
}

/// The after key of the matched counterpart of a before key.
pub fn counterpart(cx: &DetectCx<'_>, before_key: &str) -> Option<String> {
    cx.state.pairs.get(before_key).cloned()
}

/// A member of one owner that reappears in another.
#[derive(Debug, Clone)]
pub struct Move {
    pub b: Mem,
    pub a: Mem,
    /// The after key of the old owner's counterpart.
    pub old_owner_after: String,
    /// The before key of the new owner's counterpart.
    pub new_owner_before: String,
    pub body: Body,
    pub evidence: Vec<Evidence>,
}

/// Unmatched members that reappear under another matched owner: same name
/// (or, with `rename`, another name and a body that did not change).
pub fn moves(cx: &DetectCx<'_>, rename: bool) -> Vec<Move> {
    let before = unmatched(cx, Side::Before);
    let after = unmatched(cx, Side::After);
    let mut by_name: BTreeMap<(RoleClass, &str), Vec<&Mem>> = BTreeMap::new();
    let mut by_body: BTreeMap<i64, Vec<&Mem>> = BTreeMap::new();
    let mut by_type: BTreeMap<String, Vec<&Mem>> = BTreeMap::new();
    for a in &after {
        by_name
            .entry((a.class, a.name.as_str()))
            .or_default()
            .push(a);
        if !rename {
            continue;
        }
        let Some(e) = cx.after.entity(&a.key) else {
            continue;
        };
        if let Some(p) = int(e.props.get(props::FPN)) {
            by_body.entry(p).or_default().push(a);
        }
        if a.class == RoleClass::Variable {
            let kinds_: Vec<String> = declared_types(cx.after, &a.key)
                .into_iter()
                .map(|(t, _)| t)
                .collect();
            if !kinds_.is_empty() {
                by_type.entry(kinds_.join("\u{1}")).or_default().push(a);
            }
        }
    }
    let mut out = Vec::new();
    for b in &before {
        let Some(old_after) = image(cx, &b.owner) else {
            continue;
        };
        let candidates: Vec<&Mem> = if rename {
            let Some(e) = cx.before.entity(&b.key) else {
                continue;
            };
            let mut v: Vec<&Mem> = Vec::new();
            if let Some(p) = int(e.props.get(props::FPN)) {
                v.extend(by_body.get(&p).into_iter().flatten().copied());
            }
            if b.class == RoleClass::Variable {
                let kinds_: Vec<String> = declared_types(cx.before, &b.key)
                    .into_iter()
                    .map(|(t, _)| {
                        cx.state
                            .pairs
                            .get(&t)
                            .cloned()
                            .unwrap_or_else(|| cx.state.rewrite(&t))
                    })
                    .collect();
                let mut kinds_ = kinds_;
                kinds_.sort();
                if !kinds_.is_empty() {
                    v.extend(
                        by_type
                            .get(&kinds_.join("\u{1}"))
                            .into_iter()
                            .flatten()
                            .copied(),
                    );
                }
            }
            v
        } else {
            by_name
                .get(&(b.class, b.name.as_str()))
                .into_iter()
                .flatten()
                .copied()
                .collect()
        };
        for a in candidates.into_iter().take(BLOCK_LIMIT) {
            if (a.name == b.name) == rename || a.owner == old_after || a.class != b.class {
                continue;
            }
            let Some(new_before) = cx.state.reverse.get(&a.owner) else {
                continue;
            };
            let Some(view) = PairView::new(cx, &b.key, &a.key) else {
                continue;
            };
            if !view.plausible() {
                continue;
            }
            if rename
                && b.class == RoleClass::Callable
                && !matches!(view.body, Body::Equal | Body::Normalised)
            {
                continue;
            }
            let mut evidence = view.evidence();
            evidence.push(Evidence::new(if rename {
                "owner_changed_name_changed"
            } else {
                "owner_changed"
            }));
            out.push(Move {
                b: b.clone(),
                a: a.clone(),
                old_owner_after: old_after.clone(),
                new_owner_before: new_before.clone(),
                body: view.body,
                evidence,
            });
        }
    }
    out.sort_by(|x, y| (&x.b.key, &x.a.key).cmp(&(&y.b.key, &y.a.key)));
    out.dedup_by(|x, y| x.b.key == y.b.key && x.a.key == y.a.key);
    out
}

/// The weakest body among `bodies`; `None` as soon as one is known to differ.
pub fn worst_body(bodies: impl Iterator<Item = Body>) -> Option<Body> {
    let mut worst = Body::Equal;
    for b in bodies {
        if b == Body::Different {
            return None;
        }
        let rank = |x: Body| match x {
            Body::Unknown => 0,
            other => other.tier(),
        };
        if rank(b) < rank(worst) {
            worst = b;
        }
    }
    Some(worst)
}

fn dedup(mut v: Vec<String>) -> Vec<String> {
    let mut seen = BTreeSet::new();
    v.retain(|k| seen.insert(k.clone()));
    v
}

/// The candidate of a set of moves that one step accounts for (one pair, or
/// several members pulled up to one / pushed down from one). `unknown` is
/// what a missing fingerprint is worth, `hierarchy` the declaration that
/// relates the owners.
pub fn relocation_candidate(
    cx: &DetectCx<'_>,
    op: OperatorId,
    moves: &[&Move],
    ambiguous: bool,
    unknown: Confidence,
    hierarchy: Option<Provenance>,
) -> Option<Candidate> {
    let first = moves.first()?;
    let body = worst_body(moves.iter().map(|m| m.body))?;
    let (confidence, mut approximate, mut score) = body_confidence(body, unknown, ambiguous)?;
    let pairs: Vec<(String, String)> = moves
        .iter()
        .map(|m| (m.b.key.clone(), m.a.key.clone()))
        .collect();
    let stats = behaviour::references(cx, &pairs);
    let mut confidence = with_references(confidence, body, &stats, ambiguous, &mut approximate);
    if body == Body::Unknown
        && !ambiguous
        && confidence == Confidence::Low
        && unknown == Confidence::Low
        && (first
            .evidence
            .iter()
            .any(|e| e.kind == "declared_types_equal")
            || (stats.weak_total > 0 && stats.weak_retargeted == stats.weak_total))
    {
        confidence = Confidence::Likely;
    }
    if stats.strong_total + stats.weak_total > 0 {
        score += 0.05;
    }
    let mut evidence = first.evidence.clone();
    if moves.len() > 1 {
        evidence.push(Evidence::counted(
            "members_merged",
            moves.len(),
            moves.len(),
        ));
    }
    if let Some(p) = hierarchy {
        evidence.push(Evidence::new("hierarchy_declared").with_provenance(p));
    }
    if ambiguous {
        evidence.push(Evidence::new("ambiguous_candidates"));
    }
    evidence.extend(stats.evidence());
    let sources = dedup(moves.iter().map(|m| m.b.key.clone()).collect());
    let targets = dedup(moves.iter().map(|m| m.a.key.clone()).collect());
    let mut binding = Binding::new()
        .with_many("source", Side::Before, sources)
        .with_many("target", Side::After, targets)
        .with_many_shared(
            "old_owner",
            Side::Before,
            dedup(moves.iter().map(|m| m.b.owner.clone()).collect()),
        )
        .with_shared("new_owner", Side::After, first.a.owner.clone());
    if first.new_owner_before != first.a.owner {
        binding = binding.with_shared(
            "new_owner_origin",
            Side::Before,
            first.new_owner_before.clone(),
        );
    }
    Some(
        Candidate {
            operator: op,
            binding,
            evidence,
            score: round(score.min(1.0)),
            confidence,
            approximate,
        }
        .normalise(),
    )
}

/// Which way a move runs along a hierarchy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// To a supertype of the old owner.
    Up,
    /// To a subtype of the old owner.
    Down,
}

/// Whether the owners of a move are related by a declared hierarchy.
pub fn hierarchy(cx: &DetectCx<'_>, m: &Move) -> Option<(Direction, Provenance)> {
    if let Some(p) = related(
        cx,
        (Some(&m.new_owner_before), &m.a.owner),
        (Some(&m.b.owner), &m.old_owner_after),
    ) {
        return Some((Direction::Up, p));
    }
    related(
        cx,
        (Some(&m.b.owner), &m.old_owner_after),
        (Some(&m.new_owner_before), &m.a.owner),
    )
    .map(|p| (Direction::Down, p))
}

/// The role a relocation step lists for its members.
pub const fn relocation_roles(accepts: RoleClass) -> [super::types::RoleSpec; 4] {
    use super::types::RoleSpec;
    [
        RoleSpec {
            name: "source",
            side: Side::Before,
            accepts,
            many: true,
        },
        RoleSpec {
            name: "target",
            side: Side::After,
            accepts,
            many: true,
        },
        RoleSpec {
            name: "old_owner",
            side: Side::Before,
            accepts: RoleClass::Type,
            many: true,
        },
        RoleSpec {
            name: "new_owner",
            side: Side::After,
            accepts: RoleClass::Type,
            many: false,
        },
    ]
}

/// The inverse of a relocation: sources and targets swap sides.
pub fn relocation_inverse(id: OperatorId, b: &Binding) -> Option<(OperatorId, Binding)> {
    let (s, t) = (b.first("source")?, b.first("target")?);
    Some((
        id,
        Binding::new()
            .with("source", Side::Before, t)
            .with("target", Side::After, s),
    ))
}

// ---- props, parameters ----

/// The values of a list prop as strings (a single string is a list of one).
fn names(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::List(l)) => l
            .iter()
            .filter_map(|x| match x {
                Value::Str(s) => Some(s.clone()),
                _ => None,
            })
            .collect(),
        Some(Value::Str(s)) => vec![s.clone()],
        _ => Vec::new(),
    }
}

/// How a list prop of a matched pair changed: `(added, removed)` names.
pub fn list_change(
    b: &EntityFacts<'_>,
    a: &EntityFacts<'_>,
    prop: &str,
) -> (Vec<String>, Vec<String>) {
    let (lb, la) = (names(b.props.get(prop)), names(a.props.get(prop)));
    let added: Vec<String> = la.iter().filter(|x| !lb.contains(x)).cloned().collect();
    let removed: Vec<String> = lb.iter().filter(|x| !la.contains(x)).cloned().collect();
    (added, removed)
}

/// The matched pairs whose prop `selector` names changed as a list: `(before,
/// after)` in key order.
pub fn prop_changed_pairs(
    cx: &DetectCx<'_>,
    selector: impl Fn(&Profile) -> Option<&str>,
) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for c in &cx.diff.delta.changed {
        let Some(b) = cx.before.entity(&c.before) else {
            continue;
        };
        let Some(prop) = selector(cx.profiles.get(b.language)) else {
            continue;
        };
        if !c.props.iter().any(|p| p == prop) || cx.state.pairs.get(&c.before) != Some(&c.after) {
            continue;
        }
        let Some(a) = cx.after.entity(&c.after) else {
            continue;
        };
        let (added, removed) = list_change(&b, &a, prop);
        if !added.is_empty() || !removed.is_empty() {
            out.push((c.before.clone(), c.after.clone()));
        }
    }
    out
}

/// The parameters of a callable pair that no match accounts for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParamDiff {
    /// `(before, after)`: another name at the same position, same type.
    pub renamed: Vec<(String, String)>,
    pub removed: Vec<String>,
    pub added: Vec<String>,
}

impl ParamDiff {
    pub fn is_empty(&self) -> bool {
        self.renamed.is_empty() && self.removed.is_empty() && self.added.is_empty()
    }
}

/// The callable pairs `(before, after)` whose parameter entities differ
/// beyond the matching.
pub fn callables_with_param_changes(cx: &DetectCx<'_>) -> Vec<(String, String)> {
    let mut out: BTreeSet<(String, String)> = BTreeSet::new();
    let is_param = |facts: &dyn Facts, k: &str| -> Option<String> {
        let e = facts.entity(k)?;
        let p = profile_of(cx, &e);
        p.roles
            .parameter
            .iter()
            .any(|n| n == e.kind_name)
            .then(|| e.parent.map(String::from))
            .flatten()
    };
    for k in &cx.state.unmatched_before {
        if let Some(p) = is_param(cx.before, k)
            && let Some(pa) = cx.state.pairs.get(&p)
        {
            out.insert((p, pa.clone()));
        }
    }
    for k in &cx.state.unmatched_after {
        if let Some(pa) = is_param(cx.after, k)
            && let Some(p) = cx.state.reverse.get(&pa)
        {
            out.insert((p.clone(), pa));
        }
    }
    out.into_iter().collect()
}

/// The matched callable pairs `(before, after)` whose retained parameters
/// changed relative order, with the parameters concerned. A parameter is
/// retained when it is on both sides (by the matching, or, for a language
/// that keys parameters by position, by name); the order is that of the
/// parameters' ranges. Returns `(before_keys, after_keys)`: the retained
/// parameters whose rank among the retained ones differs, in before order and
/// in after order. `None` when the order is unchanged or fewer than two
/// parameters are retained.
pub fn param_reorder(
    cx: &DetectCx<'_>,
    before: &str,
    after: &str,
) -> Option<(Vec<String>, Vec<String>)> {
    let be = cx.before.entity(before)?;
    let profile = profile_of(cx, &be);
    if profile.signature.source != SignatureSource::Parameters {
        return None;
    }
    let pb = params(cx.before, profile, before);
    let pa = params(cx.after, profile, after);
    // Retained: before index -> after index.
    let mut retained: Vec<(usize, usize)> = Vec::new();
    let mut taken = BTreeSet::new();
    let unique = |list: &[Param], name: &str| list.iter().filter(|y| y.name == name).count() == 1;
    for (i, p) in pb.iter().enumerate() {
        let by_key = cx
            .state
            .pairs
            .get(&p.key)
            .and_then(|ak| pa.iter().position(|x| &x.key == ak));
        // A matched parameter keeps its name; one that does not is keyed by
        // position, and only its name tells where it went.
        let hit = match by_key {
            Some(j) if pa[j].name == p.name => Some(j),
            Some(_) | None if unique(&pb, &p.name) && unique(&pa, &p.name) => {
                pa.iter().position(|x| x.name == p.name)
            }
            _ => None,
        };
        if let Some(j) = hit
            && taken.insert(j)
        {
            retained.push((i, j));
        }
    }
    if retained.len() < 2 {
        return None;
    }
    let mut by_after: Vec<usize> = retained.iter().map(|r| r.1).collect();
    by_after.sort_unstable();
    let rank_after = |j: usize| by_after.iter().position(|x| *x == j).unwrap_or(0);
    let mut moved_b = Vec::new();
    let mut moved_a: Vec<(usize, String)> = Vec::new();
    for (rank_before, (i, j)) in retained.iter().enumerate() {
        let ra = rank_after(*j);
        if ra != rank_before {
            moved_b.push(pb[*i].key.clone());
            moved_a.push((*j, pa[*j].key.clone()));
        }
    }
    if moved_b.is_empty() {
        return None;
    }
    moved_a.sort();
    Some((moved_b, moved_a.into_iter().map(|x| x.1).collect()))
}

/// What changed among the parameters of the callable pair: renames (same
/// position and type), the rest removed or added. `None` when the language
/// has no parameter entities.
pub fn param_diff(cx: &DetectCx<'_>, before: &str, after: &str) -> Option<ParamDiff> {
    let be = cx.before.entity(before)?;
    let profile = profile_of(cx, &be);
    if profile.signature.source != SignatureSource::Parameters {
        return None;
    }
    let pb = params(cx.before, profile, before);
    let pa = params(cx.after, profile, after);
    let removed: Vec<(usize, &Param)> = pb
        .iter()
        .enumerate()
        .filter(|(_, p)| cx.state.unmatched_before.contains(&p.key))
        .collect();
    let added: Vec<(usize, &Param)> = pa
        .iter()
        .enumerate()
        .filter(|(_, p)| cx.state.unmatched_after.contains(&p.key))
        .collect();
    let mut used = BTreeSet::new();
    let mut d = ParamDiff::default();
    for (i, r) in &removed {
        let hit = added.iter().find(|(j, a)| {
            j == i
                && !used.contains(&a.key)
                && same_declared_types(cx, &r.key, &a.key) != Some(false)
        });
        match hit {
            Some((_, a)) => {
                used.insert(a.key.clone());
                d.renamed.push((r.key.clone(), a.key.clone()));
            }
            None => d.removed.push(r.key.clone()),
        }
    }
    d.added = added
        .iter()
        .filter(|(_, a)| !used.contains(&a.key))
        .map(|(_, a)| a.key.clone())
        .collect();
    Some(d)
}
