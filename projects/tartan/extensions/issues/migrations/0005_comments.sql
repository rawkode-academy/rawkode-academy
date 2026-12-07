-- Comments on issues, oldest first by id. Anyone who may participate adds one; comments are
-- never edited or deleted here, so ids are never reused. The author is the actor the host
-- gave the call, as for issues.
CREATE TABLE comments (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  number INTEGER NOT NULL REFERENCES issues(number),
  body TEXT NOT NULL,
  author_kind TEXT NOT NULL,
  author_id TEXT NOT NULL,
  on_behalf_of TEXT,
  created_at INTEGER NOT NULL
);
CREATE INDEX comments_issue ON comments(number, id);
