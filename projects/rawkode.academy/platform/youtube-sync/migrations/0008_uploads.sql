-- Uploads of approved review cuts (videos.insert), one row per request so a retry resumes the same
-- resumable session and never uploads twice. The session URI is kept until the upload completes.
CREATE TABLE IF NOT EXISTS youtube_sync_uploads (
  request_id TEXT PRIMARY KEY,
  academy_video_id TEXT NOT NULL,
  source_key TEXT NOT NULL,
  size_bytes INTEGER NOT NULL,
  title TEXT NOT NULL,
  description TEXT NOT NULL,
  privacy TEXT NOT NULL,
  playlist_id TEXT,
  status TEXT NOT NULL,
  session_uri TEXT,
  youtube_id TEXT,
  playlist_item_id TEXT,
  error TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
-- videos.insert has its own quota bucket (100 calls a day by default), counted apart from the 10,000 units.
CREATE TABLE IF NOT EXISTS youtube_sync_upload_quota (
  day TEXT PRIMARY KEY,
  calls INTEGER NOT NULL DEFAULT 0
);
