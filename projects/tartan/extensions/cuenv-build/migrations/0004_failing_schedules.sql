-- The pipelines whose last scheduled run failed or didn't start, kept only with the setting
-- `scheduleIssues`. `ref_name` is the default branch's, null when no run says so.
CREATE TABLE failing_schedules (
    project TEXT NOT NULL,
    pipeline TEXT NOT NULL,
    ref_name TEXT,
    PRIMARY KEY (project, pipeline)
);
