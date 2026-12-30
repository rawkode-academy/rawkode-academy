"""Daily summaries of the listed metrics (listed.py), kept for five years.

telemetry.metrics_daily has a row for each UTC day, metric and set of dimensions, and
telemetry.metrics_days says how complete each day is and whether its summary was checked. Each run
recomputes the days that got raw points since the last successful run, and always the last three.

A day is always computed from all its raw points, never added to. Once retention has deleted a day's
raw points the day is locked, and it is never computed again. Rows of a metric that was taken off the
list are left alone: they are kept as long as the others.

Usage: python3 basin/summarise.py [--all]
--all recomputes every day that still has its raw points, such as after a change to the list.

Requires: CLOUDFLARE_ACCOUNT_ID, BASIN_CATALOG_TOKEN (written to Infisical by infrastructure.cue).
"""
import json
import math
import os
import sys
import time
from collections import Counter, defaultdict
from dataclasses import replace
from datetime import date, datetime, timedelta, timezone

import pyarrow as pa
import pyarrow.compute as pc
from pyiceberg.exceptions import CommitFailedException
from pyiceberg.expressions import And, EqualTo, GreaterThanOrEqual, In, LessThan, NotNull, Or

from listed import BUCKETS, LEVEL, LISTED, STATUS_CLASS, TOTAL

BUCKET = "rawkode-analytics"
RAW, DAILY, DAYS = "telemetry.metrics", "telemetry.metrics_daily", "telemetry.metrics_days"
# The first day with raw metrics.
FIRST_DAY = date(2026, 12, 23)
# The day before today is complete once the last points of it have arrived; the job runs at 02:23.
ALWAYS = 3
# Raw rows can become readable a little after the time in __ingest_ts.
OVERLAP = timedelta(hours=6)
# Table property of DAILY: every raw row that arrived before this is in its day's summary.
ARRIVED = "summaries.arrived-before"
# The largest count a column holds.
MOST = 2**63 - 1
COMPUTED, VERIFIED, LOCKED = "computed", "verified", "locked"

_time = pa.timestamp("us", tz="UTC")
DAILY_SCHEMA = pa.schema([
    pa.field("day", pa.date32(), nullable=False),
    ("project", pa.string()),
    ("service", pa.string()),
    ("environment", pa.string()),
    # Only for servers.
    ("instance", pa.string()),
    ("metric", pa.string()),
    ("kind", pa.string()),
    ("unit", pa.string()),
    # JSON with sorted keys, as in telemetry.metrics.
    ("dimensions", pa.string()),
    # Totals: the day's sum. Buckets: the sum of the observations.
    ("total", pa.float64()),
    ("busiest_hour", pa.float64()),
    # Buckets. bounds and buckets are JSON arrays, as in telemetry.metrics.
    ("count", pa.int64()),
    ("bounds", pa.string()),
    ("buckets", pa.string()),
    ("min", pa.float64()),
    ("max", pa.float64()),
    # How many of the observations came with a minimum and maximum.
    ("count_with_min_max", pa.int64()),
    # Levels: of any one instance. The mean is readings_total / readings.
    ("lowest", pa.float64()),
    ("highest", pa.float64()),
    ("readings_total", pa.float64()),
    ("readings", pa.int64()),
    ("raw_points", pa.int64()),
    ("computed_at", _time),
])
DAYS_SCHEMA = pa.schema([
    pa.field("day", pa.date32(), nullable=False),
    ("project", pa.string()),
    ("service", pa.string()),
    ("environment", pa.string()),
    # In how many of the 24 hours any metric arrived, listed or not. Fewer than 24 is a partial day.
    # Never lowered: unlisted metrics expire before the last time a day can be computed.
    ("hours", pa.int64()),
    # Raw points of listed metrics, each counted once.
    ("raw_points", pa.int64()),
    ("state", pa.string()),
    ("computed_at", _time),
])
RAW_FIELDS = (
    "point_id", "project", "service", "instance", "environment", "metric", "kind", "unit",
    "temporality", "observed_at", "value", "count", "total", "min", "max", "bounds", "buckets",
    "attributes",
)


class WrongForm(Exception):
    """A metric arrived in a form its kind doesn't allow."""


