-- The installation's database already scopes these identities to a repository and project.
CREATE TABLE commit_closures (
  sha TEXT NOT NULL,
  number INTEGER NOT NULL,
  landed_by TEXT NOT NULL,
  PRIMARY KEY (sha, number)
);

CREATE TABLE closing_failures (
  push INTEGER NOT NULL,
  detail TEXT NOT NULL,
  PRIMARY KEY (push, detail)
);
