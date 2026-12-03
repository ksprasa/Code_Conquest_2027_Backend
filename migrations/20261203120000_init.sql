-- Postgres schema (replaces the earlier SQLite migrations).
-- Timestamps are unix seconds (BIGINT). Emails are stored lowercased by the app;
-- usernames and team names are unique case-insensitively via lower() indexes.

CREATE TABLE users (
    id            BIGSERIAL PRIMARY KEY,
    name          TEXT    NOT NULL,
    mail          TEXT    NOT NULL CONSTRAINT users_mail_key UNIQUE,
    display_name  TEXT    NOT NULL DEFAULT '',
    password_hash TEXT    NOT NULL,
    verified      BOOLEAN NOT NULL DEFAULT FALSE,
    created_at    BIGINT  NOT NULL DEFAULT EXTRACT(EPOCH FROM now())::BIGINT
);
CREATE UNIQUE INDEX users_name_key ON users (lower(name));

CREATE TABLE otps (
    mail       TEXT   PRIMARY KEY,
    code       TEXT   NOT NULL,
    expires_at BIGINT NOT NULL,            -- unix seconds
    attempts   BIGINT NOT NULL DEFAULT 0,  -- failed guesses so far
    sent_at    BIGINT NOT NULL DEFAULT 0   -- when the current code was issued, for the resend cooldown
);

-- Code Conquest is played in teams of 2-3. The captain creates the account and
-- registers the team (and its teammates) in the same signup request.
CREATE TABLE teams (
    id           BIGSERIAL PRIMARY KEY,
    name         TEXT   NOT NULL,
    captain_id   BIGINT NOT NULL UNIQUE REFERENCES users(id) ON DELETE CASCADE,
    invites_sent BIGINT NOT NULL DEFAULT 0,  -- invite emails sent so far (capped)
    created_at   BIGINT NOT NULL DEFAULT EXTRACT(EPOCH FROM now())::BIGINT
);
CREATE UNIQUE INDEX teams_name_key ON teams (lower(name));

-- Every member, captain included. A person (by email) can be on only one team.
CREATE TABLE team_members (
    id         BIGSERIAL PRIMARY KEY,
    team_id    BIGINT NOT NULL REFERENCES teams(id) ON DELETE CASCADE,
    name       TEXT   NOT NULL,
    mail       TEXT   NOT NULL CONSTRAINT team_members_mail_key UNIQUE,
    role       TEXT   NOT NULL CHECK (role IN ('captain', 'member')),
    position   BIGINT NOT NULL,  -- display order within the team
    invited_at BIGINT            -- when the invite email went out (NULL = not yet; captain never)
);
CREATE INDEX team_members_team_id ON team_members(team_id);
