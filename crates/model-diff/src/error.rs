/// Typed errors with a stable [`Error::code`].
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Malformed JSON for options or a neighbourhood.
    #[error("invalid JSON: {0}")]
    Json(#[from] serde_json::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    pub fn code(&self) -> &'static str {
        match self {
            Error::Json(_) => "diff.json",
        }
    }
}
