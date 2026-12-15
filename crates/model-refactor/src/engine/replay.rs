//! Replay (design §6.2): apply the edits of the steps to `before` as an
//! [`Overlay`], then take the structural delta against `after`. The residual
//! is that delta; a step whose removal does not grow it explains nothing.
//!
//! The delta is evaluated over the items of the initial diff only (what was
//! added, removed or changed, and its relations), so a replay costs the size
//! of the delta, not of the models.

use std::collections::{BTreeMap, BTreeSet};

use model_core::EntityKind;
use model_diff::{Diff, EntityFacts, Facts};

use super::overlay::Overlay;
use super::report::{Residual, ResidualChange, ResidualEntity, ResidualRelation};
use crate::ops::{Edit, SideIndex};
use crate::profile::Profiles;

/// What a replay reads, built once per detection.
pub struct ReplayEnv<'a> {
    pub before: &'a dyn Facts,
    pub after: &'a dyn Facts,
    pub diff: &'a Diff,
    pub profiles: &'a Profiles,
    pub before_index: &'a SideIndex,
    /// The initial matching, before -> after and back.
    pub pairs: BTreeMap<String, String>,
    pub reverse: BTreeMap<String, String>,
    /// Added after keys by normalised key.
    pub after_groups: BTreeMap<String, Vec<String>>,
}

impl<'a> ReplayEnv<'a> {
    pub fn new(
        before: &'a dyn Facts,
        after: &'a dyn Facts,
        diff: &'a Diff,
        profiles: &'a Profiles,
        before_index: &'a SideIndex,
    ) -> ReplayEnv<'a> {
        let pairs: BTreeMap<String, String> = diff
            .matching
            .pairs
            .iter()
            .map(|p| (p.before.clone(), p.after.clone()))
            .collect();
        let reverse = pairs.iter().map(|(b, a)| (a.clone(), b.clone())).collect();
        let mut env = ReplayEnv {
            before,
            after,
            diff,
            profiles,
            before_index,
            pairs,
            reverse,
            after_groups: BTreeMap::new(),
        };
        for a in &diff.matching.added {
            let g = env.group(after, a);
            env.after_groups.entry(g).or_default().push(a.clone());
        }
        env
    }

    fn group(&self, facts: &dyn Facts, key: &str) -> String {
        let lang = facts.entity(key).and_then(|e| e.language);
        format!(
            "{}\u{0}{}",
            lang.unwrap_or_default(),
            self.profiles.rules_for(lang).group_key(key)
        )
    }

    /// Number of items of the initial delta: removed, added and changed
    /// entities, added and removed relations.
    pub fn total_items(&self) -> usize {
        let d = &self.diff.delta;
        d.added.len()
            + d.removed.len()
            + d.changed.len()
            + d.relations_added.len()
            + d.relations_removed.len()
    }
}

fn is_fingerprint(k: &str) -> bool {
    k.starts_with("src.")
}

fn facets_between(
    o: &EntityFacts<'_>,
    a: &EntityFacts<'_>,
    to_after: &dyn Fn(&str) -> String,
) -> Vec<String> {
    let mut out = Vec::new();
    if o.kind_name != a.kind_name {
        out.push("kind".to_string());
    }
    let parent_ok = match (o.parent, a.parent) {
        (None, None) => true,
        (Some(p), Some(q)) => to_after(p) == q,
        _ => false,
    };
    if !parent_ok {
        out.push("parent".to_string());
    }
    if o.name != a.name {
        out.push("name".to_string());
    }
    if o.file != a.file {
        out.push("file".to_string());
    }
    let strip = |p: &model_core::Props| -> Vec<(String, model_core::Value)> {
        p.iter()
            .filter(|(k, _)| !is_fingerprint(k))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect()
    };
    if strip(o.props) != strip(a.props) {
        out.push("props".to_string());
    }
    if o.props
        .iter()
        .any(|(k, v)| is_fingerprint(k) && a.props.get(k).is_some_and(|w| w != v))
    {
        out.push("fingerprint".to_string());
    }
    out
}

