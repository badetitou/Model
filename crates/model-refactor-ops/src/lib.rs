//! Refactoring operators for code models (design
//! `docs/refactoring-detection.md`, section 2).
//!
//! - [`ops`]: the operator trait, the catalogue with its literature aliases,
//!   the built-in operators and the [`ops::Plugin`] trait;
//! - [`profile`]: language profiles as data (operators read them);
//! - [`Error`]: typed errors with a stable code.
//!
//! Depends on `model-core` and `model-diff` only. Plugin authors depend on
//! this crate; the detection engine lives in `model-refactor`, which
//! re-exports everything here.
//!
//! No language and no fine kind is named here: they come from profiles.

mod error;
pub mod ops;
pub mod profile;
pub mod props;

pub use error::{Error, Result};
pub use profile::{Profile, Profiles};
