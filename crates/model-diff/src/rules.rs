//! Key normalisation rules: the `keys` section of a language profile.
//!
//! Rules are data chosen per language by the caller; this crate names no
//! language. A rule set turns an entity key into a *group key*: the identity
//! shared by the entities that may be the same one on both sides.

use std::collections::BTreeMap;

use model_core::{Descriptor, SymbolKey};
use serde::{Deserialize, Serialize};

use crate::error::Result;

/// How keys are normalised before matching.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct KeyRules {
    /// Fine kind names that are not matched at all (line-keyed comments...).
    pub ignore_kinds: Vec<String>,
    /// Strip ordinal disambiguators: SCIP method `(+n)` and the sibling
    /// suffix `name+n` of any descriptor.
    pub ordinal: bool,
    /// In a descriptor like ``impl#[`EntityRef<'m>`]`` drop the `<...>` part.
    pub normalise_impl_generics: bool,
    /// Compare descriptors only (scheme, manager, package and version are
    /// ignored), like `SymbolKey::same_descriptors`.
    pub ignore_package: bool,
}

impl Default for KeyRules {
    fn default() -> Self {
        KeyRules {
            ignore_kinds: Vec::new(),
            ordinal: false,
            normalise_impl_generics: false,
            ignore_package: true,
        }
    }
}

impl KeyRules {
    pub fn ignores(&self, kind_name: &str) -> bool {
        self.ignore_kinds.iter().any(|k| k == kind_name)
    }

    /// Group key of `key`: the descriptors (and the package when it is not
    /// ignored), normalised. A key that does not parse, or a local key, is
    /// its own group key.
    pub fn group_key(&self, key: &str) -> String {
        let Ok(parsed) = SymbolKey::parse(key) else {
            return key.to_string();
        };
        let SymbolKey::Global { descriptors, .. } = &parsed else {
            return key.to_string();
        };
        let mut out = String::new();
        if !self.ignore_package {
            // The package part is the first four space-separated fields.
            let mut fields = key.splitn(5, ' ');
            for f in fields.by_ref().take(4) {
                out.push_str(f);
                out.push(' ');
            }
        }
        let mut previous_is_impl = false;
        for d in descriptors {
            let d = self.descriptor(d, previous_is_impl);
            previous_is_impl = matches!(&d, Descriptor::Type(n) if n == "impl");
            out.push_str(&d.to_string());
        }
        out
    }

    fn descriptor(&self, d: &Descriptor, after_impl: bool) -> Descriptor {
        let mut d = d.clone();
        if self.normalise_impl_generics {
            match &mut d {
                Descriptor::TypeParameter(n) if after_impl => *n = drop_angles(n),
                Descriptor::Meta(n) => *n = drop_angles(n),
                _ => {}
            }
        }
        if self.ordinal {
            match &mut d {
                Descriptor::Method {
                    name,
                    disambiguator,
                } => {
                    if is_ordinal(disambiguator) {
                        disambiguator.clear();
                    }
                    *name = strip_suffix(name);
                }
                Descriptor::Namespace(n)
                | Descriptor::Type(n)
                | Descriptor::Term(n)
                | Descriptor::TypeParameter(n)
                | Descriptor::Meta(n)
                | Descriptor::Macro(n) => *n = strip_suffix(n),
                Descriptor::Parameter(_) => {}
            }
        }
        d
    }
}

/// `+` followed by digits only.
fn is_ordinal(s: &str) -> bool {
    s.strip_prefix('+')
        .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
}

/// `name+3` -> `name`; anything else unchanged.
fn strip_suffix(name: &str) -> String {
    if let Some(i) = name.rfind('+')
        && i > 0
        && is_ordinal(&name[i..])
    {
        return name[..i].to_string();
    }
    name.to_string()
}

/// Removes every balanced `<...>` group.
fn drop_angles(name: &str) -> String {
    let mut depth = 0usize;
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        match c {
            '<' => depth += 1,
            '>' if depth > 0 => depth -= 1,
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out
}

/// Rules per language (the language id of the entity) and a default.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DiffOptions {
    pub rules: BTreeMap<String, KeyRules>,
    pub default: KeyRules,
}

impl DiffOptions {
    /// Reads options from JSON.
    pub fn from_json_str(s: &str) -> Result<DiffOptions> {
        Ok(serde_json::from_str(s)?)
    }

    /// Rules for an entity of `language`.
    pub fn rules_for(&self, language: Option<&str>) -> &KeyRules {
        language
            .and_then(|l| self.rules.get(l))
            .unwrap_or(&self.default)
    }

    /// Names of the normalisation steps any rule set enables.
    pub fn normalisation(&self) -> Vec<String> {
        let all = || std::iter::once(&self.default).chain(self.rules.values());
        let mut out = Vec::new();
        if all().any(|r| r.ignore_package) {
            out.push("package".to_string());
        }
        if all().any(|r| r.ordinal) {
            out.push("ordinal_disambiguators".to_string());
        }
        if all().any(|r| r.normalise_impl_generics) {
            out.push("impl_generics".to_string());
        }
        if all().any(|r| !r.ignore_kinds.is_empty()) {
            out.push("ignored_kinds".to_string());
        }
        out
    }
}