def connect():
    from pyiceberg.catalog.rest import RestCatalog

    account = os.environ["CLOUDFLARE_ACCOUNT_ID"]
    return RestCatalog(
        "telemetry",
        uri=f"https://catalog.cloudflarestorage.com/{account}/{BUCKET}",
        warehouse=f"{account}_{BUCKET}",
        token=os.environ["BASIN_CATALOG_TOKEN"],
    )


def commit(change, attempts=5, wait=5):
    """Runs change, again if another writer, such as a sink or compaction, committed first."""
    for attempt in range(1, attempts + 1):
        try:
            return change()
        except CommitFailedException:
            if attempt == attempts:
                raise
            time.sleep(wait * attempt)


def create_tables(catalog):
    from pyiceberg.transforms import MonthTransform

    for name, schema in ((DAILY, DAILY_SCHEMA), (DAYS, DAYS_SCHEMA)):
        if catalog.table_exists(name):
            continue
        with catalog.create_table_transaction(name, schema=schema) as table, table.update_spec() as spec:
            spec.add_field("day", MonthTransform(), "day_month")


def midnight(day):
    return datetime(day.year, day.month, day.day, tzinfo=timezone.utc)


def on(day):
    """The raw points observed on a day."""
    return And(
        GreaterThanOrEqual("observed_at", midnight(day)),
        LessThan("observed_at", midnight(day + timedelta(days=1))),
    )


def is_listed(entries=LISTED):
    """The raw points, or the daily rows, of listed metrics.

    PyIceberg's delete keeps a row whose service is null, whatever its metric, unless the filter asks
    about null too.
    """
    anywhere = [entry.metric for entry in entries if entry.service is None]
    terms = [In("metric", anywhere)] if anywhere else []
    terms += [
        And(EqualTo("metric", entry.metric), NotNull("service"), EqualTo("service", entry.service))
        for entry in entries
        if entry.service is not None
    ]
    return terms[0] if len(terms) == 1 else Or(*terms)


def compact(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":"))


def dimensions_of(entry, attributes):
    all_of = json.loads(attributes) if attributes else {}
    kept = {}
    for key in entry.dimensions:
        if key == STATUS_CLASS:
            status = all_of.get("http.response.status_code")
            value = f"{int(status) // 100}xx" if status else None
        else:
            value = all_of.get(key)
        if value is not None:
            kept[key] = value
    return compact(kept)


def check_form(entry, kind, temporality):
    if entry.kind == TOTAL:
        ok = kind == "sum" and temporality == "delta"
    elif entry.kind == BUCKETS:
        ok = kind == "histogram" and temporality == "delta"
    elif entry.running_total:
        ok = kind == "sum" and temporality == "cumulative"
    else:
        ok = kind == "gauge"
    if not ok:
        raise WrongForm(f"{entry.metric} is listed as {entry.kind} and arrived as {temporality} {kind}")


class Group:
    """The points of one row. Sums are taken at the end with fsum, so their order doesn't matter."""

    def __init__(self):
        self.points = 0
        self.sums = []
        self.hours = defaultdict(list)
        self.count = 0
        self.with_min_max = 0
        self.lowest = self.highest = None
        self.buckets = None

    def span(self, low, high):
        self.lowest = low if self.lowest is None else min(self.lowest, low)
        self.highest = high if self.highest is None else max(self.highest, high)

    def add(self, entry, point):
        self.points += 1
        if entry.kind == TOTAL:
            self.sums.append(point["value"])
            if entry.busiest_hour:
                self.hours[point["observed_at"].hour].append(point["value"])
        elif entry.kind == LEVEL:
            self.sums.append(point["value"])
            self.span(point["value"], point["value"])
        else:
            self.sums.append(point["total"] or 0.0)
            count = int(point["count"])
            if count < 0:
                raise ValueError(f"a count of {count}")
            self.count += count
            if point["min"] is not None and point["max"] is not None:
                self.with_min_max += count
                self.span(point["min"], point["max"])
            buckets = json.loads(point["buckets"])
            if self.buckets is None:
                self.buckets = buckets
            else:
                self.buckets = [a + b for a, b in zip(self.buckets, buckets, strict=True)]

    def row(self, entry):
        total = math.fsum(self.sums)
        if self.count > MOST:
            raise OverflowError(f"a count of {self.count}")
        if entry.kind == TOTAL:
            hours = [math.fsum(values) for values in self.hours.values()]
            return {"total": total, "busiest_hour": max(hours) if hours else None}
        if entry.kind == LEVEL:
            return {
                "lowest": self.lowest,
                "highest": self.highest,
                "readings_total": total,
                "readings": self.points,
            }
        return {
            "total": total,
            "count": self.count,
            "buckets": compact(self.buckets),
            "min": self.lowest,
            "max": self.highest,
            "count_with_min_max": self.with_min_max,
        }


