#!/usr/bin/env bash
# End-to-end CLI walkthrough against a local devnet (see README).
# Usage: scripts/e2e.sh path/to/devnet.json
set -euo pipefail

DEVNET=${1:?devnet.json}
DERN=${DERN_BIN:-$PWD/target/debug/dern}
WORK=$(mktemp -d)
dump_logs() {
  local rc=$?
  jobs -p | xargs -r kill 2>/dev/null || true
  echo "=== e2e.sh failed (rc=$rc) ===" >&2
  for f in join.txt add.txt revoke.txt reinit.txt init.txt; do
    if [ -s "$WORK/$f" ]; then
      echo "--- $f ---" >&2
      cat "$WORK/$f" >&2
    fi
  done
  rm -rf "$WORK"
  exit "$rc"
}
trap dump_logs ERR
export DERN_PASSPHRASE="correct horse battery staple"
DERN_PLC=$(jq -r .plc "$DEVNET")
export DERN_PLC

acct() { jq -r ".accounts.$1.$2" "$DEVNET"; }
as() { # as <home> <account> dern args...
  local home=$1 who=$2
  shift 2
  DERN_HOME="$WORK/$home" DERN_PDS=$(acct "$who" pds) DERN_HANDLE=$(acct "$who" handle) \
    DERN_PASSWORD=$(acct "$who" password) "$DERN" "$@"
}
with_tty_approve() { # runs a command with a /dev/tty PTY that approves SAS prompts
  python3 -c '
import fcntl, os, pty, select, sys, termios

master, slave = pty.openpty()
pid = os.fork()
if pid == 0:
    os.close(master)
    os.setsid()
    fcntl.ioctl(slave, termios.TIOCSCTTY, 0)
    os.close(slave)
    os.execvp(sys.argv[1], sys.argv[1:])

os.close(slave)
buf = b""
approved = False
while True:
    r, _, _ = select.select([master], [], [], 0.05)
    if master in r:
        try:
            chunk = os.read(master, 4096)
        except OSError:
            chunk = b""
        if chunk:
            os.write(2, chunk)
            buf += chunk
            if not approved and b"Approve? [y/N]" in buf:
                os.write(master, b"y\n")
                approved = True
    wpid, status = os.waitpid(pid, os.WNOHANG)
    if wpid == pid:
        while True:
            r2, _, _ = select.select([master], [], [], 0)
            if not r2:
                break
            try:
                chunk = os.read(master, 4096)
            except OSError:
                break
            if not chunk:
                break
            os.write(2, chunk)
        os.close(master)
        code = os.waitstatus_to_exitcode(status)
        sys.exit(code if code >= 0 else 128 - code)
' "$@"
}
as_tty() { # as_tty <home> <account> dern args...
  local home=$1 who=$2
  shift 2
  DERN_HOME="$WORK/$home" DERN_PDS=$(acct "$who" pds) DERN_HANDLE=$(acct "$who" handle) \
    DERN_PASSWORD=$(acct "$who" password) with_tty_approve "$DERN" "$@"
}
init_as() {
  local home=$1 who=$2 out=$3
  shift 3
  as "$home" "$who" init --credentials 1 "$@" 2>&1 | tee "$out"
}
download() { # download <home> <account> <vault> <item> <out>: the item's only attachment
  local blob
  blob=$(as "$1" "$2" item blob list "$3" "$4" --json | jq -r '.[0].blobId')
  as "$1" "$2" item download "$3" "$4" "$blob" --out "$5"
}
step() { printf '\n\033[1m== %s\033[0m\n' "$*"; }
fail() {
  echo "FAIL: $*"
  exit 1
}

step "alice: init with a few core types and a working copy"
init_as alice-laptop alice "$WORK/init.txt" --device-name laptop --dir "$WORK/alice-config" \
  --core-types Login,Secret,Env,Database
ls "$WORK/alice-config/personal"
ANCHOR=$(as alice-laptop alice anchor)

step "alice: a second init on another device is refused and changes nothing"
if as alice-desktop alice init --device-name desktop --dir "$WORK/alice-desktop" \
  </dev/null 2>"$WORK/reinit.txt"; then
  fail "a second init was accepted"
