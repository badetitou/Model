//! Shared analysis of container candidates (files, namespaces, types): which
//! removed container looks like which added one, from the entities each holds
//! under the same relative descriptor path. Operators filter these pairings by
//! the relation they model (move, rename, both).

use std::collections::{BTreeMap, BTreeSet};

use model_core::Value;
use model_diff::{EntityFacts, Facet};

use super::cx::{DetectCx, descendants};
use super::types::{Edit, Evidence, Explained, RoleClass, Side};
use crate::props;

/// Candidates tried per removed container (a safety valve on pathological
/// blocks of identical shapes).
const BLOCK_LIMIT: usize = 64;
/// Containers sharing one child above which the child is too common to block on.
const CHILD_BUCKET: usize = 8;

/// One removed container paired with one added container.
#[derive(Debug, Clone)]
pub struct Pairing {
    pub class: RoleClass,
    pub before: String,
    pub after: String,
    pub name_equal: bool,
    /// The parents are not the same entity (matched, or rewritten alike).
    pub parent_moved: bool,
    /// The source files differ (File containers).
    pub path_changed: bool,
    /// The container holds file entities: renaming it renames a directory.
    pub dir_backed: bool,
    /// Content entities under the same relative path `(before, after)`.
    pub content: Vec<(String, String)>,
    /// Children matched by fingerprint rather than by relative path (a
    /// renamed member and what it holds): they count towards the agreement
    /// but are left to the member phase, the prefix rewrite does not cover
    /// them.
    pub fp_children: usize,
    /// The content is contained in the container (it rekeys with it), not
    /// merely defined in the same source file.
    pub structural: bool,
    pub union: usize,
    pub shape_common: usize,
    pub shape_union: usize,
    pub fp_equal: usize,
    pub fp_total: usize,
    pub name_follows: bool,
    pub score: f64,
}

impl Pairing {
    pub fn jaccard(&self) -> Option<f64> {
        (self.union > 0).then(|| (self.content.len() + self.fp_children) as f64 / self.union as f64)
    }

    pub fn shape_jaccard(&self) -> Option<f64> {
        (self.shape_union > 0).then(|| self.shape_common as f64 / self.shape_union as f64)
    }

    pub fn fp_ratio(&self) -> Option<f64> {
        (self.fp_total > 0).then(|| self.fp_equal as f64 / self.fp_total as f64)
    }

