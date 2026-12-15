//! Refactoring detection between two code models (design
//! `docs/refactoring-detection.md`).
//!
//! - [`ops`] (crate `model-refactor-ops`, re-exported): the operator trait, the catalogue with its literature aliases,
//!   the built-in operators and the [`ops::Plugin`] trait;
//! - [`profile`]: language profiles as data;
//! - [`engine`]: [`Engine`] finds the steps that explain the difference of two
//!   models, orders and validates them, and reports the residual;
//! - the `model.refactor/1` document is [`Report::to_json`].
//!
//! No language and no fine kind is named here: they come from profiles.

pub mod engine;
mod json;
mod select;

pub use engine::apply::{apply, apply_edits};
pub use engine::{Engine, Options, Report, Residual, Step};
pub use json::SCHEMA;
pub use model_refactor_ops::{Error, Result, ops, profile, props};
pub use model_refactor_ops::{Profile, Profiles};
pub use select::{Applied, StepEdits, apply_selected, select};
