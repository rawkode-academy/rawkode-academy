"""Retention for the telemetry tables in the analytics lake.

Errors are kept 180 days, logs 7, metrics 90 and spans 14. Rows older than that are deleted from the
current snapshot of each table. The catalog's own snapshot expiry (7 days, set
by the observability collector's maintenance task) then removes the snapshots
that still reference them, and with them the data files. So logs are gone from
queries after 7 days and from storage within about 14. Until a snapshot expires
the old rows can still be read by time travel.

Requires: CLOUDFLARE_ACCOUNT_ID, BASIN_CATALOG_TOKEN (written to Infisical by
infrastructure.cue).
"""
import os
from datetime import datetime, timedelta, timezone

from pyiceberg.expressions import LessThan

BUCKET = "rawkode-analytics"
NAMESPACE = "telemetry"
DAYS = {"errors": 180, "logs": 7, "metrics": 90, "spans": 14}


def purge(catalog, namespace, table, days, now=None):
    """Deletes rows received before now - days. Returns the cutoff used."""
    cutoff = (now or datetime.now(timezone.utc)) - timedelta(days=days)
    tbl = catalog.load_table(f"{namespace}.{table}")
    tbl.delete(LessThan("received_at", cutoff))
    return cutoff


def main():
    from pyiceberg.catalog.rest import RestCatalog

    account = os.environ["CLOUDFLARE_ACCOUNT_ID"]
    token = os.environ["BASIN_CATALOG_TOKEN"]
    catalog = RestCatalog(
        "telemetry",
        uri=f"https://catalog.cloudflarestorage.com/{account}/{BUCKET}",
        warehouse=f"{account}_{BUCKET}",
        token=token,
    )
    for table, days in DAYS.items():
        # A sink creates its table with the first rows.
        if not catalog.table_exists(f"{NAMESPACE}.{table}"):
            print(f"{NAMESPACE}.{table}: no such table yet")
            continue
        cutoff = purge(catalog, NAMESPACE, table, days)
        print(f"{NAMESPACE}.{table}: deleted rows received before {cutoff.isoformat()}")


if __name__ == "__main__":
    main()
