//! Operators, the catalogue and plug-ins (design §2.4, §3, §5.1).
//!
//! Nothing here may depend on the engine, detection or JSON modules of this
//! crate: this directory moves to `model-refactor-ops` as a file move.

pub mod behaviour;
pub mod catalogue;
pub mod containers;
pub mod cx;
pub mod extraction;
pub mod members;
pub mod operator;
pub mod registry;
pub mod tier2;
pub mod types;
pub mod typesplit;

pub use catalogue::{CatalogueEntry, aliases_for, catalogue};
pub use cx::{DetectCx, MatchState, SideIndex, rewrite_with};
pub use operator::{Operator, Plugin};
pub use registry::{builtin, builtin_ids};
pub use types::*;
