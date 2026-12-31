"""Disposable SQLite catalog and local files. No Cloudflare credentials.

Proves what the retention task controls: the 180 and 7 day cutoffs, that a row
exactly at the cutoff survives, that a table with nothing expired is left
alone, and that appends and reads continue afterwards. Snapshot expiry and
file cleanup are Cloudflare's and are checked on telemetry, not here. The other
tests prove that no listed metric is deleted before its summary was checked.
"""
import re
from dataclasses import replace
from datetime import date, datetime, timedelta, timezone
from pathlib import Path
from tempfile import TemporaryDirectory

import pyarrow as pa
from pyiceberg.catalog.sql import SqlCatalog

import listed
import retention
import summarise
from summarise import LOCKED, VERIFIED
from test_summarise import OUTCOMES, World, at, level, ok, point, total

SCHEMA = pa.schema([
    ("event_id", pa.string()),
    ("received_at", pa.timestamp("us", tz="UTC")),
])

ERRORS_SCHEMA = pa.schema([
    ("event_id", pa.string()),
    ("project", pa.string()),
    ("environment", pa.string()),
    ("release", pa.string()),
    ("platform", pa.string()),
    ("level", pa.string()),
    ("handled", pa.bool_()),
    ("occurred_at", pa.timestamp("us", tz="UTC")),
    ("received_at", pa.timestamp("us", tz="UTC")),
    ("exception_type", pa.string()),
    ("exception_value", pa.string()),
    ("fingerprint", pa.string()),
    ("trace_id", pa.string()),
    ("span_id", pa.string()),
    ("service", pa.string()),
    ("http_status", pa.int32()),
    ("method", pa.string()),
    ("url_path", pa.string()),
    ("frames", pa.string()),
])

LOGS_COLUMNS = (
    "log_id", "project", "environment", "release", "level",
    "logged_at", "received_at", "message", "trace_id", "attributes",
)
METRICS_COLUMNS = (
    "point_id", "project", "service", "instance", "environment", "release",
    "metric", "kind", "unit", "temporality", "started_at", "observed_at",
    "received_at", "value", "count", "total", "min", "max", "bounds",
    "buckets", "attributes",
)
SPANS_COLUMNS = (
    "trace_id", "span_id", "parent_span_id", "project", "service", "instance",
    "environment", "release", "name", "kind", "started_at", "received_at",
    "duration_ms", "status", "status_message", "attributes", "events",
)


def error_row(event_id, received_at, *, platform="javascript", service="", http_status=None, span_id=""):
    return {
        "event_id": event_id,
        "project": "tartan" if http_status is not None else "star-catcher",
        "environment": "production",
        "release": "1.0.0+abc123",
        "platform": platform,
        "level": "error",
        "handled": http_status is not None,
        "occurred_at": received_at,
        "received_at": received_at,
        "exception_type": "BadGateway" if http_status == 502 else "TypeError",
        "exception_value": "synthetic error",
        "fingerprint": "a" * 32,
        "trace_id": "b" * 32,
        "span_id": span_id,
        "service": service,
        "http_status": http_status,
        "method": "GET",
        "url_path": "/api/:id",
        "frames": "[]",
    }


def table_ids(catalog, name):
    table = catalog.load_table(name)
    return sorted(table.scan().to_arrow()["event_id"].to_pylist())


def append(catalog, name, rows):
    if name == "telemetry.errors":
        records = [
            error_row(r[0], r[1], **(r[2] if len(r) > 2 else {}))
            for r in rows
        ]
        catalog.load_table(name).append(pa.Table.from_pylist(records, schema=ERRORS_SCHEMA))
        return
    catalog.load_table(name).append(pa.table({
        "event_id": [r[0] for r in rows],
        "received_at": [r[1] for r in rows],
    }, schema=SCHEMA))


