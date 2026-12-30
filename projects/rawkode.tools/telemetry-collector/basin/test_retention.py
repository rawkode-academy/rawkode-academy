"""Disposable SQLite catalog and local files. No Cloudflare credentials.

Proves what the retention task controls: the 180 and 7 day cutoffs, that a row
exactly at the cutoff survives, that a table with nothing expired is left
alone, and that appends and reads continue afterwards. Snapshot expiry and
file cleanup are Cloudflare's and are checked on telemetry, not here. The other
tests prove that no listed metric is deleted before its summary was checked.
"""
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


def table_ids(catalog, name):
    table = catalog.load_table(name)
    return sorted(table.scan().to_arrow()["event_id"].to_pylist())


def append(catalog, name, rows):
    catalog.load_table(name).append(pa.table({
        "event_id": [r[0] for r in rows],
        "received_at": [r[1] for r in rows],
    }, schema=SCHEMA))


def verify(root: Path):
    catalog = SqlCatalog("test", uri="sqlite:///:memory:", warehouse=root.as_uri())
    catalog.create_namespace("telemetry")
    for name in retention.DAYS:
        catalog.create_table(f"telemetry.{name}", schema=SCHEMA)
    now = datetime(2026, 12, 14, 12, 0, tzinfo=timezone.utc)
    second = timedelta(seconds=1)

    # Mixed ages in one file, so the delete has to rewrite it.
    for name, days in retention.DAYS.items():
        cutoff = now - timedelta(days=days)
        append(catalog, f"telemetry.{name}", [
            ("old", cutoff - second),
            ("edge", cutoff),
            ("new", now - second),
        ])

    for name, days in retention.DAYS.items():
        assert retention.purge(catalog, "telemetry", name, days, now) == now - timedelta(days=days)
        assert table_ids(catalog, f"telemetry.{name}") == ["edge", "new"]

    # Nothing left to delete: a second run changes nothing.
    snapshots = len(catalog.load_table("telemetry.logs").snapshots())
    retention.purge(catalog, "telemetry", "logs", 7, now)
    assert table_ids(catalog, "telemetry.logs") == ["edge", "new"]
    assert len(catalog.load_table("telemetry.logs").snapshots()) in (snapshots, snapshots + 1)

    # Writes and reads keep working.
    append(catalog, "telemetry.logs", [("later", now)])
    assert table_ids(catalog, "telemetry.logs") == ["edge", "later", "new"]

    # The 180 day table is not touched by the 7 day cutoff.
    append(catalog, "telemetry.errors", [("eight-days", now - timedelta(days=8))])
    retention.purge(catalog, "telemetry", "logs", 7, now)
    assert "eight-days" in table_ids(catalog, "telemetry.errors")

    assert retention.NAMESPACE == "telemetry" and retention.BUCKET == "rawkode-analytics"
    assert retention.DAYS == {"errors": 180, "logs": 7, "metrics": 90, "spans": 14}
    print("PASS: the cutoff of every table, boundary row kept, idempotent, writes continue")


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
    with TemporaryDirectory() as directory:
        verify(Path(directory))
    for name, test in list(globals().items()):
        if name.startswith("test_"):
            with TemporaryDirectory() as directory:
                test(World(Path(directory)))
            print(f"PASS: {name.removeprefix('test_').replace('_', ' ')}")
