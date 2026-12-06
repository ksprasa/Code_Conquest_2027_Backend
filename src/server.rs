use std::net::SocketAddr;

use axum::{
    extract::DefaultBodyLimit,
    routing::{delete, get, post},
    Router,
};
use tokio::net::TcpListener;
use axum::http::HeaderValue;
use tower_http::cors::{Any, CorsLayer};

use crate::{handlers, state::AppState};

pub struct Server {
    router: Router,
}

impl Server {
    pub fn new(state: AppState) -> Self {
        // In dev the Vite proxy makes requests same-origin, so CORS only matters when the
        // frontend is served from elsewhere. Set CLIENT_ORIGIN to restrict it.
        let cors = CorsLayer::new().allow_methods(Any).allow_headers(Any);
        let cors = match std::env::var("CLIENT_ORIGIN").ok().and_then(|o| o.parse::<HeaderValue>().ok()) {
            Some(origin) => cors.allow_origin(origin),
            None => cors.allow_origin(Any),
        };

        let api = Router::new()
            .route("/auth/signup", post(handlers::signup))
            .route("/auth/join", post(handlers::join))
            .route("/auth/login", post(handlers::login))
            .route("/auth/logout", post(handlers::logout))
            .route("/auth/me", get(handlers::me))
            .route("/auth/otp/send", post(handlers::send_otp))
            .route("/auth/otp/verify", post(handlers::verify_otp))
            .route("/auth/password/forgot", post(handlers::forgot_password))
            .route("/auth/password/reset", post(handlers::reset_password))
            .route("/teams/me", get(handlers::my_team))
            .route("/teams/me/members", post(handlers::invite_member))
            .route("/teams/me/membership", delete(handlers::leave_team))
            .route("/teams/me/members/{email}", delete(handlers::remove_member))
            .route("/submissions", get(handlers::list_submissions))
            .route(
                "/submissions",
                post(handlers::upload_submission)
                    // a little over the file cap, for the multipart envelope
                    .layer(DefaultBodyLimit::max(handlers::MAX_SUBMISSION_BYTES + 16 * 1024)),
            )
            .route("/submissions/{id}/activate", post(handlers::activate_submission))
            .route("/leaderboard", get(handlers::leaderboard))
            .route("/status", get(handlers::status))
            .route("/admin/submissions", get(handlers::admin_list_submissions))
            .route("/admin/submissions/{id}/file", get(handlers::admin_download_submission))
            .route("/admin/submissions/{id}/status", post(handlers::admin_set_status))
            .route("/admin/leaderboard", post(handlers::admin_post_leaderboard));

        let router = Router::new()
            .route("/health", get(handlers::health))
            .nest("/api", api)
            .with_state(state)
            .layer(cors);

        Self { router }
    }

    pub async fn run(self, addr: &SocketAddr) {
        let listener = TcpListener::bind(addr)
            .await
            .expect("failed to bind server address");

        // 0.0.0.0 isn't browsable, so show localhost in that case
        let shown = if addr.ip().is_unspecified() {
            format!("localhost:{}", addr.port())
        } else {
            addr.to_string()
        };
        println!("listening on http://{shown} (API under /api)");

        axum::serve(
            listener,
            self.router
                .into_make_service_with_connect_info::<SocketAddr>(),
        )
        .with_graceful_shutdown(shutdown_signal())
        .await
        .expect("server failed");
    }
}

async fn shutdown_signal() {
    let ctrl_c = async {
        tokio::signal::ctrl_c()
            .await
            .expect("failed to install Ctrl+C handler");
    };

    #[cfg(unix)]
    let terminate = async {
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("failed to install SIGTERM handler")
            .recv()
            .await;
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }

    println!("shutdown signal received, draining connections");
}