def verify(root: Path):
    assert len(ERRORS_SCHEMA.names) == 19
    catalog = SqlCatalog("test", uri="sqlite:///:memory:", warehouse=root.as_uri())
    catalog.create_namespace("telemetry")
    for name in retention.DAYS:
        schema = ERRORS_SCHEMA if name == "errors" else SCHEMA
        catalog.create_table(f"telemetry.{name}", schema=schema)
    now = datetime(2026, 12, 14, 12, 0, tzinfo=timezone.utc)
    second = timedelta(seconds=1)

    # Mixed ages in one file, so the delete has to rewrite it.
    for name, days in retention.DAYS.items():
        cutoff = now - timedelta(days=days)
        if name == "errors":
            append(catalog, "telemetry.errors", [
                ("old", cutoff - second, {"platform": "rust", "service": "tartan-gateway", "http_status": 500, "span_id": "1" * 16}),
                ("edge", cutoff, {"platform": "rust", "service": "tartan-gateway", "http_status": 502, "span_id": "2" * 16}),
                ("new", now - second, {"platform": "javascript", "service": "", "http_status": None, "span_id": ""}),
            ])
        else:
            append(catalog, f"telemetry.{name}", [
                ("old", cutoff - second),
                ("edge", cutoff),
                ("new", now - second),
            ])

    for name, days in retention.DAYS.items():
        assert retention.purge(catalog, "telemetry", name, days, now) == now - timedelta(days=days)
        assert table_ids(catalog, f"telemetry.{name}") == ["edge", "new"]

    errors_arrow = catalog.load_table("telemetry.errors").scan().to_arrow()
    assert errors_arrow.schema.names == ERRORS_SCHEMA.names
    by_id = {row["event_id"]: row for row in errors_arrow.to_pylist()}
    assert by_id["edge"]["http_status"] == 502 and by_id["edge"]["service"] == "tartan-gateway" and by_id["edge"]["span_id"] == "2" * 16
    assert by_id["new"]["http_status"] is None and by_id["new"]["service"] == "" and by_id["new"]["platform"] == "javascript"

    # Nothing left to delete: a second run changes nothing.
    snapshots = len(catalog.load_table("telemetry.logs").snapshots())
    retention.purge(catalog, "telemetry", "logs", 7, now)
    assert table_ids(catalog, "telemetry.logs") == ["edge", "new"]
    assert len(catalog.load_table("telemetry.logs").snapshots()) in (snapshots, snapshots + 1)

    # Writes and reads keep working.
    append(catalog, "telemetry.logs", [("later", now)])
    assert table_ids(catalog, "telemetry.logs") == ["edge", "later", "new"]

    # The 180 day table is not touched by the 7 day cutoff.
    append(catalog, "telemetry.errors", [("eight-days", now - timedelta(days=8), {"http_status": 502, "service": "tartan-gateway", "platform": "rust"})])
    retention.purge(catalog, "telemetry", "logs", 7, now)
    assert "eight-days" in table_ids(catalog, "telemetry.errors")

    assert retention.NAMESPACE == "telemetry" and retention.BUCKET == "rawkode-analytics"
    assert retention.DAYS == {"errors": 180, "logs": 7, "metrics": 90, "spans": 14}
    print("PASS: the cutoff of every table, 19-column errors schema, boundary row kept, idempotent, writes continue")


SQL_KEYWORDS = {
    "ALL", "AND", "AS", "ASC", "BY", "CASE", "CAST", "CROSS", "CURRENT_TIMESTAMP",
    "DATE", "DAY", "DESC", "DISTINCT", "ELSE", "END", "FROM", "GROUP", "HAVING",
    "IN", "INT", "INTERVAL", "IS", "JOIN", "LEFT", "LIKE", "LIMIT", "MINUTE", "NOT", "NULL",
    "ON", "OR", "ORDER", "OVER", "PARTITION", "QUALIFY", "SELECT", "THEN", "UNION",
    "USING", "VARCHAR", "WHEN", "WHERE", "WITH",
}


def _strip_sql(text: str) -> str:
    without_comments = re.sub(r"--[^\n]*", "", text)
    return re.sub(r"'(?:''|[^'])*'", "''", without_comments)


def _find_matching_paren(sql: str, open_idx: int) -> int:
    depth = 0
    for idx in range(open_idx, len(sql)):
        if sql[idx] == "(":
            depth += 1
        elif sql[idx] == ")":
            depth -= 1
            if depth == 0:
                return idx
    raise AssertionError("Unmatched parenthesis in SQL")


