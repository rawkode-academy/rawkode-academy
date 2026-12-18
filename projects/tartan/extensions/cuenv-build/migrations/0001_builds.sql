-- One row per CI run, the newest `ci.run.updated` snapshot of it. `n` orders the runs as the
-- ledger first reported them; `seq` is the ledger event that wrote the row, so a redelivered
-- older event never overwrites a newer one.
CREATE TABLE builds (
    n INTEGER PRIMARY KEY AUTOINCREMENT,
    run_id TEXT NOT NULL UNIQUE,
    seq INTEGER NOT NULL,
    state TEXT NOT NULL,
    project_name TEXT NOT NULL,
    pipeline_name TEXT NOT NULL,
    ref_name TEXT NOT NULL,
    head_sha TEXT NOT NULL,
    snapshot TEXT NOT NULL
);
CREATE INDEX build_states ON builds(state, n);
CREATE INDEX build_projects ON builds(project_name, n);
CREATE INDEX build_commits ON builds(head_sha, n);
