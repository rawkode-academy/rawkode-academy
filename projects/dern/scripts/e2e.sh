#!/usr/bin/env bash
# End-to-end CLI walkthrough against a local devnet (see README).
# Usage: scripts/e2e.sh path/to/devnet.json
set -euo pipefail

DEVNET=${1:?devnet.json}
KIST=${KIST_BIN:-$PWD/target/debug/kist}
WORK=$(mktemp -d)
export KIST_PASSPHRASE="correct horse battery staple"
KIST_PLC=$(jq -r .plc "$DEVNET")
export KIST_PLC

acct() { jq -r ".accounts.$1.$2" "$DEVNET"; }
as() { # as <home> <account> kist args...
  local home=$1 who=$2
  shift 2
  KIST_HOME="$WORK/$home" KIST_PDS=$(acct "$who" pds) KIST_HANDLE=$(acct "$who" handle) \
    KIST_APP_PASSWORD=$(acct "$who" password) "$KIST" "$@"
}
step() { printf '\n\033[1m== %s\033[0m\n' "$*"; }
fail() {
  echo "FAIL: $*"
  exit 1
}

step "alice: init with a few core types and a working copy"
as alice-laptop alice init --device-name laptop --dir "$WORK/alice-config" \
  --core-types Login,Secret,Env,Database | tee "$WORK/init.txt"
KIT=$(grep -o 'KIST-[0-9a-f-]*' "$WORK/init.txt")
ls "$WORK/alice-config/personal"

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
TEAM=$(as alice-laptop alice vault create api-prod | head -1)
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
if as alice-laptop alice run --vault api-prod -- sh -c '[ -n "${KIST_PASSPHRASE:-}" ]'; then
  fail "the passphrase leaked into the child"
fi
echo "KIST_* variables are not passed on"

step "bob: init on another PDS; alice confirms his fingerprint and shares"
as bob-laptop bob init --device-name laptop --dir "$WORK/bob-config" > /dev/null
echo y | as alice-laptop alice vault share api-prod "$(acct bob did)" --role writer
as bob-laptop bob vault join "$TEAM"
as bob-laptop bob item get "$TEAM" stripe --field value
as bob-laptop bob item set "$TEAM" sentry -f value=dsn-from-bob
as alice-laptop alice item list api-prod

step "alice: share one item with carol for 15 seconds"
as carol-laptop carol init --device-name laptop --dir "$WORK/carol-config" --core-types none > /dev/null
SHARED=$(as alice-laptop alice item share Personal github "$(acct carol did)" --ttl 15s --yes | tail -1 | tr -d ' ')
as carol-laptop carol vault join "$SHARED"
as carol-laptop carol item get "$SHARED" github --field password
as alice-laptop alice item list Personal
as alice-laptop alice item get Personal github --field password
sleep 16
as alice-laptop alice vault sweep
if as carol-laptop carol item get "$SHARED" github 2>/dev/null; then fail "carol kept access"; fi
echo "carol's grant expired and was swept"

step "alice: pair a second device over iroh (needs the kit and the code)"
as alice-phone alice device join --name phone --local > "$WORK/join.txt" 2>&1 &
JOIN_PID=$!
for _ in $(seq 1 50); do
  grep -q kistpair: "$WORK/join.txt" && break
  sleep 0.2
done
TICKET=$(grep -o 'kistpair:[A-Za-z0-9_-]*' "$WORK/join.txt")
if KIST_RECOVERY_KIT="KIST-$(printf '0%.0s' $(seq 1 64))" \
  as alice-laptop alice device add - --local <<<"$TICKET" 2>/dev/null; then
  fail "a wrong kit was accepted"
fi
{
  echo "$TICKET"
  echo y
} | KIST_RECOVERY_KIT="$KIT" as alice-laptop alice device add - --local
wait $JOIN_PID
grep -v kistpair "$WORK/join.txt"
as alice-phone alice item get Personal db --field url
as alice-laptop alice device list
PHONE=$(as alice-laptop alice device list | grep phone | cut -d' ' -f1)

step "machine: keygen, bundle, run, replay"
MACHINE=$("$KIST" machine keygen --out "$WORK/machine.key")
[ "$(stat -c %a "$WORK/machine.key")" = 600 ] || fail "machine key is not 0600"
as alice-laptop alice machine bundle api-prod --to "$MACHINE" --out "$WORK/old.json" --ttl 10m
sleep 1
as alice-laptop alice machine bundle api-prod --to "$MACHINE" --out "$WORK/new.json"
ANCHOR=$(as alice-laptop alice anchor)
"$KIST" machine run --key "$WORK/machine.key" --bundle "$WORK/new.json" --trust "$ANCHOR" \
  -- sh -c 'echo "machine sees API_KEY=$API_KEY"'
if "$KIST" machine run --key "$WORK/machine.key" --bundle "$WORK/old.json" --trust "$ANCHOR" \
  -- true 2>/dev/null; then
  fail "an older bundle was replayed"
fi
echo "older bundle refused"

step "alice: revoke the phone (needs the kit)"
KIST_RECOVERY_KIT="$KIT" as alice-laptop alice device revoke "$PHONE"
if as alice-phone alice item get Personal db 2>/dev/null; then fail "revoked phone still reads"; fi
echo "phone is locked out"

step "alice: remove bob, rotating the key"
as alice-laptop alice vault unshare api-prod "$(acct bob did)"
as alice-laptop alice item list api-prod
if as bob-laptop bob item list "$TEAM" 2>/dev/null; then fail "bob still has access"; fi
echo "bob is locked out"

step "alice: recover on a new device from the kit"
KIST_RECOVERY_KIT="$KIT" as alice-new alice recover --device-name rebuilt --dir "$WORK/alice-new-config"
as alice-new alice item get Personal passport --field country
ls "$WORK/alice-new-config"

step "all good"
rm -rf "$WORK"
