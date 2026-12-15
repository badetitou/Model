/// Typed errors with a stable [`Error::code`].
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// A profile that is not valid JSON, or has an unknown field.
    #[error("invalid profile: {0}")]
    Profile(#[from] serde_json::Error),
    /// A profile that parses but cannot be used.
    #[error("invalid profile for `{language}`: {reason}")]
    Invalid { language: String, reason: String },
    /// Steps that cannot be applied to the model (what-if application).
    #[error("cannot apply the refactoring: {0}")]
    Apply(String),
}

pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    pub fn code(&self) -> &'static str {
        match self {
            Error::Profile(_) => "refactor.profile",
            Error::Invalid { .. } => "refactor.profile_invalid",
            Error::Apply(_) => "refactor.apply",
        }
    }
}
