use sqlx::PgPool;

use crate::{
    config::{AuthConfig, FeatureConfig},
    mail::Mailer,
};

/// Shared application state, cloned cheaply into every handler.
#[derive(Clone)]
pub struct AppState {
    pub pool: PgPool,
    pub auth: AuthConfig,
    pub mailer: Mailer,
    pub features: FeatureConfig,
}

impl AppState {
    pub fn new(pool: PgPool, auth: AuthConfig, mailer: Mailer, features: FeatureConfig) -> Self {
        Self { pool, auth, mailer, features }
    }
}
