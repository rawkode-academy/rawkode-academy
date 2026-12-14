"""Disposable SQLite + local files only. No Cloudflare credentials or catalog."""
from datetime import datetime, timedelta, timezone
from pathlib import Path
from tempfile import TemporaryDirectory

import pyarrow as pa
from pyiceberg.catalog.sql import SqlCatalog
from pyiceberg.expressions import LessThan


def verify(root: Path, days: int = 30):
    catalog = SqlCatalog("test", uri="sqlite:///:memory:", warehouse=root.as_uri())
    catalog.create_namespace("errors")
    schema = pa.schema([
        ("event_id", pa.string()),
        ("received_at", pa.timestamp("us", tz="UTC")),
    ])
    table = catalog.create_table("errors.events_v1", schema=schema)
    cutoff = datetime.now(timezone.utc) - timedelta(days=days)

    def ids(snapshot=None):
        return sorted(table.scan(snapshot_id=snapshot).to_arrow()["event_id"].to_pylist())

    def files(snapshot):
        return {task.file.file_path for task in table.scan(snapshot_id=snapshot).plan_files()}

    # Mixed file requires rewriting. A row exactly at the cutoff survives.
    table.append(pa.table({
        "event_id": ["old", "keep"],
        "received_at": [cutoff - timedelta(seconds=1), cutoff],
    }, schema=schema))
    before = table.current_snapshot().snapshot_id
    original = files(before)
    table.delete(LessThan("received_at", cutoff))
    table.refresh()
    assert ids() == ["keep"]
    assert ids(before) == ["keep", "old"]
    assert original.isdisjoint(files(table.current_snapshot().snapshot_id))

    # In this isolated test there are no other writers, branches or recovery refs.
    table.maintenance.expire_snapshots().by_id(before).commit()
    table.refresh()
    assert table.snapshot_by_id(before) is None
    assert all(original.isdisjoint(files(s.snapshot_id)) for s in table.snapshots())
    assert all(table.io.new_input(path).exists() for path in original)
    table.append(pa.table({
        "event_id": ["new"], "received_at": [datetime.now(timezone.utc)]
    }, schema=schema))
    assert ids() == ["keep", "new"]
    print("PASS: logical delete, historical read, snapshot expiry, unreferenced "
          "files still present, continued writes and reads")


if __name__ == "__main__":
    with TemporaryDirectory() as directory:
        verify(Path(directory))
