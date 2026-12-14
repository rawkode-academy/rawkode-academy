-- Each observed ref has a monotonic cursor in the repository's log, even on deletion.
CREATE TABLE branch_heads (
    ref_name TEXT PRIMARY KEY,
    sha TEXT NOT NULL,
    seq INTEGER NOT NULL
);
CREATE INDEX branch_sequence ON branch_heads(seq);
CREATE INDEX branch_tips ON branch_heads(sha, ref_name);

-- An append-only review timeline. A snapshot and its feedback are one atomic insert.
CREATE TABLE review_entries (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    review_id TEXT NOT NULL,
    version INTEGER NOT NULL,
    ref_name TEXT NOT NULL,
    sha TEXT NOT NULL,
    issue INTEGER,
    reviewer TEXT,
    state TEXT NOT NULL,
    snapshot TEXT NOT NULL,
    feedback TEXT NOT NULL,
    UNIQUE (review_id, version)
);
CREATE INDEX review_assignments ON review_entries(reviewer, seq);
CREATE INDEX review_refs ON review_entries(ref_name, seq);
CREATE INDEX review_commits ON review_entries(sha, seq);
CREATE INDEX review_issues ON review_entries(issue, seq);