def _mask_nested_parens(block: str) -> tuple[str, set[str]]:
    """Replaces nested parenthesized subqueries (SELECT ...) with spaces and extracts their AS aliases."""
    out = list(block)
    nested_aliases: set[str] = set()
    idx = 0
    while idx < len(block):
        if block[idx] == "(":
            end = _find_matching_paren(block, idx)
            inner = block[idx + 1:end]
            if re.match(r"^\s*SELECT\b", inner, re.I):
                for match in re.finditer(r"\bAS\s+([A-Za-z_][A-Za-z0-9_]*)", inner, re.I):
                    nested_aliases.add(match.group(1).lower())
                for pos in range(idx + 1, end):
                    out[pos] = " "
                idx = end + 1
                continue
        idx += 1
    return "".join(out), nested_aliases


def validate_queries_sql(sql_text: str, table_columns: dict[str, set[str]]) -> None:
    cleaned = _strip_sql(sql_text)
    for raw_stmt in cleaned.split(";"):
        stmt = raw_stmt.strip()
        if not stmt:
            continue
        # Validate every SELECT block whose own FROM references telemetry.<table>.
        for select_match in re.finditer(r"\bSELECT\b", stmt, re.I):
            start = select_match.start()
            depth = 0
            end = len(stmt)
            for pos in range(start, len(stmt)):
                ch = stmt[pos]
                if ch == "(":
                    depth += 1
                elif ch == ")":
                    if depth == 0:
                        end = pos
                        break
                    depth -= 1
                elif depth == 0 and pos > start and re.match(r"\bUNION\b", stmt[pos:], re.I):
                    end = pos
                    break
            raw_block = stmt[start:end]
            block, nested_aliases = _mask_nested_parens(raw_block)
            from_match = re.search(r"\bFROM\s+telemetry\.([A-Za-z_][A-Za-z0-9_]*)", block, re.I)
            if not from_match:
                continue
            table = from_match.group(1).lower()
            assert table in table_columns, f"Unknown table telemetry.{table}"
            allowed_cols = table_columns[table]

            # Explicit check on json_get_* column arguments.
            for match in re.finditer(r"\bjson_get_\w+\(\s*([A-Za-z_][A-Za-z0-9_]*)\s*,", block, re.I):
                col = match.group(1).lower()
                assert col in allowed_cols, f"Unknown JSON column {col} on telemetry.{table}"

            # Collect column/subquery aliases declared in this SELECT block.
            aliases = set(nested_aliases)
            for match in re.finditer(r"\bAS\s+([A-Za-z_][A-Za-z0-9_]*)", block, re.I):
                aliases.add(match.group(1).lower())
            # Strip the FROM telemetry.<table> clause target so table name isn't checked as a column.
            scrubbed = re.sub(
                r"\bFROM\s+telemetry\.[A-Za-z_][A-Za-z0-9_]*",
                "FROM ",
                block,
                count=1,
                flags=re.I,
            )
            # Check bare identifiers (skip function names followed by '(' and qualified names).
            for match in re.finditer(r"(?<![.\w])([A-Za-z_][A-Za-z0-9_]*)(?![\w]|\s*\()", scrubbed):
                ident = match.group(1)
                upper = ident.upper()
                lower = ident.lower()
                if upper in SQL_KEYWORDS or lower in aliases or lower == table:
                    continue
                assert lower in allowed_cols, f"Unknown column '{ident}' in query on telemetry.{table}"

            # Enforce (project, trace_id) scoping on trace lookups.
            where_match = re.search(
                r"\bWHERE\b(.*?)(?:\bGROUP\s+BY\b|\bHAVING\b|\bQUALIFY\b|\bORDER\s+BY\b|\bLIMIT\b|$)",
                block,
                re.I | re.S,
            )
            if where_match and table in {"spans", "errors", "logs"}:
                where_clause = where_match.group(1)
                if re.search(r"\btrace_id\s*=", where_clause, re.I):
                    assert re.search(r"\bproject\s*=", where_clause, re.I), (
                        f"trace_id filter on telemetry.{table} must also scope by project"
                    )


