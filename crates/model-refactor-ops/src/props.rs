//! Names of the optional fingerprint props (frontend facts, see
//! `model_core::FINGERPRINT_PROP` and its siblings).

/// Token-identical body (name excluded).
pub(crate) const FP: &str = model_core::FINGERPRINT_PROP;
/// Identical modulo identifier renamings.
pub(crate) const FPN: &str = model_core::FINGERPRINT_NORM_PROP;
/// SimHash of token 3-grams.
#[allow(dead_code)]
pub(crate) const SIM: &str = model_core::SIMHASH_PROP;
/// Number of body tokens.
pub const TOKENS: &str = model_core::TOKENS_PROP;
