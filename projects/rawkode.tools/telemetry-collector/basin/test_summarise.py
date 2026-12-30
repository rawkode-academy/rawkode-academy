"""Disposable SQLite catalog and local files. No Cloudflare credentials.

Every test puts raw points in a table like telemetry.metrics, runs the job, and reads its tables.
"""
import json
import random
import warnings
from dataclasses import replace
from datetime import date, datetime, timedelta, timezone
from itertools import count
from pathlib import Path
from tempfile import TemporaryDirectory

import pyarrow as pa
from pyiceberg.catalog.sql import SqlCatalog

import listed
import summarise
from summarise import DAILY, DAYS, LOCKED, RAW, VERIFIED

# PyIceberg warns when there is nothing to replace.
warnings.filterwarnings("ignore", message="Delete operation did not match any records")

_time = pa.timestamp("us", tz="UTC")
SCHEMA = pa.schema([
    *((name, pa.string()) for name in (
        "point_id", "project", "service", "instance", "environment", "metric", "kind", "unit", "temporality",
    )),
    ("observed_at", _time),
    ("received_at", _time),
    *((name, pa.float64()) for name in ("value", "count", "total", "min", "max")),
    *((name, pa.string()) for name in ("bounds", "buckets", "attributes")),
    ("__ingest_ts", _time),
])
OUTCOMES, CALLS = "tartan.ci.attempt.outcomes", "tartan.actor.call.duration"
ids = count(1)


def at(day, hour=12, minute=0, second=0, month=12, year=2026):
    return datetime(year, month, day, hour, minute, second, tzinfo=timezone.utc)


def point(metric, observed, arrived=None, **fields):
    attributes = fields.pop("attributes", {})
    row = dict.fromkeys(SCHEMA.names)
    row.update(
        point_id=f"p{next(ids)}", project="tartan", service="tartan-gateway", instance="forge-1",
        environment="production", metric=metric, unit="s", observed_at=observed, received_at=observed,
        attributes=json.dumps(attributes, sort_keys=True), bounds="", buckets="",
    )
    row["__ingest_ts"] = arrived or observed + timedelta(seconds=20)
    return {**row, **fields}


def total(metric, observed, value, arrived=None, **fields):
    return point(metric, observed, arrived, kind="sum", temporality="delta", value=value, **fields)


def level(metric, observed, value, arrived=None, **fields):
    return point(metric, observed, arrived, kind="gauge", temporality="", value=value, **fields)


def buckets(metric, observed, counts, sum_of, bounds=(1, 5), low=None, high=None, **fields):
    return point(
        metric, observed, kind="histogram", temporality="delta", count=float(sum(counts)), total=sum_of,
        min=low, max=high, bounds=json.dumps(list(bounds)), buckets=json.dumps(list(counts)), **fields,
    )


class World:
    def __init__(self, root):
        self.catalog = SqlCatalog("test", uri="sqlite:///:memory:", warehouse=root.as_uri())
        self.catalog.create_namespace("telemetry")
        self.catalog.create_table(RAW, schema=SCHEMA)

    def arrive(self, *points):
        self.catalog.load_table(RAW).append(pa.Table.from_pylist(list(points), schema=SCHEMA))

    def run(self, now, **options):
        return summarise.run(self.catalog, now, **options)

    def rows(self, metric=None, day=None, name=DAILY):
        rows = summarise.stored(self.catalog, name)
        return sorted(
            (r for r in rows if metric in (None, r.get("metric")) and day in (None, r["day"])), key=str
        )

    def row(self, metric, day=None):
        (row,) = self.rows(metric, day)
        return row

    def states(self):
        return {r["day"]: r["state"] for r in self.rows(name=DAYS)}


def ok(result):
    days, problems = result
    assert not problems, problems
    return days


def without_time(rows):
    return [{key: value for key, value in row.items() if key != "computed_at"} for row in rows]


