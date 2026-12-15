//! Language profiles as data (design §5): how keys are normalised, which fine
//! kinds play which role, and which facts a language has. This crate names no
//! language: a profile is chosen by the `language` id of the entities.

use std::collections::{BTreeMap, BTreeSet};

use model_diff::{DiffOptions, KeyRules};
use serde::{Deserialize, Deserializer, Serialize};

use crate::error::{Error, Result};
use crate::ops::catalogue;

/// A fine kind that holds members without being a type (an impl block),
/// identified by the props that tell two of them apart.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MemberContainer {
    pub kind: String,
    /// The container is attached to the type it is named after (an
    /// impl block, which sits next to its type, not under it): it moves and
    /// is renamed with that type.
    #[serde(default)]
    pub attached_to_type: bool,
}

/// Fine kinds by role, beyond what the archetype says.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Roles {
    pub member_container: Vec<MemberContainer>,
    /// Fine kinds that are types though their archetype is not.
    #[serde(rename = "type")]
    pub types: Vec<String>,
    pub parameter: Vec<String>,
    pub local: Vec<String>,
    /// Fine kinds of annotation entities (when annotations are entities and
    /// not only a prop).
    pub annotation: Vec<String>,
}

/// Where a callable's signature comes from.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignatureSource {
    /// Parameter entities.
    Parameters,
    /// No signature fact.
    #[default]
    None,
    /// The arity is the number of separators in the name (keyword colons).
    ArityFromName(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Signature {
    pub source: SignatureSource,
}

/// Names of the props the operators read.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct PropsSpec {
    pub annotations: Option<String>,
    pub modifiers: Option<String>,
    /// A change of one of these props means the entity moved although its key
    /// did not change.
    pub move_props: Vec<String>,
}

/// How a language's fingerprints count tokens (design §6.3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct FingerprintSpec {
    /// Tokens a child's own name adds to the token count of its parent: the
    /// name is excluded from the child's own count but is part of the
    /// parent's body (`1` for an identifier, `0` when the frontend counts
    /// bodies without selectors).
    pub name_tokens: u32,
    /// Tokens the language requires in a type with no member (a placeholder
    /// statement): they disappear when the first member arrives.
    pub empty_body_tokens: u32,
}

impl Default for FingerprintSpec {
    fn default() -> Self {
        FingerprintSpec {
            name_tokens: 1,
            empty_body_tokens: 0,
        }
    }
}

/// Per-operator settings of a profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct OperatorSpec {
    /// `false` switches the operator off for the entities of this language
    /// (reported as not looked for).
    pub enabled: bool,
    /// Free settings for a plug-in operator that owns the entry.
    pub settings: serde_json::Value,
}

impl Default for OperatorSpec {
    fn default() -> Self {
        OperatorSpec {
            enabled: true,
            settings: serde_json::Value::Null,
        }
    }
}

const KEY_FIELDS: [&str; 4] = [
    "ignore_kinds",
    "ordinal",
    "normalise_impl_generics",
    "ignore_package",
];

/// `KeyRules` does not reject unknown fields; a typo in a profile must fail.
fn strict_keys<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<KeyRules, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    if let Some(map) = value.as_object() {
        for k in map.keys() {
            if !KEY_FIELDS.contains(&k.as_str()) {
                return Err(serde::de::Error::custom(format!(
                    "unknown field `{k}` in `keys`, expected one of {KEY_FIELDS:?}"
                )));
            }
        }
    }
    serde_json::from_value(value).map_err(serde::de::Error::custom)
}

/// One language's profile.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub language: String,
    pub version: u32,
    #[serde(default, deserialize_with = "strict_keys")]
    pub keys: KeyRules,
    #[serde(default)]
    pub roles: Roles,
    #[serde(default)]
    pub signature: Signature,
    #[serde(default)]
    pub props: PropsSpec,
    #[serde(default)]
    pub fingerprints: FingerprintSpec,
    /// Operator id -> the language is reflective for it (string or dynamic
    /// dispatch can reach what the operator changes).
    #[serde(default)]
    pub reflective: BTreeMap<String, bool>,
    /// Operator id -> per-operator settings: `enabled` and plug-in settings.
    #[serde(default)]
    pub operators: BTreeMap<String, OperatorSpec>,
}

impl Profile {
    /// Parses and validates a profile; operator ids must be those of the
    /// catalogue.
    pub fn from_json_str(s: &str) -> Result<Profile> {
        Profile::from_json_str_with(s, &[])
    }

    /// As [`Profile::from_json_str`], also accepting the ids of plug-in
    /// operators in `reflective` and `operators`.
    pub fn from_json_str_with(s: &str, plugin_operators: &[&str]) -> Result<Profile> {
        let p = Profile::from_json_str_deferred(s)?;
        p.check_operators(plugin_operators)?;
        Ok(p)
    }