fi
cat "$WORK/reinit.txt"
grep -q 'dern device join' "$WORK/reinit.txt" || fail "refusal does not name dern device join"
grep -q 'dern recover' "$WORK/reinit.txt" || fail "refusal does not name dern recover"
[ "$(as alice-laptop alice anchor)" = "$ANCHOR" ] || fail "the trust anchor changed"

step "alice: typed items, validated by CUE"
as alice-laptop alice item set Personal github -t '#Login' -f username=alice -f password=hunter2
as alice-laptop alice item get Personal github --field password
if as alice-laptop alice item set Personal broken -t '#Login' -f username=alice 2>/dev/null; then
  fail "a #Login without a password was accepted"
fi
if as alice-laptop alice item set Personal pp -t '#Passport' -f number=1 2>/dev/null; then
  fail "#Passport was not selected at init, so it should not exist"
fi
echo "invalid items are refused"

step "alice: a custom type, pushed through the working copy"
cat > "$WORK/alice-config/personal/passport.cue" <<'CUE'
package vault

#Passport: {
	number:  string & !=""
	country: =~"^[A-Z]{3}$"
	expires: =~"^[0-9]{4}-[0-9]{2}-[0-9]{2}$"
}
CUE
as alice-laptop alice push
as alice-laptop alice item set Personal passport -t '#Passport' \
  -f number=123456789 -f country=GBR -f expires=2031-04-01
as alice-laptop alice item get Personal passport

step "alice: interpolation (#Database derives url)"
as alice-laptop alice item set Personal db -t '#Database' \
  -f user=app -f password=s3cret -f host=db.internal -f name=prod
URL=$(as alice-laptop alice item get Personal db --field url)
[ "$URL" = "postgres://app:s3cret@db.internal:5432/prod" ] || fail "url was $URL"
echo "url = $URL"

step "alice: team vault with env from config; the passphrase stays out of the child"
TEAM=$(as alice-laptop alice vault create api-prod | sed -n 1p)
as alice-laptop alice pull
cat >> "$WORK/alice-config/api-prod/vault.cue" <<'CUE'

env: {
	DATABASE_URL: items.db.url
	API_KEY:      items.stripe.value
}
CUE
as alice-laptop alice item set "$TEAM" db -t '#Database' \
  -f user=api -f password=pw -f host=prod.db -f name=api
as alice-laptop alice item set "$TEAM" stripe -f value=sk-live-123
as alice-laptop alice push
as alice-laptop alice run --vault api-prod -- sh -c 'echo "run sees DATABASE_URL=$DATABASE_URL"'
if as alice-laptop alice run --vault api-prod -- sh -c '[ -n "${DERN_PASSPHRASE:-}" ]'; then
  fail "the passphrase leaked into the child"
fi
echo "DERN_* variables are not passed on"

step "bob: init on another PDS and hands alice his anchor; alice confirms it and shares"
init_as bob-laptop bob "$WORK/bob-init.txt" --device-name laptop --dir "$WORK/bob-config" >/dev/null
if echo y | as alice-laptop alice vault share api-prod "$(acct bob did)" --role writer 2>/dev/null; then
  fail "alice shared before bob let her read his identity"
fi
as bob-laptop bob anchor --for "$(acct alice did)" >/dev/null
echo y | as alice-laptop alice vault share api-prod "$(acct bob did)" --role writer
ALICE_ANCHOR=$(as alice-laptop alice anchor)
if as bob-laptop bob vault join "$TEAM" </dev/null 2>/dev/null; then
  fail "bob joined without confirming alice's fingerprint"
fi
as bob-laptop bob vault join "$TEAM" --trust "$ALICE_ANCHOR"
as bob-laptop bob item get "$TEAM" stripe --field value
as bob-laptop bob item set "$TEAM" sentry -f value=dsn-from-bob
as alice-laptop alice item list api-prod

step "alice attaches a file; she and bob, on another PDS, both open it"
head -c 200000 /dev/urandom > "$WORK/scan.bin"
as alice-laptop alice item attach api-prod stripe "$WORK/scan.bin"
download alice-laptop alice api-prod stripe "$WORK/scan-alice.bin"
download bob-laptop bob "$TEAM" stripe "$WORK/scan-bob.bin"
cmp "$WORK/scan.bin" "$WORK/scan-alice.bin" || fail "alice's attachment differs"
cmp "$WORK/scan.bin" "$WORK/scan-bob.bin" || fail "bob's attachment differs"

