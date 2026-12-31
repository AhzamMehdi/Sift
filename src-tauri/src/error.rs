use serde::{Serialize, Serializer, ser::SerializeStruct};

/// Application-level error. Serialised to the frontend as `{ code, message }`
/// so the UI can show a meaningful message without parsing strings.
#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("Database error: {0}")]
    Database(#[from] rusqlite::Error),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("{0}")]
    InvalidInput(String),

    #[error("Not found: {0}")]
    NotFound(String),

    #[error("A scan is already running. Cancel it or wait for it to finish.")]
    ScanInProgress,

    #[error("Internal error: {0}")]
    Internal(String),

    /// The user stopped it; nothing went wrong.
    #[error("{0}")]
    Cancelled(String),

    /// Windows refused because Sift isn't running as administrator (only development
    /// builds run without it); the message is safe to show as is.
    #[error("{0}")]
    NeedsAdmin(String),

    /// A VORP account request failed; the message is safe to show as is.
    #[cfg(feature = "vorp")]
    #[error("{0}")]
    Vorp(String),

    #[cfg(feature = "vorp")]
    #[error("Sign in to VORP to get updates.")]
    SignedOut,
}

impl AppError {
    pub fn code(&self) -> &'static str {
        match self {
            AppError::Database(_) => "database",
            AppError::Io(_) => "io",
            AppError::InvalidInput(_) => "invalid_input",
            AppError::NotFound(_) => "not_found",
            AppError::ScanInProgress => "scan_in_progress",
            AppError::Internal(_) => "internal",
            AppError::Cancelled(_) => "cancelled",
            AppError::NeedsAdmin(_) => "needs_admin",
            #[cfg(feature = "vorp")]
            AppError::Vorp(_) => "vorp",
            #[cfg(feature = "vorp")]
            AppError::SignedOut => "signed_out",
        }
    }
}

impl Serialize for AppError {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut s = serializer.serialize_struct("AppError", 2)?;
        s.serialize_field("code", self.code())?;
        s.serialize_field("message", &self.to_string())?;
        s.end()
    }
}

pub type AppResult<T> = Result<T, AppError>;
