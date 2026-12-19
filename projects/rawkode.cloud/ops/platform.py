"""Cuenv cloud_platform adapter. All Kubernetes data stays in memory."""
import base64
from datetime import datetime
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import time


NAMESPACE = "external-secrets"
MARKER = "rawkode-cloud-platform"
OWNER = "rawkode.cloud/owner"
REVISION = "rawkode.cloud/revision"
MANAGER = "rawkode-cloud-platform"
LEDGER = Path.home() / ".local/state/rawkode-cloud"


def require(ok, reason):
    if not ok:
        raise SystemExit(reason)


def command(*args, data=None, timeout=90):
    return subprocess.run(args, input=data, capture_output=True, check=True, timeout=timeout).stdout


def kube(*args, objects=None):
    data = None
    if objects is not None:
        data = json.dumps({"apiVersion": "v1", "kind": "List", "items": objects}).encode()
        args = (*args, "-f", "-")
    raw = command("kubectl", "--request-timeout=20s", *args, "-o", "json", data=data).decode()
    # kubectl get emits a List. Multi-object create/apply stream JSON documents.
    decoder, docs, pos = json.JSONDecoder(), [], 0
    while pos < len(raw):
        if raw[pos].isspace():
            pos += 1
            continue
        doc, pos = decoder.raw_decode(raw, pos)
        docs.append(doc)
    return docs[0] if len(docs) == 1 else ({"items": docs} if docs else {})


def exclusive():
    # Refuse even orphaned CRDs and a controller outside its default namespace.
    require(not kube("get", "namespace", "flux-system", "--ignore-not-found"), "Flux namespace exists")
    crds = kube("get", "crd")["items"]
    require(not any(c["spec"]["group"].endswith(".toolkit.fluxcd.io") for c in crds), "Flux APIs exist")
    for workload in kube("get", "deployments", "-A")["items"]:
        for container in workload["spec"]["template"]["spec"]["containers"]:
            require("/fluxcd/" not in container["image"] and
                    workload["metadata"]["name"] not in ("source-controller", "helm-controller",
                                                         "kustomize-controller"), "Flux controller exists")


def render():
    config = json.loads(command("cue", "export", "./render", "-e", "platform"))
    chart = config["chart"]
    version, digest = chart["version"], chart["sha256"]
    require(re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", version) and
            re.fullmatch("[0-9a-f]{64}", digest), "Invalid chart pin")
    archive = Path(".tmp") / ("external-secrets-" + digest + ".tgz")
    if not archive.exists():
        url = ("https://github.com/external-secrets/external-secrets/releases/download/"
               f"helm-chart-{version}/external-secrets-{version}.tgz")
        payload = command("curl", "-q", "-fsSL", "--proto", "=https", "--connect-timeout", "10",
                          "--max-time", "60", "--retry", "2", url, timeout=200)
        require(hashlib.sha256(payload).hexdigest() == digest, "Chart checksum mismatch")
        with tempfile.NamedTemporaryFile(dir=archive.parent, delete=False) as f:
            f.write(payload)
        os.replace(f.name, archive)
    require(not archive.is_symlink() and hashlib.sha256(archive.read_bytes()).hexdigest() == digest,
            "Unverified External Secrets chart")
    yaml = command("helm", "template", NAMESPACE, str(archive), "--namespace", NAMESPACE, "--include-crds",
                   "--kube-version", chart["kubernetes"], "-f", "-", data=json.dumps(chart["values"]).encode())
    objects = json.loads(command("cue", "export", "--list", "yaml:", "-", data=yaml))
    images = [c["image"] for d in objects if d["kind"] == "Deployment"
              for c in d["spec"]["template"]["spec"]["containers"]]
    tag = chart["values"]["image"]["tag"]
    require(re.fullmatch(r"v" + re.escape(version) + "@sha256:[0-9a-f]{64}", tag) and
            images == ["ghcr.io/external-secrets/external-secrets:" + tag] * 3, "Unexpected controller image")
    return [config["namespace"], *objects], config["store"], config["observer"]


def key(obj):
    m = obj["metadata"]
    return obj["kind"], m.get("namespace", ""), m["name"]


def get(objects):
    # Only send identities on GET. No bearer credentials on the command line.
    refs = [{k: o[k] for k in ("kind", "apiVersion", "metadata")} for o in objects]
    result = kube("get", "--ignore-not-found", objects=refs)
    items = result.get("items", [result] if result else [])
    return {key(o): o for o in items}