def test_dimensions_and_kinds(world):
    route = {"http.route": "/x", "http.request.method": "GET"}
    world.arrive(
        # Kinds of client aren't kept, nor is the exact status.
        buckets("http.server.request.duration", at(23), [1, 2, 0], 4.0, attributes={
            **route, "http.response.status_code": 200, "tartan.client.kind": "browser"}),
        buckets("http.server.request.duration", at(23, 13), [0, 1, 1], 9.5, attributes={
            **route, "http.response.status_code": 204, "tartan.client.kind": "git"}),
        buckets("http.server.request.duration", at(23), [1, 0, 0], 0.5, attributes={
            **route, "http.response.status_code": 503}),
        # The busiest hour, over both modes and instances.
        total("process.cpu.time", at(23, 1), 10.0, attributes={"cpu.mode": "user"}),
        total("process.cpu.time", at(23, 2, 1), 7.0, attributes={"cpu.mode": "user"}),
        total("process.cpu.time", at(23, 2, 59), 6.0, instance="forge-2", attributes={"cpu.mode": "system"}),
        total(OUTCOMES, at(23), 2.0, attributes={"outcome": "passed"}),
        # A running total whose value is the level.
        point("http.server.active_requests", at(23), kind="sum", temporality="cumulative", value=4.0,
              attributes=route),
        point("http.server.active_requests", at(23, 13), kind="sum", temporality="cumulative", value=1.0,
              attributes=route),
        total("tartan.outbox.retries", at(23), 5.0),
        # Only the engine's is wanted.
        total("rivet_process_cpu_seconds_total", at(23), 3.0, service="tartan-engine"),
        total("rivet_process_cpu_seconds_total", at(23), 100.0, service="tartan-actors"),
        # Rehearsal stays apart.
        total(OUTCOMES, at(23), 9.0, environment="rehearsal", attributes={"outcome": "passed"}),
    )
    assert ok(world.run(at(24, 2, 23))) == [date(2026, 12, 23)]
    good, bad = world.rows("http.server.request.duration")
    assert json.loads(good["dimensions"])["http.response.status_class"] == "2xx"
    assert json.loads(bad["dimensions"])["http.response.status_class"] == "5xx"
    assert (good["count"], good["total"], good["buckets"], good["raw_points"]) == (5, 13.5, "[1,3,1]", 2)
    cpu = world.row("process.cpu.time")
    assert (cpu["total"], cpu["busiest_hour"], cpu["instance"]) == (23.0, 13.0, "")
    active = world.row("http.server.active_requests")
    assert (active["lowest"], active["highest"], active["readings_total"], active["readings"]) == (1, 4, 5, 2)
    assert world.rows("tartan.outbox.retries") == []
    assert world.row("rivet_process_cpu_seconds_total")["total"] == 3.0
    assert {r["environment"]: r["total"] for r in world.rows(OUTCOMES)} == {"production": 2.0, "rehearsal": 9.0}
    busiest = {r["metric"] for r in world.rows() if r["busiest_hour"] is not None}
    assert busiest == {"process.cpu.time", "rivet_process_cpu_seconds_total"}


def test_midnight(world):
    world.arrive(
        total(OUTCOMES, at(23, 23, 59, 59), 1.0),
        # Covers 23:59:45 to 00:00:15, and is observed at its end.
        total(OUTCOMES, at(24, 0, 0, 15), 2.0),
        total(OUTCOMES, at(25, 0, 0, 0), 4.0),
    )
    assert ok(world.run(at(25, 2, 23))) == [date(2026, 12, 23), date(2026, 12, 24)]
    assert [r["total"] for r in world.rows(OUTCOMES)] == [1.0, 2.0]


