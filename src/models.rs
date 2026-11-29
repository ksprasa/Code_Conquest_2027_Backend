use serde::{Deserialize, Serialize};
use sqlx::FromRow;

// ---------- database rows ----------

#[derive(Debug, FromRow)]
pub struct User {
    pub id: i64,
    pub name: String,
    pub mail: String,
    pub display_name: String,
    pub password_hash: String,
    pub verified: bool,
    /// ISO-8601 UTC, formatted by SQLite.
    pub created_at: String,
}

// ---------- requests (field names match frontend/src/api/types.ts) ----------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SignupBody {
    pub username: String,
    pub email: String,
    pub password: String,
    #[serde(default)]
    pub display_name: String,
}

/// `email` may also be the username.
#[derive(Deserialize)]
pub struct LoginBody {
    pub email: String,
    pub password: String,
}

#[derive(Deserialize)]
pub struct OtpSendBody {
    pub email: String,
}

#[derive(Deserialize)]
pub struct OtpVerifyBody {
    pub email: String,
    pub code: String,
}

// ---------- responses ----------

#[derive(Serialize)]
pub struct MessageResponse {
    pub ok: bool,
    pub message: String,
}

impl MessageResponse {
    pub fn new(message: impl Into<String>) -> Self {
        Self { ok: true, message: message.into() }
    }
}

/// Public user shape, matches `User` in frontend/src/api/types.ts.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PublicUser {
    pub id: String,
    pub username: String,
    pub email: String,
    pub display_name: String,
    pub created_at: String,
}

impl From<&User> for PublicUser {
    fn from(u: &User) -> Self {
        Self {
            id: u.id.to_string(),
            username: u.name.clone(),
            email: u.mail.clone(),
            display_name: if u.display_name.is_empty() { u.name.clone() } else { u.display_name.clone() },
            created_at: u.created_at.clone(),
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthResponse {
    pub user: PublicUser,
    pub token: String,
    pub expires_in: u64,
}
