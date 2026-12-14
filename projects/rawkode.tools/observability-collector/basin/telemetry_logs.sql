INSERT INTO telemetry_logs_sink
SELECT
	json_get_str(value, 'log_id') AS log_id,
	json_get_str(value, 'project') AS project,
	json_get_str(value, 'environment') AS environment,
	json_get_str(value, 'release') AS release,
	json_get_str(value, 'level') AS level,
	to_timestamp_millis(json_get_str(value, 'logged_at')) AS logged_at,
	to_timestamp_millis(json_get_str(value, 'received_at')) AS received_at,
	json_get_str(value, 'message') AS message,
	json_get_str(value, 'trace_id') AS trace_id,
	json_get_str(value, 'attributes') AS attributes
FROM telemetry_logs
