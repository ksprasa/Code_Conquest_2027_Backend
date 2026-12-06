use std::time::Duration;

use sqlx::{postgres::PgPoolOptions, PgPool, Postgres, Transaction};

use crate::models::{
    AdminSubmission, LeaderboardEntry, StandingRow, SubmissionRow, TeamMemberRow, TeamRow, User,
};

/// Wrong guesses allowed per code (the correct guess counts as one too).
pub const MAX_OTP_ATTEMPTS: i64 = 5;
/// Minimum gap between two codes for the same mail; caps brute force and mail spam.
pub const OTP_RESEND_COOLDOWN_SECS: i64 = 60;

/// `created_at` (unix seconds) as ISO-8601 UTC, e.g. 2026-12-03T10:00:00Z.
macro_rules! iso_created_at {
    () => {
        "to_char(to_timestamp(created_at) AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') AS created_at"
    };
}

/// Connect and apply pending migrations.
pub async fn connect(db_url: &str) -> Result<PgPool, Box<dyn std::error::Error>> {
    // Generous acquire timeout: serverless Postgres (Neon) can take a few seconds
    // to wake its compute after being idle.
    let pool = PgPoolOptions::new()
        .max_connections(5)
        .acquire_timeout(Duration::from_secs(30))
        .connect(db_url)
        .await?;

    sqlx::migrate!().run(&pool).await?;
    Ok(pool)
}

/// Lock the team row for the rest of the transaction, so membership checks
/// (team size limits) can't race with a parallel add/remove on the same team.
async fn lock_team(tx: &mut Transaction<'_, Postgres>, team_id: i64) -> Result<(), sqlx::Error> {
    sqlx::query("SELECT id FROM teams WHERE id = $1 FOR UPDATE")
        .bind(team_id)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

// ---------- users ----------

/// A teammate as stored: (name, normalized mail).
pub struct NewMember<'a> {
    pub name: &'a str,
    pub mail: &'a str,
}

/// Create the user, their team (with them as captain) and the teammates, all or nothing.
pub async fn insert_user_with_team(
    pool: &PgPool,
    name: &str,
    mail: &str,
    display_name: &str,
    password_hash: &str,
    team_name: &str,
    teammates: &[NewMember<'_>],
) -> Result<(), sqlx::Error> {
    let mut tx = pool.begin().await?;

    let user_id: i64 = sqlx::query_scalar(
        "INSERT INTO users (name, mail, display_name, password_hash) VALUES ($1, $2, $3, $4) RETURNING id",
    )
    .bind(name)
    .bind(mail)
    .bind(display_name)
    .bind(password_hash)
    .fetch_one(&mut *tx)
    .await?;

    let team_id: i64 =
        sqlx::query_scalar("INSERT INTO teams (name, captain_id) VALUES ($1, $2) RETURNING id")
            .bind(team_name)
            .bind(user_id)
            .fetch_one(&mut *tx)
            .await?;

    let captain_name = if display_name.is_empty() { name } else { display_name };
    let captain = std::iter::once((captain_name, mail, "captain"));
    let rest = teammates.iter().map(|m| (m.name, m.mail, "member"));
    for (position, (member_name, member_mail, role)) in captain.chain(rest).enumerate() {
        sqlx::query(
            "INSERT INTO team_members (team_id, name, mail, role, position) VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(team_id)
        .bind(member_name)
        .bind(member_mail)
        .bind(role)
        .bind(position as i64)
        .execute(&mut *tx)
        .await?;
    }

    tx.commit().await
}

// ---------- teams ----------

const TEAM_COLUMNS: &str = concat!(
    "teams.id, teams.name, teams.captain_id, teams.invites_sent, ",
    // teams is the only table in these joins with a created_at column
    iso_created_at!()
);

/// The team this user captains, if any.
pub async fn find_team_by_captain(pool: &PgPool, user_id: i64) -> Result<Option<TeamRow>, sqlx::Error> {
    sqlx::query_as::<_, TeamRow>(&format!("SELECT {TEAM_COLUMNS} FROM teams WHERE captain_id = $1"))
        .bind(user_id)
        .fetch_optional(pool)
        .await
}

/// The team this email is on, as captain or teammate.
pub async fn find_team_by_member_mail(pool: &PgPool, mail: &str) -> Result<Option<TeamRow>, sqlx::Error> {
    sqlx::query_as::<_, TeamRow>(&format!(
        "SELECT {TEAM_COLUMNS} FROM teams JOIN team_members m ON m.team_id = teams.id WHERE m.mail = $1"
    ))
    .bind(mail)
    .fetch_optional(pool)
    .await
}

/// The name a teammate was invited under, if this email is a teammate (not a captain)
/// whose invite email has gone out. Only they may create a teammate account.
pub async fn find_invited_member(pool: &PgPool, mail: &str) -> Result<Option<String>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT name FROM team_members WHERE mail = $1 AND role = 'member' AND invited_at IS NOT NULL",
    )
    .bind(mail)
    .fetch_optional(pool)
    .await
}

