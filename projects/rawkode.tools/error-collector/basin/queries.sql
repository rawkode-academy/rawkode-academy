-- Top groups across the retained window
SELECT project, environment, fingerprint, COUNT(DISTINCT event_id) AS events
FROM errors.events_v1
GROUP BY project, environment, fingerprint
ORDER BY events DESC LIMIT 20;

-- First observed release per group within retained history
SELECT project, environment, release, fingerprint, received_at
FROM errors.events_v1
QUALIFY ROW_NUMBER() OVER (
  PARTITION BY project, environment, fingerprint
  ORDER BY received_at, event_id
) = 1
ORDER BY received_at DESC LIMIT 100;

-- Volume and duplicate deliveries
SELECT project, environment, COUNT(DISTINCT event_id) AS events,
       COUNT(*) - COUNT(DISTINCT event_id) AS duplicates
FROM errors.events_v1
GROUP BY project, environment;

-- Alert candidate per five-minute evaluation. Require two consecutive breaches.
SELECT project, environment, COUNT(DISTINCT event_id) AS events
FROM errors.events_v1
WHERE received_at >= CURRENT_TIMESTAMP - INTERVAL '5' MINUTE
GROUP BY project, environment
HAVING COUNT(DISTINCT event_id) >= 100;
