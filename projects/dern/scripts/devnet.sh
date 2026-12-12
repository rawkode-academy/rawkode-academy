#!/usr/bin/env bash
# Starts a fresh devnet, runs the devnet integration tests, then restarts it
# and runs the end-to-end CLI walkthrough (scripts/e2e.sh needs a fresh one)
# and the OAuth sign-in check (scripts/oauth-e2e.mjs) on the same devnet.
# Usage: scripts/devnet.sh
set -euo pipefail
cd "$(dirname "$0")/.."
ROOT=$PWD
DEVNET_PID=

start_devnet() {
  rm -f devnet/devnet.json
  (cd devnet && exec node devnet.mjs >devnet.log 2>&1) &
  DEVNET_PID=$!
  for _ in $(seq 1 90); do
    test -f devnet/devnet.json && return 0
    sleep 2
  done
  echo "devnet did not start" >&2
  cat devnet/devnet.log >&2
  return 1
}
stop_devnet() {
  if [ -n "$DEVNET_PID" ]; then
    pkill -P "$DEVNET_PID" 2>/dev/null || true
    kill "$DEVNET_PID" 2>/dev/null || true
    wait "$DEVNET_PID" 2>/dev/null || true
    DEVNET_PID=
  fi
}
# Keep the synthetic authenticator and its CLI out of the normal target directory.
fixture=$(mktemp -d)
trap 'stop_devnet; rm -rf "$fixture"' EXIT
printf '#!%s\n' "$(command -v node)" > "$fixture/key.mjs"
cat scripts/devnet-credential.mjs >> "$fixture/key.mjs"
chmod 700 "$fixture/key.mjs"

(cd devnet && npm install --workspaces=false --no-audit --no-fund)

start_devnet
DERN_DEVNET=$ROOT/devnet/devnet.json cargo test -p dern-atproto --test devnet -- --nocapture
stop_devnet

start_devnet
DERN_FIDO_PYTHON="$fixture/key.mjs" cargo build -p dern --target-dir "$fixture/target"
export DERN_BIN="$fixture/target/debug/dern"
scripts/e2e.sh devnet/devnet.json

# The OAuth check approves sign-in in a headless Chromium: the one named by
# DERN_CHROMIUM, one on PATH, or Playwright's own.
if [ -z "${DERN_CHROMIUM:-}" ]; then
  DERN_CHROMIUM=$(command -v chromium || command -v chromium-browser || command -v google-chrome || true)
fi
if [ -n "$DERN_CHROMIUM" ]; then
  export DERN_CHROMIUM
else
  (cd devnet && npx playwright install chromium)
fi
node scripts/oauth-e2e.mjs devnet/devnet.json
