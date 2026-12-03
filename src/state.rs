use std::sync::Arc;

use sqlx::PgPool;
use tokio::sync::Semaphore;

use crate::{
    auth,
    config::{AuthConfig, FeatureConfig},
    error::{internal, ApiError},
    mail::Mailer,
};

/// Password hashes running at once. Each argon2 hash needs ~19 MB of RAM, so without a cap a
/// burst of logins/signups on a small instance could run it out of memory. On one CPU more
/// concurrency doesn't make hashing any faster anyway; extra requests just wait their turn.
const MAX_CONCURRENT_HASHES: usize = 4;

/// Shared application state, cloned cheaply into every handler.
#[derive(Clone)]
pub struct AppState {
    pub pool: PgPool,
    pub auth: AuthConfig,
    pub mailer: Mailer,
    pub features: FeatureConfig,
    hash_slots: Arc<Semaphore>,
}

impl AppState {
    pub fn new(pool: PgPool, auth: AuthConfig, mailer: Mailer, features: FeatureConfig) -> Self {
        Self { pool, auth, mailer, features, hash_slots: Arc::new(Semaphore::new(MAX_CONCURRENT_HASHES)) }
    }

    /// Hash a password off the async worker threads, at most `MAX_CONCURRENT_HASHES` at a time.
    pub async fn hash_password(&self, password: String) -> Result<String, ApiError> {
        let _slot = self.hash_slots.acquire().await.map_err(internal)?;
        tokio::task::spawn_blocking(move || auth::hash_password(&password))
            .await
            .map_err(internal)?
            .map_err(internal)
    }

    /// Check a password against its hash, under the same concurrency cap.
    pub async fn verify_password(&self, password: String, hash: String) -> Result<bool, ApiError> {
        let _slot = self.hash_slots.acquire().await.map_err(internal)?;
        tokio::task::spawn_blocking(move || auth::verify_password(&password, &hash))
            .await
            .map_err(internal)
    }
}