    /// Every content entity on both sides matches, at least one exists, and
    /// no fingerprint disagrees: the container moved as it was.
    /// The best of the path-based and the shape-based agreement.
    pub fn quality(&self) -> Option<f64> {
        match (self.jaccard(), self.shape_jaccard()) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        }
    }

    pub fn complete(&self) -> bool {
        self.jaccard() == Some(1.0)
            && self.fp_children == 0
            && self.fp_ratio().is_none_or(|f| f == 1.0)
    }

    /// The pairing's structural evidence, as reported.
    pub fn evidence(&self) -> Vec<Evidence> {
        let mut out = Vec::new();
        if self.union > 0 {
            out.push(Evidence::counted(
                "children_matched",
                self.content.len() + self.fp_children,
                self.union,
            ));
            if self.fp_children > 0 {
                out.push(Evidence::counted(
                    "children_matched_by_fingerprint",
                    self.fp_children,
                    self.union,
                ));
            }
        } else if self.shape_union > 0 {
            out.push(Evidence::counted(
                "children_matched",
                self.shape_common,
                self.shape_union,
            ));
        }
        if self.fp_total > 0 {
            if self.fp_equal == self.fp_total {
                out.push(Evidence::counted(
                    "fingerprints_equal",
                    self.fp_equal,
                    self.fp_total,
                ));
            } else {
                out.push(Evidence::valued(
                    "fingerprint_similar",
                    self.fp_equal as f64 / self.fp_total as f64,
                ));
            }
        }
        if self.name_equal {
            out.push(Evidence::new("name_equal"));
        }
        if self.name_follows {
            out.push(Evidence::new("file_name_follows_type"));
        }
        out
    }

    /// The delta items this pairing accounts for: both containers, the
    /// content under equal relative paths, file facets of matched content,
    /// and the namespaces that exist only because of the move.
    pub fn explained(&self, cx: &DetectCx<'_>) -> Explained {
        let mut e = Explained::default();
        let st = cx.state;
        let mut removed: BTreeSet<String> = BTreeSet::new();
        let mut added: BTreeSet<String> = BTreeSet::new();
        if st.unmatched_before.contains(&self.before) {
            removed.insert(self.before.clone());
        }
        if st.unmatched_after.contains(&self.after) {
            added.insert(self.after.clone());
        }
        for (b, a) in &self.content {
            if self.structural && st.unmatched_before.contains(b) {
                removed.insert(b.clone());
            }
            if self.structural && st.unmatched_after.contains(a) {
                added.insert(a.clone());
            }
            if changed_facets(cx, b).contains(&Facet::File) {
                e.changed(b, Facet::File.as_str());
            }
        }
        if self.class == RoleClass::File && changed_facets(cx, &self.before).contains(&Facet::File)
        {
            e.changed(&self.before, Facet::File.as_str());
        }
        for (bc, ac) in attached(cx, self) {
            removed.extend(
                std::iter::once(bc.clone())
                    .chain(descendants(cx.before, &bc))
                    .filter(|k| st.unmatched_before.contains(k)),
            );
            added.extend(
                std::iter::once(ac.clone())
                    .chain(descendants(cx.after, &ac))
                    .filter(|k| st.unmatched_after.contains(k)),
            );
        }
        implied(cx, Side::Before, &self.before, &mut removed);
        implied(cx, Side::After, &self.after, &mut added);
        for k in &removed {
            e.removed(k);
        }
        for k in &added {
            e.added(k);
        }
        e
    }

    /// Rekey, reparent, rename and refile: what a move and/or rename of the
    /// container does to the entities under it.
    pub fn edits(&self, cx: &DetectCx<'_>) -> Vec<Edit> {
        let mut edits = vec![Edit::RekeyPrefix {
            from: self.before.clone(),
            to: self.after.clone(),
        }];
        let (Some(b), Some(a)) = (cx.before.entity(&self.before), cx.after.entity(&self.after))
        else {
            return edits;
        };
        if let Some(pa) = a.parent {
            let image = b.parent.map(|p| cx.state.rewrite(p));
            if image.as_deref() != Some(pa) {
                edits.push(Edit::Reparent {
                    key: self.before.clone(),
                    new_parent: Some(pa.to_string()),
                });
            }
        }
        if b.name != a.name {
            edits.push(Edit::SetName {
                key: self.before.clone(),
                name: a.name.to_string(),
            });
        }
        let mut files: BTreeSet<(String, String)> = BTreeSet::new();
        let mut file_pair = |b: Option<&str>, a: Option<&str>| {
            if let (Some(b), Some(a)) = (b, a)
                && b != a
            {
                files.insert((b.to_string(), a.to_string()));
            }
        };
        file_pair(b.file, a.file);
        for (cb, ca) in &self.content {
            file_pair(
                cx.before.entity(cb).and_then(|e| e.file),
                cx.after.entity(ca).and_then(|e| e.file),
            );
        }
        for (bc, ac) in attached(cx, self) {
            edits.push(Edit::RekeyPrefix {
                from: bc.clone(),
                to: ac.clone(),
            });
            let (Some(cb), Some(ca)) = (cx.before.entity(&bc), cx.after.entity(&ac)) else {
                continue;
            };
            if let Some(pa) = ca.parent {
                let image = cb.parent.map(|p| cx.state.rewrite(p));
                if image.as_deref() != Some(pa) {
                    edits.push(Edit::Reparent {
                        key: bc.clone(),
                        new_parent: Some(pa.to_string()),
                    });
                }
            }
            if cb.name != ca.name {
                edits.push(Edit::SetName {
                    key: bc.clone(),
                    name: ca.name.to_string(),
                });
            }
            file_pair(cb.file, ca.file);
        }
        edits.extend(
            files
                .into_iter()
                .map(|(from, to)| Edit::SetFile { from, to }),
        );
        edits
    }
}