def test_two_instances(world):
    disk = "rivet_host_disk_free_bytes"
    world.arrive(
        level(disk, at(23), 400e9, service="tartan-engine", instance="a"),
        level(disk, at(23), 380e9, service="tartan-engine", instance="b"),
        # Servers are kept apart.
        level("k8s.node.memory.available", at(23), 5.0, project="rawkode.cloud", service="node", instance="s1"),
        level("k8s.node.memory.available", at(23), 7.0, project="rawkode.cloud", service="node", instance="s2"),
    )
    ok(world.run(at(24, 2, 23)))
    row = world.row(disk)
    assert (row["lowest"], row["highest"], row["readings"]) == (380e9, 400e9, 2)
    servers = {r["instance"]: r["highest"] for r in world.rows("k8s.node.memory.available")}
    assert servers == {"s1": 5.0, "s2": 7.0}


def test_boundaries_and_missing_min_max(world):
    world.arrive(
        buckets(CALLS, at(23, 1), [60, 0, 0], 6.0, low=0.01, high=0.9),
        buckets(CALLS, at(23, 2), [0, 40, 0], 80.0),
        buckets(CALLS, at(23, 3), [1, 1], 3.0, bounds=(2,)),
    )
    ok(world.run(at(24, 2, 23)))
    old, new = sorted(world.rows(CALLS), key=lambda r: -r["count"])
    assert (old["count"], old["buckets"], old["count_with_min_max"]) == (100, "[60,40,0]", 60)
    assert (old["min"], old["max"]) == (0.01, 0.9)
    assert (new["bounds"], new["count"], new["min"], new["count_with_min_max"]) == ("[2]", 2, None, 0)


def test_gap(world):
    world.arrive(*(
        # An unlisted metric counts too: something was heard.
        total("tartan.outbox.retries" if hour % 2 else OUTCOMES, at(23, hour), 1.0)
        for hour in range(24) if hour not in (4, 5, 6)
    ))
    world.arrive(*(total(OUTCOMES, at(24, hour), 1.0) for hour in range(24)))
    ok(world.run(at(25, 2, 23)))
    assert [r["hours"] for r in world.rows(name=DAYS)] == [21, 24]
    assert [r["raw_points"] for r in world.rows(name=DAYS)] == [10, 24]


def test_late_point_after_failed_runs(world):
    # The example the plan was agreed on.
    world.arrive(*(total(OUTCOMES, at(day), 1.0) for day in range(23, 27)))
    ok(world.run(at(24, 2, 23)))
    world.arrive(total(OUTCOMES, at(23, 23), 10.0, arrived=at(24, 3)))
    # The runs of 25 and 26 December didn't happen. 23 December is not one of the last three days.
    assert date(2026, 12, 23) in ok(world.run(at(27, 2, 23)))
    assert world.row(OUTCOMES, date(2026, 12, 23))["total"] == 11.0
    # Nothing new arrived: only the last three.
    assert ok(world.run(at(28, 2, 23)))[0] == date(2026, 12, 25)


def test_a_failed_run_is_not_recorded(world):
    world.arrive(total(OUTCOMES, at(23), 1.0))
    ok(world.run(at(24, 2, 23)))
    recorded = world.catalog.load_table(DAILY).properties[summarise.ARRIVED]
    world.arrive(level(OUTCOMES, at(24), 1.0))
    days, problems = world.run(at(25, 2, 23))
    assert problems
    assert world.catalog.load_table(DAILY).properties[summarise.ARRIVED] == recorded


def test_same_day_twice_and_duplicates(world):
    rng = random.Random(4)
    points = [
        buckets(CALLS, at(23, n % 24), [1, 0, 0], rng.random(), attributes={"actor": "repo"}) for n in range(200)
    ] + [total("process.cpu.time", at(23, n % 24), rng.random()) for n in range(200)]
    world.arrive(*points)
    ok(world.run(at(24, 2, 23)))
    first = world.rows()
    # Delivered again, in another order.
    rng.shuffle(points)
    world.arrive(*points[:150])
    ok(world.run(at(24, 5)))
    assert without_time(world.rows()) == without_time(first)
    assert world.row(CALLS)["count"] == 200
    assert len(world.rows(name=DAYS)) == 1


