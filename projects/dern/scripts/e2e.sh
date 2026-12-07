#!/usr/bin/env bash
# End-to-end CLI walkthrough against a local devnet (see README).
# Usage: scripts/e2e.sh path/to/devnet.json
set -euo pipefail

DEVNET=${1:?devnet.json}
KIST=${KIST_BIN:-target/debug/kist}
WORK=$(mktemp -d)
export KIST_PASSPHRASE="correct horse battery staple"
export KIST_PLC=$(jq -r .plc "$DEVNET")

acct() { jq -r ".accounts.$1.$2" "$DEVNET"; }
as() { # as <home> <account> kist args...
  local home=$1 who=$2; shift 2
  KIST_HOME="$WORK/$home" KIST_PDS=$(acct "$who" pds) KIST_HANDLE=$(acct "$who" handle) \
    KIST_APP_PASSWORD=$(acct "$who" password) "$KIST" "$@"
}
step() { printf '\n\033[1m== %s\033[0m\n' "$*"; }

step "alice: init"
as alice-laptop alice init --device-name laptop | tee "$WORK/init.txt"
KIT=$(grep -o 'KIST-[0-9a-f-]*' "$WORK/init.txt")

step "alice: personal secret"
as alice-laptop alice item set Personal github --kind login -f username=alice -f password=hunter2
as alice-laptop alice item get Personal github --field password

step "alice: team vault with env items"
TEAM=$(as alice-laptop alice vault create api-prod)
as alice-laptop alice item set "$TEAM" app --kind env -f DATABASE_URL=postgres://prod -f API_KEY=sk-live-123
as alice-laptop alice run --vault api-prod -- sh -c 'echo "run sees DATABASE_URL=$DATABASE_URL"'

step "bob: init on another PDS, then alice shares"
as bob-laptop bob init --device-name laptop > /dev/null
as alice-laptop alice vault share api-prod "$(acct bob did)" --role writer
as bob-laptop bob vault join "$TEAM"
as bob-laptop bob item get "$TEAM" app --field API_KEY
as bob-laptop bob item set "$TEAM" stripe --kind secret -f value=sk-bob
as alice-laptop alice item list api-prod

step "alice: pair a second device over iroh"
as alice-phone alice device join --name phone --local > "$WORK/join.txt" 2>&1 &
JOIN_PID=$!
for _ in $(seq 1 50); do grep -q kistpair: "$WORK/join.txt" && break; sleep 0.2; done
TICKET=$(grep -o 'kistpair:[A-Za-z0-9_-]*' "$WORK/join.txt")
as alice-laptop alice device add "$TICKET" --yes --local
wait $JOIN_PID
cat "$WORK/join.txt" | grep -v kistpair
as alice-phone alice item get Personal github --field password
as alice-laptop alice device list

step "machine: keygen, bundle, run"
MACHINE=$("$KIST" machine keygen --out "$WORK/machine.key")
as alice-laptop alice machine bundle api-prod --to "$MACHINE" --out "$WORK/bundle.json" --ttl 600
ANCHOR=$(as alice-laptop alice anchor)
"$KIST" machine run --key "$WORK/machine.key" --bundle "$WORK/bundle.json" --trust "$ANCHOR" \
  -- sh -c 'echo "machine sees API_KEY=$API_KEY"'

step "alice: remove bob, rotating the key"
as alice-laptop alice vault unshare api-prod "$(acct bob did)"
as alice-laptop alice item list api-prod
if as bob-laptop bob item list "$TEAM" 2>/dev/null; then echo "FAIL: bob still has access"; exit 1; fi
echo "bob is locked out"

step "alice: recover on a new device from the kit"
KIST_RECOVERY_KIT="$KIT" as alice-new alice recover --device-name rebuilt
as alice-new alice item get Personal github --field password

step "all good"
rm -rf "$WORK"
