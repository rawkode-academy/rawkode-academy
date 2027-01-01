#!/usr/bin/env bash
# Read-only Basin SQL verification for telemetry.* tables in rawkode-analytics.
# Runs via the manual-only Tartan `verify` pipeline with BASIN_SQL_TOKEN scoped
# strictly to that task. Passes the bearer header over stdin (-H @-) so the
# token never enters argv, temp files, or stdout.
set -euo pipefail

# Read-only JSON response parser and sanitizer (never receives BASIN_SQL_TOKEN).
parse_response() {
	local name="$1"
	local check_zero_hits="${2:-0}"
	local parser_code
	IFS= read -r -d '' parser_code <<'PY' || true
import json
import math
import re
import sys

name = sys.argv[1]
check_zero_hits = sys.argv[2] == "1"
raw = sys.stdin.read()

CTRL_RE = re.compile(r"[\x00-\x08\x0b\x0c\x0e-\x1f\x7f]")
UINT_RE = re.compile(r"[0-9]+")
EXPECTED_TABLES = {"errors", "logs", "spans"}


def sanitize(value):
    if isinstance(value, str):
        cleaned = CTRL_RE.sub("", value)
        if len(cleaned) > 2048:
            return cleaned[:2048] + "...[truncated]"
        return cleaned
    if isinstance(value, list):
        return [sanitize(v) for v in value]
    if isinstance(value, dict):
        return {sanitize(str(k)): sanitize(v) for k, v in value.items()}
    return value


def fail(http_status, errors, extra=None):
    out = {"query": name, "ok": False, "http_status": http_status, "errors": errors}
    if extra:
        out.update(extra)
    print(json.dumps(out, separators=(",", ":")))
    sys.exit(1)


def parse_non_negative_int(value):
    if isinstance(value, bool) or value is None:
        return None
    if isinstance(value, int):
        return value if value >= 0 else None
    if isinstance(value, float):
        if math.isfinite(value) and value.is_integer() and value >= 0:
            return int(value)
        return None
    if isinstance(value, str) and UINT_RE.fullmatch(value):
        return int(value)
    return None


if "\n" not in raw:
    fail(None, ["missing HTTP status marker"])

body, status_text = raw.rsplit("\n", 1)
try:
    http_status = int(status_text.strip())
except ValueError:
    fail(None, ["invalid HTTP status marker"])

try:
    payload = json.loads(body)
except ValueError:
    fail(http_status, ["non-JSON error response"])

if not isinstance(payload, dict):
    fail(http_status, ["unexpected JSON response shape"])

if http_status >= 400 or payload.get("success") is False:
    errors = []
    raw_errors = payload.get("errors")
    if isinstance(raw_errors, list):
        for entry in raw_errors:
            if isinstance(entry, dict) and isinstance(entry.get("message"), str) and entry["message"]:
                errors.append(sanitize(entry["message"])[:500])
            elif isinstance(entry, str) and entry:
                errors.append(sanitize(entry)[:500])
    top_error = payload.get("error")
    if isinstance(top_error, str) and top_error:
        errors.append(sanitize(top_error)[:500])
    elif isinstance(top_error, dict) and isinstance(top_error.get("message"), str) and top_error["message"]:
        errors.append(sanitize(top_error["message"])[:500])
    if not errors:
        errors = ["Basin SQL request failed"]
    fail(http_status, errors)

if "result" in payload:
    if not isinstance(payload["result"], dict):
        fail(http_status, ["missing or non-object result in Basin SQL response"])
    result = payload["result"]
else:
    result = payload

if "rows" not in result or not isinstance(result["rows"], list):
    fail(http_status, ["missing or non-list rows in Basin SQL response"])

raw_rows = result["rows"]

schema = result.get("schema")
columns = []
if isinstance(schema, list):
    for col in schema:
        if isinstance(col, dict) and isinstance(col.get("name"), str):
            columns.append(sanitize(col["name"]))
        elif isinstance(col, str):
            columns.append(sanitize(col))

rows = []
for row in raw_rows:
    if isinstance(row, list):
        obj = {}
        for i, val in enumerate(row):
            key = columns[i] if i < len(columns) else f"col{i}"
            obj[key] = sanitize(val)
        rows.append(obj)
    elif isinstance(row, dict):
        rows.append(sanitize(row))
    else:
        rows.append({"value": sanitize(row)})

if not columns and rows:
    columns = list(rows[0].keys())

summary = {
    "query": name,
    "ok": True,
    "row_count": len(rows),
    "columns": columns,
    "rows": rows,
}

exit_code = 0
if check_zero_hits:
    validation_errors = []
    seen_tables = set()
    total_hits = 0
    for idx, row in enumerate(rows):
        if not isinstance(row, dict):
            validation_errors.append(f"row {idx} is not an object")
            continue
        tbl = row.get("tbl")
        if not isinstance(tbl, str) or tbl not in EXPECTED_TABLES:
            validation_errors.append(f"row {idx} has unexpected tbl: {tbl!r}")
        elif tbl in seen_tables:
            validation_errors.append(f"duplicate tbl row: {tbl}")
        else:
            seen_tables.add(tbl)
        if "hits" not in row:
            validation_errors.append(f"row {idx} ({tbl!r}) missing hits column")
            continue
        parsed_hits = parse_non_negative_int(row["hits"])
        if parsed_hits is None:
            validation_errors.append(f"row {idx} ({tbl!r}) has invalid hits value: {row['hits']!r}")
            continue
        total_hits += parsed_hits

    missing_tables = sorted(EXPECTED_TABLES - seen_tables)
    if missing_tables:
        validation_errors.append(f"missing expected tbl rows: {', '.join(missing_tables)}")

    if validation_errors:
        fail(http_status, validation_errors, {"row_count": len(rows), "rows": rows})

    summary["pii_hits"] = total_hits
    summary["pii_clean"] = total_hits == 0
    if total_hits > 0:
        exit_code = 1

print(json.dumps(summary, separators=(",", ":")))
sys.exit(exit_code)
PY
	env -u BASIN_SQL_TOKEN python3 -c "$parser_code" "$name" "$check_zero_hits"
}

