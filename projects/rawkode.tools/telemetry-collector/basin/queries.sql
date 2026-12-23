-- Top error groups in the last 7 days
SELECT project, fingerprint, exception_type, MIN(exception_value) AS example,
       COUNT(DISTINCT event_id) AS events, MAX(received_at) AS last_seen
FROM telemetry.errors
WHERE received_at >= CURRENT_TIMESTAMP - INTERVAL '7' DAY
GROUP BY project, fingerprint, exception_type
ORDER BY events DESC LIMIT 20;

-- First release each group was seen in (regressions)
SELECT project, fingerprint, release, received_at
FROM telemetry.errors
QUALIFY ROW_NUMBER() OVER (
  PARTITION BY project, fingerprint ORDER BY received_at, event_id
) = 1
ORDER BY received_at DESC LIMIT 100;

-- Error spike: the query the alerter runs every five minutes
SELECT project, COUNT(DISTINCT event_id) AS events
FROM telemetry.errors
WHERE received_at >= CURRENT_TIMESTAMP - INTERVAL '5' MINUTE
GROUP BY project
HAVING COUNT(DISTINCT event_id) >= 20;

-- Recent warnings and errors for one project
SELECT logged_at, level, message, trace_id
FROM telemetry.logs
WHERE project = 'star-catcher' AND level IN ('warn', 'error', 'fatal')
ORDER BY logged_at DESC LIMIT 50;

-- Tartan's slowest requests in the last day, by route (without that LIKE, actor
-- actions such as org/createChild are listed too)
SELECT name, COUNT(*) AS requests,
       SUM(CASE WHEN status = 'error' THEN 1 ELSE 0 END) AS errors,
       ROUND(approx_percentile_cont(duration_ms, 0.5), 1) AS p50_ms,
       ROUND(approx_percentile_cont(duration_ms, 0.95), 1) AS p95_ms,
       ROUND(SUM(duration_ms) / 1000, 1) AS total_s
FROM telemetry.spans
WHERE project = 'tartan' AND environment <> 'rehearsal' AND kind = 'server' AND name LIKE '% /%'
  AND started_at >= CURRENT_TIMESTAMP - INTERVAL '1' DAY
GROUP BY name
ORDER BY total_s DESC LIMIT 20;

-- Who sends Tartan's requests, by user agent (a crawler that ignores robots.txt
-- goes in refused_crawlers in projects/tartan/gitops/forge.cue)
SELECT json_get_str(attributes, 'user_agent.original') AS user_agent,
       COUNT(*) AS requests, ROUND(SUM(duration_ms) / 1000, 1) AS total_s
FROM telemetry.spans
WHERE project = 'tartan' AND environment <> 'rehearsal' AND kind = 'server' AND name LIKE 'GET %'
  AND started_at >= CURRENT_TIMESTAMP - INTERVAL '1' DAY
GROUP BY 1
ORDER BY requests DESC LIMIT 20;

-- Where registering an extension spends its time, by step, in the last week
SELECT json_get_str(attributes, 'operation') AS operation,
       json_get_str(attributes, 'step') AS step,
       SUM(count) AS times, ROUND(SUM(total), 2) AS total_s,
       ROUND(SUM(total) / SUM(count), 3) AS mean_s, ROUND(MAX(max), 3) AS slowest_s
FROM telemetry.metrics
WHERE project = 'tartan' AND environment <> 'rehearsal' AND metric = 'tartan.operation.step.duration'
  AND json_get_str(attributes, 'operation') IN ('module.register', 'extension.publish')
  AND observed_at >= CURRENT_TIMESTAMP - INTERVAL '7' DAY
GROUP BY 1, 2
ORDER BY total_s DESC LIMIT 20;

-- The engine's share of each actor call: the caller's time less the actor's own
SELECT json_get_str(attributes, 'actor') AS actor,
       json_get_str(attributes, 'action') AS action,
       SUM(CASE WHEN metric = 'tartan.actor.call.duration' THEN count ELSE 0 END) AS calls,
       ROUND(SUM(CASE WHEN metric = 'tartan.actor.call.duration' THEN total ELSE 0 END), 2) AS caller_s,
       ROUND(SUM(CASE WHEN metric = 'tartan.actor.rpc.duration' THEN total ELSE 0 END), 2) AS actor_s,
       ROUND(SUM(CASE WHEN metric = 'tartan.actor.call.duration' THEN total ELSE -total END), 2) AS engine_s
FROM telemetry.metrics
WHERE project = 'tartan' AND environment <> 'rehearsal'
  AND metric IN ('tartan.actor.call.duration', 'tartan.actor.rpc.duration')
  AND observed_at >= CURRENT_TIMESTAMP - INTERVAL '1' DAY
GROUP BY 1, 2
ORDER BY engine_s DESC LIMIT 20;

-- One slow request, span by span (take a trace_id from telemetry.spans)
SELECT started_at, duration_ms, name, status, span_id, parent_span_id, attributes
FROM telemetry.spans
WHERE trace_id = '00000000000000000000000000000000'
ORDER BY started_at LIMIT 500;

-- Rows a day in each OpenTelemetry table, to keep an eye on the volume
SELECT 'metrics' AS tbl, CAST(received_at AS DATE) AS day, COUNT(*) AS n
FROM telemetry.metrics GROUP BY 1, 2
UNION ALL
SELECT 'spans' AS tbl, CAST(received_at AS DATE) AS day, COUNT(*) AS n
FROM telemetry.spans GROUP BY 1, 2
ORDER BY day DESC, tbl LIMIT 60;