/// Create an unverified account for an invited teammate (no team row: they're already
/// in `team_members`). If an unverified account already exists for this email (an
/// earlier attempt, or someone squatting the address), it is replaced, since nobody has
/// proven they own the address yet. Verified accounts are never touched.
/// Returns `false` if the email already has a verified account.
pub async fn upsert_member_user(
    pool: &PgPool,
    name: &str,
    mail: &str,
    display_name: &str,
    password_hash: &str,
) -> Result<bool, sqlx::Error> {
    let res = sqlx::query(
        "INSERT INTO users (name, mail, display_name, password_hash) VALUES ($1, $2, $3, $4)
         ON CONFLICT (mail) DO UPDATE SET
             name = EXCLUDED.name,
             display_name = EXCLUDED.display_name,
             password_hash = EXCLUDED.password_hash
         WHERE users.verified = FALSE",
    )
    .bind(name)
    .bind(mail)
    .bind(display_name)
    .bind(password_hash)
    .execute(pool)
    .await?;
    Ok(res.rows_affected() == 1)
}

pub async fn team_members(pool: &PgPool, team_id: i64) -> Result<Vec<TeamMemberRow>, sqlx::Error> {
    sqlx::query_as::<_, TeamMemberRow>(
        "SELECT m.name, m.mail, m.role, m.invited_at,
                EXISTS(SELECT 1 FROM users u WHERE u.mail = m.mail AND u.verified) AS joined
         FROM team_members m WHERE m.team_id = $1 ORDER BY m.position",
    )
    .bind(team_id)
    .fetch_all(pool)
    .await
}

/// Add a teammate, but only while the team has fewer than `max_members`.
/// The team row is locked first, so two parallel invites can't both squeeze past the limit.
pub async fn add_member(
    pool: &PgPool,
    team_id: i64,
    name: &str,
    mail: &str,
    max_members: i64,
) -> Result<bool, sqlx::Error> {
    let mut tx = pool.begin().await?;
    lock_team(&mut tx, team_id).await?;
    let res = sqlx::query(
        "INSERT INTO team_members (team_id, name, mail, role, position)
         SELECT $1::BIGINT, $2::TEXT, $3::TEXT, 'member', COALESCE(MAX(position), 0) + 1
         FROM team_members WHERE team_id = $1
         HAVING COUNT(*) < $4",
    )
    .bind(team_id)
    .bind(name)
    .bind(mail)
    .bind(max_members)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(res.rows_affected() == 1)
}

pub enum RemoveMember {
    Removed,
    NotFound,
    TooFew,
}

/// Remove a teammate (never the captain), but only if at least `min_members` remain.
pub async fn remove_member(
    pool: &PgPool,
    team_id: i64,
    mail: &str,
    min_members: i64,
) -> Result<RemoveMember, sqlx::Error> {
    let mut tx = pool.begin().await?;
    lock_team(&mut tx, team_id).await?;
    let res = sqlx::query(
        "DELETE FROM team_members
         WHERE team_id = $1 AND mail = $2 AND role = 'member'
           AND (SELECT COUNT(*) FROM team_members WHERE team_id = $1) > $3",
    )
    .bind(team_id)
    .bind(mail)
    .bind(min_members)
    .execute(&mut *tx)
    .await?;
    if res.rows_affected() == 1 {
        tx.commit().await?;
        return Ok(RemoveMember::Removed);
    }
    let exists: Option<i64> = sqlx::query_scalar(
        "SELECT 1::BIGINT FROM team_members WHERE team_id = $1 AND mail = $2 AND role = 'member'",
    )
    .bind(team_id)
    .bind(mail)
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(if exists.is_some() { RemoveMember::TooFew } else { RemoveMember::NotFound })
}

