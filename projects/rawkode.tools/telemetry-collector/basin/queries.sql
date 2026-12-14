-- Top error groups in the last 7 days (replace staging with production)
SELECT project, fingerprint, exception_type, MIN(exception_value) AS example,
       COUNT(DISTINCT event_id) AS events, MAX(received_at) AS last_seen
FROM staging.errors
WHERE received_at >= CURRENT_TIMESTAMP - INTERVAL '7' DAY
GROUP BY project, fingerprint, exception_type
ORDER BY events DESC LIMIT 20;

-- First release each group was seen in (regressions)
SELECT project, fingerprint, release, received_at
FROM staging.errors
QUALIFY ROW_NUMBER() OVER (
  PARTITION BY project, fingerprint ORDER BY received_at, event_id
) = 1
ORDER BY received_at DESC LIMIT 100;

-- Error spike: the query the alerter runs every five minutes
SELECT project, COUNT(DISTINCT event_id) AS events
FROM staging.errors
WHERE received_at >= CURRENT_TIMESTAMP - INTERVAL '5' MINUTE
GROUP BY project
HAVING COUNT(DISTINCT event_id) >= 20;

-- Recent warnings and errors for one project
SELECT logged_at, level, message, trace_id
FROM staging.logs
WHERE project = 'star-catcher' AND level IN ('warn', 'error', 'fatal')
ORDER BY logged_at DESC LIMIT 50;
