"""Real loopback API, no kubelet or admission/controller processes."""
import datetime
import importlib.util
import json
from pathlib import Path
import subprocess
import sys
import time

spec = importlib.util.spec_from_file_location("adapter", "ops/platform.py")
adapter = importlib.util.module_from_spec(spec)
spec.loader.exec_module(adapter)
run = adapter.command
kubectl = adapter.kube
assert run("kubectl", "config", "view", "--minify", "-o",
           "jsonpath={.clusters[0].cluster.server}").decode() == "https://127.0.0.1:" + sys.argv[1]
ca, revision = "a" * 64, "b" * 64
Path("../../infrastructure/rawkode-cloud/env.cue").write_text(
    'package cuenv\ninfrastructure:resources:platform:configuration:' +
    json.dumps({"cluster_ca": ca, "revision": revision}))
adapter.LEDGER.mkdir(parents=True)
for name in ("eso-client-id", "eso-client-secret"):
    (adapter.LEDGER / name).write_text("fixture")
    (adapter.LEDGER / name).chmod(0o600)


def check(action):
    return adapter.converge(action, revision, ca)


def status(resource, fields, *args):
    kubectl("patch", resource, *args, "--subresource=status", "--type=merge", "-p", json.dumps({"status": fields}))


def controller(*args, **kwargs):
    if args[:5] == ("kubectl", "-n", "external-secrets", "rollout", "status"):
        name = args[5]
        generation = kubectl("get", name, "-n", "external-secrets")["metadata"]["generation"]
        status(name, {"replicas": 1, "updatedReplicas": 1, "readyReplicas": 1, "availableReplicas": 1,
                      "observedGeneration": generation, "conditions": [{"type": "Available", "status": "True"}]},
               "-n", "external-secrets")
    return run(*args, **kwargs)


attempts = 0


def reconcile(seconds):
    global attempts
    attempts += 1
    assert seconds == 5 and attempts <= 6, "controller readiness did not converge"
    print("Simulating ESO reconciliation", flush=True)
    time.sleep(2)
    status("clustersecretstore/infisical", {"conditions": [{"type": "Ready", "status": "True", "reason": "Valid"}]})
    store = kubectl("get", "clustersecretstore/infisical")
    stamp = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    event = {"kind": "Event", "apiVersion": "v1", "metadata": {"generateName": "validation-", "namespace": "default"},
             "involvedObject": {"kind": "ClusterSecretStore", "name": "infisical", "uid": store["metadata"]["uid"]},
             "lastTimestamp": stamp, "firstTimestamp": stamp, "reason": "Valid", "type": "Normal",
             "message": "store validated", "source": {"component": "cluster-secret-store"}}
    kubectl("create", objects=[event])


class Clock:
    sleep = staticmethod(reconcile)
    monotonic = staticmethod(time.monotonic)
    time = staticmethod(time.time)


adapter.command, adapter.time = controller, Clock
archive, = Path(".tmp").glob("external-secrets-*.tgz")
payload = archive.read_bytes()
archive.write_bytes(payload + b"corrupt")
try:
    adapter.render()
except SystemExit as exc:
    assert "Unverified" in str(exc)
else:
    raise AssertionError("accepted a modified chart")
archive.write_bytes(payload)
assert check("preflight") == "absent"
print("Checking direct platform apply", flush=True)
assert check("apply") == "applied"
assert check("verify") == "ready"
assert check("read") == "ready"
store = kubectl("get", "clustersecretstore/infisical")
assert not adapter.validated(store, time.time() + 1)
store["status"]["conditions"][0]["reason"] = "ValidationUnknown"
assert not adapter.validated(store, 0)
assert adapter.converge("verify", "0" * 64, ca) == "drift"
user = "--as=system:serviceaccount:warpgate-access:observer"
for verb, resource, answer in [("get", "pods", True), ("get", "secrets", False),
                               ("delete", "pods", False), ("create", "pods/exec", False),
                               ("create", "pods/portforward", False)]:
    args = ["kubectl", "auth", "can-i", verb, resource.split("/")[0], user]
    if "/" in resource:
        args.append("--subresource=" + resource.split("/")[1])
    result = subprocess.run(args, capture_output=True, check=False)
    assert result.stdout.strip() == (b"yes" if answer else b"no")
status("deployment/external-secrets", {"observedGeneration": 0}, "-n", "external-secrets")
assert check("verify") == "drift"
kubectl("patch", "clusterrole/academy-observer", "--type=json", "-p",
        '[{"op":"add","path":"/rules/0/resources/-","value":"secrets"}]')
assert check("apply") == "applied"
assert check("verify") == "ready"
kubectl("patch", "clusterrole/academy-observer", "--type=json", "-p",
        '[{"op":"add","path":"/rules/0/resources/-","value":"secrets"}]')
assert check("verify") == "drift"
kubectl("create", "namespace", "flux-system")
try:
    check("apply")
except SystemExit as exc:
    assert "Flux namespace" in str(exc)
else:
    raise AssertionError("accepted Flux")
assert "secrets" in kubectl("get", "clusterrole/academy-observer")["rules"][0]["resources"]
print("Direct platform verified on loopback with simulated readiness. Refused stale deployment, RBAC drift and Flux ownership.")
