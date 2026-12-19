#!/usr/bin/env bash
# Non-mutating probe. Require all checks when explicitly opting in to VMs.
set -euo pipefail
failed=0
missing() { echo "Unavailable: $*"; failed=1; }
echo "Host $(uname -sm), $(nproc) CPUs"
[[ $(uname -sm) == "Linux x86_64" ]] || missing 'Linux amd64'
for d in /dev/kvm /dev/net/tun; do
  if [[ -c $d && -w $d && -r $d ]]; then echo "$d readable and writable"
  else missing "$d (character device with read/write access)"; fi
done
if [[ -c /dev/kvm && -w /dev/kvm && -r /dev/kvm && -c /dev/net/tun && -w /dev/net/tun && -r /dev/net/tun ]]; then
  python3 - <<'PY' || missing 'KVM API or TUN/TAP support'
import fcntl
with open("/dev/kvm","r+b",buffering=0) as kvm:
    if fcntl.ioctl(kvm, 0xae00, 0) != 12:
        raise SystemExit(1)
with open("/dev/net/tun","r+b",buffering=0) as tun:
    # Linux amd64 TUNGETFEATURES, IFF_TAP. Creates no interface.
    flags = fcntl.ioctl(tun, 0x800454cf, bytes(4))
    if not (int.from_bytes(flags, "little") & 0x0002):
        raise SystemExit(1)
PY
fi
available=$(awk '$1=="MemAvailable:" {print int($2/1024)}' /proc/meminfo)
disk=$(df -Pm "${TMPDIR:-/tmp}" | awk 'END {print $4}')
echo "$available MiB RAM available, $disk MiB temporary space"
(( available >= 8192 )) || missing "8 GiB available RAM"
(( disk >= 12288 )) || missing "12 GiB free temporary space for sparse images"
for cmd in ip iptables qemu-system-x86_64; do command -v "$cmd" || missing "$cmd"; done
if [[ ${1:-} == require ]]; then
  [[ $EUID == 0 ]] || missing 'isolated Linux host with root and network administration'
  [[ ${ISOLATED_QEMU_LAB:-} == 10.5.0.0/24 ]] || missing 'external isolation and subnet confirmation'
  if command -v ip >/dev/null; then
    routes=$(ip route show match 10.5.0.0/24)
    if grep -qv '^default' <<<"$routes" && [[ -n $routes ]]; then missing 'unused 10.5.0.0/24'; fi
    [[ -z $(ip route show root 10.5.0.0/24) ]] || missing 'unused 10.5.0.0/24'
  fi
  iptables -S >/dev/null || missing 'iptables access'
  exit "$failed"
fi
