//! Plain data shared by operators, the engine and the report.

use std::collections::{BTreeMap, BTreeSet};

use model_core::{EntityKind, Provenance, RelationKind, Value};
use serde::{Deserialize, Serialize};

/// Stable identifier: never renamed, never reused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub struct OperatorId(pub &'static str);

impl OperatorId {
    pub fn as_str(self) -> &'static str {
        self.0
    }
}

/// Which model a role lives in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Before,
    After,
    Both,
}

impl Side {
    pub fn as_str(self) -> &'static str {
        match self {
            Side::Before => "before",
            Side::After => "after",
            Side::Both => "both",
        }
    }
}

/// What a role accepts: an archetype class, refined by the language profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RoleClass {
    Type,
    Callable,
    Variable,
    Namespace,
    File,
    MemberContainer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RoleSpec {
    pub name: &'static str,
    pub side: Side,
    pub accepts: RoleClass,
    pub many: bool,
}

/// A literature catalogue naming refactorings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Catalogue {
    Fowler2,
    Opdyke,
    RefactoringMiner,
    RefDiff,
}

impl Catalogue {
    pub const ALL: [Catalogue; 4] = [
        Catalogue::Fowler2,
        Catalogue::Opdyke,
        Catalogue::RefactoringMiner,
        Catalogue::RefDiff,
    ];

    /// Key used in the JSON report.
    pub fn key(self) -> &'static str {
        match self {
            Catalogue::Fowler2 => "fowler2",
            Catalogue::Opdyke => "opdyke",
            Catalogue::RefactoringMiner => "refactoringminer",
            Catalogue::RefDiff => "refdiff",
        }
    }
}

/// A name a catalogue gives to an operator; `when` restricts it to one role
/// class ("Rename Class" versus "Rename Method").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Alias {
    pub catalogue: Catalogue,
    pub name: &'static str,
    pub when: Option<RoleClass>,
}

/// Evidence an operator needs, so the output can say why it was not looked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Needs {
    pub fingerprints: bool,
    /// Minimal provenance for caller evidence.
    pub callers: Option<Provenance>,
    pub parameters: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Tier {
    /// Structural: keys, containment, kinds, props, relations.
    One = 1,
    /// Content: needs body fingerprints.
    Two = 2,
    /// Intra-body: out of scope.
    Three = 3,
}

/// When an operator runs: containers first (their key rewrites re-match their
/// descendants), then members, then content.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Phase {
    Container,
    Member,
    Content,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Confidence {
    Low,
    Likely,
    Exact,
}

impl Confidence {
    pub fn as_str(self) -> &'static str {
        match self {
            Confidence::Low => "low",
            Confidence::Likely => "likely",
            Confidence::Exact => "exact",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Tri {
    True,
    False,
    Unknown,
}

impl Tri {
    pub fn as_str(self) -> &'static str {
        match self {
            Tri::True => "true",
            Tri::False => "false",
            Tri::Unknown => "unknown",
        }
    }
}

/// Outcome of a pre- or postcondition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Check {
    Held,
    Failed(Vec<String>),
    Unchecked(&'static str),
}

impl Check {
    pub fn as_str(&self) -> &'static str {
        match self {
            Check::Held => "held",
            Check::Failed(_) => "failed",
            Check::Unchecked(_) => "unchecked",
        }
    }

    pub fn failed(&self) -> bool {
        matches!(self, Check::Failed(_))
    }
}

/// One role of a candidate: entities by key on their side. Keys of the
/// `Before` side are keys of the before model, whatever earlier steps did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoundRole {
    pub name: &'static str,
    pub side: Side,
    pub keys: Vec<String>,
    /// The entity takes part in the step without being consumed by it (the
    /// matched entity an annotation change is about, an owner): coverage does
    /// not let two steps compete for it.
    pub shared: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Binding {
    pub roles: Vec<BoundRole>,
}

impl Binding {
    pub fn new() -> Binding {
        Binding::default()
    }

    pub fn with(mut self, name: &'static str, side: Side, key: impl Into<String>) -> Binding {
        self.roles.push(BoundRole {
            name,
            side,
            keys: vec![key.into()],
            shared: false,
        });
        self
    }

