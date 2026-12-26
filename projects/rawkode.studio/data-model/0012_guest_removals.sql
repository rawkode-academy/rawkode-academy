-- The account behind a participant. Removals follow it even when someone
-- renames their GitHub handle. Rows written before this migration stay NULL.
ALTER TABLE studio_participants
	ADD COLUMN account_id TEXT;

-- One row per person removed from a session. Letting them back in sets
-- readmitted_at, which also admits them without an invite.
CREATE TABLE IF NOT EXISTS studio_guest_removals (
	session_id TEXT NOT NULL,
	user_id TEXT NOT NULL,
	account_id TEXT,
	github_handle TEXT,
	name TEXT NOT NULL,
	removed_by_id TEXT NOT NULL,
	removed_at INTEGER NOT NULL DEFAULT (unixepoch()),
	-- NULL until RealtimeKit confirmed that the participant is gone.
	provider_removed_at INTEGER,
	readmitted_by_id TEXT,
	readmitted_at INTEGER,
	PRIMARY KEY (session_id, user_id),
	FOREIGN KEY (session_id) REFERENCES studio_sessions (id) ON DELETE CASCADE
);
