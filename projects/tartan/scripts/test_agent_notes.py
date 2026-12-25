import concurrent.futures
import json
from pathlib import Path
import sqlite3
import subprocess
import tempfile
import unittest

from agent_notes import Notes, REF, opening_rows, counts


class Migration(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        repo = self.root / "repo.git"
        subprocess.run(["git", "init", "-q", "--bare", str(repo)], check=True)
        self.notes = Notes(repo)
        git = self.notes.git
        tree = git("mktree", data="")
        self.sha = git("commit-tree", tree, "-m", "original")
        self.head = git("commit-tree", tree, "-m", "replacement")
        git("update-ref", "HEAD", self.head)
        self.db = self.root / "pulls.db"
        with sqlite3.connect(self.db) as db:
            db.execute("CREATE TABLE entries(seq INTEGER PRIMARY KEY, number, at_ms, author, action, detail)")
            for i, label in enumerate(["token:tartan-mcp", "token:private"], 1):
                db.execute("INSERT INTO entries VALUES (?,?,?,?,'opened',?)",
                           (i, i, 100, json.dumps(dict(account="alice", agent=label)),
                            json.dumps(dict(sha=self.sha))))
        self.rows = list(opening_rows(self.db, {"token:private": "cursor"}))

    def test_rehearsal_and_replay(self):
        before = self.db.read_bytes()
        self.assertEqual(self.notes.append(self.rows), 1)
        self.assertFalse(self.notes.read(REF))
        self.notes.append(self.rows, True)
        tip = self.notes.head()
        self.assertEqual(self.notes.append(self.rows, True), 0)
        self.assertEqual(tip, self.notes.head())
        events = self.notes.read(REF)
        self.assertEqual(len(events), 2)
        self.assertIsNone(events[self.sha, "pull_open", 1]["client"])
        self.assertNotIn("private", str(events))
        self.assertNotIn("alice", str(events))
        self.assertNotIn(self.head, str(events))
        self.assertEqual(before, self.db.read_bytes())
        self.assertFalse(counts(events, 0, 100))
        self.assertEqual(sum(counts(events, 100, 101).values()), 2)
        for conflict in [(self.head, self.rows[0][1]),
                         (self.sha, dict(self.rows[0][1], at_ms=200))]:
            with self.assertRaises(ValueError):
                self.notes.append([conflict], True)
        self.assertEqual(self.notes.head(), tip)

    def test_race(self):
        with concurrent.futures.ThreadPoolExecutor(2) as pool:
            list(pool.map(lambda row: self.notes.append([row], True), self.rows))
        self.assertEqual(len(self.notes.read(REF)), 2)

    def test_clone(self):
        self.notes.append(self.rows, True)
        for mode, expected in [("--bare", False), ("--mirror", True)]:
            repo = self.root / mode
            subprocess.run(["git", "clone", "-q", mode, self.notes.repo, repo], check=True)
            copy = Notes(repo)
            self.assertEqual(bool(copy.read(REF)), expected)
            copy.git("fetch", "-q", "origin", REF + ":" + REF)
            self.assertEqual(copy.read(REF), self.notes.read(REF))

    def test_no_guess(self):
        with self.assertRaises(ValueError):
            list(opening_rows(self.db, {"token:tartan-mcp": "codex"}))
        with sqlite3.connect(self.db) as db:
            db.execute("UPDATE entries SET detail='{}'")
        with self.assertRaises(ValueError):
            list(opening_rows(self.db, {}))

    def test_retire_only_verified_opening_labels_on_copy(self):
        from agent_notes import cleaned_copy
        with sqlite3.connect(self.db) as db:
            db.execute("CREATE TABLE pulls(number INTEGER PRIMARY KEY, snapshot TEXT)")
            for number, author in db.execute("SELECT number,author FROM entries"):
                db.execute("INSERT INTO pulls VALUES (?,?)",
                           (number, json.dumps(dict(number=number, author=json.loads(author),
                                                    head_sha=self.head))))
            db.execute("INSERT INTO entries VALUES (3,1,101,?,'edited','{}')",
                       (json.dumps(dict(account="bob", agent="other")),))
        before = self.db.read_bytes()
        export = self.root / "clean.db"
        labels = {"token:private": "cursor"}
        with self.assertRaises(ValueError):
            cleaned_copy(self.db, export, labels, self.notes)
        self.assertFalse(export.exists())
        self.notes.append(self.rows, True)
        cleaned_copy(self.db, export, labels, self.notes)
        self.assertEqual(before, self.db.read_bytes())
        with sqlite3.connect(export) as db:
            for (snapshot,) in db.execute("SELECT snapshot FROM pulls"):
                self.assertEqual(json.loads(snapshot)["author"], {"account": "alice"})
            authors = [json.loads(a) for a, in db.execute("SELECT author FROM entries ORDER BY seq")]
            self.assertEqual(authors, [{"account": "alice"}] * 2 + [{"account": "bob", "agent": "other"}])

    def test_push_tips_are_separate_from_openings_and_rewrites(self):
        first = dict(kind="push_tip", id=1, at_ms=100, source="mcp_oauth",
                     client="codex", version="1.2")
        self.notes.append(self.rows + [(self.sha, first), (self.sha, first),
                                      (self.sha, dict(first, id=2))], True)
        events = self.notes.read(REF)
        self.assertEqual(counts(events, 0, 101)["push_tip", "mcp_oauth", "codex"], 2)
        self.assertEqual(len(events), 4)
        self.assertNotIn(self.head, str(events))
        self.assertEqual(self.notes.git("rev-parse", "HEAD"), self.head)
        for malformed in [dict(first, id=3, version="token:private"),
                          dict(first, id=3, client="token:tartan-mcp"),
                          dict(first, id=3, session="private")]:
            with self.assertRaises(ValueError):
                self.notes.append([(self.sha, malformed)], True)
        self.assertEqual(self.notes.read(REF), events)

    def test_reconcile_missed_opening_preserves_live_evidence(self):
        # Two local PRs shared an opening SHA. One publication failed. The
        # historical token conveys no product, even if the other PR has one.
        with sqlite3.connect(self.db) as db:
            db.execute("UPDATE entries SET author=(SELECT author FROM entries WHERE number=1)")
            db.execute("INSERT INTO entries VALUES (3,1,110,NULL,'pushed',?)",
                       (json.dumps({"to": self.head}),))
        live = dict(kind="pull_open", id=2, at_ms=100, source="mcp_oauth",
                    client="codex", version="1.2.3")
        self.notes.append([(self.sha, live)], True)
        rows = list(opening_rows(self.db, {}))
        self.assertEqual(self.notes.append(rows, True), 1)
        self.assertEqual(self.notes.append(rows, True), 0)
        events = self.notes.read(REF)
        self.assertEqual(events[self.sha, "pull_open", 2], live)
        recovered = events[self.sha, "pull_open", 1]
        self.assertEqual(recovered["source"], "legacy_agent")
        self.assertIsNone(recovered["client"])
        self.assertNotIn((self.head, "pull_open", 1), events)
        self.assertEqual(counts(events, 100, 101), {
            ("pull_open", "legacy_agent", "unknown"): 1,
            ("pull_open", "mcp_oauth", "codex"): 1,
        })
