"""Offline rehearsal against a trusted disposable bare repository and pulls export."""
import argparse
import collections
import json
import os
from pathlib import Path
import re
import sqlite3
import subprocess
import uuid

REF = "refs/notes/tartan/agent"
ZERO = "0" * 40
LIMIT = 256 * 1024
CLIENTS = {"codex", "claude-code", "cursor", "gemini-cli", "ChatGPT"}


def require(ok):
    if not ok:
        raise ValueError("invalid or conflicting provenance; stop migration")


def oid(value):
    require(isinstance(value, str) and re.fullmatch("[0-9a-f]{40}", value))
    return value


def validate(event):
    require(set(event) == {"kind", "id", "at_ms", "source", "client", "version"})
    require(event["kind"] in ("pull_open", "push_tip"))
    for field in ("id", "at_ms"):
        require(type(event[field]) is int and 0 < event[field] < 2**63)
    require(event["source"] in ("legacy_agent", "mcp_oauth"))
    if event["source"] == "legacy_agent":
        require(event["kind"] == "pull_open" and event["version"] is None)
    require(event["client"] is None or event["client"] in CLIENTS)
    if event["version"] is not None:
        require(event["client"] and re.fullmatch(r"[0-9]{1,4}(\.[0-9]{1,4}){1,3}", event["version"]))
    return event["kind"], event["id"]


def opening_rows(database, labels):
    with sqlite3.connect(Path(database).resolve().as_uri() + "?mode=ro", uri=True) as db:
        yield from opening_records(db, labels)


def opening_records(db, labels):
    # A reviewed, local mapping only. Never publish an actor ID or infer from a snapshot.
    require("token:tartan-mcp" not in labels and set(labels.values()) <= CLIENTS)
    for number, at, author, detail in db.execute(
        "SELECT number, at_ms, author, detail FROM entries WHERE action='opened' ORDER BY seq"
    ):
        agent = json.loads(author or "null") or {}
        label = agent.get("agent")
        if not label:
            continue
        sha = json.loads(detail).get("sha")
        if not sha:
            raise ValueError(f"PR {number} lacks opening SHA; reconcile before retirement")
        if label != "token:tartan-mcp" and label not in labels:
            raise ValueError(f"PR {number} needs a reviewed label mapping")
        yield oid(sha), dict(kind="pull_open", id=number, at_ms=at,
                             source="legacy_agent", client=labels.get(label), version=None)


def cleaned_copy(database, output, labels, notes):
    """Rehearse retirement in a NEW file only, preserving the original export."""
    import contextlib

    # Freeze the input before comparing history with notes. Never trust a
    # current head, or erase attribution from approvals, merges or later edits.
    with contextlib.closing(sqlite3.connect(":memory:")) as db:
        uri = Path(database).resolve().as_uri() + "?mode=ro"
        with contextlib.closing(sqlite3.connect(uri, uri=True)) as source:
            source.backup(db)
        events = notes.read(REF)
        with db:
            for sha, expected in opening_records(db, labels):
                number = expected["id"]
                actual = events.get((sha, "pull_open", number))
                require(actual and actual["at_ms"] == expected["at_ms"])
                require(actual == expected or (
                    actual["source"] == "mcp_oauth" and
                    (expected["client"] is None or expected["client"] == actual["client"])
                ))
                rows = db.execute(
                    """SELECT p.snapshot, e.author, e.seq FROM pulls p
                       JOIN entries e ON p.number=e.number
                       WHERE p.number=? AND e.action='opened'""", (number,)
                ).fetchall()
                require(len(rows) == 1)
                snapshot, author, seq = rows[0]
                pull, by = json.loads(snapshot), json.loads(author)
                require(pull["number"] == number and pull["author"] == by and by["account"])
                del pull["author"]["agent"]
                del by["agent"]
                db.execute("UPDATE pulls SET snapshot=? WHERE number=?", (json.dumps(pull), number))
                db.execute("UPDATE entries SET author=? WHERE seq=?", (json.dumps(by), seq))
        with Path(output).open("xb") as file:
            file.write(db.serialize())


