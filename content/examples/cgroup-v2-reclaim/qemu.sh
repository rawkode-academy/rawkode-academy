#!/usr/bin/env bash
set -euo pipefail
d="$(dirname "$0")"
export LD_LIBRARY_PATH="$d/sys/usr/lib/x86_64-linux-gnu:$d/sys/lib/x86_64-linux-gnu"
exec timeout 110s "$d/sys/usr/bin/qemu-system-x86_64" -L "$d/sys/usr/share/qemu" -accel tcg -machine q35 -cpu max -smp 2 -m 512 -nodefaults -no-reboot -display none -monitor none -serial stdio -nic none -bios "$d/sys/usr/share/seabios/bios-256k.bin" -kernel "$d/inputs/vmlinuz-apk" -initrd "${1:-$d/overlay.gz}" -append 'console=ttyS0 quiet loglevel=4 panic=3 psi=1' -drive "if=none,id=lab,file=${2:-$d/lab.ext4},format=raw,readonly=on" -device virtio-blk-pci,drive=lab