def test_wrong_form(world):
    world.arrive(
        level(OUTCOMES, at(23), 3.0),
        total(OUTCOMES, at(23), 1.0),
        point(CALLS, at(23), kind="histogram", temporality="cumulative", count=1.0, total=1.0,
              bounds="[1]", buckets="[1,0]"),
        buckets("tartan.actor.rpc.duration", at(23), [1, 0, 0], 0.1) | {"buckets": "[1"},
        level("process.memory.usage", at(23), 7.0),
        level("process.memory.usage", at(24), 8.0),
    )
    days, problems = world.run(at(25, 2, 23))
    assert len(problems) == 3 and all("2026-12-23" in problem for problem in problems), problems
    assert world.rows(OUTCOMES) == world.rows(CALLS) == world.rows("tartan.actor.rpc.duration") == []
    assert [r["highest"] for r in world.rows("process.memory.usage")] == [7.0, 8.0]
    states = world.states()
    assert (states[date(2026, 12, 23)], states[date(2026, 12, 24)]) == (summarise.COMPUTED, VERIFIED)


def test_locked_and_deleted_days(world):
    world.arrive(total(OUTCOMES, at(23), 1.0), total(OUTCOMES, at(23), 2.0), total(OUTCOMES, at(24), 4.0))
    ok(world.run(at(25, 2, 23)))
    before = world.rows()
    # Some raw points of 23 December vanish without the day being locked.
    world.catalog.load_table(RAW).delete("value = 1.0")
    days, problems = world.run(at(25, 5))
    assert problems and "fewer than" in problems[0]
    assert without_time(world.rows()) == without_time(before)
    # Retention locks 23 December and deletes the rest.
    rows = summarise.stored(world.catalog, DAYS, [date(2026, 12, 23)])
    summarise.replace_days(world.catalog, DAYS, summarise.DAYS_SCHEMA, [date(2026, 12, 23)],
                           [{**row, "state": LOCKED} for row in rows])
    world.catalog.load_table(RAW).delete("value = 2.0")
    assert ok(world.run(at(25, 6), everything=True)) == [date(2026, 12, 24)]
    # Told to compute it, the job refuses.
    assert "locked" in summarise.summarise(world.catalog, [date(2026, 12, 23)], at(25, 7))[0]
    assert without_time(world.rows()) == without_time(before)
    # A point that turns up for it changes nothing.
    world.arrive(total(OUTCOMES, at(23), 50.0, arrived=at(25, 8)))
    ok(world.run(at(26, 2, 23)))
    assert world.row(OUTCOMES, date(2026, 12, 23))["total"] == 3.0


def test_taken_off_the_list(world):
    engine = "rivet_process_cpu_seconds_total"
    world.arrive(
        total(OUTCOMES, at(23), 1.0), *(total("process.cpu.time", at(23, hour), 2.0) for hour in range(3)),
        total(OUTCOMES, at(24), 4.0), total("process.cpu.time", at(24), 8.0),
        total(engine, at(23), 16.0, service="tartan-engine"),
    )
    ok(world.run(at(25, 2, 23)))
    before = world.rows("process.cpu.time") + world.rows(engine)
    assert len(before) == 3
    # One is taken off, and the other is wanted from another service from now on.
    shorter = tuple(
        replace(entry, service="another") if entry.metric == engine else entry
        for entry in listed.LISTED if entry.metric != "process.cpu.time"
    )
    world.arrive(total(OUTCOMES, at(23), 32.0, arrived=at(25, 3)))
    for options in ({}, {"everything": True}):
        ok(world.run(at(25, 5), entries=shorter, **options))
        assert world.row(OUTCOMES, date(2026, 12, 23))["total"] == 33.0
        assert world.rows("process.cpu.time") + world.rows(engine) == before
        assert set(world.states().values()) == {VERIFIED}
    # Back on the list, its days are computed again as usual.
    ok(world.run(at(25, 6), everything=True))
    assert without_time(world.rows("process.cpu.time") + world.rows(engine)) == without_time(before)
    # More of a listed metric doesn't hide that another has lost points.
    world.catalog.load_table(RAW).delete("metric == 'process.cpu.time' and value = 8.0")
    world.arrive(*(total(OUTCOMES, at(24), 1.0) for _ in range(5)))
    days, problems = world.run(at(25, 7))
    assert len(problems) == 1 and "0 raw points of process.cpu.time, fewer than the 1" in problems[0], problems
    # Without the summary of what was lost, the day is computed from what is left.
    world.catalog.load_table(DAILY).delete("metric == 'process.cpu.time' and day == '2026-12-24'")
    ok(world.run(at(25, 8)))
    assert world.row(OUTCOMES, date(2026, 12, 24))["total"] == 9.0


