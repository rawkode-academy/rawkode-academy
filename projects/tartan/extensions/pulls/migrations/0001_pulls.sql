-- Where each branch was last seen, from the repository's log. A deleted branch keeps its row
-- with an empty sha, so a late event cannot bring it back.
CREATE TABLE branch_heads (
    ref_name TEXT PRIMARY KEY,
    sha TEXT NOT NULL,
    seq INTEGER NOT NULL
);
CREATE INDEX branch_sequence ON branch_heads(seq);

CREATE TABLE pulls (
    number INTEGER PRIMARY KEY AUTOINCREMENT,
    state TEXT NOT NULL,
    base TEXT NOT NULL,
    head TEXT NOT NULL,
    updated_ms INTEGER NOT NULL,
    -- The whole pull request as JSON; the columns above are what queries need of it.
    snapshot TEXT NOT NULL,
    -- Set while the base has moved and nobody has looked whether it now has the head.
    unchecked INTEGER NOT NULL DEFAULT 0
);
-- One open pull request for a pair of branches.
CREATE UNIQUE INDEX open_pair ON pulls(base, head) WHERE state IN ('draft', 'open', 'merging');
CREATE INDEX pulls_by_state ON pulls(state, number);

-- What happened to a pull request, in order.
CREATE TABLE entries (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    number INTEGER NOT NULL,
    at_ms INTEGER NOT NULL,
    author TEXT,
    action TEXT NOT NULL,
    detail TEXT NOT NULL
);
CREATE INDEX entries_by_pull ON entries(number, seq);