/// The containers attached to the paired type (the profile says which kinds:
/// an impl block sits next to its type, named after it) and their
/// counterparts: they move and are renamed with the type. `(before, after)`,
/// unmatched on both sides, found among the siblings of each type under the
/// same descriptor with the type's name swapped.
fn attached(cx: &DetectCx<'_>, p: &Pairing) -> Vec<(String, String)> {
    if p.class != RoleClass::Type {
        return Vec::new();
    }
    let (Some(b), Some(a)) = (cx.before.entity(&p.before), cx.after.entity(&p.after)) else {
        return Vec::new();
    };
    let (Some(pb), Some(pa)) = (b.parent, a.parent) else {
        return Vec::new();
    };
    let st = cx.state;
    let mut out = Vec::new();
    for c in cx.before.children(pb) {
        let Some(e) = cx.before.entity(c) else {
            continue;
        };
        if c == p.before
            || e.name != b.name
            || !st.unmatched_before.contains(c)
            || !cx.profiles.get(e.language).is_attached_to_type(e.kind_name)
        {
            continue;
        }
        let Some(rest) = c.strip_prefix(pb).and_then(|d| d.strip_prefix(b.name)) else {
            continue;
        };
        let target = format!("{pa}{}{rest}", a.name);
        if st.unmatched_after.contains(&target)
            && cx
                .after
                .entity(&target)
                .is_some_and(|t| t.name == a.name && t.kind_name == e.kind_name)
        {
            out.push((c.to_string(), target));
        }
    }
    out.sort();
    out
}

/// The initial delta's changed entry for a before key.
pub fn changed_entry<'a>(cx: &DetectCx<'a>, before: &str) -> Option<&'a model_diff::Changed> {
    let list = &cx.diff.delta.changed;
    list.binary_search_by(|c| c.before.as_str().cmp(before))
        .ok()
        .map(|i| &list[i])
}

/// Facets the initial delta reports for a before key.
fn changed_facets(cx: &DetectCx<'_>, before: &str) -> Vec<Facet> {
    changed_entry(cx, before).map_or_else(Vec::new, |c| c.facets.clone())
}

/// Adds the namespaces above `key` that are unmatched and hold nothing but
/// `set`: they vanish or appear with the content, they are not steps of their
/// own.
fn implied(cx: &DetectCx<'_>, side: Side, key: &str, set: &mut BTreeSet<String>) {
    let facts = cx.facts(side);
    let unmatched = match side {
        Side::After => &cx.state.unmatched_after,
        _ => &cx.state.unmatched_before,
    };
    let mut current = facts.entity(key).and_then(|e| e.parent.map(String::from));
    while let Some(p) = current {
        let Some(pe) = facts.entity(&p) else { break };
        if pe.kind != model_core::EntityKind::Namespace || !unmatched.contains(&p) {
            break;
        }
        if !facts.children(&p).all(|c| set.contains(c)) {
            break;
        }
        set.insert(p.clone());
        current = pe.parent.map(String::from);
    }
}

struct Content {
    via_file: bool,
    /// What a pairing is blocked on: the shape of a file, the relative paths
    /// of anything else. Empty means no evidence to block on.
    signature: String,
    rel: BTreeMap<String, String>,
    shape: Vec<String>,
    /// Shape string -> the entities having it below a top (files only):
    /// members compared by fingerprint when the tops are named differently.
    by_shape: BTreeMap<String, Vec<String>>,
    top_names: Vec<String>,
}

