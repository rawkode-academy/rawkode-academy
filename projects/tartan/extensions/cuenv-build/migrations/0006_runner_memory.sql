-- Null means the runner did not report the counter.
ALTER TABLE attempt_streams ADD COLUMN minimum_available_kib INTEGER;
ALTER TABLE attempt_streams ADD COLUMN oom_kills INTEGER;
