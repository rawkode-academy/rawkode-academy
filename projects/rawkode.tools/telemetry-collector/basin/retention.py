"""Retention for the telemetry lake.

Errors are kept 180 days and logs 7. Rows older than that are deleted from the
current snapshot of each table; Cloudflare's snapshot expiry (configured below)
then removes the snapshots that still reference them, and with them the data
files. Until a snapshot expires the old rows can still be read by time travel,
which is why the expiry age is short.

Requires: CLOUDFLARE_ACCOUNT_ID, BASIN_CATALOG_TOKEN (written to Infisical by
infrastructure.cue).
"""
import json
import os
import urllib.request
from datetime import datetime, timedelta, timezone

from pyiceberg.expressions import LessThan

BUCKET = "rawkode-observability"
NAMESPACES = ["staging"]  # add "production" with its collector
DAYS = {"errors": 180, "logs": 7}
# A deleted row's data file lives until every snapshot that references it has
# expired. Keep a couple of days of history for recovery, no more.
SNAPSHOT_MAX_AGE = "2d"
MIN_SNAPSHOTS = 3


def purge(catalog, namespace, table, days, now=None):
    """Deletes rows received before now - days. Returns the cutoff used."""
    cutoff = (now or datetime.now(timezone.utc)) - timedelta(days=days)
    tbl = catalog.load_table(f"{namespace}.{table}")
    tbl.delete(LessThan("received_at", cutoff))
    return cutoff


def maintenance_request(account, bucket=BUCKET):
    url = f"https://api.cloudflare.com/client/v4/accounts/{account}/r2-catalog/{bucket}/maintenance-configs"
    body = {
        "compaction": {"state": "enabled", "target_size_mb": "128"},
        "snapshot_expiration": {
            "state": "enabled",
            "max_snapshot_age": SNAPSHOT_MAX_AGE,
            "min_snapshots_to_keep": MIN_SNAPSHOTS,
        },
    }
    return url, body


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
    for namespace in NAMESPACES:
        for table, days in DAYS.items():
            cutoff = purge(catalog, namespace, table, days)
            print(f"{namespace}.{table}: deleted rows received before {cutoff.isoformat()}")

    url, body = maintenance_request(account)
    request = urllib.request.Request(
        url,
        data=json.dumps(body).encode(),
        headers={"Authorization": f"Bearer {token}", "Content-Type": "application/json"},
        method="POST",
    )
    with urllib.request.urlopen(request) as response:
        print("maintenance configured:", response.status)


if __name__ == "__main__":
    main()
