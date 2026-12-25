-- Rows written before this migration lack a known position. They may already
-- have lost their last lines or had their first lines evicted.
ALTER TABLE attempt_output ADD COLUMN position INTEGER;
