"""Read-only apply input for Cuenv. Never forward a state payload or CLI error."""
import json
from pathlib import Path
import subprocess
import sys

project = Path(__file__).resolve().parents[1]
ledger = Path.home() / ".local/state/rawkode-cloud"


def require(ok, stage):
    if not ok:
        raise SystemExit("Refused production apply. Check " + stage)


def read(*argv, cwd=None):
    result = subprocess.run(argv, cwd=cwd, capture_output=True, timeout=90, check=True)
    return json.loads(result.stdout)


def state(path, name):
    def query(action):
        result = read("cuenv", "infra", "state", action, "--json", cwd=path)
        require(result["status"] == "ok", "state access")
        data = result["data"]
        require(data["environment"] is None and
                data["tenant"] == "github.com/rawkode-academy/rawkode-academy#" + name, "state tenant")
        return data
    listing = query("list")
    require(listing["otherEnvironments"] == [] and listing["inFlight"] == [], "other state or interrupted operations")
    require(all(item["tainted"] is False for item in listing["resources"]), "tainted resources")
    snapshot = query("pull")
    if path == project:
        require(snapshot["lock"] is None and snapshot["lastWriter"] is None, "legacy controller history or lock")
    records = {}
    for item in snapshot["records"]:
        key = item["address"]["resource_type"] + "." + item["address"]["name"]
        require(key not in records, "duplicate resource")
        records[key] = item["state"]
    require(sorted(records) == sorted(item["address"] for item in listing["resources"]), "concurrent state change")
    return records


def guard():
    site = read("cue", "export", "./model", "-e", "deployment.production", cwd=project)
    graph = read("cue", "export", ".", "-e", "infrastructure.resources")
    declared = {r["type"] + "." + name for name, r in graph.items()}
    require("cloud_preflight.preflight" in declared, "production inventory")
    require(not state(project, "rawkode-cloud"), "legacy lifecycle state")
    records = state(Path.cwd(), "infrastructure-rawkode-cloud")
    require(records.keys() <= declared, "unknown or retired addresses")
    require(not records or "cloud_preflight.preflight" in records, "unreconciled base infrastructure")
    for record in records.values():
        if "cluster_ca" in record:
            require(record["cluster_ca"] == site["clusterCA"], "cluster ownership")
    found = set()
    for slot in ("cp01", "cp02", "cp03"):
        record = records.get("cloud_order." + slot)
        intent = ledger / ("order-" + slot + ".intent")
        receipt = ledger / ("order-" + slot + ".verified")
        if record is None:
            require(not intent.exists() and not receipt.exists(), "unrecorded allocation or intent")
            continue
        proof = json.loads(receipt.read_bytes())
        require(proof["intent"] == json.loads(intent.read_bytes()), "order evidence")
        require(proof["server"] == record["id"] and record["id"] not in found, "order UUID")
        found.add(record["id"])
        desired = graph[slot]["configuration"]
        require(record["slot"] == slot and all(record[key] == desired[key] for key in (
            "project_id", "zone", "offer_id", "option_id", "option_mode", "commitment",
            "monthly_cents", "setup_cents", "name", "private_ip")), "approved inventory")
    subprocess.run(["bash", "ops/verify-bundle.sh", site["platformDigest"]], cwd=project,
                   check=True, timeout=180, capture_output=True)
    print("verified")


if __name__ == "__main__":
    try:
        guard()
    except (OSError, ValueError, TypeError, KeyError, subprocess.SubprocessError):
        sys.exit("Refused production apply. Verify site inventory, state access, ledger and platform bundle.")
