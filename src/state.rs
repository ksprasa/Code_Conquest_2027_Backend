use sqlx::SqlitePool;

use crate::{config::AuthConfig, mail::Mailer};

/// Shared application state, cloned cheaply into every handler.
#[derive(Clone)]
pub struct AppState {
    pub pool: SqlitePool,
    pub auth: AuthConfig,
    pub mailer: Mailer,
}

impl AppState {
    pub fn new(pool: SqlitePool, auth: AuthConfig, mailer: Mailer) -> Self {
        Self { pool, auth, mailer }
    }
}