/// Mark every not-yet-invited teammate as invited and return them, so the caller
/// mails each exactly once. All or nothing: if that would take the team past
/// `max_invites` emails in total, nobody is marked and the list is empty.
pub async fn claim_pending_invites(
    pool: &PgPool,
    team_id: i64,
    now: i64,
    max_invites: i64,
) -> Result<Vec<(String, String)>, sqlx::Error> {
    let mut tx = pool.begin().await?;
    lock_team(&mut tx, team_id).await?;
    let pending: Vec<(String, String)> = sqlx::query_as(
        "UPDATE team_members SET invited_at = $1
         WHERE team_id = $2 AND role = 'member' AND invited_at IS NULL
         RETURNING name, mail",
    )
    .bind(now)
    .bind(team_id)
    .fetch_all(&mut *tx)
    .await?;
    if pending.is_empty() {
        tx.rollback().await?;
        return Ok(pending);
    }
    let within_cap = sqlx::query(
        "UPDATE teams SET invites_sent = invites_sent + $1 WHERE id = $2 AND invites_sent + $1 <= $3",
    )
    .bind(pending.len() as i64)
    .bind(team_id)
    .bind(max_invites)
    .execute(&mut *tx)
    .await?
    .rows_affected()
        == 1;
    if !within_cap {
        tx.rollback().await?;
        return Ok(Vec::new());
    }
    tx.commit().await?;
    Ok(pending)
}

// ---------- users (lookups) ----------

/// Case-insensitive, like the unique index on lower(name).
pub async fn find_user_by_name(pool: &PgPool, name: &str) -> Result<Option<User>, sqlx::Error> {
    sqlx::query_as::<_, User>(concat!(
        "SELECT id, name, mail, display_name, password_hash, verified, ",
        iso_created_at!(),
        " FROM users WHERE lower(name) = lower($1)"
    ))
    .bind(name)
    .fetch_optional(pool)
    .await
}

/// `mail` must already be normalized (lowercased).
pub async fn find_user_by_mail(pool: &PgPool, mail: &str) -> Result<Option<User>, sqlx::Error> {
    sqlx::query_as::<_, User>(concat!(
        "SELECT id, name, mail, display_name, password_hash, verified, ",
        iso_created_at!(),
        " FROM users WHERE mail = $1"
    ))
    .bind(mail)
    .fetch_optional(pool)
    .await
}

pub async fn set_password_hash(pool: &PgPool, mail: &str, hash: &str) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE users SET password_hash = $1 WHERE mail = $2")
        .bind(hash)
        .bind(mail)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn find_user_by_id(pool: &PgPool, id: i64) -> Result<Option<User>, sqlx::Error> {
    sqlx::query_as::<_, User>(concat!(
        "SELECT id, name, mail, display_name, password_hash, verified, ",
        iso_created_at!(),
        " FROM users WHERE id = $1"
    ))
    .bind(id)
    .fetch_optional(pool)
    .await
}

// ---------- otps ----------

/// Store a fresh code for this mail, replacing any previous one and resetting the
/// attempt counter. Returns `false` (and changes nothing) if the previous code was
/// issued less than `OTP_RESEND_COOLDOWN_SECS` ago. Single statement, so it's atomic.
pub async fn upsert_otp(
    pool: &PgPool,
    mail: &str,
    code: &str,
    expires_at: i64,
    now: i64,
) -> Result<bool, sqlx::Error> {
    let res = sqlx::query(
        "INSERT INTO otps (mail, code, expires_at, attempts, sent_at) VALUES ($1, $2, $3, 0, $4)
         ON CONFLICT (mail) DO UPDATE SET
             code = excluded.code,
             expires_at = excluded.expires_at,
             attempts = 0,
             sent_at = excluded.sent_at
         WHERE otps.sent_at <= excluded.sent_at - $5",
    )
    .bind(mail)
    .bind(code)
    .bind(expires_at)
    .bind(now)
    .bind(OTP_RESEND_COOLDOWN_SECS)
    .execute(pool)
    .await?;
    Ok(res.rows_affected() == 1)
}

pub enum OtpCheck {
    Verified,
    Invalid,
    Expired,
    TooManyAttempts,
}