/// The residual after `edits`.
pub fn residual(env: &ReplayEnv<'_>, edits: &[Edit]) -> Residual {
    let ov = Overlay::new(env.before, edits, env.before_index);
    let m = &env.diff.matching;
    // What the edits create or delete outright.
    let mut created: BTreeSet<&str> = BTreeSet::new();
    let mut deleted_relations: BTreeSet<(&str, &str, &str)> = BTreeSet::new();
    for e in edits {
        match e {
            Edit::Add { key, .. } => {
                created.insert(key);
            }
            Edit::RemoveRelation { from, kind, to } => {
                deleted_relations.insert((from, kind.as_str(), to));
            }
            _ => {}
        }
    }
    let added_set: BTreeSet<&str> = m.added.iter().map(String::as_str).collect();

    // Removed entities that land on an added one under the rewrite.
    let mut by_ov: BTreeMap<String, String> = BTreeMap::new();
    let mut rev_ov: BTreeMap<String, String> = BTreeMap::new();
    let mut by_orig: BTreeMap<&str, String> = BTreeMap::new();
    let mut taken: BTreeSet<String> = BTreeSet::new();
    let mut unmatched_removed: Vec<&str> = Vec::new();
    for b in &m.removed {
        let k2 = ov.rewrite(b);
        if ov.entity(&k2).is_none() {
            continue;
        }
        let found = if k2 != *b {
            if added_set.contains(k2.as_str()) && !taken.contains(&k2) {
                Some(k2.clone())
            } else {
                env.after_groups
                    .get(&env.group(&ov, &k2))
                    .and_then(|v| v.iter().find(|a| !taken.contains(*a)).cloned())
            }
        } else {
            None
        };
        match found {
            Some(a) => {
                taken.insert(a.clone());
                by_ov.insert(k2.clone(), a.clone());
                rev_ov.insert(a.clone(), k2);
                by_orig.insert(b, a);
            }
            None => unmatched_removed.push(b),
        }
    }

    let to_after = |k: &str| -> String {
        by_ov
            .get(k)
            .or_else(|| env.pairs.get(k))
            .cloned()
            .unwrap_or_else(|| k.to_string())
    };
    let to_ov = |a: &str| -> String {
        rev_ov
            .get(a)
            .cloned()
            .or_else(|| env.reverse.get(a).map(|b| ov.rewrite(b)))
            .unwrap_or_else(|| a.to_string())
    };

    let mut res = Residual::default();
    let info = |facts: &dyn Facts, key: &str| -> ResidualEntity {
        match facts.entity(key) {
            Some(e) => ResidualEntity {
                key: key.to_string(),
                kind: e.kind_name.to_string(),
                file: e.file.map(String::from),
                range: e.range,
            },
            None => ResidualEntity {
                key: key.to_string(),
                kind: String::new(),
                file: None,
                range: None,
            },
        }
    };

    // Removed: unmatched, minus namespaces that were vacated by the moves.
    for b in unmatched_removed {
        let vacated = env
            .before
            .entity(b)
            .is_some_and(|e| e.kind == EntityKind::Namespace)
            && env.before.children(b).next().is_some()
            && ov.children(b).next().is_none();
        if !vacated {
            res.entities_removed.push(info(env.before, b));
        }
    }

    // Added: unmatched, minus namespaces that exist only to hold moved content.
    fn implied(
        env: &ReplayEnv<'_>,
        taken: &BTreeSet<String>,
        added: &BTreeSet<&str>,
        key: &str,
    ) -> bool {
        let is_ns = env
            .after
            .entity(key)
            .is_some_and(|e| e.kind == EntityKind::Namespace);
        if !is_ns {
            return false;
        }
        let mut any = false;
        for c in env.after.children(key) {
            any = true;
            let ok = taken.contains(c)
                || env.reverse.contains_key(c)
                || (added.contains(c) && implied(env, taken, added, c));
            if !ok {
                return false;
            }
        }
        any
    }
    for a in &m.added {
        if taken.contains(a) || created.contains(a.as_str()) || implied(env, &taken, &added_set, a)
        {
            continue;
        }
        res.entities_added.push(info(env.after, a));
    }

    // Changed: initial changed pairs and the newly matched ones.
    let check = |before_key: &str, after_key: &str, res: &mut Residual| {
        let k = ov.rewrite(before_key);
        let (Some(o), Some(a)) = (ov.entity(&k), env.after.entity(after_key)) else {
            return;
        };
        let facets = facets_between(&o, &a, &to_after);
        if !facets.is_empty() {
            res.entities_changed.push(ResidualChange {
                before: before_key.to_string(),
                after: after_key.to_string(),
                facets,
            });
        }
    };
    for c in &env.diff.delta.changed {
        check(&c.before, &c.after, &mut res);
    }
    for (b, a) in &by_orig {
        check(b, a, &mut res);
    }

    // Relations.
    // A before key that exists there but not in the overlay was removed by a
    // step: the relations that touched it went with it.
    // An external entity (a library type) is not a step's own: the relations
    // to it are explained by relation edits only.
    let gone = |k: &str| {
        env.before.entity(k).is_some_and(|e| !e.external) && ov.entity(&ov.rewrite(k)).is_none()
    };
    let made = |k: &str| created.contains(k) && env.after.entity(k).is_some_and(|e| !e.external);
    for r in &env.diff.delta.relations_removed {
        if deleted_relations.contains(&(r.from.as_str(), r.kind.as_str(), r.to.as_str()))
            || gone(&r.from)
            || gone(&r.to)
        {
            continue;
        }
        let map = |k: &str| match env.before.entity(k) {
            Some(_) => to_after(&ov.rewrite(k)),
            None => k.to_string(),
        };
        let (from, to) = (map(&r.from), map(&r.to));
        let present = env
            .after
            .outgoing(&from, Some(&r.kind))
            .any(|x| x.other == to);
        if !present {
            res.relations_removed.push(ResidualRelation {
                from: r.from.clone(),
                kind: r.kind.as_str().to_string(),
                to: r.to.clone(),
            });
        }
    }
    for r in &env.diff.delta.relations_added {
        if made(&r.from) || made(&r.to) {
            continue;
        }
        let (from, to) = (to_ov(&r.from), to_ov(&r.to));
        let present = ov.outgoing(&from, Some(&r.kind)).any(|x| x.other == to);
        if !present {
            res.relations_added.push(ResidualRelation {
                from: r.from.clone(),
                kind: r.kind.as_str().to_string(),
                to: r.to.clone(),
            });
        }
    }

    res.entities_added.sort_by(|x, y| x.key.cmp(&y.key));
    res.entities_removed.sort_by(|x, y| x.key.cmp(&y.key));
    res.entities_changed.sort_by(|x, y| x.before.cmp(&y.before));
    for list in [&mut res.relations_added, &mut res.relations_removed] {
        list.sort_by(|x, y| (&x.from, &x.kind, &x.to).cmp(&(&y.from, &y.kind, &y.to)));
    }
    res
}
