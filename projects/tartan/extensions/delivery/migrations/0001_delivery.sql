-- A work snapshot and its audit entry share one append. The unique version guards
-- concurrent edits. Replaying a report cannot insert the same evidence twice.
CREATE TABLE work (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    number INTEGER NOT NULL,
    version INTEGER NOT NULL,
    open INTEGER NOT NULL,
    rank INTEGER NOT NULL,
    milestone TEXT NOT NULL,
    owner TEXT,
    blocked INTEGER NOT NULL,
    shipped INTEGER NOT NULL,
    snapshot TEXT NOT NULL,
    activity TEXT NOT NULL,
    evidence_key TEXT,
    UNIQUE(number,version),
    UNIQUE(number,evidence_key)
);
CREATE INDEX work_order ON work(open,rank);
CREATE INDEX work_milestones ON work(milestone,rank);

-- Issue and review streams can arrive in either order. Retain each review independently.
CREATE TABLE linked_reviews (
    id TEXT PRIMARY KEY,
    number INTEGER NOT NULL,
    version INTEGER NOT NULL,
    updated INTEGER NOT NULL,
    snapshot TEXT NOT NULL
);
CREATE INDEX linked_issue ON linked_reviews(number, updated);
