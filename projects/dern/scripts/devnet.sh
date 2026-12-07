#!/usr/bin/env bash
# Starts a fresh devnet, runs the devnet integration tests, then restarts it
# and runs the end-to-end CLI walkthrough (scripts/e2e.sh needs a fresh one).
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
trap stop_devnet EXIT

(cd devnet && npm install --workspaces=false --no-audit --no-fund)

start_devnet
DERN_DEVNET=$ROOT/devnet/devnet.json cargo test -p dern-atproto --test devnet -- --nocapture
stop_devnet

start_devnet
cargo build -p dern
scripts/e2e.sh devnet/devnet.json
