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
init_as() { # init_as <home> <account> <transcript> init-args...: types the kit's last group back
  local home=$1 who=$2 out=$3 fifo line kit="" wr status
  shift 3
  fifo=$(mktemp -u)
  mkfifo "$fifo"
  exec {wr}<>"$fifo"
  : >"$out"
  set +e
  as "$home" "$who" init "$@" <"$fifo" 2>&1 | while IFS= read -r line; do
    printf '%s\n' "$line" | tee -a "$out"
    if [[ -z $kit && $line =~ (DERN-[0-9a-f-]+) ]]; then
      kit=${BASH_REMATCH[1]}
      printf '%s\n' "${kit##*-}" >&"$wr"
    fi
  done
  status=${PIPESTATUS[0]}
  set -e
  exec {wr}>&-
  rm -f "$fifo"
  return "$status"
}
step() { printf '\n\033[1m== %s\033[0m\n' "$*"; }
fail() {
  echo "FAIL: $*"
  exit 1
}

step "alice: init does not finish until the recovery kit is confirmed"
if as alice-laptop alice init --device-name laptop --dir "$WORK/alice-config" </dev/null; then
  fail "init finished without confirming the kit"
fi
echo "unconfirmed init refused"

step "alice: init with a few core types and a working copy"
init_as alice-laptop alice "$WORK/init.txt" --device-name laptop --dir "$WORK/alice-config" \
  --core-types Login,Secret,Env,Database
KIT=$(grep -o 'DERN-[0-9a-f-]*' "$WORK/init.txt")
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
if grep -q 'DERN-' "$WORK/reinit.txt"; then fail "a refused init showed a kit"; fi
[ "$(as alice-laptop alice anchor)" = "$ANCHOR" ] || fail "the trust anchor changed"

step "alice: the kit verifies; another one does not"
DERN_RECOVERY_KIT="$KIT" as alice-laptop alice kit verify
if DERN_RECOVERY_KIT="DERN-$(printf '0%.0s' $(seq 1 64))" as alice-laptop alice kit verify 2>/dev/null; then
  fail "a wrong kit verified"
fi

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

step "bob: init on another PDS; alice confirms his fingerprint and shares"
init_as bob-laptop bob "$WORK/bob-init.txt" --device-name laptop --dir "$WORK/bob-config" >/dev/null
echo y | as alice-laptop alice vault share api-prod "$(acct bob did)" --role writer
ALICE_ANCHOR=$(as alice-laptop alice anchor)
if as bob-laptop bob vault join "$TEAM" </dev/null 2>/dev/null; then
  fail "bob joined without confirming alice's fingerprint"
fi
as bob-laptop bob vault join "$TEAM" --trust "$ALICE_ANCHOR"
as bob-laptop bob item get "$TEAM" stripe --field value
as bob-laptop bob item set "$TEAM" sentry -f value=dsn-from-bob
as alice-laptop alice item list api-prod

step "alice: share one item with carol for 15 seconds"
init_as carol-laptop carol "$WORK/carol-init.txt" --device-name laptop --dir "$WORK/carol-config" \
  --core-types none >/dev/null
SHARED=$(as alice-laptop alice item share Personal github "$(acct carol did)" --ttl 15s --yes | tail -1 | tr -d ' ')
as carol-laptop carol vault join "$SHARED" --trust "$ALICE_ANCHOR"
as carol-laptop carol item get "$SHARED" github --field password
as alice-laptop alice item list Personal
as alice-laptop alice item get Personal github --field password
sleep 16
as alice-laptop alice vault sweep
if as carol-laptop carol item get "$SHARED" github 2>/dev/null; then fail "carol kept access"; fi
echo "carol's grant expired and was swept"

step "alice: pair a phone through the PDS (the phone shows the code; the laptop vouches, no kit)"
as_tty alice-phone alice device join --name phone > "$WORK/join.txt" 2>&1 &
JOIN_PID=$!
for _ in $(seq 1 50); do
  grep -q dernpair: "$WORK/join.txt" && break
  sleep 0.2
done
TICKET=$(grep -o 'dernpair:[A-Za-z0-9_-]*' "$WORK/join.txt" | head -1)
if DERN_RECOVERY_KIT="DERN-$(printf '0%.0s' $(seq 1 64))" \
  as alice-laptop alice device add - --kit <<<"$TICKET" 2>/dev/null; then
  fail "a wrong kit was accepted"
fi
as_tty alice-laptop alice device add - <<<"$TICKET"
wait $JOIN_PID
grep -v dernpair "$WORK/join.txt" | grep -v '[▀▄█]' || true
as alice-phone alice item get Personal db --field url
as alice-laptop alice device list
as alice-laptop alice device list | grep phone | grep -q 'added by' || fail "the phone was not vouched for"

step "alice: pair a tablet the other way round (the phone shows the code)"
as_tty alice-phone alice device add > "$WORK/add.txt" 2>&1 &
ADD_PID=$!
for _ in $(seq 1 50); do
  grep -q dernpair: "$WORK/add.txt" && break
  sleep 0.2
done
TICKET=$(grep -o 'dernpair:[A-Za-z0-9_-]*' "$WORK/add.txt" | head -1)
as_tty alice-tablet alice device join --name tablet --ticket - <<<"$TICKET"
wait $ADD_PID
as alice-tablet alice item get Personal db --field url
as alice-laptop alice device list | grep tablet | grep -q 'added by' || fail "the tablet was not vouched for"
PHONE=$(as alice-laptop alice device list | grep phone | cut -d' ' -f1)

step "machine: keygen, bundle, run, replay"
MACHINE=$("$DERN" machine keygen --out "$WORK/machine.key")
[ "$(stat -c %a "$WORK/machine.key")" = 600 ] || fail "machine key is not 0600"
as alice-laptop alice machine bundle api-prod --to "$MACHINE" --out "$WORK/old.json" --ttl 10m
sleep 1
as alice-laptop alice machine bundle api-prod --to "$MACHINE" --out "$WORK/new.json"
ANCHOR=$(as alice-laptop alice anchor)
"$DERN" machine run --key "$WORK/machine.key" --bundle "$WORK/new.json" --trust "$ANCHOR" \
  -- sh -c 'echo "machine sees API_KEY=$API_KEY"'
if "$DERN" machine run --key "$WORK/machine.key" --bundle "$WORK/old.json" --trust "$ANCHOR" \
  -- true 2>/dev/null; then
  fail "an older bundle was replayed"
fi
echo "older bundle refused"

step "alice: revoke the phone (needs the kit), and with it the tablet it added"
DERN_RECOVERY_KIT="$KIT" as alice-laptop alice device revoke "$PHONE" | tee "$WORK/revoke.txt"
grep -q 'Also revoked .*tablet' "$WORK/revoke.txt" || fail "revocation did not cascade to the tablet"
if as alice-phone alice item get Personal db 2>/dev/null; then fail "revoked phone still reads"; fi
if as alice-tablet alice item get Personal db 2>/dev/null; then fail "the tablet the phone added still reads"; fi
echo "phone and tablet are locked out"

step "alice: remove bob, rotating the key"
as alice-laptop alice vault unshare api-prod "$(acct bob did)"
as alice-laptop alice item list api-prod
if as bob-laptop bob item list "$TEAM" 2>/dev/null; then fail "bob still has access"; fi
echo "bob is locked out"

step "alice: recover on a new device from the kit"
DERN_RECOVERY_KIT="$KIT" as alice-new alice recover --device-name rebuilt --dir "$WORK/alice-new-config"
as alice-new alice item get Personal passport --field country
ls "$WORK/alice-new-config"

step "all good"
rm -rf "$WORK"