class Notes:
    def __init__(self, repo):
        self.repo = repo
        require(self.git("rev-parse", "--is-bare-repository") == "true")

    def git(self, *args, data=None):
        env = dict(os.environ, GIT_AUTHOR_NAME="Tartan", GIT_COMMITTER_NAME="Tartan",
                   GIT_AUTHOR_EMAIL="forge@invalid", GIT_COMMITTER_EMAIL="forge@invalid")
        return subprocess.run(["git", "--no-replace-objects", *args], cwd=self.repo,
                              input=data, stdout=subprocess.PIPE, check=True,
                              env=env, text=True).stdout.strip()

    def head(self):
        return self.git("for-each-ref", "--format=%(objectname)", REF) or ZERO

    def read(self, ref):
        events = {}
        openings = set()
        if ref == ZERO:
            return events
        for line in self.git("notes", "--ref=" + ref, "list").splitlines():
            blob, sha = map(oid, line.split())
            require(int(self.git("cat-file", "-s", blob)) <= LIMIT)
            note = json.loads(self.git("cat-file", "blob", blob))
            require(type(note.get("schema")) is int and set(note) == {"schema", "commit", "events"} and note["schema"] == 1
                    and note["commit"] == sha and note["events"])
            previous = None
            for event in note["events"]:
                identity = validate(event)
                require(previous is None or previous < identity)
                previous = identity
                if event["kind"] == "pull_open":
                    require(event["id"] not in openings)
                    openings.add(event["id"])
                key = (sha, *identity)
                require(key not in events)
                events[key] = event
        return events

    def append(self, rows, apply=False):
        rows = list(rows)
        for _ in range(8):
            old = self.head()
            tmp = "refs/notes/rehearsal-" + uuid.uuid4().hex
            try:
                if old != ZERO:
                    self.git("update-ref", tmp, oid(old), ZERO)
                events = self.read(tmp)
                pulls = {i: sha for sha, kind, i in events if kind == "pull_open"}
                changed = set()
                for sha, event in rows:
                    key = (oid(sha), *validate(event))
                    if event["kind"] == "pull_open":
                        require(pulls.setdefault(event["id"], sha) == sha)
                    if key in events:
                        existing = events[key]
                        require(existing == event or (
                            event["source"] == "legacy_agent" and existing["source"] == "mcp_oauth"
                            and existing["at_ms"] == event["at_ms"]
                            and event["client"] in (None, existing["client"])
                        ))
                        continue
                    require(self.git("cat-file", "-t", sha) == "commit")
                    events[key] = event
                    changed.add(sha)
                if not changed:
                    return 0
                grouped = collections.defaultdict(list)
                for key in sorted(events):
                    grouped[key[0]].append(events[key])
                for sha in sorted(changed):
                    record = dict(schema=1, commit=sha, events=grouped[sha])
                    data = json.dumps(record, sort_keys=True, separators=(",", ":"))
                    require(len(data) < LIMIT)
                    self.git("notes", "--ref=" + tmp, "add", "-f", "-F", "-", sha, data=data)
                require(self.read(tmp) == events)
                if not apply:
                    return len(changed)
                try:
                    self.git("update-ref", REF, self.git("rev-parse", tmp), old)
                    return len(changed)
                except subprocess.CalledProcessError:
                    if self.head() == old:
                        raise
            finally:
                self.git("update-ref", "-d", tmp)
        raise RuntimeError("notes ref busy; retry")


def counts(events, start, end):
    return collections.Counter((e["kind"], e["source"], e["client"] or "unknown")
                               for e in events.values() if start <= e["at_ms"] < end)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bare_repo")
    parser.add_argument("--pulls")
    parser.add_argument("--labels", type=Path)
    parser.add_argument("--clean-copy", type=Path)
    parser.add_argument("--apply", action="store_true")
    parser.add_argument("--start", type=int, default=0)
    parser.add_argument("--end", type=int, default=2**63)
    args = parser.parse_args()
    notes = Notes(args.bare_repo)
    if args.pulls:
        labels = json.loads(args.labels.read_text()) if args.labels else {}
        if args.clean_copy:
            require(not args.apply)
            cleaned_copy(args.pulls, args.clean_copy, labels, notes)
        else:
            print("Changed commits", notes.append(opening_rows(args.pulls, labels), args.apply))
    for group, total in sorted(counts(notes.read(REF), args.start, args.end).items()):
        print(*group, total)
