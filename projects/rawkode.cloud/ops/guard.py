"""Read-only apply input for Cuenv. Never forward a state payload or CLI error."""
import json
import os
import stat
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


def local_inputs():
    require(Path.cwd() == project.parents[1] / "infrastructure/rawkode-cloud", "working directory")
    require((project / "model/site.cue").is_file() and not (project / "model/site.cue").is_symlink(), "projects/rawkode.cloud/model/site.cue")
    for key in ("INFISICAL_CLIENT_ID", "INFISICAL_CLIENT_SECRET"):
        require(os.environ.get(key, "").strip(), key)
    provider = project / ".tmp/terraform-provider-cloud"
    require(provider.is_file() and not provider.is_symlink() and os.access(provider, os.X_OK),
            "built Cuenv provider")
    for path in (ledger, ledger / "authority", ledger / "talos-secrets.yaml",
                 Path.home() / ".ssh/rawkode-warpgate"):
        require(path.exists() and not path.is_symlink(), str(path))
        meta = path.stat()
        valid = (path.is_dir() and stat.S_IMODE(meta.st_mode) == 0o700 if path == ledger else
                 path.is_file() and meta.st_size > 0 and stat.S_IMODE(meta.st_mode) == 0o600)
        require(valid and meta.st_uid == os.getuid(), str(path) + " ownership or permissions")
    require((ledger / "authority").read_text().strip() == "6f6da5bd-f7a3-45ac-b0f1-3aae5bd0f436", "authority")
    # No backend, secret resolver, provider or registry calls during this phase.
    env = {"PATH": os.environ["PATH"], "HOME": str(Path.home()), "CUE_REGISTRY": "none"}
    for key in ("CUE_CACHE_DIR", "XDG_CACHE_HOME"):
        if key in os.environ:
            env[key] = os.environ[key]

    def local(*args):
        return subprocess.run(args, cwd=project, env=env, check=True, capture_output=True,
                              timeout=45).stdout.decode().strip()

    site = json.loads(local("cue", "export", "./model", "-e", "deployment.production"))
    graph = json.loads(local("cue", "export", "../../infrastructure/rawkode-cloud", "-e", "infrastructure.resources"))
    # The reviewed CUE tree is the source of truth, including untracked
    # files CUE would merge. Only the local site inventory may vary.
    root = project.parents[1]
    for folder in (project / "render", project / "model", project / "lifecycle", project / "ops", Path.cwd()):
        names = local("git", "--no-replace-objects", "ls-tree", "-r", "--full-tree",
                      "--name-only", "HEAD", "--", ":/" + str(folder.relative_to(root))).splitlines()
        names = [f for f in names if f.endswith((".cue", ".sh", ".py", ".service"))]
        inputs = {str(f.relative_to(root)) for f in folder.iterdir()
                  if f.suffix in (".cue", ".sh", ".py", ".service") and f != project / "model/site.cue"}
        require(inputs and inputs == set(names), "reviewed " + folder.name + " files")
        actual = local("git", "hash-object", "--no-filters", *(str(root / name) for name in names)).splitlines()
        expected = local("git", "--no-replace-objects", "rev-parse", *("HEAD:" + name for name in names)).splitlines()
        require(not folder.is_symlink() and all((root / name).is_file() and not (root / name).is_symlink()
                                                for name in names) and actual == expected,
                "unchanged " + folder.name + " files")
    require(graph["platform"]["configuration"]["revision"] ==
            graph["warpgate"]["configuration"]["platform_revision"], "platform revision")
    require(len(graph) == 25, "complete production resource graph")
    return site, graph


def guard():
    site, graph = local_inputs()
    if sys.argv[1:] == ["--local"]:
        print("Local inputs and 25 declarations checked. External systems were not contacted.")
        return
    require(len(sys.argv) == 1, "arguments")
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
    # Legacy OCI-backed records require separate migration. No takeover
    # of old state, even when a cluster cannot currently be contacted.
    require(all("source_digest" not in record for record in records.values()), "legacy platform state")
    if records.keys() & {"cloud_etcd.quorum", "cloud_gateway.gateway", "cloud_cilium.cilium",
                         "cloud_platform.platform", "cloud_warpgate.warpgate"}:
        subprocess.run(["bash", "ops/check-owner.sh", site["clusterCA"]], cwd=project,
                       check=True, timeout=90, capture_output=True)
    print("verified")


if __name__ == "__main__":
    try:
        guard()
    except (OSError, ValueError, TypeError, KeyError, subprocess.SubprocessError):
        sys.exit("Refused production apply. Verify site inventory, state access, ledger and platform ownership.")