def verify_sql_schema_and_query_contracts():
    basin_dir = Path(__file__).resolve().parent
    obs_basin = basin_dir.parents[1] / "observability-collector" / "basin"
    expected_sql_cols = {
        "errors": list(ERRORS_SCHEMA.names),
        "logs": list(LOGS_COLUMNS),
        "metrics": list(METRICS_COLUMNS),
        "spans": list(SPANS_COLUMNS),
    }
    for name, expected in expected_sql_cols.items():
        sql = (obs_basin / f"telemetry_{name}.sql").read_text()
        actual = re.findall(r"\bAS\s+([a-z_][a-z0-9_]*)\s*(?:,|\n)", sql)
        assert actual == expected, f"telemetry_{name}.sql columns mismatch: {actual} != {expected}"
    errors_sql = (obs_basin / "telemetry_errors.sql").read_text()
    assert "CAST(NULLIF(json_get_str(value, 'http_status'), '') AS INT) AS http_status" in errors_sql

    table_columns = {
        **{name: {c.lower() for c in cols} for name, cols in expected_sql_cols.items()},
        "metrics_daily": {c.lower() for c in summarise.DAILY_SCHEMA.names},
        "metrics_days": {c.lower() for c in summarise.DAYS_SCHEMA.names},
    }

    # Negative self-tests ensure the static contract checker catches real drift.
    for label, bad_sql in [
        ("unknown column", "SELECT nonexistent_col FROM telemetry.errors;"),
        ("unscoped trace_id", "SELECT span_id FROM telemetry.spans WHERE trace_id = 'abc';"),
        ("unknown table", "SELECT x FROM telemetry.bogus;"),
    ]:
        try:
            validate_queries_sql(bad_sql, table_columns)
        except AssertionError:
            pass
        else:
            raise AssertionError(f"Expected validator to reject {label}")

    queries_sql = (basin_dir / "queries.sql").read_text()
    validate_queries_sql(queries_sql, table_columns)
    print("PASS: SQL sink column contracts (19-column errors) and queries.sql (project, trace_id) scoping")


# The rest is about metrics with a daily summary.

FIRST = date(2026, 12, 23)
DUE = datetime(2027, 3, 24, 3, 23, tzinfo=timezone.utc)
UNLISTED = "tartan.outbox.retries"


def raw(world, metric=None):
    rows = world.catalog.load_table(summarise.RAW).scan().to_arrow().to_pylist()
    return sorted(row["value"] for row in rows if metric in (None, row["metric"]))


def expire(world, now=DUE, **options):
    return retention.run(world.catalog, now, **options)


def test_only_due_days_go(world):
    world.arrive(
        total(OUTCOMES, at(23), 1.0), total(OUTCOMES, at(23, 23, 59, 59), 2.0), total(OUTCOMES, at(24), 4.0),
        total(UNLISTED, at(23), 8.0), total(UNLISTED, at(24), 16.0),
        # The actor runtime's isn't wanted, so it expires as an unlisted metric does.
        total("rivet_process_cpu_seconds_total", at(23), 32.0, service="tartan-actors"),
    )
    ok(world.run(at(25, 2, 23)))
    before = world.rows()
    # 23 December ended 89 days and 23 hours ago.
    assert expire(world, datetime(2027, 3, 23, 23, tzinfo=timezone.utc)) == []
    assert raw(world, OUTCOMES) == [1.0, 2.0, 4.0]
    assert raw(world, UNLISTED) == [16.0] and raw(world, "rivet_process_cpu_seconds_total") == []
    assert expire(world) == []
    assert raw(world) == [4.0, 16.0]
    assert world.states() == {FIRST: LOCKED, date(2026, 12, 24): VERIFIED}
    assert world.rows() == before
    # Again changes nothing.
    assert expire(world) == [] and raw(world) == [4.0, 16.0] and world.rows() == before


def test_a_point_that_every_run_missed(world):
    world.arrive(total(OUTCOMES, at(23), 1.0))
    ok(world.run(at(24, 2, 23)))
    world.arrive(total(OUTCOMES, at(23), 10.0))
    assert expire(world) == []
    assert world.row(OUTCOMES)["total"] == 11.0
    assert raw(world) == [] and world.states() == {FIRST: LOCKED}