def write(objects, *, create=False, dry=False):
    args = ["create"] if create else ["apply", "--server-side", "--field-manager=" + MANAGER, "--force-conflicts"]
    if dry:
        args.append("--dry-run=server")
    result = kube(*args, objects=objects)
    return {key(o): o for o in result.get("items", [result])}


def owned(live, ca):
    for obj in live.values():
        meta = obj["metadata"]
        require(meta.get("annotations", {}).get(OWNER) == ca and not meta.get("deletionTimestamp"),
                "Refusing unowned or terminating platform resource")


def credential():
    fields = {}
    for name, path in (("clientId", "eso-client-id"), ("clientSecret", "eso-client-secret")):
        file = LEDGER / path
        require(file.is_file() and not file.is_symlink() and file.stat().st_uid == os.getuid()
                and file.stat().st_mode & 0o777 == 0o600, "Missing protected ESO credential")
        raw = file.read_bytes().rstrip(b"\n")
        require(raw, "Empty ESO credential")
        fields[name] = base64.b64encode(raw).decode()
    return {"kind": "Secret", "apiVersion": "v1", "type": "Opaque", "data": fields,
            "metadata": {"namespace": NAMESPACE, "name": "infisical-universal-auth"}}


def exact_workload(desired, obj):
    # SSA preserves fields owned by another manager. Never bless a sidecar
    # or extra environment after an otherwise successful repair.
    wanted = desired["spec"]["template"]["spec"]
    actual = obj["spec"]["template"]["spec"]
    fields = ("name", "image", "command", "args", "env", "envFrom", "lifecycle")
    def containers(spec):
        return [{f: c.get(f) for f in fields} for c in spec["containers"]]
    return (not actual.get("initContainers") and containers(actual) == containers(wanted)
            and actual["serviceAccountName"] == wanted["serviceAccountName"])


def rolled(obj):
    status = obj.get("status", {})
    count = obj["spec"].get("replicas", 1)
    return (count > 0 and status.get("observedGeneration") == obj["metadata"]["generation"] and
            all(status.get(field) == count for field in
                ("replicas", "updatedReplicas", "readyReplicas", "availableReplicas")) and
            any(c["type"] == "Available" and c["status"] == "True" for c in status.get("conditions", [])))


def validated(store, since):
    # ESO 2.15's ClusterSecretStore conditions have no observedGeneration.
    # Require the controller's periodic successful validation of this exact
    # UID after the last change. ValidationUnknown also reports Ready=True.
    if not any(c["type"] == "Ready" and c["status"] == "True" and c["reason"] == "Valid"
               for c in store.get("status", {}).get("conditions", [])):
        return False
    uid = store["metadata"]["uid"]
    events = kube("get", "events", "-A", "--field-selector=involvedObject.uid=" + uid)["items"]
    now = time.time()
    for event in events:
        ref = event["involvedObject"]
        stamp = (event.get("series") or {}).get("lastObservedTime") or event.get("lastTimestamp") or event.get("eventTime")
        if (stamp and ref["uid"] == uid and ref["kind"] == "ClusterSecretStore" and
                event["reason"] == "Valid" and event["type"] == "Normal" and event.get("message") == "store validated"):
            at = datetime.fromisoformat(stamp.replace("Z", "+00:00")).timestamp()
            if since < at and 0 <= now - at <= 180:
                return True
    return False


def evidence(live, store, secret, deployments):
    result = []
    for obj in [store, secret, *deployments]:
        meta = live[key(obj)]["metadata"]
        result.append([meta["uid"], meta["resourceVersion" if obj["kind"] == "Secret" else "generation"]])
    return json.dumps(result)


def projection(obj):
    # Ignore status, admission bookkeeping and clock values. Keep all
    # security-relevant fields, labels and annotations in the comparison.
    return {**{k: v for k, v in obj.items() if k not in ("metadata", "status")},
            "metadata": {k: obj["metadata"].get(k) for k in ("annotations", "labels")}}