def read_points(raw, day, entries=LISTED):
    """Yields each raw point of a listed metric on a day once."""
    seen = set()
    scan = raw.scan(row_filter=And(on(day), is_listed(entries)), selected_fields=RAW_FIELDS)
    for batch in scan.to_arrow_batch_reader():
        for point in batch.to_pylist():
            if point["point_id"] not in seen:
                seen.add(point["point_id"])
                yield point


def hours_with_data(raw, day):
    """In which hours of a day each source sent anything."""
    hours = defaultdict(set)
    fields = ("project", "service", "environment", "observed_at")
    for batch in raw.scan(row_filter=on(day), selected_fields=fields).to_arrow_batch_reader():
        table = pa.Table.from_batches([batch])
        hour = pc.hour(table["observed_at"])
        table = table.drop_columns(["observed_at"]).append_column("hour", hour)
        for row in table.group_by(["project", "service", "environment", "hour"]).aggregate([]).to_pylist():
            hours[row["project"], row["service"], row["environment"]].add(row["hour"])
    return hours


def source_order(source):
    return tuple(part or "" for part in source)


def aggregate(raw, day, now, entries, previous=()):
    """Group listed points for a daily run, or to check previously stored rows."""
    earlier = {row["metric"]: row for row in previous}
    by_name = {entry.metric: entry for entry in entries}
    groups = defaultdict(Group)
    points, per_metric = Counter(), Counter()
    wrong = {}
    for point in read_points(raw, day, entries):
        source = point["project"], point["service"], point["environment"]
        points[source] += 1
        per_metric[point["metric"]] += 1
        entry = by_name[point["metric"]]
        old = earlier.pop(entry.metric, None)
        if old and old["kind"] != entry.kind:
            # A verified total can predate a switch to a level, or vice versa.
            # A level's original encoding (gauge or cumulative sum) isn't stored.
            # Use the first point's encoding and require the rest to agree.
            entry = replace(
                entry, kind=old["kind"], busiest_hour=old["busiest_hour"] is not None,
                running_total=point["kind"] == "sum",
            )
            by_name[entry.metric] = entry
        try:
            check_form(entry, point["kind"], point["temporality"])
            key = (
                *source,
                point["instance"] if entry.by_instance else "",
                entry.metric,
                point["unit"],
                dimensions_of(entry, point["attributes"]),
                compact(json.loads(point["bounds"])) if entry.kind == BUCKETS else None,
            )
            groups[key].add(entry, point)
        except WrongForm as error:
            wrong[entry.metric] = str(error)
        except (TypeError, ValueError, OverflowError) as error:
            wrong[entry.metric] = f"{entry.metric} has a point that can't be read: {error}"

    daily = []
    for key in sorted(groups, key=source_order):
        project, service, environment, instance, metric, unit, dimensions, bounds = key
        if metric in wrong:
            continue
        entry = by_name[metric]
        try:
            values = groups[key].row(entry)
        except (TypeError, OverflowError) as error:
            wrong[metric] = f"{metric} can't be added up: {error}"
            continue
        row = dict.fromkeys(DAILY_SCHEMA.names)
        row.update(
            day=day, project=project, service=service, environment=environment, instance=instance,
            metric=metric, kind=entry.kind, unit=unit, dimensions=dimensions, bounds=bounds,
            raw_points=groups[key].points, computed_at=now, **values,
        )
        daily.append(row)
    # An earlier group of a metric may have been fine.
    return [row for row in daily if row["metric"] not in wrong], points, per_metric, wrong


