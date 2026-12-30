"""Retention for the telemetry tables in the analytics lake.

Errors are kept 180 days, logs 7, metrics 90 and spans 14. Rows older than that are deleted from the
current snapshot of each table. The catalog's own snapshot expiry (7 days, set
by the observability collector's maintenance task) then removes the snapshots
that still reference them, and with them the data files. So logs are gone from
queries after 7 days and from storage within about 14. Until a snapshot expires
the old rows can still be read by time travel.

Metrics with a daily summary (listed.py) go a whole day at a time, once the summary has been checked
against the raw points again. A day that doesn't match is computed again, and held if it still
doesn't. The summaries themselves are kept for five years.

Requires: CLOUDFLARE_ACCOUNT_ID, BASIN_CATALOG_TOKEN (written to Infisical by
infrastructure.cue).
"""
import sys
from collections import Counter
from datetime import date, datetime, timedelta, timezone

import pyarrow as pa
import pyarrow.compute as pc
from pyiceberg.expressions import And, LessThan, Not

import summarise
from listed import LISTED
from summarise import BUCKET, DAILY, DAYS_SCHEMA, LOCKED, RAW, VERIFIED, commit, midnight
from summarise import DAYS as SUMMARISED

NAMESPACE = "telemetry"
DAYS = {"errors": 180, "logs": 7, "metrics": 90, "spans": 14}
SUMMARY_YEARS = 5


def purge(catalog, namespace, table, days, now=None, only=None):
    """Deletes rows received before now - days, of those that only matches. Returns the cutoff."""
    cutoff = (now or datetime.now(timezone.utc)) - timedelta(days=days)
    expired = LessThan("received_at", cutoff)
    delete(catalog, f"{namespace}.{table}", expired if only is None else And(expired, only))
    return cutoff


def delete(catalog, name, rows):
    commit(lambda: catalog.load_table(name).delete(rows))


def old_days(catalog, now, entries=LISTED):
    """The days over 90 days old that still have raw points of listed metrics."""
    first_kept = (now - timedelta(days=DAYS["metrics"])).date()
    scan = catalog.load_table(RAW).scan(
        row_filter=And(LessThan("observed_at", midnight(first_kept)), summarise.is_listed(entries)),
        selected_fields=("observed_at",),
    )
    days = set()
    for batch in scan.to_arrow_batch_reader():
        days.update(pc.unique(pc.cast(batch["observed_at"], pa.date32())).to_pylist())
    return sorted(days)


def matches(catalog, day, entries=LISTED):
    """Whether a day has a verified summary of exactly the raw points that are there now.

    Each metric is counted by itself, so one that was put on or taken off the list since can't hide
    another that is missing.
    """
    rows = summarise.stored(catalog, SUMMARISED, [day])
    if not rows or any(row["state"] != VERIFIED for row in rows):
        return False
    raw = catalog.load_table(RAW)
    daily = summarise.stored(catalog, DAILY, [day], summarise.is_listed(entries))
    # The last verification may have excluded a metric now back on the list.
    # Compare every listed row, including its form and dimensions, without
    # rewriting a historical summary in the metric's current form.
    expected, _, _, wrong = summarise.aggregate(raw, day, None, entries, previous=daily)
    fields = [field for field in summarise.DAILY_SCHEMA.names if field != "computed_at"]

    def contents(records):
        return Counter(tuple(row[field] for field in fields) for row in records)

    if wrong or contents(expected) != contents(daily):
        return False
    return not summarise.differences(summarise.raw_sums(raw, day, entries), summarise.stored_sums(daily))


def lock(catalog, day):
    rows = summarise.stored(catalog, SUMMARISED, [day])
    summarise.replace_days(catalog, SUMMARISED, DAYS_SCHEMA, [day], [{**row, "state": LOCKED} for row in rows])


def expire_day(catalog, day, now, entries=LISTED):
    """Deletes a day's raw points of listed metrics. Returns why not, if the day is held."""
    if day in summarise.locked_days(catalog):
        # An earlier run stopped before it deleted them, or they arrived since.
        print(f"{day} is locked already: deleting the raw points it has")
    else:
        if not matches(catalog, day, entries):
            problems = summarise.summarise(catalog, [day], now, entries)
            if problems or not matches(catalog, day, entries):
                return f"{day} is held: " + ("; ".join(problems) or "its summary doesn't match its raw points")
        lock(catalog, day)
    delete(catalog, RAW, And(summarise.on(day), summarise.is_listed(entries)))
    return None


def first_summary_kept(today):
    """The oldest day whose summary is kept: the same date five years ago."""
    try:
        return today.replace(year=today.year - SUMMARY_YEARS)
    except ValueError:  # 29 February
        return date(today.year - SUMMARY_YEARS, 3, 1)


def run(catalog, now=None, entries=LISTED):
    """Everything that is due. One failure doesn't stop the rest. Returns what went wrong."""
    now = now or datetime.now(timezone.utc)
    problems = []

    def attempt(what, action):
        try:
            print(f"{what}: {action()}")
        except Exception as error:  # noqa: BLE001 - reported at the end
            problems.append(f"{what}: {error!r}")

    for table, days in DAYS.items():
        name = f"{NAMESPACE}.{table}"
        # A sink creates its table with the first rows.
        if not catalog.table_exists(name):
            print(f"{name}: no such table yet")
            continue

        only = Not(summarise.is_listed(entries)) if name == RAW else None

        def expire(table=table, days=days, only=only):
            cutoff = purge(catalog, NAMESPACE, table, days, now, only)
            return f"deleted rows received before {cutoff.isoformat()}"

        attempt(name, expire)

    if catalog.table_exists(RAW):
        summarise.create_tables(catalog)
        days = []
        attempt("Days of listed metrics that are due", lambda: days.extend(old_days(catalog, now, entries)) or len(days))
        for day in days:
            def expire(day=day):
                held = expire_day(catalog, day, now, entries)
                if held:
                    problems.append(held)
                return "held" if held else "deleted its raw points"

            attempt(f"Listed metrics of {day}", expire)

        kept = first_summary_kept(now.date())
        for name in (DAILY, SUMMARISED):
            attempt(name, lambda name=name: delete(catalog, name, LessThan("day", kept)) or f"kept from {kept}")
    return problems


def main():
    problems = run(summarise.connect())
    if problems:
        sys.exit("\n".join(["Not everything could be deleted:", *problems]))


if __name__ == "__main__":
    main()
