#!/usr/bin/env bash
# Model-checks the Quint specs by simulation. Safety invariants must hold;
# witnesses must be violated (they show the models are not vacuous).
# Usage: scripts/quint.sh [samples]
set -euo pipefail
cd "$(dirname "$0")/.."
SAMPLES=${1:-10000}
BACKEND=${QUINT_BACKEND:-typescript}

holds() { # holds <file> <module> <invariant> <steps>
  echo "== $2: $3 holds"
  quint run "specs/$1" --main="$2" --invariant="$3" --max-steps="$4" \
    --max-samples="$SAMPLES" --backend="$BACKEND" --verbosity=1
}
fails() { # fails <file> <module> <invariant> <steps>
  echo "== $2: $3 is violated (expected)"
  if quint run "specs/$1" --main="$2" --invariant="$3" --max-steps="$4" \
    --max-samples="$SAMPLES" --backend="$BACKEND" --verbosity=0; then
    echo "expected a violation of $3 in $2"
    exit 1
  fi
}

holds membership.qnt membership safety 25
fails membership.qnt membershipWithoutDemotionRotation safety 25
holds membershiplog.qnt membershipLog safety 8
fails membershiplog.qnt membershipLogAsBefore noForkAccepted 8
fails membershiplog.qnt membershipLogAsBefore freshDeviceSeesHead 8
holds pairing.qnt pairing safety 12
fails pairing.qnt pairingCompletes notEnrolled 12
holds certs.qnt certs safety 10
fails certs.qnt certsWithoutCascade theftContained 10
fails certs.qnt certs noDeepChain 10
holds rollback.qnt rollback safety 20
fails rollback.qnt rollback witnessNoProgress 20
echo "all specs ok"
