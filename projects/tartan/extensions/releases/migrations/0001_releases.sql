CREATE TABLE releases (
    version TEXT PRIMARY KEY,
    -- Orders versions by precedence as text (`model::sort_key`).
    sort TEXT NOT NULL UNIQUE,
    prerelease INTEGER NOT NULL,
    state TEXT NOT NULL,
    tag TEXT NOT NULL UNIQUE,
    -- The whole release as JSON; the columns above are what queries need of it.
    snapshot TEXT NOT NULL
);
CREATE INDEX releases_by_state ON releases(state, prerelease, sort);

-- What happened to a release, in order.
CREATE TABLE entries (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    version TEXT NOT NULL,
    at_ms INTEGER NOT NULL,
    author TEXT,
    action TEXT NOT NULL,
    detail TEXT NOT NULL
);
CREATE INDEX entries_by_release ON entries(version, seq);
