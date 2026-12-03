//! Typed errors of the SCIP loader, each with a stable machine-readable code.

use std::path::PathBuf;

/// Why a SCIP index could not be read. Match on the variant or on
/// [`ScipError::code`], never on the message.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ScipError {
    /// The file could not be opened.
    #[error("cannot open {}: {source}", path.display())]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    /// The bytes are not a valid SCIP protobuf.
    #[error("cannot decode {}: {message}", path.as_ref().map_or("SCIP bytes".into(), |p| p.display().to_string()))]
    Decode {
        path: Option<PathBuf>,
        message: String,
    },
}

impl ScipError {
    /// Stable code: `scip.io` or `scip.decode`.
    pub fn code(&self) -> &'static str {
        match self {
            ScipError::Io { .. } => "scip.io",
            ScipError::Decode { .. } => "scip.decode",
        }
    }

    pub(crate) fn decode(path: Option<&std::path::Path>, e: &anyhow::Error) -> Self {
        ScipError::Decode {
            path: path.map(PathBuf::from),
            message: format!("{e:#}"),
        }
    }

    pub(crate) fn io(path: &std::path::Path, source: std::io::Error) -> Self {
        ScipError::Io {
            path: path.into(),
            source,
        }
    }
}
