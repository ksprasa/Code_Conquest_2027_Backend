use std::fmt::Display;

use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::Serialize;

#[derive(Debug)]
pub enum ApiError {
    BadRequest(&'static str),
    Unauthorized(&'static str),
    Forbidden(&'static str),
    NotFound(&'static str),
    Conflict(&'static str),
    TooManyRequests(&'static str),
    /// 400 with a message built at runtime (e.g. naming the offending row).
    BadRequestOwned(String),
    Internal,
}

#[derive(Serialize)]
struct ErrorBody {
    ok: bool,
    error: String,
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, error) = match self {
            ApiError::BadRequest(m) => (StatusCode::BAD_REQUEST, m.to_string()),
            ApiError::Unauthorized(m) => (StatusCode::UNAUTHORIZED, m.to_string()),
            ApiError::Forbidden(m) => (StatusCode::FORBIDDEN, m.to_string()),
            ApiError::NotFound(m) => (StatusCode::NOT_FOUND, m.to_string()),
            ApiError::Conflict(m) => (StatusCode::CONFLICT, m.to_string()),
            ApiError::TooManyRequests(m) => (StatusCode::TOO_MANY_REQUESTS, m.to_string()),
            ApiError::BadRequestOwned(m) => (StatusCode::BAD_REQUEST, m),
            ApiError::Internal => {
                (StatusCode::INTERNAL_SERVER_ERROR, "internal server error".to_string())
            }
        };
        (status, Json(ErrorBody { ok: false, error })).into_response()
    }
}

impl From<sqlx::Error> for ApiError {
    fn from(e: sqlx::Error) -> Self {
        if let sqlx::Error::Database(db) = &e {
            if db.is_unique_violation() {
                // Postgres reports which constraint/index failed (named in migrations/).
                return ApiError::Conflict(match db.constraint() {
                    Some("users_name_key") => "username already taken",
                    Some("users_mail_key") => "email already registered",
                    Some("teams_name_key") => "team name already taken",
                    Some("team_members_mail_key") => "one of these emails is already on another team",
                    _ => "already registered",
                });
            }
        }
        internal(e)
    }
}

/// Log the real cause server-side, return an opaque 500 to the client.
pub fn internal<E: Display>(e: E) -> ApiError {
    eprintln!("internal error: {e}");
    ApiError::Internal
}