    /// Parses a profile without checking its operator ids: they are checked
    /// later by [`Profile::check_operators`], once the plug-ins that may own
    /// some are known (`Engine::validate` does it for an engine).
    pub fn from_json_str_deferred(s: &str) -> Result<Profile> {
        let p: Profile = serde_json::from_str(s)?;
        if p.language.is_empty() {
            return Err(Error::Invalid {
                language: String::new(),
                reason: "empty language".into(),
            });
        }
        Ok(p)
    }

    /// Fails when `reflective` or `operators` name an id that is neither in
    /// the catalogue nor in `plugin_operators`.
    pub fn check_operators(&self, plugin_operators: &[&str]) -> Result<()> {
        let known: BTreeSet<&str> = catalogue()
            .iter()
            .map(|e| e.id.as_str())
            .chain(plugin_operators.iter().copied())
            .collect();
        for (section, ids) in [
            ("reflective", self.reflective.keys().collect::<Vec<_>>()),
            ("operators", self.operators.keys().collect::<Vec<_>>()),
        ] {
            if let Some(id) = ids.into_iter().find(|id| !known.contains(id.as_str())) {
                return Err(Error::Invalid {
                    language: self.language.clone(),
                    reason: format!("`{section}.{id}`: unknown operator id `{id}`"),
                });
            }
        }
        Ok(())
    }

    pub fn is_member_container(&self, kind_name: &str) -> bool {
        self.roles
            .member_container
            .iter()
            .any(|m| m.kind == kind_name)
    }

    /// Whether the container kind is attached to the type it is named after.
    pub fn is_attached_to_type(&self, kind_name: &str) -> bool {
        self.roles
            .member_container
            .iter()
            .any(|m| m.kind == kind_name && m.attached_to_type)
    }

    /// Whether the profile lets the operator run (the default).
    pub fn operator_enabled(&self, op: &str) -> bool {
        self.operators.get(op).is_none_or(|o| o.enabled)
    }

    pub fn reflective_for(&self, op: &str) -> bool {
        self.reflective.get(op).copied().unwrap_or(false)
    }
}

/// Profiles by language id.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Profiles {
    by_language: BTreeMap<String, Profile>,
    options: DiffOptions,
    fallback: Profile,
}

impl Profiles {
    pub fn new(profiles: impl IntoIterator<Item = Profile>) -> Profiles {
        let mut by_language = BTreeMap::new();
        for p in profiles {
            by_language.insert(p.language.clone(), p);
        }
        let options = DiffOptions {
            rules: by_language
                .iter()
                .map(|(l, p)| (l.clone(), p.keys.clone()))
                .collect(),
            default: KeyRules::default(),
        };
        Profiles {
            by_language,
            options,
            fallback: Profile::default(),
        }
    }

    /// Parses one profile per JSON string; a later profile replaces an earlier
    /// one of the same language.
    pub fn from_json_strs(sources: &[&str]) -> Result<Profiles> {
        Profiles::from_json_strs_with(sources, &[])
    }

    /// As [`Profiles::from_json_strs`], also accepting plug-in operator ids.
    pub fn from_json_strs_with(sources: &[&str], plugin_operators: &[&str]) -> Result<Profiles> {
        let mut all = Vec::with_capacity(sources.len());
        for s in sources {
            all.push(Profile::from_json_str_with(s, plugin_operators)?);
        }
        Ok(Profiles::new(all))
    }

    /// As [`Profiles::from_json_strs`] without checking operator ids: attach
    /// the plug-ins to an `Engine` and call `Engine::validate`, or call
    /// [`Profiles::check_operators`] yourself.
    pub fn from_json_strs_deferred(sources: &[&str]) -> Result<Profiles> {
        let mut all = Vec::with_capacity(sources.len());
        for s in sources {
            all.push(Profile::from_json_str_deferred(s)?);
        }
        Ok(Profiles::new(all))
    }

    /// [`Profile::check_operators`] for every profile.
    pub fn check_operators(&self, plugin_operators: &[&str]) -> Result<()> {
        self.by_language
            .values()
            .try_for_each(|p| p.check_operators(plugin_operators))
    }

    /// The profile of `language`, or an empty one (no normalisation, no role
    /// beyond the archetype).
    pub fn get(&self, language: Option<&str>) -> &Profile {
        language
            .and_then(|l| self.by_language.get(l))
            .unwrap_or(&self.fallback)
    }

    pub fn languages(&self) -> impl Iterator<Item = &Profile> {
        self.by_language.values()
    }

    /// Options for `model_diff::diff`: the `keys` section of every profile.
    pub fn to_diff_options(&self) -> DiffOptions {
        self.options.clone()
    }

    pub fn rules_for(&self, language: Option<&str>) -> &KeyRules {
        self.options.rules_for(language)
    }
}
