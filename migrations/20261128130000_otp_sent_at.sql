-- When the current code was issued (unix seconds), for the resend cooldown.
ALTER TABLE otps ADD COLUMN sent_at INTEGER NOT NULL DEFAULT 0;