def converge(action, revision, ca):
    exclusive()
    desired = json.loads(command("cue", "export", "../../infrastructure/rawkode-cloud",
                                 "-e", "infrastructure.resources.platform.configuration"))
    require(desired["cluster_ca"] == ca, "Wrong cluster authority")
    if desired["revision"] != revision:
        require(action in ("read", "verify"), "Wrong requested platform revision")
        return "drift"
    chart, store, observer = render()
    secret = credential()
    marker = {"apiVersion": "v1", "kind": "ConfigMap", "metadata": {"namespace": "kube-system", "name": MARKER}}
    control = get([marker]).get(key(marker))
    data = control["data"] if control else {}
    if control:
        require(data.get("owner") == ca and data.get("mode") == "direct", "Foreign platform owner")
    # A conflicting store cannot exist before the CRD exists.
    crd = "clustersecretstores.external-secrets.io"
    resources = [*chart, secret, *observer]
    live = get(resources)
    if ("CustomResourceDefinition", "", crd) in live:
        live.update(get([store]))
    require(control or not live, "Explicit adoption required")
    owned(live, ca)
    deployments = [o for o in chart if o["kind"] == "Deployment"]
    resources.append(store)
    for obj in resources:
        obj["metadata"].setdefault("annotations", {}).update({OWNER: ca, REVISION: revision})
        if obj["kind"] == "Deployment":
            obj["spec"]["template"]["metadata"].setdefault("annotations", {})[REVISION] = revision

    def ready(since, proof):
        current = get(resources)
        owned(current, ca)
        if current.keys() != {key(o) for o in resources} or proof != evidence(current, store, secret, deployments):
            return False
        if not all(rolled(current[key(d)]) and exact_workload(d, current[key(d)]) for d in deployments):
            return False
        if not validated(current[key(store)], since):
            return False
        # Exact atomic RBAC lists, including no added rules, subjects or aggregation.
        for obj in observer:
            actual = current[key(obj)]
            for field in ("rules", "aggregationRule", "subjects", "roleRef", "automountServiceAccountToken"):
                if actual.get(field) != obj.get(field):
                    return False
        if current[key(store)]["spec"] != store["spec"] or current[key(secret)]["data"] != secret["data"]:
            return False
        expected = write(resources, dry=True)
        return (current.keys() == expected.keys() and
                all(projection(current[k]) == projection(expected[k]) for k in expected))

    if action != "apply":
        if not control:
            return "absent"
        if data.get("revision") != revision or key(store) not in live:
            return "drift"
        return "ready" if ready(int(data["since"]), data["proof"]) else "drift"

    def record(value, **extra):
        marker["data"] = dict(owner=ca, mode="direct", revision=value, **extra)
        write([marker], create=not control and value == "pending")

    def reconcile(batch):
        # Force a field conflict only on the objects this authority already
        # owns. An unexpected concurrent creation must fail, never be adopted.
        known = get(batch)
        owned(known, ca)
        missing = [o for o in batch if key(o) not in known]
        existing = [o for o in batch if key(o) in known]
        if missing:
            write(missing, create=True)
        if existing:
            for obj in existing:
                obj["metadata"]["resourceVersion"] = known[key(obj)]["metadata"]["resourceVersion"]
            write(existing)
            for obj in existing:
                del obj["metadata"]["resourceVersion"]

    record("pending")
    reconcile([chart[0], observer[0]])
    reconcile(chart[1:])
    for d in deployments:
        command("kubectl", "-n", NAMESPACE, "rollout", "status", "deployment/" + key(d)[2],
                "--timeout=5m", timeout=320)
    reconcile([secret])
    reconcile([store])
    reconcile(observer[1:])
    proof = evidence(get([store, secret, *deployments]), store, secret, deployments)
    since = int(time.time()) + 1
    until = time.monotonic() + 240
    while time.monotonic() < until:
        if validated(get([store])[key(store)], since) and ready(since, proof):
            record(revision, since=str(since), proof=proof)
            return "applied"
        time.sleep(5)
    raise SystemExit("Platform did not reach the reviewed revision")


if __name__ == "__main__":
    try:
        if sys.argv[1:] == ["ownership"]:
            exclusive()
        elif sys.argv[1:] == ["render"]:
            render()
        else:
            action, revision, ca = sys.argv[1:]
            require(action in ("read", "preflight", "apply", "verify"), "Unknown action")
            print(converge(action, revision, ca))
    except (OSError, KeyError, ValueError, TypeError, subprocess.SubprocessError):
        sys.exit("Could not verify platform inputs, ownership or current readiness")