def test_good_rows_outlive_a_wrong_point(world):
    cpu = "process.cpu.time"
    world.arrive(total(OUTCOMES, at(23), 1.0), total(cpu, at(23), 2.0))
    ok(world.run(at(24, 2, 23)))
    before = world.rows(cpu)
    world.arrive(level(cpu, at(23), 4.0, arrived=at(24, 3)))
    days, problems = world.run(at(24, 5))
    assert len(problems) == 1 and "arrived as" in problems[0], problems
    assert world.rows(cpu) == before and world.states() == {date(2026, 12, 23): summarise.COMPUTED}
    # So does one that can be read, but not added up exactly.
    world.catalog.load_table(RAW).delete("kind == 'gauge'")
    world.arrive(total(cpu, at(23), 1.7e308), total(cpu, at(23, 13), 1.7e308, project="another"))
    days, problems = world.run(at(24, 5, 30))
    assert len(problems) == 1 and "in its raw points" in problems[0], problems
    assert world.rows(cpu) == before and world.states()[date(2026, 12, 23)] == summarise.COMPUTED
    # Deleting the bad points repairs the day.
    world.catalog.load_table(RAW).delete("value > 1000.0")
    ok(world.run(at(24, 5, 45)))
    assert without_time(world.rows(cpu)) == without_time(before)
    before = world.rows(cpu)
    world.arrive(level(cpu, at(23), 4.0, arrived=at(24, 5, 50)))
    # Taking the metric off the list verifies the day, with the row it had.
    ok(world.run(at(24, 6), entries=tuple(entry for entry in listed.LISTED if entry.metric != cpu)))
    assert world.rows(cpu) == before and world.states() == {date(2026, 12, 23): VERIFIED}


def test_numbers_that_are_too_large(world):
    world.arrive(
        total("process.cpu.time", at(23), 1.7e308), total("process.cpu.time", at(23), 1.7e308),
        buckets(CALLS, at(23), [1], 1.0, bounds=()) | {"count": 1e300},
        # Two rows of one metric, and only the second can't be added up.
        buckets("tartan.ci.attempt.duration", at(23), [1], 1.0, bounds=(), attributes={"outcome": "a"}),
        buckets("tartan.ci.attempt.duration", at(23), [1], 1.0, bounds=(), attributes={"outcome": "b"})
        | {"count": 1e300},
        # Each of these fits, and their sum doesn't.
        buckets("tartan.ci.queue.duration", at(23), [1], 1.0, bounds=()) | {"count": 1.7e308},
        buckets("tartan.ci.queue.duration", at(23), [1], 1.0, bounds=(), project="b") | {"count": 1.7e308},
        buckets("tartan.actor.rpc.duration", at(23), [1], 1.0, bounds=()) | {"count": -1e300},
        total(OUTCOMES, at(23), 1.0), total(OUTCOMES, at(24), 2.0),
    )
    days, problems = world.run(at(25, 2, 23))
    assert len(problems) == 5 and all("2026-12-23" in problem for problem in problems), problems
    assert [(row["metric"], row["total"]) for row in world.rows()] == [(OUTCOMES, 1.0), (OUTCOMES, 2.0)]
    assert world.states()[date(2026, 12, 24)] == VERIFIED


