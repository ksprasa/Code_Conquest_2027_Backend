-- Bot submissions (source files, stored in the database) and the manually-posted leaderboard.

CREATE TABLE submissions (
    id         BIGSERIAL PRIMARY KEY,
    team_id    BIGINT  NOT NULL REFERENCES teams(id) ON DELETE CASCADE,
    file_name  TEXT    NOT NULL,
    language   TEXT    NOT NULL CHECK (language IN ('Python', 'C++')),
    notes      TEXT    NOT NULL DEFAULT '',
    status     TEXT    NOT NULL DEFAULT 'queued' CHECK (status IN ('queued', 'compiling', 'ready', 'failed')),
    content    BYTEA   NOT NULL,
    is_active  BOOLEAN NOT NULL DEFAULT FALSE,
    created_at BIGINT  NOT NULL DEFAULT EXTRACT(EPOCH FROM now())::BIGINT
);
CREATE INDEX submissions_team_id ON submissions(team_id);
-- At most one active submission per team.
CREATE UNIQUE INDEX submissions_one_active ON submissions(team_id) WHERE is_active;

-- Posted by the organisers after running matches offline (POST /api/admin/leaderboard
-- replaces the whole table). Teams not listed are simply unranked.
CREATE TABLE leaderboard (
    team_id    BIGINT PRIMARY KEY REFERENCES teams(id) ON DELETE CASCADE,
    rank       BIGINT NOT NULL,
    elo        BIGINT NOT NULL,
    wins       BIGINT NOT NULL DEFAULT 0,
    losses     BIGINT NOT NULL DEFAULT 0,
    trend      BIGINT NOT NULL DEFAULT 0,
    updated_at BIGINT NOT NULL DEFAULT EXTRACT(EPOCH FROM now())::BIGINT
);
