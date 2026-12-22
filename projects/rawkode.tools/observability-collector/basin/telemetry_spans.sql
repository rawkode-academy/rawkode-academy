INSERT INTO telemetry_spans_sink
SELECT
	json_get_str(value, 'trace_id') AS trace_id,
	json_get_str(value, 'span_id') AS span_id,
	json_get_str(value, 'parent_span_id') AS parent_span_id,
	json_get_str(value, 'project') AS project,
	json_get_str(value, 'service') AS service,
	json_get_str(value, 'instance') AS instance,
	json_get_str(value, 'environment') AS environment,
	json_get_str(value, 'release') AS release,
	json_get_str(value, 'name') AS name,
	json_get_str(value, 'kind') AS kind,
	to_timestamp_millis(json_get_str(value, 'started_at')) AS started_at,
	to_timestamp_millis(json_get_str(value, 'received_at')) AS received_at,
	CAST(NULLIF(json_get_str(value, 'duration_ms'), '') AS DOUBLE) AS duration_ms,
	json_get_str(value, 'status') AS status,
	json_get_str(value, 'status_message') AS status_message,
	json_get_str(value, 'attributes') AS attributes,
	json_get_str(value, 'events') AS events
FROM telemetry_spans