LAST_QUERY_OUTPUT=""

is_schema_error_result() {
	local json_line="${1:-}"
	printf '%s' "$json_line" | env -u BASIN_SQL_TOKEN python3 -c '
import json, re, sys

SCHEMA_RE = re.compile(
    r"no field named|schema error|unknown (?:column|field)|(?:column|field)[^.\n]*(?:not found|does not exist)|invalid (?:column|field)",
    re.IGNORECASE,
)

raw = sys.stdin.read()
try:
    data = json.loads(raw)
except ValueError:
    sys.exit(1)

if not isinstance(data, dict):
    sys.exit(1)
if data.get("ok") is not False:
    sys.exit(1)
if data.get("http_status") != 400:
    sys.exit(1)
errors = data.get("errors")
if not isinstance(errors, list):
    sys.exit(1)
if any(isinstance(entry, str) and SCHEMA_RE.search(entry) for entry in errors):
    sys.exit(0)
sys.exit(1)
'
}

run_query() {
	local endpoint="$1"
	local token="$2"
	local name="$3"
	local sql="$4"
	local check_zero_hits="${5:-0}"
	LAST_QUERY_OUTPUT=""
	local payload
	payload="$(env -u BASIN_SQL_TOKEN python3 -c 'import json, sys; print(json.dumps({"query": sys.argv[1]}))' "$sql")" || return 1

	local response
	local curl_rc=0
	if response="$(printf 'Authorization: Bearer %s\n' "$token" | curl -sS --max-time 60 --proto '=https' --tlsv1.2 -H @- -H 'Content-Type: application/json' --data-raw "$payload" -w $'\n%{http_code}' "$endpoint")"; then
		curl_rc=0
	else
		curl_rc=$?
	fi

	if [[ "$curl_rc" -ne 0 ]]; then
		LAST_QUERY_OUTPUT="$(env -u BASIN_SQL_TOKEN python3 -c 'import json, sys; print(json.dumps({"query": sys.argv[1], "ok": False, "curl_exit": int(sys.argv[2])}))' "$name" "$curl_rc")" || return 1
		printf '%s\n' "$LAST_QUERY_OUTPUT"
		return 1
	fi

	local parse_rc=0
	if LAST_QUERY_OUTPUT="$(printf '%s' "$response" | parse_response "$name" "$check_zero_hits")"; then
		parse_rc=0
	else
		parse_rc=$?
	fi
	printf '%s\n' "$LAST_QUERY_OUTPUT"
	return "$parse_rc"
}