step "bob: import a 1Password export into his Personal vault, twice"
python3 - "$WORK/export.1pux" "$WORK/scan.bin" <<'PY'
import json, sys, zipfile

out, scan = sys.argv[1:]
items = [
    {"uuid": "i1", "categoryUuid": "001", "overview": {"title": "Shop"},
     "details": {"loginFields": [
         {"designation": "username", "value": "bob"},
         {"designation": "password", "value": "shop-pw"}]}},
    {"uuid": "i2", "categoryUuid": "005", "overview": {"title": "Gate code"},
     "details": {"password": "gate-pw"}},
    {"uuid": "i3", "categoryUuid": "001", "overview": {"title": "Sign in with Google"},
     "details": {"loginFields": [{"designation": "username", "value": "bob@example.com"}]}},
    {"uuid": "i4", "categoryUuid": "006", "overview": {"title": "Lease"},
     "details": {"documentAttributes": {"fileName": "lease.bin", "documentId": "doc1"}}},
]
data = {"accounts": [{"attrs": {"uuid": "A"}, "vaults": [
    {"attrs": {"uuid": "V", "name": "Personal"}, "items": items}]}]}
with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as z:
    z.writestr("export.data", json.dumps(data))
    z.write(scan, "files/doc1__lease.bin")
PY
as bob-laptop bob import "$WORK/export.1pux" --dry-run
as bob-laptop bob import "$WORK/export.1pux"
[ "$(as bob-laptop bob item get Personal 'Gate code' --field value)" = gate-pw ] ||
  fail "a Password item lost its password"
as bob-laptop bob item list Personal | grep 'Sign in with Google' | grep -q '#Note' ||
  fail "a login without a password was not kept"
download bob-laptop bob Personal Lease "$WORK/lease.bin"
cmp "$WORK/scan.bin" "$WORK/lease.bin" || fail "the imported document differs"
as bob-laptop bob import "$WORK/export.1pux" | tee "$WORK/again.txt"
grep -q ' 0 item(s) written' "$WORK/again.txt" || fail "importing again wrote items"

step "bob backs up his Personal vault, attachment included; carol restores it"
BOB_PERSONAL="at:space/$(acct bob did)/academy.rawkode.dern.vault/personal"
init_as carol-laptop carol "$WORK/carol-init.txt" --device-name laptop --dir "$WORK/carol-config" \
  >/dev/null
DERN_BACKUP_PASSWORD=backup-pw as bob-laptop bob export --vault "$BOB_PERSONAL" -o "$WORK/bob.dern-backup"
DERN_IMPORT_PASSWORD=backup-pw as carol-laptop carol import "$WORK/bob.dern-backup"
as carol-laptop carol item get Personal Shop --field password
download carol-laptop carol Personal Lease "$WORK/lease-carol.bin"
cmp "$WORK/scan.bin" "$WORK/lease-carol.bin" || fail "the restored document differs"

step "alice: share one item with carol for 15 seconds"
as carol-laptop carol anchor --for "$(acct alice did)" >/dev/null
SHARED=$(as alice-laptop alice item share Personal github "$(acct carol did)" --ttl 15s --yes | tail -1 | tr -d ' ')
as carol-laptop carol vault join "$SHARED" --trust "$ALICE_ANCHOR"
as carol-laptop carol item get "$SHARED" github --field password
as alice-laptop alice item list Personal
as alice-laptop alice item get Personal github --field password
sleep 16
as alice-laptop alice vault sweep
if as carol-laptop carol item get "$SHARED" github 2>/dev/null; then fail "carol kept access"; fi
echo "carol's grant expired and was swept"
printf 'Title,Url,Username,Password,Type\nForum,https://forum.example,carol,forum-pw,Login\n' > "$WORK/forum.csv"
as carol-laptop carol import "$WORK/forum.csv" --format 1p-csv
[ "$(as carol-laptop carol item get Personal Forum --field password)" = forum-pw ] ||
  fail "an import after a shared vault went away lost an item"
DERN_BACKUP_PASSWORD=backup-pw as carol-laptop carol export -o "$WORK/carol.dern-backup" 2>&1 | tee "$WORK/export.txt"
grep -q 'left out this vault' "$WORK/export.txt" || fail "the backup did not say what it lacks"

