-- What cuenv reported while an attempt ran (`ci.attempt.events`): the context it saw, the task
-- graph it planned, each task's progress, cache result and output. `last_seq` is the newest
-- batch applied, so a redelivered batch is not applied twice.
CREATE TABLE attempt_streams (
    attempt_id TEXT PRIMARY KEY,
    run_id TEXT NOT NULL,
    attempt_number INTEGER NOT NULL,
    last_seq INTEGER NOT NULL DEFAULT 0,
    provider TEXT,
    event_type TEXT,
    changed_files INTEGER,
    projects INTEGER,
    gaps INTEGER NOT NULL DEFAULT 0,
    finished INTEGER,
    success INTEGER
);
CREATE INDEX attempt_stream_runs ON attempt_streams(run_id, attempt_number);

CREATE TABLE attempt_skips (
    attempt_id TEXT NOT NULL,
    path TEXT NOT NULL,
    reason TEXT NOT NULL,
    PRIMARY KEY (attempt_id, path)
);

-- One row per task of the attempt's graph, in the order cuenv planned them.
CREATE TABLE attempt_tasks (
    attempt_id TEXT NOT NULL,
    name TEXT NOT NULL,
    ord INTEGER NOT NULL,
    depends_on TEXT NOT NULL DEFAULT '[]',
    selected INTEGER NOT NULL DEFAULT 0,
    state TEXT NOT NULL DEFAULT 'planned',
    command TEXT,
    cache TEXT,
    cache_detail TEXT,
    started_at TEXT,
    duration_ms INTEGER,
    exit_code INTEGER,
    error TEXT,
    lines INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (attempt_id, name)
);

-- Each task's output lines, oldest first; at most `MAX_TASK_LINES` kept per task.
CREATE TABLE attempt_output (
    n INTEGER PRIMARY KEY AUTOINCREMENT,
    attempt_id TEXT NOT NULL,
    task TEXT NOT NULL,
    stream TEXT NOT NULL,
    line TEXT NOT NULL
);
CREATE INDEX attempt_output_tasks ON attempt_output(attempt_id, task, n);
