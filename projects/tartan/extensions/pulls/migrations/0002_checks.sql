-- The newest CI run of each pipeline for each branch.
CREATE TABLE checks (
    ref_name TEXT NOT NULL,
    project TEXT NOT NULL,
    pipeline TEXT NOT NULL,
    sha TEXT NOT NULL,
    run_id TEXT NOT NULL,
    state TEXT NOT NULL,
    -- The push that started the run, and the event that told of it.
    push INTEGER NOT NULL,
    seq INTEGER NOT NULL,
    PRIMARY KEY (ref_name, project, pipeline)
);