main() {
	local account_id="${CLOUDFLARE_ACCOUNT_ID:-}"
	if [[ ! "$account_id" =~ ^[a-f0-9]{32}$ ]]; then
		echo '{"query":"config","ok":false,"error":"invalid CLOUDFLARE_ACCOUNT_ID"}' >&2
		exit 1
	fi

	local token="${BASIN_SQL_TOKEN:-}"
	if [[ -z "$token" ]]; then
		echo '{"query":"config","ok":false,"error":"missing BASIN_SQL_TOKEN"}' >&2
		exit 1
	fi
	case "$token" in
		*[[:cntrl:]]*)
			echo '{"query":"config","ok":false,"error":"invalid control character in BASIN_SQL_TOKEN"}' >&2
			exit 1
			;;
	esac

	local endpoint="https://api.sql.cloudflarestorage.com/api/v1/accounts/${account_id}/basin-sql/query/rawkode-analytics"
	local failures=0

	# 1) 19-column telemetry.errors verification (star-catcher staging probe)
	local q1="SELECT event_id, project, environment, release, platform, level, handled,
       occurred_at, received_at, exception_type, exception_value, fingerprint,
       trace_id, span_id, service, http_status, method, url_path, frames
FROM telemetry.errors
WHERE project = 'star-catcher' AND environment = 'staging'
ORDER BY received_at DESC
LIMIT 20"

	# Read-only base-column diagnostic fallback run only when q1 fails with an HTTP 400 schema error.
	local q1_fallback="SELECT project, environment, COUNT(*) AS n, MAX(received_at) AS last_seen
FROM telemetry.errors
GROUP BY project, environment
ORDER BY project, environment
LIMIT 20"

	# 2) Correlated telemetry.spans join on (project, trace_id) + real CF OTLP attributes
	local q2="SELECT s.trace_id, s.span_id, s.parent_span_id, s.project, s.service, s.environment,
       s.release, s.name, s.kind, s.started_at, s.duration_ms, s.status,
       s.attributes, s.events
FROM telemetry.spans s
INNER JOIN (
  SELECT DISTINCT project, trace_id
  FROM telemetry.errors
  WHERE project = 'star-catcher' AND environment = 'staging' AND trace_id <> ''
) e ON s.project = e.project AND s.trace_id = e.trace_id
ORDER BY s.started_at
LIMIT 100"

	# 3) telemetry.logs check for star-catcher staging probe
	local q3="SELECT log_id, project, environment, release, level, logged_at, received_at,
       message, trace_id, attributes
FROM telemetry.logs
WHERE project = 'star-catcher' AND environment = 'staging'
ORDER BY received_at DESC
LIMIT 20"

	# 4) Zero-PII marker scan across all 7 text columns in telemetry.errors, telemetry.logs, and telemetry.spans
	local q4="SELECT 'errors' AS tbl, COUNT(*) AS hits