fn class_of(cx: &DetectCx<'_>, side: Side, key: &str) -> Option<RoleClass> {
    cx.facts(side).entity(key).map(|e| cx.role_class(&e))
}

fn content(cx: &DetectCx<'_>, side: Side, class: RoleClass, key: &str) -> Content {
    let facts = cx.facts(side);
    let matched = |k: &str| match side {
        Side::After => cx.state.is_matched_after(k),
        _ => cx.state.is_matched_before(k),
    };
    let mut list: Vec<String> = descendants(facts, key)
        .into_iter()
        .filter(|k| !matched(k))
        .collect();
    let mut via_file = false;
    if class == RoleClass::File
        && list.is_empty()
        && let Some(path) = facts.entity(key).and_then(|e| e.file.map(String::from))
    {
        list = cx
            .side_index(side)
            .by_file
            .get(&path)
            .map(|v| v.iter().filter(|k| *k != key).cloned().collect())
            .unwrap_or_default();
        via_file = true;
    }
    let set: BTreeSet<&str> = list.iter().map(String::as_str).collect();
    let parent_of = |k: &str| facts.entity(k).and_then(|e| e.parent.map(String::from));
    let mut rel = BTreeMap::new();
    let mut shape = Vec::new();
    let mut by_shape: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut top_names = Vec::new();
    for k in &list {
        let Some(e) = facts.entity(k) else { continue };
        // Walk up to the top of the content.
        let mut top = k.clone();
        while let Some(p) = parent_of(&top) {
            if set.contains(p.as_str()) {
                top = p;
            } else {
                break;
            }
        }
        let gk = cx.group_key(&e);
        let (prefix, top_gk) = match facts.entity(&top) {
            Some(t) => {
                let pk = t
                    .parent
                    .and_then(|p| facts.entity(p))
                    .map(|p| cx.group_key(&p))
                    .unwrap_or_default();
                if top == *k {
                    top_names.push(t.name.to_string());
                }
                (pk, cx.group_key(&t))
            }
            None => (String::new(), String::new()),
        };
        let r = gk.strip_prefix(prefix.as_str()).unwrap_or(&gk).to_string();
        let s = format!("${}", gk.strip_prefix(top_gk.as_str()).unwrap_or(""));
        rel.insert(r, k.clone());
        if top != *k {
            by_shape.entry(s.clone()).or_default().push(k.clone());
        }
        shape.push(s);
    }
    // Only a file can be renamed together with the type it holds: the shape
    // (names of the tops erased) is evidence for files alone.
    if class != RoleClass::File {
        shape.clear();
        by_shape.clear();
    }
    shape.sort();
    top_names.sort();
    let signature = if class == RoleClass::File {
        shape.join("\u{1}")
    } else {
        rel.keys().cloned().collect::<Vec<_>>().join("\u{1}")
    };
    Content {
        via_file,
        signature,
        rel,
        shape,
        by_shape,
        top_names,
    }
}

fn int(v: Option<&Value>) -> Option<i64> {
    match v {
        Some(Value::Int(i)) => Some(*i),
        _ => None,
    }
}

fn multiset_jaccard(a: &[String], b: &[String]) -> (usize, usize) {
    let (mut i, mut j, mut common) = (0, 0, 0);
    while i < a.len() && j < b.len() {
        match a[i].cmp(&b[j]) {
            std::cmp::Ordering::Equal => {
                common += 1;
                i += 1;
                j += 1;
            }
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
        }
    }
    (common, a.len() + b.len() - common)
}

fn stem(file_name: &str) -> &str {
    file_name.rsplit_once('.').map_or(file_name, |(s, _)| s)
}