def test_hours_outlive_the_unlisted_metrics(world):
    world.arrive(
        total(OUTCOMES, at(23), 1.0), *(total(UNLISTED, at(23, hour), 2.0) for hour in range(24)),
        # Its only metric is taken off the list.
        total("process.cpu.time", at(23), 2.0, service="other"),
    )
    ok(world.run(at(24, 2, 23)))
    # The day is computed again when only its listed points are left.
    world.arrive(total(OUTCOMES, at(23), 10.0))
    shorter = tuple(entry for entry in listed.LISTED if entry.metric != "process.cpu.time")
    assert expire(world, entries=shorter) == []
    assert raw(world) == [] and world.row(OUTCOMES)["total"] == 11.0
    days = {row["service"]: (row["hours"], row["raw_points"], row["state"]) for row in world.rows(name=summarise.DAYS)}
    assert days == {"tartan-gateway": (24, 2, LOCKED), "other": (1, 0, LOCKED)}


def test_a_held_day_stops_nothing_else(world):
    world.catalog.create_table("telemetry.logs", schema=SCHEMA)
    append(world.catalog, "telemetry.logs", [("old", DUE - timedelta(days=8)), ("new", DUE)])
    # A gauge where a total is listed: it can't be summarised.
    world.arrive(level(OUTCOMES, at(22), 1.0), total(OUTCOMES, at(23), 2.0), total(UNLISTED, at(22), 4.0))
    (problem,) = expire(world)
    assert "2026-12-22 is held" in problem, problem
    assert raw(world) == [1.0]
    assert table_ids(world.catalog, "telemetry.logs") == ["new"]
    assert world.states()[FIRST] == LOCKED
    # Repaired by hand: the next run finishes the day.
    world.catalog.load_table(summarise.RAW).delete("metric == 'tartan.ci.attempt.outcomes'")
    world.arrive(total(OUTCOMES, at(22), 1.0))
    assert expire(world) == []
    assert raw(world) == [] and world.row(OUTCOMES, date(2026, 12, 22))["total"] == 1.0


def test_taken_off_the_list(world):
    world.arrive(total(OUTCOMES, at(23), 1.0), total("process.cpu.time", at(23), 2.0),
                 total("process.cpu.time", at(24), 4.0))
    ok(world.run(at(25, 2, 23)))
    before = world.rows()
    shorter = tuple(entry for entry in listed.LISTED if entry.metric != "process.cpu.time")
    assert expire(world, entries=shorter) == []
    # The other metric's day is locked as it is, and the removed one's points expire as unlisted ones do.
    assert raw(world) == [4.0] and world.rows() == before
    assert world.states() == {FIRST: LOCKED, date(2026, 12, 24): VERIFIED}
    # A point that every run missed computes the day again, and leaves the removed metric's row.
    world.arrive(total(OUTCOMES, at(24), 8.0), total(OUTCOMES, at(24), 16.0))
    assert expire(world, DUE + timedelta(days=1), entries=shorter) == []
    assert raw(world) == [] and world.row(OUTCOMES, date(2026, 12, 24))["total"] == 24.0
    assert world.rows("process.cpu.time") == [row for row in before if row["metric"] == "process.cpu.time"]


def test_one_on_and_one_off_the_list(world):
    # As many points as before, but of a metric that has no summary yet.
    world.arrive(total(OUTCOMES, at(23), 1.0), total("process.cpu.time", at(23), 2.0))
    without = lambda metric: tuple(entry for entry in listed.LISTED if entry.metric != metric)  # noqa: E731
    ok(world.run(at(24, 2, 23), entries=without("process.cpu.time")))
    assert expire(world, entries=without(OUTCOMES)) == []
    assert raw(world) == [] and world.states() == {FIRST: LOCKED}
    assert (world.row("process.cpu.time")["total"], world.row(OUTCOMES)["total"]) == (2.0, 1.0)


