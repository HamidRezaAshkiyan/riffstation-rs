use thiserror::Error;

/// Errors returned by every `Service` action. Display text is plain English and
/// is what the desktop app shows to the user.
#[derive(Debug, Error)]
pub enum ServiceError {
    /// The action needs a loaded track and none is loaded.
    #[error("No active track loaded")]
    NoSession,
    /// A file path was rejected by an access policy (reserved for the MCP and CLI adapters).
    #[error("Path not allowed: {0}")]
    PathNotAllowed(String),
    /// An argument was invalid or referred to something that does not exist.
    #[error("{0}")]
    InvalidParam(String),
    /// Reading or writing a file failed (sessions, downloads).
    #[error("{0}")]
    Io(String),
    /// Decoding, analysing or exporting audio failed.
    #[error("{0}")]
    Audio(String),
    /// An AI feature was requested but this service was created with AI disabled.
    #[error("AI features are disabled for this session")]
    AiDisabled,
}
