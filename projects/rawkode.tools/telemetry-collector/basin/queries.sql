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
WHERE project = 'tartan' AND trace_id = '00000000000000000000000000000000'
ORDER BY started_at LIMIT 500;

-- Rows a day in each OpenTelemetry table, to keep an eye on the volume
SELECT 'metrics' AS tbl, CAST(received_at AS DATE) AS day, COUNT(*) AS n
FROM telemetry.metrics GROUP BY 1, 2
UNION ALL
SELECT 'spans' AS tbl, CAST(received_at AS DATE) AS day, COUNT(*) AS n
FROM telemetry.spans GROUP BY 1, 2
ORDER BY day DESC, tbl LIMIT 60;

-- The rest read the daily summaries, which are kept for five years. Each is by week: for another
-- period, put 'day', 'month' or 'quarter' in every DATE_TRUNC. `partial_days` counts the days on which
-- a source sent nothing for an hour or more, and `days` how many days the period has data for.

-- Tartan's build rates. They count attempts. Cancelled ones and those with nothing to run are left out
SELECT period, days, partial_days, COALESCE(attempts, 0) AS attempts,
       COALESCE(CAST(ROUND(100 * failed / NULLIF(passed + failed, 0), 1) AS VARCHAR), 'no data') AS build_failure_pct,
       COALESCE(CAST(ROUND(100 * platform / NULLIF(passed + failed + platform, 0), 1) AS VARCHAR), 'no data') AS platform_failure_pct,
       COALESCE(CAST(ROUND(100 * passed / NULLIF(passed + failed + platform, 0), 1) AS VARCHAR), 'no data') AS success_pct
FROM (
  SELECT DATE_TRUNC('week', day) AS period, COUNT(*) AS days,
         SUM(CASE WHEN hours < 24 THEN 1 ELSE 0 END) AS partial_days
  FROM telemetry.metrics_days
  WHERE service = 'tartan-gateway' AND environment = 'production'
  GROUP BY 1
) AS days LEFT JOIN (
  SELECT DATE_TRUNC('week', day) AS period,
         SUM(CASE WHEN json_get_str(dimensions, 'outcome') = 'passed' THEN total ELSE 0 END) AS passed,
         SUM(CASE WHEN json_get_str(dimensions, 'outcome') IN ('failed', 'timed_out') THEN total ELSE 0 END) AS failed,
         SUM(CASE WHEN json_get_str(dimensions, 'outcome') IN ('infra_error', 'report_invalid') THEN total ELSE 0 END) AS platform,
         SUM(total) AS attempts
  FROM telemetry.metrics_daily
  WHERE metric = 'tartan.ci.attempt.outcomes' AND environment = 'production'
  GROUP BY 1
) AS outcomes USING (period)
ORDER BY period DESC LIMIT 60;

-- Latency percentiles in seconds, estimated from the added-up buckets. Other metrics of kind 'buckets'
-- work too, such as tartan.ci.queue.duration. One in the last bucket shows that bucket's lower bound
WITH buckets AS (
  SELECT DATE_TRUNC('week', day) AS period, bounds, i,
         COALESCE(json_get_float(bounds, i - 1), 0) AS low, json_get_float(bounds, i) AS high,
         SUM(json_get_int(buckets, i)) AS n
  FROM telemetry.metrics_daily CROSS JOIN (SELECT UNNEST(range(0, 64)) AS i) AS positions
  WHERE metric = 'http.server.request.duration' AND service = 'tartan-gateway' AND environment = 'production'
    AND i < json_length(buckets)
  GROUP BY 1, 2, 3, 4, 5
), added AS (
  SELECT *, SUM(n) OVER (PARTITION BY period, bounds ORDER BY i) AS up_to,
         SUM(n) OVER (PARTITION BY period, bounds) AS total
  FROM buckets
), estimates AS (
  SELECT period, bounds, total, q, COALESCE(low + (high - low) * (q * total - (up_to - n)) / n, low) AS estimate
  FROM added CROSS JOIN (SELECT UNNEST(make_array(0.5, 0.95, 0.99)) AS q) AS wanted
  WHERE up_to - n < q * total AND up_to >= q * total
), days AS (
  SELECT DATE_TRUNC('week', day) AS period, COUNT(*) AS days,
         SUM(CASE WHEN hours < 24 THEN 1 ELSE 0 END) AS partial_days
  FROM telemetry.metrics_days
  WHERE service = 'tartan-gateway' AND environment = 'production'
  GROUP BY 1
)
SELECT period, MAX(days) AS days, MAX(partial_days) AS partial_days, total AS observations,
       ROUND(MAX(CASE WHEN q = 0.5 THEN estimate END), 4) AS p50,
       ROUND(MAX(CASE WHEN q = 0.95 THEN estimate END), 4) AS p95,
       ROUND(MAX(CASE WHEN q = 0.99 THEN estimate END), 4) AS p99
FROM estimates JOIN days USING (period)
GROUP BY period, bounds, total
ORDER BY period DESC LIMIT 60;

-- Capacity of Rawkode Cloud's servers. The mean of the cores is over the hours that have data
WITH servers AS (
  SELECT DATE_TRUNC('week', day) AS period, instance,
         SUM(CASE WHEN metric = 'k8s.node.cpu.time' THEN total END) AS cpu_s,
         MAX(CASE WHEN metric = 'k8s.node.cpu.time' THEN busiest_hour END) AS cpu_busiest_s,
         SUM(CASE WHEN metric = 'k8s.node.memory.working_set' THEN readings_total END)
           / SUM(CASE WHEN metric = 'k8s.node.memory.working_set' THEN readings END) AS memory_mean,
         MAX(CASE WHEN metric = 'k8s.node.memory.working_set' THEN highest END) AS memory_highest,
         MIN(CASE WHEN metric = 'k8s.node.memory.available' THEN lowest END) AS memory_left,
         MAX(CASE WHEN metric = 'k8s.node.filesystem.usage' THEN highest END) AS disk_highest,
         MAX(CASE WHEN metric = 'k8s.node.filesystem.capacity' THEN highest END) AS disk_size,
         SUM(CASE WHEN metric = 'k8s.node.network.io' THEN total END) AS network
  FROM telemetry.metrics_daily
  WHERE service = 'rawkode-cloud-node' AND environment = 'production'
  GROUP BY 1, 2
), days AS (
  SELECT DATE_TRUNC('week', day) AS period, COUNT(*) AS days, SUM(hours) AS hours,
         SUM(CASE WHEN hours < 24 THEN 1 ELSE 0 END) AS partial_days
  FROM telemetry.metrics_days
  WHERE service = 'rawkode-cloud-node' AND environment = 'production'
  GROUP BY 1
)
SELECT period, instance, days, partial_days,
       ROUND(cpu_s / (hours * 3600), 2) AS cores_mean, ROUND(cpu_busiest_s / 3600, 2) AS cores_busiest_hour,
       ROUND(memory_mean / 1e9, 1) AS memory_mean_gb, ROUND(memory_highest / 1e9, 1) AS memory_highest_gb,
       ROUND(memory_left / 1e9, 1) AS memory_least_left_gb,
       ROUND(100 * disk_highest / disk_size, 1) AS disk_highest_pct, ROUND(network / 1e9, 1) AS network_gb
FROM servers JOIN days USING (period)
ORDER BY period DESC, instance LIMIT 100;
