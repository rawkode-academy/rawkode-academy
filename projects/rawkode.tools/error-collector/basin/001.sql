INSERT INTO errors_events_v1
SELECT
	json_get_str(value, 'event_id') AS event_id,
	json_get_str(value, 'project') AS project,
	json_get_str(value, 'environment') AS environment,
	json_get_str(value, 'release') AS release,
	json_get_str(value, 'platform') AS platform,
	json_get_str(value, 'level') AS level,
	to_timestamp_millis(json_get_str(value, 'occurred_at')) AS occurred_at,
	to_timestamp_millis(json_get_str(value, 'received_at')) AS received_at,
	json_get_str(value, 'fingerprint') AS fingerprint,
	json_get_str(value, 'exception_type') AS exception_type,
	json_get_str(value, 'frame') AS frame
FROM errors_ingress_v1