def compute(raw, day, now, entries=LISTED):
    """The rows of a day in both tables, its raw points per metric, and what was wrong with it."""
    daily, points, per_metric, wrong = aggregate(raw, day, now, entries)
    hours = hours_with_data(raw, day)
    days = [
        {
            "day": day, "project": source[0], "service": source[1], "environment": source[2],
            "hours": len(hours[source]), "raw_points": points[source], "state": COMPUTED,
            "computed_at": now,
        }
        for source in sorted(hours, key=source_order)
    ]
    return daily, days, per_metric, wrong


def rows_of(days, only=None):
    of_days = In("day", list(days))
    return of_days if only is None else And(of_days, only)


def replace_days(catalog, name, schema, days, rows, only=None):
    """Puts rows in place of those a table has for days, or of the ones only matches, in one commit."""
    data = pa.Table.from_pylist(rows, schema=schema)

    def change():
        catalog.load_table(name).overwrite(data, overwrite_filter=rows_of(days, only))

    commit(change)


def stored(catalog, name, days=None, only=None):
    table = catalog.load_table(name)
    scan = table.scan(row_filter=rows_of(days, only)) if days is not None else table.scan()
    return scan.to_arrow().to_pylist()


def points_per_metric(rows):
    """How many raw points the daily rows of each metric were computed from."""
    points = Counter()
    for row in rows:
        points[row["metric"]] += row["raw_points"]
    return points


def locked_days(catalog):
    scan = catalog.load_table(DAYS).scan(row_filter=EqualTo("state", LOCKED), selected_fields=("day",))
    return set(scan.to_arrow()["day"].to_pylist())


def whole(number):
    """A count as an integer. One that is too large for a float equals nothing."""
    return int(number) if math.isfinite(number) else math.nan


def raw_sums(raw, day, entries=LISTED):
    """What a day's summary must add up to, worked out apart from compute()."""
    fields = ("point_id", "metric", "value", "count", "total")
    table = raw.scan(row_filter=And(on(day), is_listed(entries)), selected_fields=fields).to_arrow()
    once = table.group_by(["point_id", "metric"]).aggregate([("value", "max"), ("count", "max"), ("total", "max")])
    sums = once.group_by("metric").aggregate([
        ("point_id", "count"), ("value_max", "sum"), ("count_max", "sum"), ("total_max", "sum"),
    ])
    return {
        row["metric"]: (
            row["point_id_count"],
            whole(row["count_max_sum"] or 0),
            (row["value_max_sum"] or 0.0) + (row["total_max_sum"] or 0.0),
        )
        for row in sums.to_pylist()
    }


def add_up(values):
    """The sum, or NaN, which equals nothing, if it is too large."""
    try:
        return math.fsum(values)
    except OverflowError:
        return math.nan


def stored_sums(rows):
    sums = defaultdict(lambda: [0, 0, []])
    for row in rows:
        of = sums[row["metric"]]
        of[0] += row["raw_points"]
        of[1] += row["count"] or 0
        of[2].append(row["readings_total"] if row["kind"] == LEVEL else row["total"])
    return {metric: (points, count, add_up(total)) for metric, (points, count, total) in sums.items()}


def differences(expected, found):
    """In which metrics a summary isn't what the raw points say, and how."""
    wrong = {}
    for metric in sorted(expected.keys() | found.keys()):
        a, b = expected.get(metric, (0, 0, 0.0)), found.get(metric, (0, 0, 0.0))
        if a[:2] != b[:2] or not math.isclose(a[2], b[2], rel_tol=1e-9, abs_tol=1e-9):
            wrong[metric] = f"{metric} has {b} in its summary and {a} in its raw points"
    return wrong


def keep_hours(sources, before, now):
    """Raises the hours of a day's sources to what they had before, and keeps those with no points left."""
    had = {(row["project"], row["service"], row["environment"]): row for row in before}
    for row in sources:
        old = had.pop((row["project"], row["service"], row["environment"]), None)
        row["hours"] = max(row["hours"], old["hours"] if old else 0)
    gone = [{**row, "raw_points": 0, "state": COMPUTED, "computed_at": now} for row in had.values()]
    return sources + gone