step "alice: pair a phone through the PDS (the phone shows the code; the laptop vouches)"
as_tty alice-phone alice device join --name phone > "$WORK/join.txt" 2>&1 &
JOIN_PID=$!
for _ in $(seq 1 150); do
  grep -q dernpair: "$WORK/join.txt" && break
  sleep 0.2
done
TICKET=$(grep -o 'dernpair:[A-Za-z0-9_-]*' "$WORK/join.txt" | head -1)
as_tty alice-laptop alice device add - <<<"$TICKET"
wait $JOIN_PID
grep -v dernpair "$WORK/join.txt" | grep -v '[▀▄█]' || true
as alice-phone alice item get Personal db --field url
as alice-laptop alice device list
PHONE=$(as alice-phone alice device list | awk '/this device/ {print $1}')
test -n "$PHONE" || fail "missing phone ID"
as alice-laptop alice device list | grep -F "$PHONE" | grep -q 'added by' || fail "the phone was not vouched for"

step "alice: pair a tablet the other way round (the phone shows the code)"
as_tty alice-phone alice device add > "$WORK/add.txt" 2>&1 &
ADD_PID=$!
for _ in $(seq 1 150); do
  grep -q dernpair: "$WORK/add.txt" && break
  sleep 0.2
done
TICKET=$(grep -o 'dernpair:[A-Za-z0-9_-]*' "$WORK/add.txt" | head -1)
as_tty alice-tablet alice device join --name tablet --ticket - <<<"$TICKET"
wait $ADD_PID
as alice-tablet alice item get Personal db --field url
TABLET=$(as alice-tablet alice device list | awk '/this device/ {print $1}')
test -n "$TABLET" || fail "missing tablet ID"
as alice-laptop alice device list | grep -F "$TABLET" | grep -q 'added by' || fail "the tablet was not vouched for"

step "machine: keygen, bundle, run, replay"
MACHINE=$("$DERN" machine keygen --out "$WORK/machine.key")
[ "$(stat -c %a "$WORK/machine.key")" = 600 ] || fail "machine key is not 0600"
as alice-laptop alice machine bundle api-prod --to "$MACHINE" --out "$WORK/old.json" --ttl 10m
sleep 1
as alice-laptop alice machine bundle api-prod --to "$MACHINE" --out "$WORK/new.json"
ANCHOR=$(as alice-laptop alice anchor)
as alice-laptop alice machine crl --out "$WORK/crl.json"
if "$DERN" machine run --key "$WORK/machine.key" --bundle "$WORK/new.json" --trust "$ANCHOR" \
  -- true 2>/dev/null; then
  fail "a machine ran without a revocation list"
fi
"$DERN" machine run --key "$WORK/machine.key" --bundle "$WORK/new.json" --trust "$ANCHOR" \
  --crl "$WORK/crl.json" -- sh -c 'echo "machine sees API_KEY=$API_KEY"'
if "$DERN" machine run --key "$WORK/machine.key" --bundle "$WORK/old.json" --trust "$ANCHOR" \
  --crl "$WORK/crl.json" -- true 2>/dev/null; then
  fail "an older bundle was replayed"
fi
echo "older bundle refused"

step "alice: verify the credential and revoke the phone and its tablet"
as alice-laptop alice device revoke "$PHONE" | tee "$WORK/revoke.txt"
grep -Fq "Also revoked $TABLET " "$WORK/revoke.txt" || fail "revocation did not cascade to the tablet"
if as alice-phone alice item get Personal db 2>/dev/null; then fail "revoked phone still reads"; fi
if as alice-tablet alice item get Personal db 2>/dev/null; then fail "the tablet the phone added still reads"; fi
echo "phone and tablet are locked out"

step "alice: remove bob, rotating the key"
as alice-laptop alice vault unshare api-prod "$(acct bob did)"
as alice-laptop alice item list api-prod
if as bob-laptop bob item list "$TEAM" 2>/dev/null; then fail "bob still has access"; fi
echo "bob is locked out"

step "alice: recover on a new device with the registered credential"
as alice-new alice recover --expected-anchor "$ANCHOR" --device-name rebuilt --dir "$WORK/alice-new-config"
as alice-new alice item get Personal passport --field country
ls "$WORK/alice-new-config"

step "all good"
rm -rf "$WORK"