FROM telemetry.errors
WHERE project IN ('star-catcher', 'tartan', 'chinstrap')
  AND (
    exception_value LIKE '%jane.doe@example.com%'
    OR exception_value LIKE '%203.0.113.77%'
    OR exception_value LIKE '%hunter2hunter2%'
    OR exception_value LIKE '%s3cr3t-session-cookie%'
    OR exception_value LIKE '%s3cr3tval%'
    OR frames LIKE '%jane.doe@example.com%'
    OR frames LIKE '%203.0.113.77%'
    OR frames LIKE '%hunter2hunter2%'
    OR frames LIKE '%s3cr3t-session-cookie%'
    OR frames LIKE '%s3cr3tval%'
  )
UNION ALL
SELECT 'logs' AS tbl, COUNT(*) AS hits
FROM telemetry.logs
WHERE project IN ('star-catcher', 'tartan', 'chinstrap')
  AND (
    message LIKE '%jane.doe@example.com%'
    OR message LIKE '%203.0.113.77%'
    OR message LIKE '%hunter2hunter2%'
    OR message LIKE '%s3cr3t-session-cookie%'
    OR message LIKE '%s3cr3tval%'
    OR attributes LIKE '%jane.doe@example.com%'
    OR attributes LIKE '%203.0.113.77%'
    OR attributes LIKE '%hunter2hunter2%'
    OR attributes LIKE '%s3cr3t-session-cookie%'
    OR attributes LIKE '%s3cr3tval%'
  )
UNION ALL
SELECT 'spans' AS tbl, COUNT(*) AS hits
FROM telemetry.spans
WHERE project IN ('star-catcher', 'tartan', 'chinstrap')
  AND (
    status_message LIKE '%jane.doe@example.com%'
    OR status_message LIKE '%203.0.113.77%'
    OR status_message LIKE '%hunter2hunter2%'
    OR status_message LIKE '%s3cr3t-session-cookie%'
    OR status_message LIKE '%s3cr3tval%'
    OR attributes LIKE '%jane.doe@example.com%'
    OR attributes LIKE '%203.0.113.77%'
    OR attributes LIKE '%hunter2hunter2%'
    OR attributes LIKE '%s3cr3t-session-cookie%'
    OR attributes LIKE '%s3cr3tval%'
    OR events LIKE '%jane.doe@example.com%'
    OR events LIKE '%203.0.113.77%'
    OR events LIKE '%hunter2hunter2%'
    OR events LIKE '%s3cr3t-session-cookie%'
    OR events LIKE '%s3cr3tval%'
  )"

	# 5) Issue #1 three-sender-class coverage summary
	local q5="SELECT 'errors' AS tbl, project, COUNT(DISTINCT event_id) AS n, MAX(received_at) AS last_seen
FROM telemetry.errors
GROUP BY project
UNION ALL
SELECT 'logs' AS tbl, project, COUNT(*) AS n, MAX(received_at) AS last_seen
FROM telemetry.logs
GROUP BY project
UNION ALL
SELECT 'spans' AS tbl, project, COUNT(*) AS n, MAX(received_at) AS last_seen
FROM telemetry.spans
GROUP BY project
ORDER BY tbl, project"

	if ! run_query "$endpoint" "$token" "errors_staging_19col" "$q1"; then
		failures=$((failures + 1))
		if is_schema_error_result "$LAST_QUERY_OUTPUT"; then
			run_query "$endpoint" "$token" "errors_schema_fallback" "$q1_fallback" || true
		fi
	fi
	run_query "$endpoint" "$token" "spans_correlated_join" "$q2" || failures=$((failures + 1))
	run_query "$endpoint" "$token" "logs_staging" "$q3" || failures=$((failures + 1))
	run_query "$endpoint" "$token" "zero_pii_marker_scan" "$q4" 1 || failures=$((failures + 1))
	run_query "$endpoint" "$token" "sender_class_coverage" "$q5" || failures=$((failures + 1))

	if [[ "$failures" -ne 0 ]]; then
		exit 1
	fi
}

if [[ "${BASH_SOURCE[0]}" == "$0" ]]; then
	main "$@"
fi
