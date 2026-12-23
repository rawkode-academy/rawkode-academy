-- Every attempt that named an environment, as the forge's CI ledger last reported it.
CREATE TABLE attempts (
    attempt_id TEXT PRIMARY KEY,
    run_id TEXT NOT NULL,
    -- The report's place in the ledger's log.
    seq INTEGER NOT NULL,
    environment TEXT NOT NULL,
    project TEXT NOT NULL,
    pipeline TEXT NOT NULL,
    state TEXT NOT NULL,
    created_ms INTEGER NOT NULL,
    completed_ms INTEGER,
    -- The rest of what is shown, as JSON (`model::Attempt`).
    attempt TEXT NOT NULL
);
CREATE INDEX attempts_by_environment ON attempts (environment, created_ms DESC, attempt_id DESC);
CREATE INDEX attempts_by_pipeline ON attempts (environment, project, pipeline, completed_ms DESC);

-- What people decided about attempts that waited for approval.
CREATE TABLE decisions (
    attempt_id TEXT PRIMARY KEY,
    approved INTEGER NOT NULL,
    account TEXT NOT NULL,
    at_ms INTEGER NOT NULL
);
