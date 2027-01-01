#!/usr/bin/env python3
"""Guarded drop for the empty legacy 16-column telemetry.errors Iceberg table.

Runs only via the manual Tartan `drop-empty-errors` pipeline on main while
telemetry_errors_sink and telemetry_errors_pipeline are absent from
infrastructure.cue. Fails closed unless telemetry.errors still lacks all new
19-column fields and is proven empty across snapshots and a live scan.

Requires: CLOUDFLARE_ACCOUNT_ID, BASIN_CATALOG_TOKEN (written to Infisical by
infrastructure.cue).
"""
from collections.abc import Mapping
import inspect
import json
import os
import re
import sys

BUCKET = "rawkode-analytics"
TABLE = "telemetry.errors"
NEW_SCHEMA_COLUMNS = frozenset({"span_id", "service", "http_status"})
COUNT_KEYS = ("total-records", "total-data-files")
ACCOUNT_ID_RE = re.compile(r"^[a-f0-9]{32}$")
UINT_RE = re.compile(r"^[0-9]+$")


class RefusalError(RuntimeError):
    """Raised when any fail-closed safety guard refuses to drop the table."""


def connect():
    from pyiceberg.catalog.rest import RestCatalog

    account = os.environ.get("CLOUDFLARE_ACCOUNT_ID", "")
    if not ACCOUNT_ID_RE.fullmatch(account):
        raise RefusalError("invalid or missing CLOUDFLARE_ACCOUNT_ID")

    token = os.environ.get("BASIN_CATALOG_TOKEN", "")
    if not token:
        raise RefusalError("missing BASIN_CATALOG_TOKEN")
    if any(ord(ch) < 32 or ord(ch) == 127 for ch in token):
        raise RefusalError("invalid control character in BASIN_CATALOG_TOKEN")

    return RestCatalog(
        "telemetry",
        uri=f"https://catalog.cloudflarestorage.com/{account}/{BUCKET}",
        warehouse=f"{account}_{BUCKET}",
        token=token,
    )


def _parse_non_negative_int(value):
    if isinstance(value, bool) or value is None:
        return None
    if isinstance(value, int):
        return value if value >= 0 else None
    if isinstance(value, str) and UINT_RE.fullmatch(value):
        return int(value)
    return None


def _assert_snapshot_empty(snapshot, label, *, require_counts: bool):
    summary = getattr(snapshot, "summary", None)
    if not isinstance(summary, Mapping):
        raise RefusalError(f"{label} is missing a mapping summary")

    for key in COUNT_KEYS:
        if key not in summary:
            if require_counts:
                raise RefusalError(f"{label} is missing summary count {key!r}")
            continue
        parsed = _parse_non_negative_int(summary.get(key))
        if parsed is None:
            raise RefusalError(f"{label} has unparseable summary count {key!r}")
        if parsed > 0:
            raise RefusalError(f"{label} reports non-zero {key}={parsed}")


def _drop_without_purge(catalog, table_name):
    sig = inspect.signature(catalog.drop_table)
    if "purge_requested" in sig.parameters:
        catalog.drop_table(table_name, purge_requested=False)
    else:
        catalog.drop_table(table_name)


def drop_empty_errors(catalog):
    """Drop telemetry.errors only if absent->noop or legacy 16-col and empty."""
    if not catalog.table_exists(TABLE):
        return {"table": TABLE, "action": "noop", "reason": "table_absent"}

    table = catalog.load_table(TABLE)
    columns = sorted(field.name for field in table.schema().fields)
    present_new = sorted(NEW_SCHEMA_COLUMNS.intersection(columns))
    if present_new:
        raise RefusalError(
            f"{TABLE} already contains new schema column(s): {', '.join(present_new)}"
        )

    for index, snapshot in enumerate(table.snapshots()):
        _assert_snapshot_empty(snapshot, f"snapshot[{index}]", require_counts=False)

    current = table.current_snapshot()
    if current is not None:
        _assert_snapshot_empty(current, "current_snapshot", require_counts=True)

    arrow = table.scan(limit=1).to_arrow()
    if arrow.num_rows > 0:
        raise RefusalError(f"{TABLE} scan returned {arrow.num_rows} row(s)")

    _drop_without_purge(catalog, TABLE)
    if catalog.table_exists(TABLE):
        raise RefusalError(f"{TABLE} still exists after drop_table")

    return {"table": TABLE, "action": "dropped", "legacy_columns": columns}


def main():
    try:
        result = drop_empty_errors(connect())
    except RefusalError as exc:
        print(
            json.dumps(
                {"table": TABLE, "action": "refused", "reason": str(exc)},
                separators=(",", ":"),
            ),
            file=sys.stderr,
        )
        sys.exit(1)

    print(json.dumps(result, separators=(",", ":")))


if __name__ == "__main__":
    main()
