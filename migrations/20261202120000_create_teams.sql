-- Code Conquest is played in teams of 2-3. The captain creates the account and
-- registers the team (and its teammates) in the same signup request.
CREATE TABLE teams (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    name       TEXT    NOT NULL UNIQUE COLLATE NOCASE,
    captain_id INTEGER NOT NULL UNIQUE REFERENCES users(id) ON DELETE CASCADE,
    created_at INTEGER NOT NULL DEFAULT (CAST(strftime('%s', 'now') AS INTEGER))
);

-- Every member, captain included. A person (by email) can be on only one team.
CREATE TABLE team_members (
    id       INTEGER PRIMARY KEY AUTOINCREMENT,
    team_id  INTEGER NOT NULL REFERENCES teams(id) ON DELETE CASCADE,
    name     TEXT    NOT NULL,
    mail     TEXT    NOT NULL UNIQUE COLLATE NOCASE,
    role     TEXT    NOT NULL CHECK (role IN ('captain', 'member')),
    position INTEGER NOT NULL  -- display order within the team
);

CREATE INDEX team_members_team_id ON team_members(team_id);
