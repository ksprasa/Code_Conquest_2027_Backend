use std::{str::FromStr, time::Duration};

use sqlx::{
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous},
    SqlitePool,
};

use crate::models::User;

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

pub async fn insert_user(
    pool: &SqlitePool,
    name: &str,
    mail: &str,
    display_name: &str,
    password_hash: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query("INSERT INTO users (name, mail, display_name, password_hash) VALUES (?, ?, ?, ?)")
        .bind(name)
        .bind(mail)
        .bind(display_name)
        .bind(password_hash)
        .execute(pool)
        .await?;
    Ok(())
}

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
