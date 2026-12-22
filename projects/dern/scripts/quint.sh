#!/usr/bin/env bash
# Model-checks the Quint specs by simulation (`quint run`) and, when enabled,
# bounded model checking (`quint verify`, requires Java / Apalache).
# Safety invariants must hold; witnesses must be violated (non-vacuity).
#
# Usage:
#   scripts/quint.sh [samples]              # simulation only (default: 10000)
#   scripts/quint.sh --verify [samples]     # simulation + bounded model checking
#   QUINT_MODE=verify scripts/quint.sh      # bounded model checking only
#   QUINT_MODE=all scripts/quint.sh 10000   # simulation + bounded model checking
set -euo pipefail
cd "$(dirname "$0")/.."

MODE=${QUINT_MODE:-run}
if [ "${1:-}" = "--verify" ]; then
  MODE=all
  shift
elif [ "${1:-}" = "--verify-only" ]; then
  MODE=verify
  shift
fi

SAMPLES=${1:-10000}
BACKEND=${QUINT_BACKEND:-typescript}

run_holds() { # run_holds <file> <module> <invariant> <sim_steps> <bmc_steps>
  local file=$1 mod=$2 inv=$3 sim_steps=$4 bmc_steps=$5
  if [ "$MODE" = "run" ] || [ "$MODE" = "all" ]; then
    echo "== [run] $mod: $inv holds"
    quint run "specs/$file" --main="$mod" --invariant="$inv" --max-steps="$sim_steps" \
      --max-samples="$SAMPLES" --backend="$BACKEND" --verbosity=1
  fi
  if [ "$MODE" = "verify" ] || [ "$MODE" = "all" ]; then
    echo "== [verify] $mod: $inv holds (max-steps=$bmc_steps)"
    quint verify "specs/$file" --main="$mod" --invariant="$inv" --max-steps="$bmc_steps"
  fi
}

run_fails() { # run_fails <file> <module> <invariant> <sim_steps> <bmc_steps>
  local file=$1 mod=$2 inv=$3 sim_steps=$4 bmc_steps=$5
  if [ "$MODE" = "run" ] || [ "$MODE" = "all" ]; then
    echo "== [run] $mod: $inv is violated (expected)"
    # Random simulation can miss a deep attack trace on one seed, so an
    # expected violation gets up to three independent runs; any one that
    # finds it shows the property is not vacuous.
    local attempt found=false
    for attempt in 1 2 3; do
      if ! quint run "specs/$file" --main="$mod" --invariant="$inv" --max-steps="$sim_steps" \
        --max-samples="$SAMPLES" --backend="$BACKEND" --verbosity=0; then
        found=true
        break
      fi
      echo "no violation of $inv in $mod on run $attempt"
    done
    if [ "$found" = false ]; then
      echo "expected a simulation violation of $inv in $mod"
      exit 1
    fi
  fi
  if [ "$MODE" = "verify" ] || [ "$MODE" = "all" ]; then
    echo "== [verify] $mod: $inv is violated (expected, max-steps=$bmc_steps)"
    if quint verify "specs/$file" --main="$mod" --invariant="$inv" --max-steps="$bmc_steps"; then
      echo "expected a BMC violation of $inv in $mod"
      exit 1
    fi
  fi
}

run_holds membership.qnt membership safety 25 10
run_fails membership.qnt membershipWithoutDemotionRotation safety 25 10
run_fails membership.qnt membership witnessNoRotation 25 10
run_fails membership.qnt membership witnessNoCrash 25 10

run_holds membershiplog.qnt membershipLog safety 10 8
run_fails membershiplog.qnt membershipLogAsBefore noForkAccepted 10 8
run_fails membershiplog.qnt membershipLogAsBefore freshDeviceSeesHead 10 8
run_fails membershiplog.qnt membershipLog witnessNoSeenProgress 10 8
run_fails membershiplog.qnt membershipLog witnessNoFailedRotation 10 8
run_fails membershiplog.qnt membershipLog witnessNoStaleWrite 10 8
run_fails membershiplog.qnt membershipLogOverwriting ownWritesNeverRollBack 10 8

run_holds leftbehind.qnt leftBehind safety 16 8
run_fails leftbehind.qnt leftBehindWithoutRestore nothingLeftBehind 16 8
run_fails leftbehind.qnt leftBehindFromAnyone forgeriesStayOut 16 8
run_fails leftbehind.qnt leftBehind witnessNoRestore 16 8

run_holds pairing.qnt pairing safety 16 10
run_fails pairing.qnt pairingCompletes notEnrolled 16 10
run_fails pairing.qnt pairingCompletes notEnrolledViaDeviceChain 16 10
run_fails pairing.qnt pairingLeakyWire safety 16 10
run_fails pairing.qnt pairingWithoutRootBinding safety 16 10
run_fails pairing.qnt pairingWithoutCommitment safety 16 10

run_holds introduction.qnt introduction safety 12 8
run_fails introduction.qnt introduction notBothPinned 12 8
run_fails introduction.qnt introduction guestNeverRefuses 12 8
run_fails introduction.qnt introductionWithoutCommitment safety 12 8

run_holds certs.qnt certs safety 10 8
run_fails certs.qnt certsWithoutCascade theftContained 10 8
run_fails certs.qnt certs noDeepChain 10 8
run_fails certs.qnt certs witnessVerifyChainBlindWithoutCrl 10 8
run_fails certs.qnt certs witnessNoRootRotation 10 8

run_holds identity.qnt identity safety 12 8
run_fails identity.qnt identityWithoutMarker safety 12 8
run_fails identity.qnt identity witnessNoRevocationSeen 12 8
run_fails identity.qnt identity witnessNoForgedAccepted 12 8

run_holds rollback.qnt rollback safety 20 8
run_fails rollback.qnt rollback witnessNoProgress 20 8
run_fails rollback.qnt rollback witnessBundleNoProgress 20 8
run_fails rollback.qnt rollback witnessBundleNoLapse 20 8

run_holds travel.qnt travel safety 16 8
run_fails travel.qnt travelWithoutPurge safety 16 8
run_fails travel.qnt travelWithMutablePolicy safety 16 8
run_fails travel.qnt travel witnessNoPurge 16 8
run_fails travel.qnt travel witnessNoBlockedRead 16 8
run_fails travel.qnt travel witnessNoResyncRollbackGuard 16 8

echo "all specs ok (mode=$MODE)"