    pub fn with_many(mut self, name: &'static str, side: Side, keys: Vec<String>) -> Binding {
        self.roles.push(BoundRole {
            name,
            side,
            keys,
            shared: false,
        });
        self
    }

    /// A role whose entities are not consumed by the step.
    pub fn with_shared(
        mut self,
        name: &'static str,
        side: Side,
        key: impl Into<String>,
    ) -> Binding {
        self.roles.push(BoundRole {
            name,
            side,
            keys: vec![key.into()],
            shared: true,
        });
        self
    }

    /// [`Binding::with_many`] for entities the step does not consume.
    pub fn with_many_shared(
        mut self,
        name: &'static str,
        side: Side,
        keys: Vec<String>,
    ) -> Binding {
        self.roles.push(BoundRole {
            name,
            side,
            keys,
            shared: true,
        });
        self
    }

    pub fn get(&self, name: &str) -> &[String] {
        self.roles
            .iter()
            .find(|r| r.name == name)
            .map_or(&[], |r| r.keys.as_slice())
    }

    pub fn first(&self, name: &str) -> Option<&str> {
        self.get(name).first().map(String::as_str)
    }

    /// Every bound key with its side, in role order.
    pub fn keys(&self) -> impl Iterator<Item = (Side, &str)> {
        self.roles
            .iter()
            .flat_map(|r| r.keys.iter().map(move |k| (r.side, k.as_str())))
    }

    /// The bound keys the step consumes: coverage lets one step per entity
    /// have it.
    pub fn exclusive_keys(&self) -> impl Iterator<Item = (Side, &str)> {
        self.roles
            .iter()
            .filter(|r| !r.shared)
            .flat_map(|r| r.keys.iter().map(move |k| (r.side, k.as_str())))
    }
}

/// Facts of an entity added by an [`Edit::Add`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NewEntity {
    pub kind: EntityKind,
    pub kind_name: String,
    pub name: String,
    pub parent: Option<String>,
    pub file: Option<String>,
    /// Facts of the `after` entity, so the created entity matches it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub external: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<model_core::Range>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name_range: Option<model_core::Range>,
    #[serde(default, skip_serializing_if = "model_core::Props::is_empty")]
    pub props: model_core::Props,
}

/// What replay and application understand. Keys are original `before` keys
/// for what exists there and `after` keys for what is produced.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "edit", rename_all = "snake_case")]
pub enum Edit {
    /// The entity `from` and its descendants get the key prefix `to`.
    RekeyPrefix {
        from: String,
        to: String,
    },
    /// `key` (a before key) now has `new_parent` (an after key).
    Reparent {
        key: String,
        new_parent: Option<String>,
    },
    SetName {
        key: String,
        name: String,
    },
    /// Every entity of source file `from` is now in file `to`.
    SetFile {
        from: String,
        to: String,
    },
    /// The entity `key` alone is now defined in file `file`.
    SetFileOf {
        key: String,
        file: Option<String>,
    },
    SetProp {
        key: String,
        prop: String,
        value: Option<Value>,
    },
    Add {
        key: String,
        entity: NewEntity,
    },
    Remove {
        key: String,
    },
    /// References to `from` now point to `to`.
    RetargetRelations {
        from: String,
        to: String,
    },
    /// The relation `from -kind-> to` now exists. Keys are original `before`
    /// keys for entities that exist there, `after` keys otherwise.
    AddRelation {
        from: String,
        kind: RelationKind,
        to: String,
    },
    /// The relation `from -kind-> to` (original `before` keys) is gone.
    RemoveRelation {
        from: String,
        kind: RelationKind,
        to: String,
    },
}

/// The primitive delta items a binding accounts for. Items are strings:
/// `rm:KEY` (removed, before key), `add:KEY` (added, after key),
/// `chg:KEY:FACET` (changed, before key) and `rel-:FROM:KIND:TO` /
/// `rel+:FROM:KIND:TO` (a relation lost or gained between entities that
/// exist on both sides, before and after keys respectively).
///
/// `shared` items are accounted for without being claimed: several steps may
/// explain the same one (the fingerprint of an owner whose members several
/// steps changed, an external type several declarations now name).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Explained {
    pub items: BTreeSet<String>,
    pub shared: BTreeSet<String>,
}

