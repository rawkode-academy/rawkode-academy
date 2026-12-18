"""Check the actual Academy client migration and matching access policy offline."""
import json
from pathlib import Path
import sqlite3
import subprocess

cloud = Path(__file__).parent
identity = cloud.parent / "rawkode.academy/identity"
def render(package, expression, *args):
    return json.loads(subprocess.check_output(["cue", "export", package, "-e", expression, *args], cwd=cloud))


academy = render("./model", "production.academy")
client, redirect, subject = academy["client"], academy["redirect"], academy["subject"]
sql = (identity / "migrations/0031_add_rawkode_cloud_kubectl.sql").read_text()
db = sqlite3.connect(":memory:")
db.execute("""CREATE TABLE oauth_application (
    id TEXT PRIMARY KEY, name TEXT, client_id TEXT UNIQUE, client_secret TEXT,
    redirect_urls TEXT, type TEXT, disabled INT, created_at INT, updated_at INT
)""")
db.executescript(sql)
db.executescript(sql)
row = db.execute("SELECT client_id, redirect_urls, type, disabled FROM oauth_application").fetchone()
assert row == (client, json.dumps([redirect]), "public", 0), row
auth = (identity / "src/lib/auth.ts").read_text()
registration = auth.split(f'clientId: "{client}",')[1].split("},", 1)[0]
assert f'redirectUrls: ["{redirect}"]' in registration and 'type: "public"' in registration
assert "validNativeAuthorization(url.searchParams)" in (identity / "src/pages/auth/[...all].ts").read_text()
guard = (identity / "src/lib/native-pkce.ts").read_text()
assert f'clientId === "{client}"' in guard and '"code_challenge_method") === "S256"' in guard
rbac = (cloud / "gitops/academy.yaml").read_text()
assert rbac.count(f"name: academy:{subject}\n") == 1
assert "kind: Group" not in rbac and "cluster-admin" not in rbac
assert all(line.strip() == "verbs: [get, list, watch]" for line in rbac.splitlines() if "verbs:" in line)
login = render("./render", "kubeconfig", "-t", "slot=cp01", "-t", "ca=dGVzdA==")
args = login["users"][0]["user"]["exec"]["args"]
assert f"--oidc-client-id={client}" in args and f"--oidc-redirect-url={redirect}" in args
assert "--oidc-pkce-method=S256" in args and not any("secret" in arg for arg in args)
patch = render("./render", "patch", "-t", "slot=cp01", "-t", "vlan=123")
for claim in [f"oidc-client-id: {client}", f"oidc-required-claim: sub={subject}", "oidc-signing-algs: RS256"]:
    assert claim in patch, claim
print("Academy migration, issuer client, PKCE, loopback and subject binding agree.")
