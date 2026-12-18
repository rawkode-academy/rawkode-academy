"""Check the actual Academy client migration and matching access policy offline."""
import json
from pathlib import Path
import sqlite3

cloud = Path(__file__).parent
identity = cloud.parent / "rawkode.academy/identity"
client = "rawkode-cloud-kubectl"
redirect = "http://127.0.0.1:18000/"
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
subject = (cloud / "clusters/production.yaml").read_text().split("academySubject: ")[1].splitlines()[0]
assert (cloud / "gitops/academy.yaml").read_text().count(f"name: academy:{subject}\n") == 1
assert f'AcademyClient = "{client}"' in (cloud / "internal/talos/academy.go").read_text()
assert f'"--oidc-redirect-url={redirect}"' in (cloud / "cmd/oidc.go").read_text()
print("Academy migration, issuer client, PKCE, loopback and subject binding agree.")