/// Constant-time string comparison, so response timing doesn't leak matching digits.
fn same_code(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Check a code. On success, delete it and mark the user verified.
///
/// Every check first bumps the attempt counter in one atomic `UPDATE ... RETURNING`,
/// so parallel guesses can't all read the same count and slip past the limit.
pub async fn verify_otp(pool: &PgPool, mail: &str, code: &str, now: i64) -> Result<OtpCheck, sqlx::Error> {
    let row: Option<(String, i64, i64)> = sqlx::query_as(
        "UPDATE otps SET attempts = attempts + 1 WHERE mail = $1
         RETURNING code, expires_at, attempts",
    )
    .bind(mail)
    .fetch_optional(pool)
    .await?;

    let Some((saved, expires_at, attempts)) = row else {
        return Ok(OtpCheck::Invalid);
    };

    let dead = if now > expires_at {
        Some(OtpCheck::Expired)
    } else if attempts > MAX_OTP_ATTEMPTS {
        Some(OtpCheck::TooManyAttempts)
    } else {
        None
    };
    // A dead code stays in the table (it can never match again) so `sent_at` keeps
    // enforcing the resend cooldown; deleting it would let a fresh code be issued at once.
    if let Some(outcome) = dead {
        return Ok(outcome);
    }

    if !same_code(&saved, code) {
        return Ok(OtpCheck::Invalid);
    }

    // Consume the code; only the request whose DELETE removes the row wins, so
    // concurrent correct guesses can't both succeed.
    let mut tx = pool.begin().await?;
    let consumed = sqlx::query("DELETE FROM otps WHERE mail = $1 AND code = $2")
        .bind(mail)
        .bind(&saved)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    if consumed != 1 {
        tx.rollback().await?;
        return Ok(OtpCheck::Invalid);
    }
    sqlx::query("UPDATE users SET verified = TRUE WHERE mail = $1")
        .bind(mail)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(OtpCheck::Verified)
}

// ---------- submissions ----------

const SUBMISSION_COLS: &str = concat!(
    "id, team_id, file_name, language, notes, status, is_active, ",
    "to_char(to_timestamp(created_at) AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') AS created_at"
);

pub async fn list_submissions(pool: &PgPool, team_id: i64) -> Result<Vec<SubmissionRow>, sqlx::Error> {
    sqlx::query_as(&format!(
        "SELECT {SUBMISSION_COLS} FROM submissions WHERE team_id = $1 ORDER BY id DESC"
    ))
    .bind(team_id)
    .fetch_all(pool)
    .await
}

pub async fn active_submission_id(pool: &PgPool, team_id: i64) -> Result<Option<i64>, sqlx::Error> {
    sqlx::query_scalar("SELECT id FROM submissions WHERE team_id = $1 AND is_active")
        .bind(team_id)
        .fetch_optional(pool)
        .await
}

pub struct NewSubmission<'a> {
    pub file_name: &'a str,
    pub language: &'a str,
    pub notes: &'a str,
    pub content: &'a [u8],
}

pub struct UploadLimits {
    pub max_per_hour: i64,
    /// Newest submissions kept per team; older non-active ones are deleted.
    pub keep: i64,
    pub now: i64,
}

pub enum InsertSubmission {
    Stored(Box<SubmissionRow>),
    RateLimited,
}

/// Store a submission unless the team already uploaded `max_per_hour` in the last hour,
/// then prune the team's oldest non-active submissions beyond `keep`. The team's first
/// upload becomes active automatically.
pub async fn insert_submission(
    pool: &PgPool,
    team_id: i64,
    s: &NewSubmission<'_>,
    limits: &UploadLimits,
) -> Result<InsertSubmission, sqlx::Error> {
    let mut tx = pool.begin().await?;
    lock_team(&mut tx, team_id).await?;

    let recent: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM submissions WHERE team_id = $1 AND created_at > $2")
        .bind(team_id)
        .bind(limits.now - 3600)
        .fetch_one(&mut *tx)
        .await?;
    if recent >= limits.max_per_hour {
        return Ok(InsertSubmission::RateLimited);
    }
    let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM submissions WHERE team_id = $1")
        .bind(team_id)
        .fetch_one(&mut *tx)
        .await?;

    let row = sqlx::query_as(&format!(
        "INSERT INTO submissions (team_id, file_name, language, notes, content, is_active, created_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7) RETURNING {SUBMISSION_COLS}"
    ))
    .bind(team_id)
    .bind(s.file_name)
    .bind(s.language)
    .bind(s.notes)
    .bind(s.content)
    .bind(total == 0)
    .bind(limits.now)
    .fetch_one(&mut *tx)
    .await?;

    sqlx::query(
        "DELETE FROM submissions
         WHERE team_id = $1 AND NOT is_active
           AND id NOT IN (SELECT id FROM submissions WHERE team_id = $1 ORDER BY id DESC LIMIT $2)",
    )
    .bind(team_id)
    .bind(limits.keep)
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(InsertSubmission::Stored(Box::new(row)))
}

