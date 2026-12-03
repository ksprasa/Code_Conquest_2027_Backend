use std::{str::FromStr, time::Duration};

use sqlx::{
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous},
    SqlitePool,
};

use crate::models::{TeamMemberRow, TeamRow, User};

/// Wrong guesses allowed per code (the correct guess counts as one too).
pub const MAX_OTP_ATTEMPTS: i64 = 5;
/// Minimum gap between two codes for the same mail; caps brute force and mail spam.
pub const OTP_RESEND_COOLDOWN_SECS: i64 = 60;

/// Connect, creating the database file if needed, and apply pending migrations.
pub async fn connect(db_url: &str) -> Result<SqlitePool, Box<dyn std::error::Error>> {
    // WAL lets readers run alongside the writer; busy_timeout makes writers queue
    // instead of failing with "database is locked" under concurrent load.
    let opts = SqliteConnectOptions::from_str(db_url)?
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .synchronous(SqliteSynchronous::Normal)
        .busy_timeout(Duration::from_secs(10))
        .foreign_keys(true);

    let pool = SqlitePoolOptions::new()
        .max_connections(5)
        .connect_with(opts)
        .await?;

    sqlx::migrate!().run(&pool).await?;
    Ok(pool)
}

// ---------- users ----------

/// A teammate as stored: (name, normalized mail).
pub struct NewMember<'a> {
    pub name: &'a str,
    pub mail: &'a str,
}

