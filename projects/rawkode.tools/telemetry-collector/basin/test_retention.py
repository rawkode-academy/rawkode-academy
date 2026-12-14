"""Disposable SQLite catalog and local files. No Cloudflare credentials.

Proves what the retention task controls: the 180 and 7 day cutoffs, that a row
exactly at the cutoff survives, that a table with nothing expired is left
alone, and that appends and reads continue afterwards. Snapshot expiry and
file cleanup are Cloudflare's and are checked on staging, not here.
"""
from datetime import datetime, timedelta, timezone
from pathlib import Path
from tempfile import TemporaryDirectory

import pyarrow as pa
from pyiceberg.catalog.sql import SqlCatalog

import retention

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
    catalog.create_namespace("staging")
    for name in ("errors", "logs"):
        catalog.create_table(f"staging.{name}", schema=SCHEMA)
    now = datetime(2026, 12, 14, 12, 0, tzinfo=timezone.utc)
    second = timedelta(seconds=1)

    # Mixed ages in one file, so the delete has to rewrite it.
    for name, days in retention.DAYS.items():
        cutoff = now - timedelta(days=days)
        append(catalog, f"staging.{name}", [
            ("old", cutoff - second),
            ("edge", cutoff),
            ("new", now - second),
        ])

    assert retention.purge(catalog, "staging", "errors", 180, now) == now - timedelta(days=180)
    assert retention.purge(catalog, "staging", "logs", 7, now) == now - timedelta(days=7)
    assert table_ids(catalog, "staging.errors") == ["edge", "new"]
    assert table_ids(catalog, "staging.logs") == ["edge", "new"]

    # Nothing left to delete: a second run changes nothing.
    snapshots = len(catalog.load_table("staging.logs").snapshots())
    retention.purge(catalog, "staging", "logs", 7, now)
    assert table_ids(catalog, "staging.logs") == ["edge", "new"]
    assert len(catalog.load_table("staging.logs").snapshots()) in (snapshots, snapshots + 1)

    # Writes and reads keep working.
    append(catalog, "staging.logs", [("later", now)])
    assert table_ids(catalog, "staging.logs") == ["edge", "later", "new"]

    # The 180 day table is not touched by the 7 day cutoff.
    append(catalog, "staging.errors", [("eight-days", now - timedelta(days=8))])
    retention.purge(catalog, "staging", "logs", 7, now)
    assert "eight-days" in table_ids(catalog, "staging.errors")

    url, body = retention.maintenance_request("acct")
    assert url.endswith("/accounts/acct/r2-catalog/rawkode-observability/maintenance-configs")
    assert body["snapshot_expiration"]["max_snapshot_age"] == "2d"
    assert retention.DAYS == {"errors": 180, "logs": 7}
    print("PASS: 180 and 7 day cutoffs, boundary row kept, idempotent, writes continue")


if __name__ == "__main__":
    with TemporaryDirectory() as directory:
        verify(Path(directory))