/// Make `id` the team's active submission. False if it isn't theirs.
pub async fn activate_submission(pool: &PgPool, team_id: i64, id: i64) -> Result<bool, sqlx::Error> {
    let mut tx = pool.begin().await?;
    lock_team(&mut tx, team_id).await?;

    let owned: Option<i64> =
        sqlx::query_scalar("SELECT id FROM submissions WHERE id = $1 AND team_id = $2")
            .bind(id)
            .bind(team_id)
            .fetch_optional(&mut *tx)
            .await?;
    if owned.is_none() {
        return Ok(false);
    }
    sqlx::query("UPDATE submissions SET is_active = FALSE WHERE team_id = $1 AND is_active")
        .bind(team_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE submissions SET is_active = TRUE WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(true)
}

/// Admin export: every team's active submission (or every submission with `all`).
pub async fn admin_submissions(pool: &PgPool, all: bool) -> Result<Vec<AdminSubmission>, sqlx::Error> {
    sqlx::query_as(
        "SELECT s.id, s.team_id, t.name AS team_name, s.file_name, s.language, s.status, s.is_active,
                to_char(to_timestamp(s.created_at) AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') AS uploaded_at
         FROM submissions s JOIN teams t ON t.id = s.team_id
         WHERE $1 OR s.is_active
         ORDER BY t.id, s.id",
    )
    .bind(all)
    .fetch_all(pool)
    .await
}

/// (file name, bytes) of one submission.
pub async fn submission_file(pool: &PgPool, id: i64) -> Result<Option<(String, Vec<u8>)>, sqlx::Error> {
    sqlx::query_as("SELECT file_name, content FROM submissions WHERE id = $1")
        .bind(id)
        .fetch_optional(pool)
        .await
}

pub async fn set_submission_status(pool: &PgPool, id: i64, status: &str) -> Result<bool, sqlx::Error> {
    let r = sqlx::query("UPDATE submissions SET status = $2 WHERE id = $1")
        .bind(id)
        .bind(status)
        .execute(pool)
        .await?;
    Ok(r.rows_affected() > 0)
}

// ---------- leaderboard ----------

pub async fn team_standing(pool: &PgPool, team_id: i64) -> Result<Option<StandingRow>, sqlx::Error> {
    sqlx::query_as("SELECT rank, elo, wins, losses FROM leaderboard WHERE team_id = $1")
        .bind(team_id)
        .fetch_optional(pool)
        .await
}

pub async fn leaderboard(pool: &PgPool) -> Result<Vec<LeaderboardEntry>, sqlx::Error> {
    sqlx::query_as(
        "SELECT l.rank, l.team_id::TEXT AS team_id, t.name AS team_name, l.elo, l.wins, l.losses, l.trend
         FROM leaderboard l JOIN teams t ON t.id = l.team_id
         ORDER BY l.rank, t.name",
    )
    .fetch_all(pool)
    .await
}

/// Replace the whole leaderboard. Rank is by elo (highest first, ties share a rank).
/// Returns the names that didn't match any team (nothing is written then).
pub async fn replace_leaderboard(
    pool: &PgPool,
    rows: &[crate::models::LeaderboardInput],
) -> Result<Result<usize, Vec<String>>, sqlx::Error> {
    let mut tx = pool.begin().await?;

    let mut resolved = Vec::with_capacity(rows.len());
    let mut unknown = Vec::new();
    for r in rows {
        let id: Option<i64> = sqlx::query_scalar("SELECT id FROM teams WHERE lower(name) = lower($1)")
            .bind(r.team_name.trim())
            .fetch_optional(&mut *tx)
            .await?;
        match id {
            Some(id) => resolved.push((id, r)),
            None => unknown.push(r.team_name.clone()),
        }
    }
    if !unknown.is_empty() {
        return Ok(Err(unknown));
    }

    resolved.sort_by(|a, b| b.1.elo.cmp(&a.1.elo));
    sqlx::query("DELETE FROM leaderboard").execute(&mut *tx).await?;
    let mut rank = 0i64;
    let mut prev_elo = None;
    for (i, (team_id, r)) in resolved.iter().enumerate() {
        if prev_elo != Some(r.elo) {
            rank = i as i64 + 1;
            prev_elo = Some(r.elo);
        }
        sqlx::query(
            "INSERT INTO leaderboard (team_id, rank, elo, wins, losses, trend) VALUES ($1,$2,$3,$4,$5,$6)",
        )
        .bind(team_id)
        .bind(rank)
        .bind(r.elo)
        .bind(r.wins)
        .bind(r.losses)
        .bind(r.trend)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(Ok(resolved.len()))
}