/// Create the user, their team (with them as captain) and the teammates, all or nothing.
pub async fn insert_user_with_team(
    pool: &SqlitePool,
    name: &str,
    mail: &str,
    display_name: &str,
    password_hash: &str,
    team_name: &str,
    teammates: &[NewMember<'_>],
) -> Result<(), sqlx::Error> {
    let mut tx = pool.begin().await?;

    let user_id: i64 = sqlx::query_scalar(
        "INSERT INTO users (name, mail, display_name, password_hash) VALUES (?, ?, ?, ?) RETURNING id",
    )
    .bind(name)
    .bind(mail)
    .bind(display_name)
    .bind(password_hash)
    .fetch_one(&mut *tx)
    .await?;

    let team_id: i64 =
        sqlx::query_scalar("INSERT INTO teams (name, captain_id) VALUES (?, ?) RETURNING id")
            .bind(team_name)
            .bind(user_id)
            .fetch_one(&mut *tx)
            .await?;

    let captain_name = if display_name.is_empty() { name } else { display_name };
    let captain = std::iter::once((captain_name, mail, "captain"));
    let rest = teammates.iter().map(|m| (m.name, m.mail, "member"));
    for (position, (member_name, member_mail, role)) in captain.chain(rest).enumerate() {
        sqlx::query(
            "INSERT INTO team_members (team_id, name, mail, role, position) VALUES (?, ?, ?, ?, ?)",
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

const TEAM_COLUMNS: &str = "teams.id, teams.name, teams.captain_id, teams.invites_sent, \
     strftime('%Y-%m-%dT%H:%M:%SZ', teams.created_at, 'unixepoch') AS created_at";

/// The team this user captains, if any.
pub async fn find_team_by_captain(
    pool: &SqlitePool,
    user_id: i64,
) -> Result<Option<TeamRow>, sqlx::Error> {
    sqlx::query_as::<_, TeamRow>(&format!("SELECT {TEAM_COLUMNS} FROM teams WHERE captain_id = ?"))
        .bind(user_id)
        .fetch_optional(pool)
        .await
}

/// The team this email is on, as captain or teammate.
pub async fn find_team_by_member_mail(
    pool: &SqlitePool,
    mail: &str,
) -> Result<Option<TeamRow>, sqlx::Error> {
    sqlx::query_as::<_, TeamRow>(&format!(
        "SELECT {TEAM_COLUMNS} FROM teams JOIN team_members m ON m.team_id = teams.id WHERE m.mail = ?"
    ))
    .bind(mail)
    .fetch_optional(pool)
    .await
}

/// The name a teammate was invited under, if this email is a teammate (not a captain)
/// whose invite email has gone out. Only they may create a teammate account.
pub async fn find_invited_member(pool: &SqlitePool, mail: &str) -> Result<Option<String>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT name FROM team_members WHERE mail = ? AND role = 'member' AND invited_at IS NOT NULL",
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
    pool: &SqlitePool,
    name: &str,
    mail: &str,
    display_name: &str,
    password_hash: &str,
) -> Result<bool, sqlx::Error> {
    let res = sqlx::query(
        "INSERT INTO users (name, mail, display_name, password_hash) VALUES (?, ?, ?, ?)
         ON CONFLICT(mail) DO UPDATE SET
             name = excluded.name,
             display_name = excluded.display_name,
             password_hash = excluded.password_hash
         WHERE users.verified = 0",
    )
    .bind(name)
    .bind(mail)
    .bind(display_name)
    .bind(password_hash)
    .execute(pool)
    .await?;
    Ok(res.rows_affected() == 1)
}

pub async fn team_members(pool: &SqlitePool, team_id: i64) -> Result<Vec<TeamMemberRow>, sqlx::Error> {
    sqlx::query_as::<_, TeamMemberRow>(
        "SELECT m.name, m.mail, m.role, m.invited_at,
                EXISTS(SELECT 1 FROM users u WHERE u.mail = m.mail AND u.verified = 1) AS joined
         FROM team_members m WHERE m.team_id = ? ORDER BY m.position",
    )
    .bind(team_id)
    .fetch_all(pool)
    .await
}

/// Add a teammate, but only while the team has fewer than `max_members`.
/// One statement, so two parallel invites can't both squeeze past the limit.
pub async fn add_member(
    pool: &SqlitePool,
    team_id: i64,
    name: &str,
    mail: &str,
    max_members: i64,
) -> Result<bool, sqlx::Error> {
    let res = sqlx::query(
        "INSERT INTO team_members (team_id, name, mail, role, position)
         SELECT ?, ?, ?, 'member', COALESCE(MAX(position), 0) + 1
         FROM team_members WHERE team_id = ?
         HAVING COUNT(*) < ?",
    )
    .bind(team_id)
    .bind(name)
    .bind(mail)
    .bind(team_id)
    .bind(max_members)
    .execute(pool)
    .await?;
    Ok(res.rows_affected() == 1)
}

pub enum RemoveMember {
    Removed,
    NotFound,
    TooFew,
}

/// Remove a teammate (never the captain), but only if at least `min_members` remain.
pub async fn remove_member(
    pool: &SqlitePool,
    team_id: i64,
    mail: &str,
    min_members: i64,
) -> Result<RemoveMember, sqlx::Error> {
    let res = sqlx::query(
        "DELETE FROM team_members
         WHERE team_id = ? AND mail = ? AND role = 'member'
           AND (SELECT COUNT(*) FROM team_members WHERE team_id = ?) > ?",
    )
    .bind(team_id)
    .bind(mail)
    .bind(team_id)
    .bind(min_members)
    .execute(pool)
    .await?;
    if res.rows_affected() == 1 {
        return Ok(RemoveMember::Removed);
    }
    let exists: Option<i64> = sqlx::query_scalar(
        "SELECT 1 FROM team_members WHERE team_id = ? AND mail = ? AND role = 'member'",
    )
    .bind(team_id)
    .bind(mail)
    .fetch_optional(pool)
    .await?;
    Ok(if exists.is_some() { RemoveMember::TooFew } else { RemoveMember::NotFound })
}

/// Mark every not-yet-invited teammate as invited and return them, so the caller
/// mails each exactly once. All or nothing: if that would take the team past
/// `max_invites` emails in total, nobody is marked and the list is empty.
pub async fn claim_pending_invites(
    pool: &SqlitePool,
    team_id: i64,
    now: i64,
    max_invites: i64,
) -> Result<Vec<(String, String)>, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let pending: Vec<(String, String)> = sqlx::query_as(
        "UPDATE team_members SET invited_at = ?
         WHERE team_id = ? AND role = 'member' AND invited_at IS NULL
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
        "UPDATE teams SET invites_sent = invites_sent + ?1 WHERE id = ?2 AND invites_sent + ?1 <= ?3",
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

pub async fn find_user_by_name(pool: &SqlitePool, name: &str) -> Result<Option<User>, sqlx::Error> {
    sqlx::query_as::<_, User>(
        "SELECT id, name, mail, display_name, password_hash, verified, \
         strftime('%Y-%m-%dT%H:%M:%SZ', created_at, 'unixepoch') AS created_at \
         FROM users WHERE name = ?",
    )
    .bind(name)
    .fetch_optional(pool)
    .await
}

pub async fn find_user_by_mail(pool: &SqlitePool, mail: &str) -> Result<Option<User>, sqlx::Error> {
    sqlx::query_as::<_, User>(
        "SELECT id, name, mail, display_name, password_hash, verified, \
         strftime('%Y-%m-%dT%H:%M:%SZ', created_at, 'unixepoch') AS created_at \
         FROM users WHERE mail = ?",
    )
    .bind(mail)
    .fetch_optional(pool)
    .await
}

pub async fn find_user_by_id(pool: &SqlitePool, id: i64) -> Result<Option<User>, sqlx::Error> {
    sqlx::query_as::<_, User>(
        "SELECT id, name, mail, display_name, password_hash, verified, \
         strftime('%Y-%m-%dT%H:%M:%SZ', created_at, 'unixepoch') AS created_at \
         FROM users WHERE id = ?",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
}

// ---------- otps ----------

/// Store a fresh code for this mail, replacing any previous one and resetting the
/// attempt counter. Returns `false` (and changes nothing) if the previous code was
/// issued less than `OTP_RESEND_COOLDOWN_SECS` ago. Single statement, so it's atomic.
pub async fn upsert_otp(
    pool: &SqlitePool,
    mail: &str,
    code: &str,
    expires_at: i64,
    now: i64,
) -> Result<bool, sqlx::Error> {
    let res = sqlx::query(
        "INSERT INTO otps (mail, code, expires_at, attempts, sent_at) VALUES (?, ?, ?, 0, ?)
         ON CONFLICT(mail) DO UPDATE SET
             code = excluded.code,
             expires_at = excluded.expires_at,
             attempts = 0,
             sent_at = excluded.sent_at
         WHERE otps.sent_at <= excluded.sent_at - ?",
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
pub async fn verify_otp(
    pool: &SqlitePool,
    mail: &str,
    code: &str,
    now: i64,
) -> Result<OtpCheck, sqlx::Error> {
    let row: Option<(String, i64, i64)> = sqlx::query_as(
        "UPDATE otps SET attempts = attempts + 1 WHERE mail = ?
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
    // concurrent correct guesses can't both succeed. The write comes first, so the
    // transaction takes the write lock up front (no read-to-write upgrade deadlock).
    let mut tx = pool.begin().await?;
    let consumed = sqlx::query("DELETE FROM otps WHERE mail = ? AND code = ?")
        .bind(mail)
        .bind(&saved)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    if consumed != 1 {
        tx.rollback().await?;
        return Ok(OtpCheck::Invalid);
    }
    sqlx::query("UPDATE users SET verified = 1 WHERE mail = ?")
        .bind(mail)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(OtpCheck::Verified)
}
