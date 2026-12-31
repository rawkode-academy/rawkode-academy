INSERT INTO telemetry_errors_sink
SELECT
	json_get_str(value, 'event_id') AS event_id,
	json_get_str(value, 'project') AS project,
	json_get_str(value, 'environment') AS environment,
	json_get_str(value, 'release') AS release,
	json_get_str(value, 'platform') AS platform,
	json_get_str(value, 'level') AS level,
	json_get_bool(value, 'handled') AS handled,
	to_timestamp_millis(json_get_str(value, 'occurred_at')) AS occurred_at,
	to_timestamp_millis(json_get_str(value, 'received_at')) AS received_at,
	json_get_str(value, 'exception_type') AS exception_type,
	json_get_str(value, 'exception_value') AS exception_value,
	json_get_str(value, 'fingerprint') AS fingerprint,
	json_get_str(value, 'trace_id') AS trace_id,
	json_get_str(value, 'span_id') AS span_id,
	json_get_str(value, 'service') AS service,
	CAST(NULLIF(json_get_str(value, 'http_status'), '') AS INT) AS http_status,
	json_get_str(value, 'method') AS method,
	json_get_str(value, 'url_path') AS url_path,
	json_get_str(value, 'frames') AS frames
FROM telemetry_errors