def test_a_metric_that_changed_its_form(world):
    # The steps in the README, for a change at noon on 24 December.
    cpu = "process.cpu.time"
    world.arrive(total(cpu, at(23), 1.0), total(cpu, at(24, 11), 2.0))
    world.arrive(*(level(cpu, at(day, 13), 4.0) for day in range(24, 29)))
    assert world.run(at(25, 2, 23))[1]
    without = tuple(entry for entry in listed.LISTED if entry.metric != cpu)
    ok(world.run(at(25, 9), everything=True, entries=without))
    world.catalog.load_table(summarise.DAILY).delete(f"metric == '{cpu}' and day == '2026-12-24'")
    world.catalog.load_table(summarise.RAW).delete("value = 2.0")
    changed = tuple(
        replace(entry, kind=listed.LEVEL, busiest_hour=False) if entry.metric == cpu else entry
        for entry in listed.LISTED
    )
    ok(world.run(at(28, 2, 23), entries=changed))
    ok(world.run(at(29, 2, 23), entries=changed))
    assert expire(world, DUE + timedelta(days=5), entries=changed) == []
    assert raw(world) == [] and set(world.states().values()) == {LOCKED}
    assert [row["kind"] for row in sorted(world.rows(cpu), key=lambda row: row["day"])] == ["total"] + ["level"] * 5


def test_a_relisted_metric_is_checked_again(world):
    cpu = "process.cpu.time"
    first = total(cpu, at(23), 1.0)
    world.arrive(first, total(OUTCOMES, at(23), 4.0))
    ok(world.run(at(24, 2, 23)))
    before = world.rows(cpu)
    world.arrive(level(cpu, at(23), 2.0, arrived=at(24, 3), point_id=first["point_id"]))
    assert world.run(at(24, 5))[1]
    assert world.states() == {FIRST: summarise.COMPUTED}
    without = tuple(entry for entry in listed.LISTED if entry.metric != cpu)
    ok(world.run(at(24, 6), everything=True, entries=without))
    assert world.states() == {FIRST: VERIFIED} and world.rows(cpu) == before

    # Only the other metric was verified by the last run.
    (problem,) = expire(world)
    assert "held" in problem and cpu in problem, problem
    assert world.states() == {FIRST: summarise.COMPUTED}
    assert raw(world) == [1.0, 2.0, 4.0] and world.rows(cpu) == before
    world.catalog.load_table(summarise.RAW).delete("kind == 'gauge'")
    assert expire(world) == []
    assert world.states() == {FIRST: LOCKED} and raw(world) == []


def test_relisted_levels_keep_their_historical_form(world):
    gauge, running = "process.memory.usage", "http.server.active_requests"
    world.arrive(
        level(gauge, at(23), 4.0),
        point(running, at(23), value=5.0, kind="sum", temporality="cumulative"),
    )
    ok(world.run(at(24, 2, 23)))
    before = world.rows()
    without = tuple(entry for entry in listed.LISTED if entry.metric not in (gauge, running))
    ok(world.run(at(24, 6), everything=True, entries=without))
    changed = tuple(
        replace(entry, kind=listed.TOTAL, running_total=False) if entry.metric in (gauge, running) else entry
        for entry in listed.LISTED
    )
    assert expire(world, entries=changed) == []
    assert world.rows() == before and world.states() == {FIRST: LOCKED} and raw(world) == []


def test_relisted_wrong_form_with_the_same_value_is_held(world):
    cpu = "process.cpu.time"
    world.arrive(total(cpu, at(23), 1.0), total(OUTCOMES, at(23), 4.0))
    ok(world.run(at(24, 2, 23)))
    before = world.rows(cpu)
    world.catalog.load_table(summarise.RAW).delete("value == 1.0")
    world.arrive(level(cpu, at(23), 1.0))
    assert world.run(at(24, 5))[1]
    without = tuple(entry for entry in listed.LISTED if entry.metric != cpu)
    ok(world.run(at(24, 6), everything=True, entries=without))
    assert world.states() == {FIRST: VERIFIED}
    (problem,) = expire(world)
    assert "held" in problem and cpu in problem, problem
    assert world.states() == {FIRST: summarise.COMPUTED}
    assert raw(world) == [1.0, 4.0] and world.rows(cpu) == before


def test_a_relisted_metric_with_different_dimensions_is_recomputed(world):
    world.arrive(total(OUTCOMES, at(23), 1.0, attributes={"outcome": "passed"}))
    ok(world.run(at(24, 2, 23)))
    without = tuple(entry for entry in listed.LISTED if entry.metric != OUTCOMES)
    ok(world.run(at(24, 6), everything=True, entries=without))
    world.catalog.load_table(summarise.RAW).delete("value == 1.0")
    world.arrive(total(OUTCOMES, at(23), 1.0, attributes={"outcome": "failed"}))
    assert expire(world) == []
    assert world.row(OUTCOMES)["dimensions"] == '{"outcome":"failed"}'
    assert world.states() == {FIRST: LOCKED} and raw(world) == []


