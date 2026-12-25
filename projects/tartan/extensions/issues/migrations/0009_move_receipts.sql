-- One outgoing destination per source issue. The snapshot is retained until
-- the move note, close and receipt commit together in the source installation.
CREATE TABLE issue_moves (
    number INTEGER PRIMARY KEY,
    destination TEXT NOT NULL,
    target_id TEXT NOT NULL,
    transfer_id TEXT NOT NULL UNIQUE,
    version INTEGER NOT NULL,
    snapshot TEXT,
    receipt TEXT,
    CHECK ((snapshot IS NULL) != (receipt IS NULL))
);

-- The importer must remember dropped fields even after configuration changes.
CREATE TABLE move_imports (
    transfer_id TEXT PRIMARY KEY,
    moved_from TEXT NOT NULL UNIQUE,
    number INTEGER NOT NULL UNIQUE,
    dropped TEXT NOT NULL
);
