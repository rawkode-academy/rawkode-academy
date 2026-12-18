#!/usr/bin/env bash
# Independent first-boot TLS smoke test. No host networking privileges,
# persistent disk, cluster apply or external identity.
set -euo pipefail
umask 077
cd "$(dirname "$0")/.."
source tests/console.sh
source ops/pin.sh
work=$(mktemp -d)
cleanup() {
  if [[ -n ${guest_pid:-} ]]; then kill "$guest_pid" 2>/dev/null || true; wait "$guest_pid" || true; fi
  rm -rf -- "$work"
}
trap cleanup EXIT
trap 'exit 130' INT TERM
export HOME="$work"
unset TALOSCONFIG KUBECONFIG
[[ $(talosctl version --client --short | tail -1) == 'Talos v1.13.14' ]]
command -v qemu-system-x86_64 >/dev/null
fetch() {
  echo "Verifying Talos v1.13.14 $1"
  if [[ -n ${TALOS_BOOT_CACHE:-} ]]; then
    cp "$TALOS_BOOT_CACHE/$1" "$work/$1"
  else
    curl -q --proto '=https' --proto-redir '=https' --connect-timeout 10 --max-time 120 --retry 1 -fsSL \
      "https://github.com/siderolabs/talos/releases/download/v1.13.14/$1" -o "$work/$1"
  fi
  echo "$2  $work/$1" | sha256sum --check
}
fetch vmlinuz-amd64 90dc1de1342a9833582b4ca14344d87253178fdaed3b1acd536a7424f19a6065
fetch initramfs-amd64.xz 83eaeeb07726ad008028d863880f689e010eea4f2e908d6a2f0fa03ef53dbf2e
port=$(python3 -c 'import socket;s=socket.socket();s.bind(("127.0.0.1",0));print(s.getsockname()[1])')
ip="127.0.0.1:$port"
echo "Booting one diskless Talos guest on restricted loopback using QEMU TCG"
qemu-system-x86_64 -no-reboot -machine q35 -accel tcg,thread=multi -cpu max -m 2400 -smp 2 \
  -display none -monitor none -serial "file:$work/console" \
  -kernel "$work/vmlinuz-amd64" -initrd "$work/initramfs-amd64.xz" \
  -append 'talos.platform=metal init_on_alloc=1 slab_nomerge pti=on consoleblank=0 nvme_core.io_timeout=4294967295 printk.devkmsg=on ima_template=ima-ng ima_appraise=fix ima_hash=sha512 console=ttyS0 talos.dashboard.disabled=1' \
  -netdev "user,id=lab,restrict=on,hostfwd=tcp:$ip-:50000" -device virtio-net-pci,netdev=lab &
guest_pid=$!
talosctl gen config lab https://10.0.2.15:6443 --talos-version v1.13.14 --kubernetes-version 1.36.8 \
  --install-disk /dev/vda -t controlplane -o "$work/disposable.yaml"
console_pin "$work/console" "$ip" 10.0.2.15 >/dev/null
timeout 25 talosctl version --insecure -n "$ip" -e "$ip" | awk '/Tag:/ { print; good+=($2=="v1.13.14") } END {exit good!=2}'
timeout 25 talosctl get machinestatus machine --insecure -n "$ip" -e "$ip" -o json |
  jq -ce '.spec|select(.stage=="maintenance" and .status.ready)'
REVIEWED_FINGERPRINT=AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=
if apply_pinned "$work/disposable.yaml" --dry-run >"$work/refusal" 2>&1; then exit 1; fi
grep -q "leaf peer certificate doesn't match" "$work/refusal"
REVIEWED_FINGERPRINT=$(console_pin "$work/console" "$ip" 10.0.2.15)
apply_pinned "$work/disposable.yaml" --dry-run >"$work/dry-run" 2>&1
grep -q 'Dry run summary' "$work/dry-run"
echo "Real Talos maintenance TLS rejected wrong key and accepted console-pinned dry run"