def test_no_service(world):
    world.arrive(total(OUTCOMES, at(23), 1.0, service=None), total(OUTCOMES, at(23), 2.0))
    ok(world.run(at(24, 2, 23)))
    world.arrive(total(OUTCOMES, at(23), 4.0, service=None))
    ok(world.run(at(24, 5)))
    assert {row["service"]: row["total"] for row in world.rows(OUTCOMES)} == {None: 5.0, "tartan-gateway": 2.0}
    assert len(world.rows()) == 2


def test_a_run_that_dies_leaves_the_old_rows(world):
    world.arrive(total(OUTCOMES, at(23), 1.0))
    ok(world.run(at(24, 2, 23)))
    world.arrive(total(OUTCOMES, at(23), 2.0))
    store = summarise.replace_days

    def dies(catalog, name, *rest):
        if name == DAILY:
            raise KeyboardInterrupt
        store(catalog, name, *rest)

    summarise.replace_days = dies
    try:
        world.run(at(24, 5))
        raise AssertionError("it didn't die")
    except KeyboardInterrupt:
        pass
    finally:
        summarise.replace_days = store
    assert world.row(OUTCOMES)["total"] == 1.0
    assert world.states() == {date(2026, 12, 23): summarise.COMPUTED}
    ok(world.run(at(24, 6)))
    assert world.row(OUTCOMES)["total"] == 3.0
    assert world.states() == {date(2026, 12, 23): VERIFIED}


def test_what_is_read_back_is_checked(world):
    world.arrive(total(OUTCOMES, at(23), 1.0))
    store = summarise.replace_days

    def loses(catalog, name, schema, days, rows, *only):
        store(catalog, name, schema, days, [] if name == DAILY else rows, *only)

    summarise.replace_days = loses
    try:
        days, problems = world.run(at(24, 2, 23))
    finally:
        summarise.replace_days = store
    assert "in its raw points" in problems[0], problems
    assert world.states() == {date(2026, 12, 23): summarise.COMPUTED}
    assert summarise.ARRIVED not in world.catalog.load_table(DAILY).properties


def test_a_week_adds_up(world):
    # Any period from the daily rows is the same as from the raw points.
    rng = random.Random(7)
    points = [
        total(OUTCOMES, at(23) + timedelta(minutes=rng.randrange(7 * 1440 - 720)), 1.0,
              attributes={"outcome": rng.choice(["passed", "failed", "cancelled"])})
        for _ in range(500)
    ]
    world.arrive(*points)
    ok(world.run(datetime(2026, 12, 30, 2, 23, tzinfo=timezone.utc)))
    for outcome in ("passed", "failed", "cancelled"):
        raw = sum(1 for p in points if json.loads(p["attributes"])["outcome"] == outcome)
        week = [r["total"] for r in world.rows(OUTCOMES) if json.loads(r["dimensions"])["outcome"] == outcome]
        assert sum(week) == raw
    assert set(world.states().values()) == {VERIFIED}


def test_tables_are_partitioned_by_month(world):
    world.arrive(total(OUTCOMES, at(23), 1.0))
    ok(world.run(at(24, 2, 23)))
    for name in (DAILY, DAYS):
        (field,) = world.catalog.load_table(name).spec().fields
        assert str(field.transform) == "month"


def test_the_list(_world):
    assert len({entry.metric for entry in listed.LISTED}) == len(listed.LISTED)
    assert all(entry.kind in (listed.TOTAL, listed.BUCKETS, listed.LEVEL) for entry in listed.LISTED)
    assert not any(entry.busiest_hour and entry.kind != listed.TOTAL for entry in listed.LISTED)


if __name__ == "__main__":
    for name, test in list(globals().items()):
        if name.startswith("test_"):
            with TemporaryDirectory() as directory:
                test(World(Path(directory)))
            print(f"PASS: {name.removeprefix('test_').replace('_', ' ')}")