/// Children of two containers left without a partner by relative path and
/// paired by body fingerprint (`src.fp`, then `src.fpn`), one to one: a member
/// renamed with its container. What these children hold follows them.
fn fingerprint_children(cx: &DetectCx<'_>, cb: &Content, ca: &Content) -> Vec<(String, String)> {
    let only_b: Vec<(&String, &String)> = cb
        .rel
        .iter()
        .filter(|(r, _)| !ca.rel.contains_key(*r))
        .collect();
    let only_a: Vec<(&String, &String)> = ca
        .rel
        .iter()
        .filter(|(r, _)| !cb.rel.contains_key(*r))
        .collect();
    if only_b.is_empty() || only_a.is_empty() {
        return Vec::new();
    }
    let fp = |side: Side, k: &str, prop: &str| -> Option<i64> {
        cx.facts(side)
            .entity(k)
            .and_then(|e| int(e.props.get(prop)))
    };
    let mut taken_b: BTreeSet<&str> = BTreeSet::new();
    let mut taken_a: BTreeSet<&str> = BTreeSet::new();
    let mut tops: Vec<(&String, &String)> = Vec::new();
    for prop in [props::FP, props::FPN] {
        let mut left: BTreeMap<i64, Vec<(&String, &String)>> = BTreeMap::new();
        let mut right: BTreeMap<i64, Vec<(&String, &String)>> = BTreeMap::new();
        for (r, k) in &only_b {
            if taken_b.contains(r.as_str()) {
                continue;
            }
            if let Some(v) = fp(Side::Before, k, prop) {
                left.entry(v).or_default().push((r, k));
            }
        }
        for (r, k) in &only_a {
            if taken_a.contains(r.as_str()) {
                continue;
            }
            if let Some(v) = fp(Side::After, k, prop) {
                right.entry(v).or_default().push((r, k));
            }
        }
        for (v, l) in &left {
            if let (&[(rb, kb)], Some(&[(ra, ka)])) =
                (l.as_slice(), right.get(v).map(Vec::as_slice))
            {
                taken_b.insert(rb.as_str());
                taken_a.insert(ra.as_str());
                tops.push((rb, kb));
                tops.push((ra, ka));
            }
        }
    }
    // Pair up: `tops` holds before/after alternately.
    let mut out: Vec<(String, String)> = Vec::new();
    let mut rels: Vec<(&String, &String)> = Vec::new();
    for pair in tops.chunks(2) {
        let [(rb, kb), (ra, ka)] = pair else { continue };
        out.push(((*kb).clone(), (*ka).clone()));
        rels.push((rb, ra));
    }
    // What the paired children hold follows them, under the same suffix.
    for (rb, ra) in rels {
        for (r2, k2) in &only_b {
            let Some(suffix) = r2.strip_prefix(rb.as_str()) else {
                continue;
            };
            if suffix.is_empty() {
                continue;
            }
            if let Some(k3) = ca.rel.get(&format!("{ra}{suffix}"))
                && only_a.iter().any(|(_, k)| *k == k3)
            {
                out.push(((*k2).clone(), k3.clone()));
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

fn analyse(
    cx: &DetectCx<'_>,
    class: RoleClass,
    b: &str,
    a: &str,
    cb: &Content,
    ca: &Content,
) -> Option<Pairing> {
    let (be, ae) = (cx.before.entity(b)?, cx.after.entity(a)?);
    let name_equal = be.name == ae.name;
    let image = |p: Option<&str>| {
        p.map(|p| {
            cx.state
                .pairs
                .get(p)
                .cloned()
                .unwrap_or_else(|| cx.state.rewrite(p))
        })
    };
    let parent_moved = match (image(be.parent), ae.parent) {
        (None, None) => false,
        (Some(x), Some(y)) => x != y,
        _ => true,
    };
    let path_changed = be.file != ae.file;

    let content: Vec<(String, String)> = cb
        .rel
        .iter()
        .filter_map(|(r, kb)| ca.rel.get(r).map(|ka| (kb.clone(), ka.clone())))
        .collect();
    let by_fp = fingerprint_children(cx, cb, ca);
    let union = cb.rel.len() + ca.rel.len() - content.len() - by_fp.len();
    let (shape_common, shape_union) = multiset_jaccard(&cb.shape, &ca.shape);

    let (mut fp_equal, mut fp_total) = (0, 0);
    let mut fp_pair = |kb: &str, ka: &str, modulo_names: bool| {
        let (Some(x), Some(y)) = (cx.before.entity(kb), cx.after.entity(ka)) else {
            return;
        };
        if let (Some(p), Some(q)) = (int(x.props.get(props::FP)), int(y.props.get(props::FP))) {
            fp_total += 1;
            if p == q {
                fp_equal += 1;
            } else if modulo_names
                && let (Some(p), Some(q)) =
                    (int(x.props.get(props::FPN)), int(y.props.get(props::FPN)))
            {
                fp_equal += usize::from(p == q);
            }
        }
    };
    if class == RoleClass::Type {
        fp_pair(b, a, !name_equal);
    }
    for (kb, ka) in &content {
        fp_pair(kb, ka, false);
    }
    for (kb, ka) in &by_fp {
        fp_pair(kb, ka, true);
    }
    // Paired by shape alone (the tops are named differently): the members
    // with a unique shape on both sides must still agree by fingerprint.
    if content.is_empty() {
        for (shape, kbs) in &cb.by_shape {
            if let ([kb], Some([ka])) = (kbs.as_slice(), ca.by_shape.get(shape).map(Vec::as_slice))
            {
                fp_pair(kb, ka, false);
            }
        }
    }

    let dir_backed = class == RoleClass::Namespace
        && content.iter().any(|(kb, _)| {
            cx.before
                .entity(kb)
                .is_some_and(|e| e.kind == model_core::EntityKind::File)
        });

    let name_follows = class == RoleClass::File
        && cb.top_names.iter().any(|n| n == stem(be.name))
        && ca.top_names.iter().any(|n| n == stem(ae.name));

    let j = [
        (union > 0).then(|| (content.len() + by_fp.len()) as f64 / union as f64),
        (shape_union > 0).then(|| shape_common as f64 / shape_union as f64),
    ]
    .into_iter()
    .flatten()
    .fold(None, |m: Option<f64>, x| Some(m.map_or(x, |m| m.max(x))));
    let f = (fp_total > 0).then(|| fp_equal as f64 / fp_total as f64);
    let mut score = match (j, f) {
        (Some(j), Some(f)) => 0.7 * j + 0.3 * f,
        (Some(j), None) => j,
        (None, Some(f)) => 0.8 * f,
        (None, None) => 0.0,
    };
    // Most children agree (by path or by fingerprint): edited bodies do not
    // disqualify the container, the member phase finds what changed inside.
    if let Some(j) = j
        && j >= 0.5
        && content.len() + by_fp.len() >= 1
    {
        score = score.max(0.6 + (j - 0.5) * 0.4);
    }
    if name_equal {
        score = score.max(0.35);
    }
    if score < 0.3 {
        return None;
    }
    Some(Pairing {
        class,
        before: b.to_string(),
        after: a.to_string(),
        name_equal,
        parent_moved,
        path_changed,
        dir_backed,
        structural: !cb.via_file && !ca.via_file,
        content,
        fp_children: by_fp.len(),
        union,
        shape_common,
        shape_union,
        fp_equal,
        fp_total,
        name_follows,
        score,
    })
}

/// Every plausible pairing of an unmatched before container of `class` with an
/// unmatched after container, blocked by name, content shape and own
/// fingerprint (never removed x added in full).
pub fn pairings(cx: &DetectCx<'_>, class: RoleClass) -> Vec<Pairing> {
    let pick = |side: Side, set: &BTreeSet<String>| -> Vec<String> {
        set.iter()
            .filter(|k| class_of(cx, side, k) == Some(class))
            .cloned()
            .collect()
    };
    let removed = pick(Side::Before, &cx.state.unmatched_before);
    let added = pick(Side::After, &cx.state.unmatched_after);
    if removed.is_empty() || added.is_empty() {
        return Vec::new();
    }
    let cb: BTreeMap<&str, Content> = removed
        .iter()
        .map(|k| (k.as_str(), content(cx, Side::Before, class, k)))
        .collect();
    let ca: BTreeMap<&str, Content> = added
        .iter()
        .map(|k| (k.as_str(), content(cx, Side::After, class, k)))
        .collect();

    let name = |side: Side, k: &str| {
        cx.facts(side)
            .entity(k)
            .map(|e| e.name.to_string())
            .unwrap_or_default()
    };
    let own_fpn = |side: Side, k: &str| -> Option<i64> {
        if class != RoleClass::Type {
            return None;
        }
        cx.facts(side)
            .entity(k)
            .and_then(|e| int(e.props.get(props::FPN)))
    };
    let mut by_name: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    let mut by_shape: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    let mut by_fpn: BTreeMap<i64, Vec<&str>> = BTreeMap::new();
    // Containers sharing one child (same relative path, or same body
    // fingerprint) with a container whose own body was edited.
    let mut by_child: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    let child_keys = |side: Side, c: &Content| -> Vec<String> {
        let mut v: Vec<String> = Vec::new();
        if class == RoleClass::File {
            return v;
        }
        for (r, k) in &c.rel {
            v.push(format!("r{r}"));
            if let Some(f) = cx
                .facts(side)
                .entity(k)
                .and_then(|e| int(e.props.get(props::FP)))
            {
                v.push(format!("f{f}"));
            }
        }
        v
    };
    for a in &added {
        for key in child_keys(Side::After, &ca[a.as_str()]) {
            by_child.entry(key).or_default().push(a);
        }
    }
    for a in &added {
        by_name.entry(name(Side::After, a)).or_default().push(a);
        let c = &ca[a.as_str()];
        if !c.signature.is_empty() {
            by_shape.entry(c.signature.clone()).or_default().push(a);
        }
        if let Some(f) = own_fpn(Side::After, a) {
            by_fpn.entry(f).or_default().push(a);
        }
    }
    let mut out = Vec::new();
    for b in &removed {
        let c = &cb[b.as_str()];
        let mut near: BTreeSet<&str> = BTreeSet::new();
        if let Some(v) = by_name.get(&name(Side::Before, b)) {
            near.extend(v.iter().copied());
        }
        if !c.signature.is_empty()
            && let Some(v) = by_shape.get(&c.signature)
        {
            near.extend(v.iter().copied());
        }
        if let Some(f) = own_fpn(Side::Before, b)
            && let Some(v) = by_fpn.get(&f)
        {
            near.extend(v.iter().copied());
        }
        for key in child_keys(Side::Before, c) {
            if let Some(v) = by_child.get(&key)
                && v.len() <= CHILD_BUCKET
            {
                near.extend(v.iter().copied());
            }
        }
        for a in near.into_iter().take(BLOCK_LIMIT) {
            if let Some(p) = analyse(cx, class, b, a, c, &ca[a]) {
                out.push(p);
            }
        }
    }
    out
}

/// Facts of an entity on a side, for roles in candidates.
pub fn entity<'a>(cx: &DetectCx<'a>, side: Side, key: &str) -> Option<EntityFacts<'a>> {
    cx.facts(side).entity(key)
}

// ---- helpers shared by the container operators ----

use super::behaviour;
use super::types::{Binding, Candidate, Check, Confidence, OperatorId, Tri};

/// The binding of a pairing: `source` (before) and `target` (after).
pub fn binding(p: &Pairing) -> Binding {
    Binding::new()
        .with("source", Side::Before, p.before.clone())
        .with("target", Side::After, p.after.clone())
}

/// The pairing a binding was made from.
pub fn find(cx: &DetectCx<'_>, b: &Binding) -> Option<Pairing> {
    let (src, dst) = (b.first("source")?, b.first("target")?);
    let class = class_of(cx, Side::Before, src)?;
    cx.pairings(class)
        .iter()
        .find(|p| p.before == src && p.after == dst)
        .cloned()
}

/// Pairs the step moved or renamed: the container, then its content.
pub fn moved_pairs(p: &Pairing) -> Vec<(String, String)> {
    std::iter::once((p.before.clone(), p.after.clone()))
        .chain(p.content.iter().cloned())
        .collect()
}

/// A candidate from a pairing. `rename` says the name changes, which caps the
/// confidence at `likely` unless resolved references follow the entity.
pub fn candidate(cx: &DetectCx<'_>, op: OperatorId, p: &Pairing, rename: bool) -> Candidate {
    let mut evidence = p.evidence();
    let mut confidence = if p.score >= 0.6 {
        Confidence::Likely
    } else {
        Confidence::Low
    };
    let complete = p.complete() && !p.content.is_empty();
    if complete && !rename {
        confidence = Confidence::Exact;
    }
    if rename && p.class != RoleClass::File {
        let refs = behaviour::references(cx, &[(p.before.clone(), p.after.clone())]);
        if complete && refs.strong_total > 0 && refs.strong_lost == 0 {
            confidence = Confidence::Exact;
        }
        evidence.extend(refs.evidence());
    }
    let approximate = p.quality().is_some_and(|j| j < 1.0) || p.fp_ratio().is_some_and(|f| f < 1.0);
    Candidate {
        operator: op,
        binding: binding(p),
        evidence,
        score: (p.score * 1000.0).round() / 1000.0,
        confidence,
        approximate,
    }
    .normalise()
}

/// Candidates of `op` over the pairings of `class` that `keep` accepts;
/// `rename(p)` says the pairing changes the name.
pub fn candidates(
    cx: &DetectCx<'_>,
    op: OperatorId,
    class: RoleClass,
    keep: impl Fn(&Pairing) -> bool,
) -> Vec<Candidate> {
    cx.pairings(class)
        .iter()
        .filter(|p| keep(p))
        .map(|p| candidate(cx, op, p, !p.name_equal && class != RoleClass::File))
        .collect()
}

/// The source exists in `state` and the target key is free.
pub fn precondition(state: &dyn model_diff::Facts, b: &Binding) -> Check {
    let (Some(src), Some(dst)) = (b.first("source"), b.first("target")) else {
        return Check::Unchecked("binding has no source and target");
    };
    let mut failed = Vec::new();
    if state.entity(src).is_none() {
        failed.push(format!("source `{src}` does not exist"));
    }
    if src != dst && state.entity(dst).is_some() {
        failed.push(format!("target `{dst}` already exists"));
    }
    if failed.is_empty() {
        Check::Held
    } else {
        Check::Failed(failed)
    }
}

/// The target exists in `after`.
pub fn postcondition(after: &dyn model_diff::Facts, b: &Binding) -> Check {
    match b.first("target") {
        Some(t) if after.entity(t).is_some() => Check::Held,
        Some(t) => Check::Failed(vec![format!("target `{t}` does not exist")]),
        None => Check::Unchecked("binding has no target"),
    }
}

/// Behaviour verdict of a container step.
pub fn verdict(cx: &DetectCx<'_>, op: &str, b: &Binding) -> (Tri, String) {
    match find(cx, b) {
        Some(p) => behaviour::verdict(cx, op, &moved_pairs(&p), !p.name_equal),
        None => (Tri::Unknown, "binding not found among the pairings".into()),
    }
}

/// The inverse of a move or rename: same operator, roles swapped.
pub fn inverse(id: OperatorId, b: &Binding) -> Option<(OperatorId, Binding)> {
    let (s, t) = (b.first("source")?, b.first("target")?);
    Some((
        id,
        Binding::new()
            .with("source", Side::Before, t)
            .with("target", Side::After, s),
    ))
}
