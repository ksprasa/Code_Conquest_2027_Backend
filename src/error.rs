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
    Internal,
}

#[derive(Serialize)]
struct ErrorBody {
    ok: bool,
    error: &'static str,
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, error) = match self {
            ApiError::BadRequest(m) => (StatusCode::BAD_REQUEST, m),
            ApiError::Unauthorized(m) => (StatusCode::UNAUTHORIZED, m),
            ApiError::Forbidden(m) => (StatusCode::FORBIDDEN, m),
            ApiError::NotFound(m) => (StatusCode::NOT_FOUND, m),
            ApiError::Conflict(m) => (StatusCode::CONFLICT, m),
            ApiError::TooManyRequests(m) => (StatusCode::TOO_MANY_REQUESTS, m),
            ApiError::Internal => (StatusCode::INTERNAL_SERVER_ERROR, "internal server error"),
        };
        (status, Json(ErrorBody { ok: false, error })).into_response()
    }
}

impl From<sqlx::Error> for ApiError {
    fn from(e: sqlx::Error) -> Self {
        if let sqlx::Error::Database(db) = &e {
            if db.is_unique_violation() {
                // SQLite names the column: "UNIQUE constraint failed: <table>.<column>".
                let msg = db.message();
                return ApiError::Conflict(if msg.contains("users.name") {
                    "username already taken"
                } else if msg.contains("users.mail") {
                    "email already registered"
                } else if msg.contains("teams.name") {
                    "team name already taken"
                } else if msg.contains("team_members.mail") {
                    "one of these emails is already on another team"
                } else {
                    "already registered"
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
