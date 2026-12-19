"""Cross-check the actual login file, Academy clients, proxy and cluster offline."""
import json
from pathlib import Path
import sqlite3
import subprocess
import sys

cloud = Path(__file__).parent
identity = cloud.parent / "rawkode.academy/identity"
lab = Path(sys.argv[1])


def export(*args):
    return json.loads(subprocess.check_output(["cue", "export", *args], cwd=cloud))


production = export("./model", "-e", "production")
academy = production["academy"]
wg = production["warpgate"]
client, web = academy["client"], academy["webClient"]
assert client == "rawkode-cloud-kubectl" and web == "rawkode-cloud-warpgate"
redirect = "http://127.0.0.1:18000/"
callback = f"https://{wg['host']}/@warpgate/api/sso/return"
assert academy["redirect"] == redirect and academy["webRedirect"] == callback
assert academy["issuer"] == "https://id.rawkode.academy"
assert production["api"] == "https://10.77.0.11:6443"

# Use the real D1 schema. The web row is a disabled FK anchor, never a
# fallback for the runtime-only trusted client's secret.
db = sqlite3.connect(":memory:")
migrations = identity / "migrations"
db.executescript((migrations / "0000_flowery_proemial_gods.sql").read_text())
for _ in range(2):
    for name in ["0031_add_rawkode_cloud_kubectl.sql", "0032_add_rawkode_cloud_warpgate.sql"]:
        db.executescript((migrations / name).read_text())
rows = db.execute("SELECT client_id, redirect_urls, type, disabled, client_secret FROM oauth_application ORDER BY client_id")
assert rows.fetchall() == [
    (client, json.dumps([redirect]), "public", 0, None),
    (web, json.dumps([callback]), "web", 1, None),
]
auth = (identity / "src/lib/auth.ts").read_text()
native = auth.split(f'clientId: "{client}",')[1].split("},", 1)[0]
assert f'redirectUrls: ["{redirect}"]' in native and 'type: "public"' in native
assert "clientSecret" not in native
confidential = auth.split(f'clientId: "{web}",')[1].split("},", 1)[0]
assert f'redirectUrls: ["{callback}"]' in confidential and 'type: "web"' in confidential
assert "clientSecret: env.RAWKODE_CLOUD_WARPGATE_SECRET," in confidential
assert "disabled: !env.RAWKODE_CLOUD_WARPGATE_SECRET?.trim()," in confidential
assert "validNativeAuthorization(url.searchParams)" in (identity / "src/pages/auth/[...all].ts").read_text()
guard = (identity / "src/lib/native-pkce.ts").read_text()
assert f'clientId === "{client}"' in guard and '"code_challenge_method") === "S256"' in guard

daemon = export(lab / "daemon-fragment.yaml")
assert daemon["external_host"] == wg["host"] and daemon["http"]["external_port"] == 443
assert daemon["http"]["listen"] == "127.0.0.1:443"
listener = daemon["kubernetes"]
assert listener["session_max_age"] == "5m", "Bound reuse of Kubernetes authorization to five minutes"
assert listener["enable"] and listener["listen"] == "127.0.0.1:8443" and listener["external_port"] == wg["port"] == 8443
sso, = daemon["sso_providers"]
assert sso["return_url_domain"] == "external_host" and sso["return_url_prefix"] == "@"
assert sso["match_by"] == "subject" and sso["auto_create_users"] is False
assert sso["kubernetes"] == {"client_id": client, "scopes": ["openid"]}
provider = sso["provider"]
assert provider["type"] == "custom" and provider["issuer_url"] == academy["issuer"]
assert provider["client_id"] == web and "client_secret" not in provider
assert provider["additional_trusted_audiences"] == [client] and provider["trust_unknown_audiences"] is False
assert provider["role_mappings"] == provider["admin_role_mappings"] == {}
role, target = export("--list", lab / "resources.yaml")
assert role["kind"] == "Role" and role["spec"]["is_default"] is False
assert target["kind"] == "Target" and target["metadata"]["name"] == wg["target"]
assert target["spec"]["roles"] == [role["metadata"]["name"]] == [wg["role"]]
assert target["spec"]["ticket_requests_disabled"] is True
assert target["spec"]["options"] == {"kubernetes": {
    "cluster_url": production["api"], "tls": {"mode": "required", "verify": True},
    "impersonation": "off", "auth": {"kind": "token", "token": "secret://vault/kv/rawkode-cloud#observer"},
}}

path = lab / "home/.kube/rawkode-cloud-production"
assert path.stat().st_mode & 0o777 == 0o600
login, = export("--list", "yaml:", path)
assert login["current-context"] == wg["target"]
assert login["contexts"] == [{"name": wg["target"], "context": {"cluster": wg["target"], "user": "academy"}}]
assert login["clusters"] == [{"name": wg["target"], "cluster": {
    "server": f"https://{wg['host']}:{wg['port']}/{wg['target']}",
}}]
assert login["users"] == [{"name": "academy", "user": {"exec": {
    "apiVersion": "client.authentication.k8s.io/v1", "command": "kubectl",
    "interactiveMode": "IfAvailable", "args": [
        "oidc-login", "get-token", f"--oidc-issuer-url={academy['issuer']}",
        f"--oidc-client-id={client}", "--listen-address=127.0.0.1:18000",
        f"--oidc-redirect-url={redirect}", "--oidc-pkce-method=S256", "--token-cache-storage=keyring",
    ],
}}}]
print("Verified client separation, callbacks, PKCE, keyring, TLS and Warpgate target.")

members = {node["ip"] + "/32" for node in production["nodes"].values()}
for slot in production["nodes"]:
    rules = json.loads((lab / f"{slot}.json").read_text())
    assert len(rules) == 3 and all(rule["portSelector"]["protocol"] == "tcp" for rule in rules)
    assert {tuple(rule["portSelector"]["ports"]): {entry["subnet"] for entry in rule["ingress"]}
            for rule in rules} == {
        (6443,): members | {"10.77.0.21/32", "10.77.0.22/32"},
        (50000,): {"10.77.0.22/32"},
        (50001, 2379, 2380, 10250): members,
    }, slot
assert "netbird" not in json.dumps(production["schematic"]).lower()

platform = export("--list", lab / "platform.yaml")
account, = [doc for doc in platform if doc["kind"] == "ServiceAccount"]
assert account["automountServiceAccountToken"] is False
subject = {"kind": "ServiceAccount", "name": "observer", "namespace": "warpgate-access"}
assert all(account["metadata"][k] == subject[k] for k in ("name", "namespace"))
binding, = [doc for doc in platform if doc["kind"] in ("RoleBinding", "ClusterRoleBinding")]
assert binding["subjects"] == [subject]
observer, = [doc for doc in platform if doc["kind"] in ("Role", "ClusterRole")]
assert binding["roleRef"]["name"] == observer["metadata"]["name"] == "academy-observer"
assert "aggregationRule" not in observer
for rule in observer["rules"]:
    assert set(rule["verbs"]) == {"get", "list", "watch"}
    assert "*" not in rule["apiGroups"] and "nonResourceURLs" not in rule
    assert set(rule["resources"]) <= {
        "nodes", "namespaces", "pods", "services", "events", "persistentvolumeclaims",
        "daemonsets", "deployments", "replicasets", "statefulsets", "kustomizations",
        "helmreleases", "ocirepositories", "helmrepositories",
    }
assert any("" in rule["apiGroups"] and "pods" in rule["resources"] for rule in observer["rules"])
print("Verified exact ingress per node. Rendered RBAC grants pod reads and excludes Secrets, writes, exec and port-forward.")
