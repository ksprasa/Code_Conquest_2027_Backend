CREATE TABLE users (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    name          TEXT    NOT NULL UNIQUE COLLATE NOCASE,
    mail          TEXT    NOT NULL UNIQUE COLLATE NOCASE,
    password_hash TEXT    NOT NULL,
    verified      INTEGER NOT NULL DEFAULT 0,
    created_at    INTEGER NOT NULL DEFAULT (CAST(strftime('%s', 'now') AS INTEGER))
);

CREATE TABLE otps (
    mail       TEXT    PRIMARY KEY COLLATE NOCASE,
    code       TEXT    NOT NULL,
    expires_at INTEGER NOT NULL,           -- unix seconds
    attempts   INTEGER NOT NULL DEFAULT 0  -- failed guesses so far
);
