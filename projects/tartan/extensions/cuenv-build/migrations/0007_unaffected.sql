-- What a run on the default branch read, as cuenv reported it from the machine, for the pipelines
-- that the setting `unaffected` names. Another run is compared with the commit it tested. `digest` is
-- the SHA-256 of `manifest`, and the last three columns are what the run was tested with.
CREATE TABLE manifests (
    run_id TEXT PRIMARY KEY,
    project TEXT NOT NULL,
    pipeline TEXT NOT NULL,
    head_sha TEXT NOT NULL,
    manifest TEXT NOT NULL,
    digest TEXT NOT NULL,
    at_ms INTEGER NOT NULL,
    cuenv_pin TEXT NOT NULL,
    runner_image TEXT NOT NULL,
    policy_revision TEXT NOT NULL
);

-- What the setting says about each pipeline, and since when.
CREATE TABLE modes (
    project TEXT NOT NULL,
    pipeline TEXT NOT NULL,
    mode TEXT NOT NULL,
    since_ms INTEGER NOT NULL,
    PRIMARY KEY (project, pipeline)
);

-- What this extension answered about each run before it joined the queue, and how the run's first
-- attempt went. `proposal` is null when it gave no answer in time.
CREATE TABLE proposals (
    run_id TEXT PRIMARY KEY,
    project TEXT NOT NULL,
    pipeline TEXT NOT NULL,
    ref_name TEXT NOT NULL,
    head_sha TEXT NOT NULL,
    base_sha TEXT,
    base_run_id TEXT,
    proposal TEXT,
    reason TEXT NOT NULL,
    detail TEXT NOT NULL,
    sampled INTEGER NOT NULL,
    took_ms INTEGER NOT NULL,
    at_ms INTEGER NOT NULL,
    state TEXT NOT NULL,
    started_ms INTEGER,
    ended_ms INTEGER
);
CREATE INDEX proposal_pipelines ON proposals(project, pipeline, at_ms);
