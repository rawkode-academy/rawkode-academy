-- Reviews of pull requests. Those from before are of branches and have none.
ALTER TABLE review_entries ADD COLUMN pull INTEGER;
CREATE INDEX review_pulls ON review_entries(pull, seq);