def summarise(catalog, days, now, entries=LISTED):
    """Computes days, stores them, reads them back and marks the good ones verified.

    Returns what went wrong. A locked day is refused, and so is one where a listed metric has fewer
    raw points than its summary was computed from, because some of them must have been deleted.
    """
    problems = []
    locked = locked_days(catalog)
    raw = catalog.load_table(RAW)
    listed = is_listed(entries)
    before, sources_before = defaultdict(list), defaultdict(list)
    if days:
        for row in stored(catalog, DAILY, days, listed):
            before[row["day"]].append(row)
        for row in stored(catalog, DAYS, days):
            sources_before[row["day"]].append(row)
    daily_rows, days_rows, unverified, expected = [], [], set(), {}
    computed = []
    for day in sorted(days):
        if day in locked:
            problems.append(f"{day} is locked: its raw points were deleted")
            continue
        daily, sources, points, wrong = compute(raw, day, now, entries)
        known = points_per_metric(before[day])
        fewer = [metric for metric in sorted(known) if points[metric] < known[metric]]
        if fewer:
            problems += [
                f"{day} has {points[metric]} raw points of {metric}, fewer than the "
                f"{known[metric]} of its summary"
                for metric in fewer
            ]
            continue
        # Checked before anything is written, so that bad points can't replace good rows.
        sums = raw_sums(raw, day, entries)
        wrong = differences(sums, stored_sums(daily)) | wrong
        if wrong:
            problems += [f"{day}: {error}" for error in wrong.values()]
            unverified.add(day)
            # The rows such a metric had were good.
            daily = [row for row in daily if row["metric"] not in wrong]
            daily += [row for row in before[day] if row["metric"] in wrong]
        computed.append(day)
        expected[day] = sums
        daily_rows += daily
        days_rows += keep_hours(sources, sources_before[day], now)
    if not computed:
        return problems

    # No day counts as verified while its rows are being replaced.
    replace_days(catalog, DAYS, DAYS_SCHEMA, computed, days_rows)
    replace_days(catalog, DAILY, DAILY_SCHEMA, computed, daily_rows, listed)
    back = defaultdict(list)
    for row in stored(catalog, DAILY, computed, listed):
        back[row["day"]].append(row)
    for day in computed:
        if day in unverified:
            continue
        lost = differences(expected[day], stored_sums(back[day]))
        if lost:
            problems += [f"{day}: {error}" for error in lost.values()]
            unverified.add(day)
    for row in days_rows:
        if row["day"] not in unverified:
            row["state"] = VERIFIED
    replace_days(catalog, DAYS, DAYS_SCHEMA, computed, days_rows)
    return problems


def days_touched(raw, since):
    """The days that raw rows which arrived since then belong to."""
    days = set()
    scan = raw.scan(row_filter=GreaterThanOrEqual("__ingest_ts", since), selected_fields=("observed_at",))
    for batch in scan.to_arrow_batch_reader():
        dates = pc.cast(batch["observed_at"], pa.date32())
        days.update(pc.unique(dates).to_pylist())
    return days


def run(catalog, now=None, everything=False, entries=LISTED):
    """One run of the job. Returns the days it computed and what went wrong."""
    now = now or datetime.now(timezone.utc)
    create_tables(catalog)
    today = now.date()
    arrived = catalog.load_table(DAILY).properties.get(ARRIVED)
    if everything or arrived is None:
        days = {FIRST_DAY + timedelta(days=n) for n in range((today - FIRST_DAY).days)}
    else:
        since = datetime.fromisoformat(arrived) - OVERLAP
        days = days_touched(catalog.load_table(RAW), since)
        days |= {today - timedelta(days=n) for n in range(1, ALWAYS + 1)}
    days = {day for day in days if FIRST_DAY <= day < today}
    late = sorted(days & locked_days(catalog))
    for day in late:
        print(f"{day} is locked: points that arrived for it since are left out")
    days -= set(late)
    problems = summarise(catalog, days, now, entries)
    if not problems:
        def record():
            with catalog.load_table(DAILY).transaction() as change:
                change.set_properties({ARRIVED: now.isoformat()})

        commit(record)
    return sorted(days), problems


def main():
    days, problems = run(connect(), everything="--all" in sys.argv[1:])
    print(f"Computed {', '.join(map(str, days)) or 'no days'}")
    if problems:
        sys.exit("\n".join(["Some days aren't verified:", *problems]))


if __name__ == "__main__":
    main()
