-- Invite emails sent for this team so far (capped, so invite/remove loops can't spam).
ALTER TABLE teams ADD COLUMN invites_sent INTEGER NOT NULL DEFAULT 0;
-- When the invite email for this member went out (NULL = not yet; the captain is never invited).
ALTER TABLE team_members ADD COLUMN invited_at INTEGER;
