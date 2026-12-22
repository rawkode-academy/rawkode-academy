INSERT INTO telemetry_metrics_sink
SELECT
	json_get_str(value, 'point_id') AS point_id,
	json_get_str(value, 'project') AS project,
	json_get_str(value, 'service') AS service,
	json_get_str(value, 'instance') AS instance,
	json_get_str(value, 'environment') AS environment,
	json_get_str(value, 'release') AS release,
	json_get_str(value, 'metric') AS metric,
	json_get_str(value, 'kind') AS kind,
	json_get_str(value, 'unit') AS unit,
	json_get_str(value, 'temporality') AS temporality,
	to_timestamp_millis(json_get_str(value, 'started_at')) AS started_at,
	to_timestamp_millis(json_get_str(value, 'observed_at')) AS observed_at,
	to_timestamp_millis(json_get_str(value, 'received_at')) AS received_at,
	CAST(NULLIF(json_get_str(value, 'value'), '') AS DOUBLE) AS value,
	CAST(NULLIF(json_get_str(value, 'count'), '') AS DOUBLE) AS count,
	CAST(NULLIF(json_get_str(value, 'total'), '') AS DOUBLE) AS total,
	CAST(NULLIF(json_get_str(value, 'min'), '') AS DOUBLE) AS min,
	CAST(NULLIF(json_get_str(value, 'max'), '') AS DOUBLE) AS max,
	json_get_str(value, 'bounds') AS bounds,
	json_get_str(value, 'buckets') AS buckets,
	json_get_str(value, 'attributes') AS attributes
FROM telemetry_metrics
