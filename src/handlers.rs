//! HTTP handlers. Routes and request/response shapes follow docs/BACKEND_HOOKS.md
//! so the frontend's `api/client.ts` can call them directly.

use axum::{
    extract::{Path, State},
    http::HeaderMap,
    http::StatusCode,
    Json,
};

use crate::{
    auth,
    db::{self, OtpCheck},
    error::{internal, ApiError},
    models::{
        AuthResponse, JoinBody, LoginBody, MessageResponse, OtpSendBody, OtpVerifyBody, PublicTeam,
        PublicUser, SignupBody, TeamRow, TeammateBody, User,
    },
    state::AppState,
};

const MIN_PASSWORD_LEN: usize = 8;
/// Teams are 2-3 people: the captain (who signs up) plus 1-2 teammates.
const MIN_TEAMMATES: usize = 1;
const MAX_TEAMMATES: usize = 2;
const MAX_PERSON_NAME_LEN: usize = 60;
/// Invite emails a team can trigger in total (signup teammates included), so
/// invite/remove loops can't turn the site into a spam relay.
const MAX_INVITES_PER_TEAM: i64 = 6;

fn normalize_mail(mail: &str) -> String {
    mail.trim().to_lowercase()
}

fn valid_username(name: &str) -> bool {
    (3..=20).contains(&name.len()) && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// 3-24 characters, letters/digits/spaces/`_`/`-`, no leading/trailing or doubled spaces.
fn valid_team_name(name: &str) -> bool {
    let len = name.chars().count();
    (3..=24).contains(&len)
        && name.chars().all(|c| c.is_alphanumeric() || matches!(c, ' ' | '_' | '-'))
        && !name.starts_with(' ')
        && !name.ends_with(' ')
        && !name.contains("  ")
}

fn display_name(user: &User) -> &str {
    if user.display_name.is_empty() { &user.name } else { &user.display_name }
}

/// Mail every teammate who hasn't been invited yet, in the background.
/// Only called for verified captains, so unverified signups can't mail strangers.
async fn send_pending_invites(st: &AppState, captain: &User, team: &TeamRow) -> Result<(), ApiError> {
    let pending =
        db::claim_pending_invites(&st.pool, team.id, auth::now_secs(), MAX_INVITES_PER_TEAM).await?;
    for (name, mail) in pending {
        let mailer = st.mailer.clone();
        let captain = display_name(captain).to_owned();
        let team = team.name.clone();
        tokio::spawn(async move {
            if let Err(e) = mailer.send_invite(&mail, &name, &captain, &team).await {
                eprintln!("failed to send invite mail to {mail}: {e}");
            }
        });
    }
    Ok(())
}

fn valid_person_name(name: &str) -> bool {
    let len = name.chars().count();
    (1..=MAX_PERSON_NAME_LEN).contains(&len) && !name.chars().any(char::is_control)
}

fn valid_mail(mail: &str) -> bool {
    match mail.split_once('@') {
        Some((local, domain)) => {
            !local.is_empty() && domain.contains('.') && !mail.chars().any(char::is_whitespace)
        }
        None => false,
    }
}

async fn public_user(st: &AppState, user: &User) -> Result<PublicUser, ApiError> {
    let team = db::find_team_by_member_mail(&st.pool, &user.mail).await?;
    Ok(PublicUser::new(user, team.map(|t| t.id)))
}

async fn issue_session(st: &AppState, user: &User) -> Result<AuthResponse, ApiError> {
    let token = auth::create_token(&st.auth.jwt_secret, user.id, &user.name, st.auth.session_expiry)
        .map_err(internal)?;
    Ok(AuthResponse {
        user: public_user(st, user).await?,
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

/// POST /api/auth/signup — creates an unverified account plus its team (the user is
/// captain) and mails an OTP.
pub async fn signup(
    State(st): State<AppState>,
    Json(body): Json<SignupBody>,
) -> Result<(StatusCode, Json<MessageResponse>), ApiError> {
    let name = body.username.trim().to_owned();
    let mail = normalize_mail(&body.email);
    let display_name = body.display_name.trim().to_owned();
    let team_name = body.team.name.trim().to_owned();
    let teammates: Vec<(String, String)> = body
        .team
        .members
        .iter()
        .map(|m| (m.name.trim().to_owned(), normalize_mail(&m.email)))
        .collect();

    if !valid_username(&name) {
        return Err(ApiError::BadRequest("username must be 3-20 letters, digits or _"));
    }
    if !valid_mail(&mail) {
        return Err(ApiError::BadRequest("invalid email"));
    }
    if display_name.chars().count() > MAX_PERSON_NAME_LEN {
        return Err(ApiError::BadRequest("display name is too long"));
    }
    if body.password.len() < MIN_PASSWORD_LEN {
        return Err(ApiError::BadRequest("password must be at least 8 characters"));
    }
    if !valid_team_name(&team_name) {
        return Err(ApiError::BadRequest(
            "team name must be 3-24 letters, digits, spaces, _ or -",
        ));
    }
    if !(MIN_TEAMMATES..=MAX_TEAMMATES).contains(&teammates.len()) {
        return Err(ApiError::BadRequest("teams have 2 or 3 members: add 1 or 2 teammates"));
    }
    for (i, (member_name, member_mail)) in teammates.iter().enumerate() {
        if !valid_person_name(member_name) {
            return Err(ApiError::BadRequest("every teammate needs a name (up to 60 characters)"));
        }
        if !valid_mail(member_mail) {
            return Err(ApiError::BadRequest("invalid teammate email"));
        }
        if *member_mail == mail || teammates[..i].iter().any(|(_, m)| m == member_mail) {
            return Err(ApiError::BadRequest("each team member needs a different email"));
        }
    }

    // argon2 is deliberately slow, keep it off the async worker threads
    let password = body.password;
    let hash = tokio::task::spawn_blocking(move || auth::hash_password(&password))
        .await
        .map_err(internal)?
        .map_err(internal)?;

    let members: Vec<db::NewMember> = teammates
        .iter()
        .map(|(n, m)| db::NewMember { name: n, mail: m })
        .collect();
    db::insert_user_with_team(&st.pool, &name, &mail, &display_name, &hash, &team_name, &members)
        .await?;

    if let Some(user) = db::find_user_by_mail(&st.pool, &mail).await? {
        start_otp(&st, user).await?;
    }

    Ok((
        StatusCode::CREATED,
        Json(MessageResponse::new("account created; check your email for a verification code")),
    ))
}

/// POST /api/auth/join — an invited teammate creates their own login. The email must be
/// one a captain added to their team (and whose invite went out). Creates an unverified
/// account and mails an OTP; `/auth/otp/verify` then signs them in, as after signup.
pub async fn join(
    State(st): State<AppState>,
    Json(body): Json<JoinBody>,
) -> Result<(StatusCode, Json<MessageResponse>), ApiError> {
    let name = body.username.trim().to_owned();
    let mail = normalize_mail(&body.email);
    let display_name = body.display_name.trim().to_owned();

    if !valid_username(&name) {
        return Err(ApiError::BadRequest("username must be 3-20 letters, digits or _"));
    }
    if !valid_mail(&mail) {
        return Err(ApiError::BadRequest("invalid email"));
    }
    if display_name.chars().count() > MAX_PERSON_NAME_LEN {
        return Err(ApiError::BadRequest("display name is too long"));
    }
    if body.password.len() < MIN_PASSWORD_LEN {
        return Err(ApiError::BadRequest("password must be at least 8 characters"));
    }
    let Some(invited_name) = db::find_invited_member(&st.pool, &mail).await? else {
        return Err(ApiError::NotFound(
            "this email isn't on a team yet: ask your captain to add you, using this exact email",
        ));
    };
    let display_name = if display_name.is_empty() { invited_name } else { display_name };

    let password = body.password;
    let hash = tokio::task::spawn_blocking(move || auth::hash_password(&password))
        .await
        .map_err(internal)?
        .map_err(internal)?;

    if !db::upsert_member_user(&st.pool, &name, &mail, &display_name, &hash).await? {
        return Err(ApiError::Conflict("you already have an account: log in instead"));
    }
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

    Ok(Json(issue_session(&st, &user).await?))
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
            // The captain's email is now confirmed: let their teammates know.
            if let Some(team) = db::find_team_by_captain(&st.pool, user.id).await? {
                send_pending_invites(&st, &user, &team).await?;
            }
            Ok(Json(issue_session(&st, &user).await?))
        }
        OtpCheck::Invalid => Err(ApiError::BadRequest("invalid code")),
        OtpCheck::Expired => Err(ApiError::BadRequest("code expired, request a new one")),
        OtpCheck::TooManyAttempts => {
            Err(ApiError::TooManyRequests("too many attempts, request a new code"))
        }
    }
}

async fn current_user(st: &AppState, headers: &HeaderMap) -> Result<User, ApiError> {
    let claims = auth::authenticate(headers, &st.auth.jwt_secret)?;
    let id: i64 = claims.sub.parse().map_err(|_| ApiError::Unauthorized("invalid token"))?;
    db::find_user_by_id(&st.pool, id)
        .await?
        .ok_or(ApiError::Unauthorized("account no longer exists"))
}

/// GET /api/auth/me
pub async fn me(
    State(st): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<PublicUser>, ApiError> {
    let user = current_user(&st, &headers).await?;
    Ok(Json(public_user(&st, &user).await?))
}

/// The team the signed-in user is on, as captain or teammate.
async fn current_team(st: &AppState, user: &User) -> Result<TeamRow, ApiError> {
    db::find_team_by_member_mail(&st.pool, &user.mail)
        .await?
        .ok_or(ApiError::NotFound("you are not on a team"))
}

/// The team the signed-in user captains; teammates can view the team but not change it.
async fn captained_team(st: &AppState, user: &User) -> Result<TeamRow, ApiError> {
    let team = current_team(st, user).await?;
    if team.captain_id != user.id {
        return Err(ApiError::Forbidden("only the team captain can change the team"));
    }
    Ok(team)
}

async fn team_response(st: &AppState, team: TeamRow) -> Result<Json<PublicTeam>, ApiError> {
    let members = db::team_members(&st.pool, team.id).await?;
    Ok(Json(PublicTeam::new(team, members)))
}

/// GET /api/teams/me — the signed-in user's team (captain or teammate).
pub async fn my_team(
    State(st): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<PublicTeam>, ApiError> {
    let user = current_user(&st, &headers).await?;
    let team = current_team(&st, &user).await?;
    team_response(&st, team).await
}

/// POST /api/teams/me/members — invite a teammate (adds them and emails them).
pub async fn invite_member(
    State(st): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<TeammateBody>,
) -> Result<(StatusCode, Json<PublicTeam>), ApiError> {
    let user = current_user(&st, &headers).await?;
    let team = captained_team(&st, &user).await?;
    let name = body.name.trim();
    let mail = normalize_mail(&body.email);
    if !valid_person_name(name) {
        return Err(ApiError::BadRequest("teammate needs a name (up to 60 characters)"));
    }
    if !valid_mail(&mail) {
        return Err(ApiError::BadRequest("invalid teammate email"));
    }
    if db::team_members(&st.pool, team.id).await?.iter().any(|m| m.mail == mail) {
        return Err(ApiError::Conflict("already on your team"));
    }
    if team.invites_sent >= MAX_INVITES_PER_TEAM {
        return Err(ApiError::TooManyRequests(
            "this team has used all its invite emails; contact the organisers",
        ));
    }
    let max_members = (MAX_TEAMMATES + 1) as i64;
    if !db::add_member(&st.pool, team.id, name, &mail, max_members).await? {
        return Err(ApiError::Conflict("team is full (3 members max)"));
    }
    send_pending_invites(&st, &user, &team).await?;
    Ok((StatusCode::CREATED, team_response(&st, team).await?))
}

/// DELETE /api/teams/me/members/{email} — remove a teammate (not the captain).
pub async fn remove_member(
    State(st): State<AppState>,
    headers: HeaderMap,
    Path(email): Path<String>,
) -> Result<Json<PublicTeam>, ApiError> {
    let user = current_user(&st, &headers).await?;
    let team = captained_team(&st, &user).await?;
    let min_members = (MIN_TEAMMATES + 1) as i64;
    match db::remove_member(&st.pool, team.id, &normalize_mail(&email), min_members).await? {
        db::RemoveMember::Removed => team_response(&st, team).await,
        db::RemoveMember::NotFound => Err(ApiError::NotFound("no such teammate")),
        db::RemoveMember::TooFew => Err(ApiError::Conflict(
            "teams need at least 2 members: invite a replacement first",
        )),
    }
}

/// POST /api/auth/logout — sessions are stateless JWTs, so the client just drops its token.
pub async fn logout() -> StatusCode {
    StatusCode::NO_CONTENT
}
