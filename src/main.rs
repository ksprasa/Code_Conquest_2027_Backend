use cq::{config::ServerConfig, db, mail::Mailer, server::Server, state::AppState};

#[tokio::main]
async fn main() {
    dotenvy::dotenv().ok();
    let config = ServerConfig::load().expect("invalid configuration");

    let pool = db::connect(&config.db_url)
        .await
        .expect("failed to connect to database");

    let mailer = Mailer::new(&config.mail).expect("invalid mail configuration");

    let state = AppState::new(pool, config.auth.clone(), mailer, config.features.clone());

    Server::new(state).run(&config.connection.addr).await;
}
