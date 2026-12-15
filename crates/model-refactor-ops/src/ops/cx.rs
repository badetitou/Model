//! What operators read: both sides as [`Facts`], the diff, the profiles and
//! the matching as it stands (descendants re-matched under accepted key
//! rewrites). Plain data and queries: the engine mutates [`MatchState`].

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use model_core::EntityKind;
use model_diff::{Diff, EntityFacts, Facts, Matching};

use super::containers::{self, Pairing};
use super::types::{RoleClass, Side};
use crate::profile::Profiles;

/// The matching under the rewrites accepted so far.
#[derive(Debug, Clone, Default)]
pub struct MatchState {
    /// before key -> after key.
    pub pairs: BTreeMap<String, String>,
    pub reverse: BTreeMap<String, String>,
    pub unmatched_before: BTreeSet<String>,
    pub unmatched_after: BTreeSet<String>,
    /// `(from, to)` key prefixes of accepted container steps.
    pub rewrites: Vec<(String, String)>,
}

impl MatchState {
    pub fn from_matching(m: &Matching) -> MatchState {
        let mut s = MatchState::default();
        for p in &m.pairs {
            s.pairs.insert(p.before.clone(), p.after.clone());
            s.reverse.insert(p.after.clone(), p.before.clone());
        }
        s.unmatched_before = m.removed.iter().cloned().collect();
        s.unmatched_after = m.added.iter().cloned().collect();
        s
    }

    /// `key` under the accepted rewrites: the longest matching prefix wins.
    pub fn rewrite(&self, key: &str) -> String {
        rewrite_with(&self.rewrites, key)
    }

    pub fn pair(&mut self, before: &str, after: &str) {
        self.unmatched_before.remove(before);
        self.unmatched_after.remove(after);
        self.pairs.insert(before.to_string(), after.to_string());
        self.reverse.insert(after.to_string(), before.to_string());
    }

    pub fn is_matched_before(&self, key: &str) -> bool {
        self.pairs.contains_key(key)
    }

    pub fn is_matched_after(&self, key: &str) -> bool {
        self.reverse.contains_key(key)
    }
}

/// Longest-prefix rewrite of `key`.
pub fn rewrite_with(rewrites: &[(String, String)], key: &str) -> String {
    let mut best: Option<&(String, String)> = None;
    for r in rewrites {
        if key.starts_with(r.0.as_str()) && best.is_none_or(|b| r.0.len() > b.0.len()) {
            best = Some(r);
        }
    }
    match best {
        Some((from, to)) => format!("{to}{}", &key[from.len()..]),
        None => key.to_string(),
    }
}

/// Per-side lookups built once.
#[derive(Debug, Clone, Default)]
pub struct SideIndex {
    /// Source file -> keys of the entities defined in it.
    pub by_file: BTreeMap<String, Vec<String>>,
}

impl SideIndex {
    pub fn build(facts: &dyn Facts) -> SideIndex {
        let mut by_file: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for k in facts.keys() {
            if let Some(f) = facts.entity(k).and_then(|e| e.file.map(String::from)) {
                by_file.entry(f).or_default().push(k.to_string());
            }
        }
        for v in by_file.values_mut() {
            v.sort();
        }
        SideIndex { by_file }
    }
}

/// Everything an operator may read while detecting.
pub struct DetectCx<'a> {
    pub before: &'a dyn Facts,
    pub after: &'a dyn Facts,
    pub diff: &'a Diff,
    pub profiles: &'a Profiles,
    pub state: &'a MatchState,
    pub before_index: &'a SideIndex,
    pub after_index: &'a SideIndex,
    cache: RefCell<BTreeMap<RoleClass, Rc<Vec<Pairing>>>>,
}

impl<'a> DetectCx<'a> {
    pub fn new(
        before: &'a dyn Facts,
        after: &'a dyn Facts,
        diff: &'a Diff,
        profiles: &'a Profiles,
        state: &'a MatchState,
        before_index: &'a SideIndex,
        after_index: &'a SideIndex,
    ) -> DetectCx<'a> {
        DetectCx {
            before,
            after,
            diff,
            profiles,
            state,
            before_index,
            after_index,
            cache: RefCell::new(BTreeMap::new()),
        }
    }

    pub fn facts(&self, side: Side) -> &'a dyn Facts {
        match side {
            Side::After => self.after,
            _ => self.before,
        }
    }

    pub fn side_index(&self, side: Side) -> &'a SideIndex {
        match side {
            Side::After => self.after_index,
            _ => self.before_index,
        }
    }

    pub fn role_class(&self, e: &EntityFacts<'_>) -> RoleClass {
        role_class(self.profiles, e.language, e.kind, e.kind_name)
    }

    /// Normalised group key of an entity (the identity matching uses).
    pub fn group_key(&self, e: &EntityFacts<'_>) -> String {
        self.profiles.rules_for(e.language).group_key(e.key)
    }

    /// Descendants of `key` (excluding it), sorted.
    pub fn descendants(&self, side: Side, key: &str) -> Vec<String> {
        descendants(self.facts(side), key)
    }

    /// Container pairings of `class` over the unmatched entities, memoised for
    /// the lifetime of this context.
    pub fn pairings(&self, class: RoleClass) -> Rc<Vec<Pairing>> {
        if let Some(p) = self.cache.borrow().get(&class) {
            return p.clone();
        }
        let p = Rc::new(containers::pairings(self, class));
        self.cache.borrow_mut().insert(class, p.clone());
        p
    }
}

/// Archetype class of an entity, refined by the profile of its language.
pub fn role_class(
    profiles: &Profiles,
    language: Option<&str>,
    kind: EntityKind,
    kind_name: &str,
) -> RoleClass {
    let p = profiles.get(language);
    if p.is_member_container(kind_name) {
        return RoleClass::MemberContainer;
    }
    if p.roles.types.iter().any(|t| t == kind_name) {
        return RoleClass::Type;
    }
    match kind {
        EntityKind::Namespace => RoleClass::Namespace,
        EntityKind::File => RoleClass::File,
        EntityKind::Class
        | EntityKind::Interface
        | EntityKind::Trait
        | EntityKind::Enum
        | EntityKind::Struct
        | EntityKind::TypeAlias => RoleClass::Type,
        EntityKind::Method | EntityKind::Constructor | EntityKind::Function => RoleClass::Callable,
        EntityKind::Field | EntityKind::Property | EntityKind::Constant | EntityKind::Variable => {
            RoleClass::Variable
        }
    }
}

/// Descendants of `key` in `facts`, excluding it, sorted.
pub fn descendants(facts: &dyn Facts, key: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack: Vec<String> = facts.children(key).map(String::from).collect();
    while let Some(k) = stack.pop() {
        stack.extend(facts.children(&k).map(String::from));
        out.push(k);
    }
    out.sort();
    out.dedup();
    out
}
