//! HTTP handlers. Routes and request/response shapes follow docs/BACKEND_HOOKS.md
//! so the frontend's `api/client.ts` can call them directly.

use axum::{extract::State, http::HeaderMap, http::StatusCode, Json};

use crate::{
    auth,
    db::{self, OtpCheck},
    error::{internal, ApiError},
    models::{
        AuthResponse, LoginBody, MessageResponse, OtpSendBody, OtpVerifyBody, PublicUser,
        SignupBody, User,
    },
    state::AppState,
};

const MIN_PASSWORD_LEN: usize = 8;

fn normalize_mail(mail: &str) -> String {
    mail.trim().to_lowercase()
}

fn valid_username(name: &str) -> bool {
    (3..=20).contains(&name.len()) && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn issue_session(st: &AppState, user: &User) -> Result<AuthResponse, ApiError> {
    let token = auth::create_token(&st.auth.jwt_secret, user.id, &user.name, st.auth.session_expiry)
        .map_err(internal)?;
    Ok(AuthResponse {
        user: PublicUser::from(user),
        token,
        expires_in: st.auth.session_expiry.as_secs(),
    })
}

/// Generate and store a fresh code, then mail it in the background
/// (SMTP latency must not reveal whether the account exists).
/// Does nothing for verified accounts (codes only verify an email, and a valid code
/// signs you in) or within the resend cooldown.
async fn start_otp(st: &AppState, user: User) -> Result<(), ApiError> {
    if user.verified {
        return Ok(());
    }
    let code = auth::generate_otp();
    let now = auth::now_secs();
    let expires_at = now + st.auth.otp_expiry.as_secs() as i64;
    if !db::upsert_otp(&st.pool, &user.mail, &code, expires_at, now).await? {
        return Ok(()); // previous code is still fresh; don't spam the inbox
    }

    let mailer = st.mailer.clone();
    let minutes = (st.auth.otp_expiry.as_secs() / 60).max(1);
    tokio::spawn(async move {
        if let Err(e) = mailer.send_otp(&user.mail, &user.name, &code, minutes).await {
            eprintln!("failed to send otp mail to {}: {e}", user.mail);
        }
    });
    Ok(())
}

pub async fn health() -> Json<serde_json::Value> {
    Json(serde_json::json!({ "ok": true }))
}

/// POST /api/auth/signup — creates an unverified account and mails an OTP.
pub async fn signup(
    State(st): State<AppState>,
    Json(body): Json<SignupBody>,
) -> Result<(StatusCode, Json<MessageResponse>), ApiError> {
    let name = body.username.trim().to_owned();
    let mail = normalize_mail(&body.email);
    let display_name = body.display_name.trim().to_owned();

    if !valid_username(&name) {
        return Err(ApiError::BadRequest("username must be 3-20 letters, digits or _"));
    }
    if !mail.contains('@') {
        return Err(ApiError::BadRequest("invalid email"));
    }
    if body.password.len() < MIN_PASSWORD_LEN {
        return Err(ApiError::BadRequest("password must be at least 8 characters"));
    }

    // argon2 is deliberately slow, keep it off the async worker threads
    let password = body.password;
    let hash = tokio::task::spawn_blocking(move || auth::hash_password(&password))
        .await
        .map_err(internal)?
        .map_err(internal)?;

    db::insert_user(&st.pool, &name, &mail, &display_name, &hash).await?;

    if let Some(user) = db::find_user_by_mail(&st.pool, &mail).await? {
        start_otp(&st, user).await?;
    }

    Ok((
        StatusCode::CREATED,
        Json(MessageResponse::new("account created; check your email for a verification code")),
    ))
}

/// POST /api/auth/login — `email` may be the email or the username.
pub async fn login(
    State(st): State<AppState>,
    Json(body): Json<LoginBody>,
) -> Result<Json<AuthResponse>, ApiError> {
    let ident = body.email.trim();
    let user = if ident.contains('@') {
        db::find_user_by_mail(&st.pool, &normalize_mail(ident)).await?
    } else {
        db::find_user_by_name(&st.pool, ident).await?
    }
    .ok_or(ApiError::Unauthorized("invalid credentials"))?;

    let password = body.password;
    let hash = user.password_hash.clone();
    let ok = tokio::task::spawn_blocking(move || auth::verify_password(&password, &hash))
        .await
        .map_err(internal)?;
    if !ok {
        return Err(ApiError::Unauthorized("invalid credentials"));
    }
    if !user.verified {
        return Err(ApiError::Forbidden("email not verified"));
    }

    Ok(Json(issue_session(&st, &user)?))
}

/// POST /api/auth/otp/send — (re)send a verification code to an unverified account.
/// Same reply in every case so it can't be used to probe accounts.
pub async fn send_otp(
    State(st): State<AppState>,
    Json(body): Json<OtpSendBody>,
) -> Result<Json<MessageResponse>, ApiError> {
    let mail = normalize_mail(&body.email);

    if let Some(user) = db::find_user_by_mail(&st.pool, &mail).await? {
        start_otp(&st, user).await?;
    }

    Ok(Json(MessageResponse::new("if the email is registered, a code has been sent")))
}

/// POST /api/auth/otp/verify — verifies the email and signs the user in.
pub async fn verify_otp(
    State(st): State<AppState>,
    Json(body): Json<OtpVerifyBody>,
) -> Result<Json<AuthResponse>, ApiError> {
    let mail = normalize_mail(&body.email);

    match db::verify_otp(&st.pool, &mail, body.code.trim(), auth::now_secs()).await? {
        OtpCheck::Verified => {
            let user = db::find_user_by_mail(&st.pool, &mail).await?.ok_or(ApiError::Internal)?;
            Ok(Json(issue_session(&st, &user)?))
        }
        OtpCheck::Invalid => Err(ApiError::BadRequest("invalid code")),
        OtpCheck::Expired => Err(ApiError::BadRequest("code expired, request a new one")),
        OtpCheck::TooManyAttempts => {
            Err(ApiError::TooManyRequests("too many attempts, request a new code"))
        }
    }
}

/// GET /api/auth/me
pub async fn me(
    State(st): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<PublicUser>, ApiError> {
    let claims = auth::authenticate(&headers, &st.auth.jwt_secret)?;
    let id: i64 = claims.sub.parse().map_err(|_| ApiError::Unauthorized("invalid token"))?;
    let user = db::find_user_by_id(&st.pool, id)
        .await?
        .ok_or(ApiError::Unauthorized("account no longer exists"))?;
    Ok(Json(PublicUser::from(&user)))
}

/// POST /api/auth/logout — sessions are stateless JWTs, so the client just drops its token.
pub async fn logout() -> StatusCode {
    StatusCode::NO_CONTENT
}
