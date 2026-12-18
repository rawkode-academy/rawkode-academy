"""Exclusive, durable intent on the provisioning authority, never on a node.

Only public inventory and the random order correlation tag are recorded.
A missing journal, incomplete record or changed intent stops commissioning.
"""
import json
import os
from pathlib import Path
import secrets
import sys

root = Path.home() / ".local/state/rawkode-cloud"
project = "6f6da5bd-f7a3-45ac-b0f1-3aae5bd0f436"
kind, action = sys.argv[1:3]
env = {k.removeprefix("REVIEWED_"): v for k, v in os.environ.items() if k.startswith("REVIEWED_")}

def require(condition):
    if not condition:
        raise SystemExit("Missing or conflicting commissioning evidence")

require(root.is_dir() and root.stat().st_mode & 0o077 == 0)
require((root / "authority").read_text().strip() == project)
require(env["SLOT"] in ("cp01", "cp02", "cp03"))
if kind == "order":
    require(env.pop("PROJECT_ID") == project)
    key = "order-" + env["SLOT"]
    # Import must supply the actual provider ID, not a guessed one.
    server = env.pop("SERVER_ID", "")
elif kind == "disk":
    key = "disk-" + env["SERVER_ID"]
    require(len(key) == 41 and "/" not in key)
    server = env["SERVER_ID"]
    env.pop("FINGERPRINT", None)
else:
    raise SystemExit(2)

intent = root / (key + ".intent")
receipt = root / (key + ".verified")

def persist(path, data):
    # O_EXCL precedes the external effect. Never truncate, reuse or expire.
    with open(path, "x", opener=lambda name, flags: os.open(name, flags, 0o600)) as f:
        json.dump(data, f, sort_keys=True)
        f.flush()
        os.fsync(f.fileno())
    fd = os.open(root, os.O_DIRECTORY)
    try:
        os.fsync(fd)
    finally:
        os.close(fd)

if action == "available":
    require(not intent.exists() and not receipt.exists())
    sys.exit(0)
if action == "claim":
    require(not receipt.exists())
    persist(intent, {"attributes": env, "tag": "intent-" + secrets.token_hex(16)})
record = json.loads(intent.read_text())
require(record["attributes"] == env)
if action in ("claim", "tag"):
    print(record["tag"])
elif action in ("verify", "complete"):
    require(server and len(server) == 36)
    expected = {"intent": record, "server": server}
    if action == "complete" and not receipt.exists():
        persist(receipt, expected)
    require(json.loads(receipt.read_text()) == expected)
else:
    raise SystemExit(2)
