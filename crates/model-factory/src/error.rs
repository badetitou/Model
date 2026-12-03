//! Typed errors of the factory, each with a stable machine-readable code a
//! host can map to its own error type without string matching.

use std::path::PathBuf;

use model_index::IndexError;
use model_scip::ScipError;

/// Why a build or an incremental update failed. Match on the variant or on
/// [`Error::code`], never on the message.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The root to analyse is not a directory.
    #[error("not a directory: {}", .0.display())]
    NotADirectory(PathBuf),
    /// Inputs changed but the SCIP index was not refreshed (reindexing is off).
    #[error(
        "inputs changed but SCIP index {} was not refreshed; regenerate it or allow reindexing",
        path.display()
    )]
    IndexStale { path: PathBuf },
    /// A SCIP index that must be refreshed could not be produced (indexer
    /// missing, failed, or timed out); `details` holds the indexer's warnings.
    #[error("cannot refresh the SCIP index in {}: {details}", dir.display())]
    IndexUnavailable { dir: PathBuf, details: String },
    /// An input appeared or changed while the build ran: retry the update.
    #[error("{what}; retry the update")]
    InputChanged { what: String },
    /// A path given to an update is outside the root.
    #[error("path outside the analysed root: {}", path.display())]
    InvalidPath { path: PathBuf },
    #[error(transparent)]
    Scip(#[from] ScipError),
    #[error(transparent)]
    Index(#[from] IndexError),
    /// A filesystem failure.
    #[error("{context}: {source}")]
    Io {
        context: String,
        source: std::io::Error,
    },
    /// Anything else; the message is for humans only.
    #[error("{0:#}")]
    Internal(anyhow::Error),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

impl Error {
    /// Stable code, safe to match on: `factory.not_a_directory`,
    /// `factory.index_stale`, `factory.index_unavailable`,
    /// `factory.input_changed`, `factory.invalid_path`, `factory.io`, `factory.internal`, plus the
    /// codes of [`ScipError`] (`scip.*`) and [`IndexError`] (`index.*`).
    pub fn code(&self) -> &'static str {
        match self {
            Error::NotADirectory(_) => "factory.not_a_directory",
            Error::IndexStale { .. } => "factory.index_stale",
            Error::IndexUnavailable { .. } => "factory.index_unavailable",
            Error::InputChanged { .. } => "factory.input_changed",
            Error::InvalidPath { .. } => "factory.invalid_path",
            Error::Scip(e) => e.code(),
            Error::Index(e) => e.code(),
            Error::Io { .. } => "factory.io",
            Error::Internal(_) => "factory.internal",
        }
    }

    /// Whether the same call may succeed when retried.
    pub fn is_retryable(&self) -> bool {
        matches!(self, Error::InputChanged { .. })
    }
}

impl From<anyhow::Error> for Error {
    /// Internal code reports typed errors through `anyhow`; this recovers
    /// them, so adding context on the way does not hide the variant.
    fn from(e: anyhow::Error) -> Self {
        let e = match e.downcast::<Error>() {
            Ok(typed) => return typed,
            Err(e) => e,
        };
        let e = match e.downcast::<ScipError>() {
            Ok(typed) => return Error::Scip(typed),
            Err(e) => e,
        };
        let e = match e.downcast::<IndexError>() {
            Ok(typed) => return Error::Index(typed),
            Err(e) => e,
        };
        let message = format!("{e:#}");
        match e.downcast::<std::io::Error>() {
            Ok(source) => Error::Io {
                context: message,
                source,
            },
            Err(e) => Error::Internal(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Context;

    #[test]
    fn typed_errors_survive_context() {
        let e: anyhow::Error = anyhow::Error::new(Error::IndexStale { path: "x".into() });
        let e = e.context("while building");
        let typed = Error::from(e);
        assert_eq!(typed.code(), "factory.index_stale");
    }

    #[test]
    fn io_and_unknown_errors_are_classified() {
        let io: anyhow::Result<()> = Err(std::io::Error::other("boom")).context("reading x");
        assert_eq!(Error::from(io.unwrap_err()).code(), "factory.io");
        assert_eq!(
            Error::from(anyhow::anyhow!("other")).code(),
            "factory.internal"
        );
    }

    #[test]
    fn build_reports_a_typed_error() {
        let e = crate::build(
            std::path::Path::new("/definitely/not/here"),
            &crate::BuildOptions::default(),
            &|_| {},
        )
        .unwrap_err();
        assert!(matches!(e, Error::NotADirectory(_)));
        assert_eq!(e.code(), "factory.not_a_directory");
    }

    #[test]
    fn codes_are_stable() {
        let all = [
            Error::NotADirectory("a".into()).code(),
            Error::IndexStale { path: "a".into() }.code(),
            Error::IndexUnavailable {
                dir: "a".into(),
                details: String::new(),
            }
            .code(),
            Error::InputChanged { what: "a".into() }.code(),
            Error::Scip(ScipError::Decode {
                path: None,
                message: String::new(),
            })
            .code(),
            Error::Index(IndexError::Cache(String::new())).code(),
        ];
        assert_eq!(
            all,
            [
                "factory.not_a_directory",
                "factory.index_stale",
                "factory.index_unavailable",
                "factory.input_changed",
                "scip.decode",
                "index.cache"
            ]
        );
    }
}
