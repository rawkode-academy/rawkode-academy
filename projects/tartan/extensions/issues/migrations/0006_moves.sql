-- Issues moved between Issues installations of a repository and its projects. `moved_from` is
-- where an imported issue came from (`<scope>#<number>`); moving it again finds this one
-- instead of adding another. `moved_to` is where a closed issue went, so marking it moved
-- twice changes nothing.
ALTER TABLE issues ADD COLUMN moved_from TEXT;
ALTER TABLE issues ADD COLUMN moved_to TEXT;
CREATE UNIQUE INDEX issues_moved_from ON issues(moved_from) WHERE moved_from IS NOT NULL;
