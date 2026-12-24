-- The issue opened for each scheduled pipeline that Cuenv Build reported as failing. It stays
-- here once closed: reopened, it is the pipeline's issue again. `reported_ms` is when the issue
-- was opened or last got a comment about a failure.
CREATE TABLE schedule_issues (
  project TEXT NOT NULL,
  pipeline TEXT NOT NULL,
  number INTEGER NOT NULL REFERENCES issues(number),
  reported_ms INTEGER NOT NULL,
  PRIMARY KEY (project, pipeline)
);
-- The last report handled from each installation of Cuenv Build, so that one delivered twice
-- counts once.
CREATE TABLE schedule_reports (source TEXT PRIMARY KEY, seq INTEGER NOT NULL);
