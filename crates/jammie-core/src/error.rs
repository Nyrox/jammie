use std::fmt;

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Error type shared by all Jammie crates. The server maps variants to HTTP status codes.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("not found: {0}")]
    NotFound(String),
    #[error("invalid input: {0}")]
    Invalid(String),
    #[error("conflict: {0}")]
    Conflict(String),
    /// Jammie's own authentication failed: no session, a revoked token or a wrong password.
    /// The only variant that maps to HTTP 401, which clients treat as "log in again".
    #[error("unauthorized: {0}")]
    Unauthenticated(String),
    /// A third-party service rejected our credentials (API key, cookie, OAuth token, password).
    /// This is not a problem with the Jammie session, so it must not map to 401.
    #[error("unauthorized: {0}")]
    Unauthorized(String),
    #[error("forbidden: {0}")]
    Forbidden(String),
    /// A provider/integration is not configured (missing API key etc.).
    #[error("not configured: {0}")]
    NotConfigured(String),
    /// An upstream service failed or returned something we could not understand.
    #[error("upstream error ({service}): {message}")]
    Upstream { service: String, message: String },
    /// Upstream asked us to slow down.
    #[error("rate limited by {0}")]
    RateLimited(String),
    #[error("cancelled")]
    Cancelled,
    #[error("database error: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("http error: {0}")]
    Http(#[from] reqwest::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("{0}")]
    Other(#[from] anyhow::Error),
}

impl Error {
    pub fn not_found(what: impl fmt::Display) -> Self {
        Error::NotFound(what.to_string())
    }
    pub fn invalid(msg: impl fmt::Display) -> Self {
        Error::Invalid(msg.to_string())
    }
    pub fn upstream(service: impl Into<String>, message: impl fmt::Display) -> Self {
        Error::Upstream { service: service.into(), message: message.to_string() }
    }
    pub fn other(msg: impl fmt::Display) -> Self {
        Error::Other(anyhow::anyhow!("{msg}"))
    }
    /// Stable machine readable code used in API error bodies.
    pub fn code(&self) -> &'static str {
        match self {
            Error::NotFound(_) => "not_found",
            Error::Invalid(_) => "invalid",
            Error::Conflict(_) => "conflict",
            Error::Unauthenticated(_) => "unauthorized",
            Error::Unauthorized(_) => "upstream_unauthorized",
            Error::Forbidden(_) => "forbidden",
            Error::NotConfigured(_) => "not_configured",
            Error::Upstream { .. } => "upstream",
            Error::RateLimited(_) => "rate_limited",
            Error::Cancelled => "cancelled",
            Error::Db(rusqlite::Error::QueryReturnedNoRows) => "not_found",
            Error::Db(_) => "database",
            Error::Io(_) => "io",
            Error::Http(_) => "http",
            Error::Json(_) => "json",
            Error::Other(_) => "internal",
        }
    }
    /// Is retrying this operation later likely to help?
    pub fn is_transient(&self) -> bool {
        match self {
            Error::RateLimited(_) | Error::Upstream { .. } | Error::Io(_) => true,
            Error::Http(e) => e.is_timeout() || e.is_connect() || e.status().is_some_and(|s| s.is_server_error()),
            Error::Db(rusqlite::Error::SqliteFailure(e, _)) => {
                matches!(e.code, rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)
            }
            _ => false,
        }
    }
}

/// Convenience: turn `Option<T>` into `Result<T>` with a NotFound error.
pub trait OptionExt<T> {
    fn or_not_found(self, what: impl fmt::Display) -> Result<T>;
}
impl<T> OptionExt<T> for Option<T> {
    fn or_not_found(self, what: impl fmt::Display) -> Result<T> {
        self.ok_or_else(|| Error::not_found(what))
    }
}
