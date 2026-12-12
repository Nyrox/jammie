//! Mapping of `jammie_core::Error` to HTTP responses.

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use jammie_api::{ApiError, ApiErrorBody};
use jammie_core::Error;

/// Wrapper so handlers can `?` core errors.
#[derive(Debug)]
pub struct ApiErr(pub Error);

pub type ApiResult<T> = Result<Json<T>, ApiErr>;
pub type Res<T> = Result<T, ApiErr>;

impl<E: Into<Error>> From<E> for ApiErr {
    fn from(e: E) -> Self {
        ApiErr(e.into())
    }
}

pub fn status_for(e: &Error) -> StatusCode {
    match e {
        Error::NotFound(_) | Error::Db(rusqlite::Error::QueryReturnedNoRows) => StatusCode::NOT_FOUND,
        Error::Invalid(_) | Error::Json(_) => StatusCode::BAD_REQUEST,
        Error::Conflict(_) => StatusCode::CONFLICT,
        Error::Unauthenticated(_) => StatusCode::UNAUTHORIZED,
        // A third party rejected credentials the user supplied or connected earlier.
        Error::Unauthorized(_) => StatusCode::UNPROCESSABLE_ENTITY,
        Error::Forbidden(_) => StatusCode::FORBIDDEN,
        Error::NotConfigured(_) => StatusCode::PRECONDITION_FAILED,
        Error::Upstream { .. } | Error::Http(_) => StatusCode::BAD_GATEWAY,
        Error::RateLimited(_) => StatusCode::TOO_MANY_REQUESTS,
        Error::Cancelled => StatusCode::CONFLICT,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

impl IntoResponse for ApiErr {
    fn into_response(self) -> Response {
        let status = status_for(&self.0);
        if status.is_server_error() {
            tracing::error!(error = %self.0, "request failed");
        } else {
            tracing::debug!(error = %self.0, "request rejected");
        }
        let message = match &self.0 {
            // Don't leak SQL details.
            Error::Db(rusqlite::Error::QueryReturnedNoRows) => "not found".to_string(),
            Error::Db(_) => "database error".to_string(),
            e => e.to_string(),
        };
        let body = ApiError { error: ApiErrorBody { code: self.0.code().to_string(), message } };
        (status, Json(body)).into_response()
    }
}

/// Shorthand constructors.
pub fn invalid(msg: impl std::fmt::Display) -> ApiErr {
    ApiErr(Error::invalid(msg))
}
pub fn not_found(msg: impl std::fmt::Display) -> ApiErr {
    ApiErr(Error::not_found(msg))
}