def test_same_count_is_rechecked_after_a_correction(world):
    world.arrive(total(OUTCOMES, at(23), 1.0))
    ok(world.run(at(24, 2, 23)))
    world.catalog.load_table(summarise.RAW).delete("value == 1.0")
    world.arrive(total(OUTCOMES, at(23), 3.0))
    assert expire(world) == []
    assert world.row(OUTCOMES)["total"] == 3.0
    assert world.states() == {FIRST: LOCKED} and raw(world) == []


def test_one_more_does_not_hide_one_less(world):
    world.arrive(total(OUTCOMES, at(23), 1.0), total(OUTCOMES, at(23), 2.0), total("process.cpu.time", at(23), 4.0))
    ok(world.run(at(24, 2, 23)))
    before = world.rows()
    world.catalog.load_table(summarise.RAW).delete("value = 1.0")
    world.arrive(total("process.cpu.time", at(23), 8.0))
    (problem,) = expire(world)
    assert "held" in problem and "1 raw points of tartan.ci.attempt.outcomes, fewer than the 2" in problem, problem
    assert raw(world) == [2.0, 4.0, 8.0] and world.rows() == before


def test_unlisted_without_a_service(world):
    world.arrive(total(UNLISTED, at(23), 1.0, service=None), total(OUTCOMES, at(23), 2.0, service=None))
    ok(world.run(at(24, 2, 23)))
    assert expire(world) == []
    assert raw(world) == []


def test_a_run_that_dies_after_locking(world):
    world.arrive(total(OUTCOMES, at(23), 1.0))
    ok(world.run(at(24, 2, 23)))
    retention.lock(world.catalog, FIRST)
    before = world.rows()
    # And a point that turns up for the locked day.
    world.arrive(total(OUTCOMES, at(23), 50.0))
    assert expire(world) == []
    assert raw(world) == [] and world.rows() == before


def test_five_years(world):
    metric = {"project": "tartan", "service": "tartan-gateway", "environment": "production"}
    first, last = date(2026, 12, 20), date(2033, 3, 5)
    days = [first + timedelta(days=n) for n in range((last - first).days)]
    computed = datetime(2027, 1, 1, tzinfo=timezone.utc)
    daily = [
        {**dict.fromkeys(summarise.DAILY_SCHEMA.names), **metric, "day": day, "metric": "gone.from.the.list",
         "kind": "total", "total": 1.0, "computed_at": computed}
        for day in days
    ]
    states = [{**metric, "day": day, "hours": 24, "raw_points": 1, "state": LOCKED, "computed_at": computed}
              for day in days]
    summarise.create_tables(world.catalog)
    world.catalog.load_table(summarise.DAILY).append(pa.Table.from_pylist(daily, schema=summarise.DAILY_SCHEMA))
    world.catalog.load_table(summarise.DAYS).append(pa.Table.from_pylist(states, schema=summarise.DAYS_SCHEMA))

    def oldest(*today):
        assert expire(world, datetime(*today, 3, 23, tzinfo=timezone.utc)) == []
        kept = {name: min(row["day"] for row in world.rows(name=name)) for name in (summarise.DAILY, summarise.DAYS)}
        assert len(set(kept.values())) == 1
        return kept[summarise.DAILY]

    assert oldest(2031, 12, 23) == date(2026, 12, 23)
    # A leap day to run on, and one to delete.
    assert oldest(2032, 2, 28) == date(2027, 2, 28)
    assert oldest(2032, 2, 29) == date(2027, 3, 1)
    assert oldest(2032, 3, 1) == date(2027, 3, 1)
    assert oldest(2033, 2, 28) == date(2028, 2, 28)
    assert oldest(2033, 3, 1) == date(2028, 3, 1)


if __name__ == "__main__":
    verify_sql_schema_and_query_contracts()
    with TemporaryDirectory() as directory:
        verify(Path(directory))
    for name, test in list(globals().items()):
        if name.startswith("test_"):
            with TemporaryDirectory() as directory:
                test(World(Path(directory)))
            print(f"PASS: {name.removeprefix('test_').replace('_', ' ')}")
