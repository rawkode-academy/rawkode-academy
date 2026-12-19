#!/usr/bin/env bash
# One local entry point. No remote state, orders or service credentials.
set -euo pipefail
umask 077
cd "$(dirname "$0")/../../.."
if [[ ${1:-} != --bounded ]]; then
  exec timeout --kill-after=120s 75m bash projects/rawkode.cloud/tests/run.sh --bounded
fi
for cmd in bash git tar xz gzip curl jq python3 openssl sha256sum timeout go nix; do
  command -v "$cmd" >/dev/null || { echo "Install $cmd first" >&2; exit 1; }
done
[[ $(uname -sm) == 'Linux x86_64' ]] || { echo 'Requires Linux amd64' >&2; exit 1; }
project="$PWD/projects/rawkode.cloud"
vm=()
if [[ -n ${ISOLATED_QEMU_LAB:-} ]]; then
  if (( EUID != 0 )); then vm=(sudo -n); fi
  "${vm[@]}" env -i PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin \
    ISOLATED_QEMU_LAB="$ISOLATED_QEMU_LAB" bash "$project/tests/probe.sh" require
else
  bash "$project/tests/probe.sh"
fi
bash "$project/tests/tools.sh"
export PATH="$project/.tmp/bin:$PATH"
cuenv sync -A
cd "$project"
cuenv task build-provider
cuenv task check
go -C provider test -mod=readonly ./...
go -C provider vet -mod=readonly ./...
for mode in metal-plan production order-ok order fixture api qemu-plan; do
  echo "Testing $mode"
  timeout --kill-after=90s 10m bash tests/lab.sh "$mode"
done
if [[ -n ${ISOLATED_QEMU_LAB:-} ]]; then
  # Only the isolated, disposable QEMU lab needs network administration.
  "${vm[@]}" env -i PATH="$project/.tmp/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin" \
    HOME=/root CUE_CACHE_DIR="${CUE_CACHE_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}/cue}" \
    ISOLATED_QEMU_LAB="$ISOLATED_QEMU_LAB" timeout --kill-after=120s 45m bash tests/lab.sh qemu
elif command -v qemu-system-x86_64 >/dev/null; then
  timeout --kill-after=30s 10m bash tests/kernel.sh
  echo 'Single-kernel and API checks passed. Three-node test not requested.'
else
  echo 'API and provider checks passed. QEMU absent, no Talos guest booted.'
fi
