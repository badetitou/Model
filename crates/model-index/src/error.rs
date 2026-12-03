//! Typed errors of the git helpers and document caches, each with a stable
//! machine-readable code.

/// Match on the variant or on [`IndexError::code`], never on the message.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum IndexError {
    /// A `git` command could not run or failed.
    #[error("git {command} failed: {message}")]
    Git { command: String, message: String },
    /// A filesystem or process I/O failure.
    #[error("{context}: {source}")]
    Io {
        context: String,
        source: std::io::Error,
    },
    /// A cache entry could not be read, written or decoded.
    #[error("{0}")]
    Cache(String),
}

impl IndexError {
    /// Stable code: `index.git`, `index.io` or `index.cache`.
    pub fn code(&self) -> &'static str {
        match self {
            IndexError::Git { .. } => "index.git",
            IndexError::Io { .. } => "index.io",
            IndexError::Cache(_) => "index.cache",
        }
    }
}

impl From<anyhow::Error> for IndexError {
    fn from(e: anyhow::Error) -> Self {
        let e = match e.downcast::<IndexError>() {
            Ok(typed) => return typed,
            Err(e) => e,
        };
        let message = format!("{e:#}");
        match e.downcast::<std::io::Error>() {
            Ok(source) => IndexError::Io {
                context: message,
                source,
            },
            Err(_) => IndexError::Cache(message),
        }
    }
}
