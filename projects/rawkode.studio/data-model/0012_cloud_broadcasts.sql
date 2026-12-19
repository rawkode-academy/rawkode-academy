CREATE TABLE IF NOT EXISTS studio_destinations (
	id TEXT PRIMARY KEY,
	name TEXT NOT NULL,
	platform TEXT NOT NULL CHECK (platform IN ('youtube', 'twitch', 'linkedin', 'x', 'custom')),
	rtmp_url TEXT NOT NULL,
	stream_key_encrypted TEXT NOT NULL,
	stream_key_iv TEXT NOT NULL,
	default_enabled INTEGER NOT NULL DEFAULT 0 CHECK (default_enabled IN (0, 1)),
	created_by_id TEXT NOT NULL,
	created_at INTEGER NOT NULL DEFAULT (unixepoch()),
	updated_at INTEGER NOT NULL DEFAULT (unixepoch())
);

CREATE TABLE IF NOT EXISTS studio_session_destinations (
	session_id TEXT NOT NULL,
	destination_id TEXT NOT NULL,
	enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
	cloudflare_output_uid TEXT,
	status TEXT NOT NULL DEFAULT 'idle' CHECK (status IN ('idle', 'starting', 'live', 'error', 'stopped')),
	last_error TEXT,
	updated_at INTEGER NOT NULL DEFAULT (unixepoch()),
	PRIMARY KEY (session_id, destination_id),
	FOREIGN KEY (session_id) REFERENCES studio_sessions (id) ON DELETE CASCADE,
	FOREIGN KEY (destination_id) REFERENCES studio_destinations (id) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS studio_broadcasts (
	broadcast_id TEXT PRIMARY KEY,
	session_id TEXT NOT NULL,
	stream_environment TEXT NOT NULL CHECK (stream_environment IN ('prod', 'test')),
	transport TEXT NOT NULL DEFAULT 'cloud-rtmps' CHECK (transport IN ('cloud-rtmps', 'whip')),
	state TEXT NOT NULL CHECK (state IN ('starting', 'connecting', 'live', 'stopping', 'ended', 'failed')),
	cloudflare_live_input_id TEXT,
	realtimekit_recording_id TEXT,
	hls_playback_url TEXT,
	llhls_playback_url TEXT,
	dash_playback_url TEXT,
	error_message TEXT,
	started_by_id TEXT NOT NULL,
	started_at INTEGER,
	ended_at INTEGER,
	created_at INTEGER NOT NULL DEFAULT (unixepoch()),
	updated_at INTEGER NOT NULL DEFAULT (unixepoch()),
	FOREIGN KEY (session_id) REFERENCES studio_sessions (id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS studio_broadcasts_session_idx
	ON studio_broadcasts (session_id, created_at DESC);

CREATE UNIQUE INDEX IF NOT EXISTS studio_broadcasts_one_active_per_session_idx
	ON studio_broadcasts (session_id)
	WHERE state IN ('starting', 'connecting', 'live', 'stopping');

CREATE UNIQUE INDEX IF NOT EXISTS studio_broadcasts_one_active_prod_idx
	ON studio_broadcasts (stream_environment)
	WHERE stream_environment = 'prod' AND state IN ('starting', 'connecting', 'live', 'stopping');