impl Explained {
    pub fn removed(&mut self, key: &str) {
        self.items.insert(format!("rm:{key}"));
    }
    pub fn added(&mut self, key: &str) {
        self.items.insert(format!("add:{key}"));
    }
    pub fn changed(&mut self, key: &str, facet: &str) {
        self.items.insert(format!("chg:{key}:{facet}"));
    }
    pub fn relation_removed(&mut self, from: &str, kind: &RelationKind, to: &str) {
        self.items
            .insert(format!("rel-:{from}:{}:{to}", kind.as_str()));
    }
    pub fn relation_added(&mut self, from: &str, kind: &RelationKind, to: &str) {
        self.items
            .insert(format!("rel+:{from}:{}:{to}", kind.as_str()));
    }
    /// The body fingerprint change of `key` (a before key) is accounted for.
    pub fn shared_fingerprint(&mut self, key: &str) {
        self.shared.insert(format!("fp:{key}"));
    }
    /// An entity that exists only as the end of explained relations.
    pub fn shared_entity(&mut self, key: &str, added: bool) {
        self.shared
            .insert(format!("{}:{key}", if added { "add" } else { "rm" }));
    }
    /// Relations the items name.
    pub fn relation_items(&self) -> usize {
        self.items
            .iter()
            .filter(|i| i.starts_with("rel-:") || i.starts_with("rel+:"))
            .count()
    }
    pub fn len(&self) -> usize {
        self.items.len()
    }
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

/// One piece of evidence behind a candidate.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Evidence {
    pub kind: String,
    /// `"builtin"` or the id of the plug-in that added it.
    pub source: String,
    pub provenance: Option<Provenance>,
    /// `(shown, total)` for evidence that counts things.
    pub counted: Option<(usize, usize)>,
    pub value: Option<f64>,
    pub items: Vec<String>,
    pub detail: BTreeMap<String, String>,
}

impl Evidence {
    pub fn new(kind: &str) -> Evidence {
        Evidence {
            kind: kind.to_string(),
            source: "builtin".to_string(),
            provenance: None,
            counted: None,
            value: None,
            items: Vec::new(),
            detail: BTreeMap::new(),
        }
    }

    pub fn counted(kind: &str, shown: usize, total: usize) -> Evidence {
        Evidence {
            counted: Some((shown, total)),
            ..Evidence::new(kind)
        }
    }

    pub fn valued(kind: &str, value: f64) -> Evidence {
        Evidence {
            value: Some(value),
            ..Evidence::new(kind)
        }
    }

    pub fn with_provenance(mut self, p: Provenance) -> Evidence {
        self.provenance = Some(p);
        self
    }

    pub fn with_items(mut self, items: Vec<String>) -> Evidence {
        self.items = items;
        self
    }

    pub fn with_detail(mut self, k: &str, v: impl Into<String>) -> Evidence {
        self.detail.insert(k.to_string(), v.into());
        self
    }

    pub fn from_source(mut self, source: &str) -> Evidence {
        self.source = source.to_string();
        self
    }
}

/// An operator's proposal: a binding with its evidence.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub operator: OperatorId,
    pub binding: Binding,
    pub evidence: Vec<Evidence>,
    pub score: f64,
    pub confidence: Confidence,
    pub approximate: bool,
}

impl Candidate {
    /// Applies the rule of design §4.2: `tree_sitter` provenance evidence or a
    /// similarity below 1 makes a candidate approximate, and approximate is
    /// never exact.
    pub fn normalise(mut self) -> Candidate {
        let uses_syntax = self
            .evidence
            .iter()
            .any(|e| e.provenance == Some(Provenance::TreeSitter));
        let inexact = self.evidence.iter().any(|e| {
            e.kind.contains("similar")
                || e.value
                    .is_some_and(|v| v < 1.0 && e.kind.contains("similar"))
        });
        if uses_syntax || inexact {
            self.approximate = true;
        }
        if self.approximate && self.confidence == Confidence::Exact {
            self.confidence = Confidence::Likely;
        }
        self
    }
}
