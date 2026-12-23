-- When each pipeline that has a schedule runs next. `crons` is the JSON list it was worked out
-- from; `next_ms` is null for one that never comes round or can't be read, which `problem` says.
CREATE TABLE schedules (
    project TEXT NOT NULL,
    pipeline TEXT NOT NULL,
    crons TEXT NOT NULL,
    next_ms INTEGER,
    problem TEXT,
    PRIMARY KEY (project, pipeline)
);
-- One row once the schedules were read from the forge.
CREATE TABLE schedules_read (id INTEGER PRIMARY KEY CHECK (id = 1), at_ms INTEGER NOT NULL);

-- The last start of each pipeline that a schedule or a person (`started_by`) asked for, and what
-- came of it.
CREATE TABLE starts (
    project TEXT NOT NULL,
    pipeline TEXT NOT NULL,
    job TEXT NOT NULL,
    started_by TEXT,
    at_ms INTEGER NOT NULL,
    run_id TEXT,
    problem TEXT,
    PRIMARY KEY (project, pipeline)
);
