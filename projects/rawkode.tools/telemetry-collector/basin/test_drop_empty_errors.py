"""Unit tests for basin/drop_empty_errors.py using a local SQLite Iceberg catalog."""
from datetime import datetime, timezone
import os
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
from unittest import mock

import pyarrow as pa
from pyiceberg.catalog.sql import SqlCatalog

import drop_empty_errors
from drop_empty_errors import RefusalError, TABLE, connect, drop_empty_errors as run_drop

LEGACY_16_SCHEMA = pa.schema([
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
    ("method", pa.string()),
    ("url_path", pa.string()),
    ("frames", pa.string()),
])

NEW_19_SCHEMA = pa.schema([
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


class RestCatalogSpy:
    """Wraps SqlCatalog with RestCatalog.drop_table(identifier, purge_requested=False)."""

    def __init__(self, inner):
        self._inner = inner
        self.drop_calls = []
        self.purge_calls = []

    def table_exists(self, identifier):
        return self._inner.table_exists(identifier)

    def load_table(self, identifier):
        return self._inner.load_table(identifier)

    def drop_table(self, identifier, purge_requested: bool = False):
        self.drop_calls.append((identifier, purge_requested))
        self._inner.drop_table(identifier)

    def purge_table(self, identifier):
        self.purge_calls.append(identifier)
        raise AssertionError("purge_table must never be called")


def make_catalog(root: Path):
    catalog = SqlCatalog("test", uri="sqlite:///:memory:", warehouse=root.as_uri())
    catalog.create_namespace("telemetry")
    return catalog


def sample_legacy_row():
    now = datetime(2027, 1, 1, 12, 0, tzinfo=timezone.utc)
    return {
        "event_id": "evt-1",
        "project": "star-catcher",
        "environment": "staging",
        "release": "1.0.0",
        "platform": "javascript",
        "level": "error",
        "handled": False,
        "occurred_at": now,
        "received_at": now,
        "exception_type": "Error",
        "exception_value": "boom",
        "fingerprint": "a" * 32,
        "trace_id": "b" * 32,
        "method": "GET",
        "url_path": "/api/:id",
        "frames": "[]",
    }


def make_fake_catalog(columns, *, snapshots=(), current=None, scan_rows=0):
    calls = []

    class FakeScan:
        def to_arrow(self):
            return SimpleNamespace(num_rows=scan_rows)

    class FakeTable:
        def schema(self):
            return SimpleNamespace(fields=[SimpleNamespace(name=c) for c in columns])

        def snapshots(self):
            return list(snapshots)

        def current_snapshot(self):
            return current

        def scan(self, limit=None):
            assert limit == 1
            return FakeScan()

    class FakeCatalog:
        def table_exists(self, identifier):
            assert identifier == TABLE
            return True

        def load_table(self, identifier):
            assert identifier == TABLE
            return FakeTable()

        def drop_table(self, identifier, purge_requested: bool = False):
            calls.append((identifier, purge_requested))

    return FakeCatalog(), calls


def expect_refused(fn, substring):
    try:
        fn()
    except RefusalError as exc:
        assert substring in str(exc), f"{substring!r} not in {str(exc)!r}"
    else:
        raise AssertionError(f"Expected RefusalError containing {substring!r}")


def test_absent_table_is_noop():
    with TemporaryDirectory() as tmp:
        catalog = make_catalog(Path(tmp))
        spy = RestCatalogSpy(catalog)
        result = run_drop(spy)
        assert result == {"table": TABLE, "action": "noop", "reason": "table_absent"}
        assert spy.drop_calls == []
        assert spy.purge_calls == []
    print("PASS: absent table is noop")


def test_legacy_16col_empty_table_drops_without_purge():
    with TemporaryDirectory() as tmp:
        catalog = make_catalog(Path(tmp))
        catalog.create_table(TABLE, schema=LEGACY_16_SCHEMA)
        spy = RestCatalogSpy(catalog)
        result = run_drop(spy)
        assert result["table"] == TABLE
        assert result["action"] == "dropped"
        assert len(result["legacy_columns"]) == 16
        assert not catalog.table_exists(TABLE)
        assert spy.drop_calls == [(TABLE, False)]
        assert spy.purge_calls == []

    # Direct SqlCatalog compatibility (drop_table without purge_requested kwarg).
    with TemporaryDirectory() as tmp:
        catalog = make_catalog(Path(tmp))
        catalog.create_table(TABLE, schema=LEGACY_16_SCHEMA)
        result = run_drop(catalog)
        assert result["action"] == "dropped"
        assert not catalog.table_exists(TABLE)
    print("PASS: legacy 16-column empty table drops with purge_requested=False")


def test_refuses_19col_and_partial_new_schema():
    with TemporaryDirectory() as tmp:
        catalog = make_catalog(Path(tmp))
        catalog.create_table(TABLE, schema=NEW_19_SCHEMA)
        spy = RestCatalogSpy(catalog)
        expect_refused(lambda: run_drop(spy), "new schema column")
        assert catalog.table_exists(TABLE)
        assert spy.drop_calls == []

    partial_schema = LEGACY_16_SCHEMA.append(pa.field("span_id", pa.string()))
    with TemporaryDirectory() as tmp:
        catalog = make_catalog(Path(tmp))
        catalog.create_table(TABLE, schema=partial_schema)
        spy = RestCatalogSpy(catalog)
        expect_refused(lambda: run_drop(spy), "span_id")
        assert catalog.table_exists(TABLE)
        assert spy.drop_calls == []
    print("PASS: refuses 19-column and partial new-schema tables")


def test_refuses_non_empty_legacy_table():
    with TemporaryDirectory() as tmp:
        catalog = make_catalog(Path(tmp))
        table = catalog.create_table(TABLE, schema=LEGACY_16_SCHEMA)
        table.append(pa.Table.from_pylist([sample_legacy_row()], schema=LEGACY_16_SCHEMA))
        spy = RestCatalogSpy(catalog)
        expect_refused(lambda: run_drop(spy), "non-zero total-records")
        assert catalog.table_exists(TABLE)
        assert spy.drop_calls == []
    print("PASS: refuses non-empty legacy 16-column table")


def test_snapshot_summary_and_scan_fail_closed_guards():
    legacy_cols = list(LEGACY_16_SCHEMA.names)

    # Active snapshot with empty summary dict.
    cat, calls = make_fake_catalog(
        legacy_cols,
        snapshots=[SimpleNamespace(summary={})],
        current=SimpleNamespace(summary={}),
    )
    expect_refused(lambda: run_drop(cat), "missing summary count")
    assert calls == []

    # Active snapshot with unparseable count.
    bad_summary = {"total-records": "abc", "total-data-files": "0"}
    cat, calls = make_fake_catalog(
        legacy_cols,
        snapshots=[SimpleNamespace(summary=bad_summary)],
        current=SimpleNamespace(summary=bad_summary),
    )
    expect_refused(lambda: run_drop(cat), "unparseable summary count")
    assert calls == []

    # Active snapshot with summary = None.
    cat, calls = make_fake_catalog(
        legacy_cols,
        snapshots=[SimpleNamespace(summary=None)],
        current=SimpleNamespace(summary=None),
    )
    expect_refused(lambda: run_drop(cat), "missing a mapping summary")
    assert calls == []

    # Historical snapshot with non-zero counts even when current_snapshot is None.
    cat, calls = make_fake_catalog(
        legacy_cols,
        snapshots=[SimpleNamespace(summary={"total-records": "1", "total-data-files": "1"})],
        current=None,
    )
    expect_refused(lambda: run_drop(cat), "non-zero total-records")
    assert calls == []

    # Scan fallback catches row even if active snapshot reports zeros.
    zero_summary = {"total-records": "0", "total-data-files": "0"}
    cat, calls = make_fake_catalog(
        legacy_cols,
        snapshots=[SimpleNamespace(summary=zero_summary)],
        current=SimpleNamespace(summary=zero_summary),
        scan_rows=1,
    )
    expect_refused(lambda: run_drop(cat), "scan returned 1 row")
    assert calls == []
    print("PASS: snapshot summary and scan guards fail closed")


def test_env_validation_never_leaks_token():
    canary = "canary_catalog_token_never_leak_7e3b9d"
    for label, env_vars in [
        ("missing account", {"BASIN_CATALOG_TOKEN": canary}),
        ("bad account", {"CLOUDFLARE_ACCOUNT_ID": "not-hex", "BASIN_CATALOG_TOKEN": canary}),
        ("missing token", {"CLOUDFLARE_ACCOUNT_ID": "0aeb879de8e3cdde5fb3d413025222ce"}),
        (
            "control char in token",
            {"CLOUDFLARE_ACCOUNT_ID": "0aeb879de8e3cdde5fb3d413025222ce", "BASIN_CATALOG_TOKEN": f"{canary}\nX"},
        ),
    ]:
        with mock.patch.dict(os.environ, env_vars, clear=True):
            try:
                connect()
            except RefusalError as exc:
                assert canary not in str(exc), f"{label} leaked token"
            else:
                raise AssertionError(f"Expected RefusalError for {label}")
    assert drop_empty_errors.TABLE == "telemetry.errors"
    print("PASS: env validation rejects bad inputs without leaking token")


def main():
    test_absent_table_is_noop()
    test_legacy_16col_empty_table_drops_without_purge()
    test_refuses_19col_and_partial_new_schema()
    test_refuses_non_empty_legacy_table()
    test_snapshot_summary_and_scan_fail_closed_guards()
    test_env_validation_never_leaks_token()


if __name__ == "__main__":
    main()
