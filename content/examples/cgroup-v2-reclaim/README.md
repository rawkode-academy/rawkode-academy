# Isolated memory.high benchmark evidence

Synthetic workload and disposable Linux guest, not Kubernetes. Do not modify a
live cluster's cgroups. The `init*` files are guest PID 1 scripts, not host scripts: they mount filesystems, write guest cgroups and power off the machine. Boot them only in an isolated guest. All instrumented kernel operations ran inside an
x86_64 QEMU 10.0.13 TCG guest (q35, CPU max, 2 vCPUs, 512 MiB, networking
disabled), Alpine linux-virt 6.12.121-0-virt, cgroup v2, ext4 on a
read-only virtio block device. Boot flag psi=1. GCC Debian 14.2.0-19.

Artifact source/pins:

- Alpine v3.22 official linux-virt-6.12.121-r0.apk SHA256 9fb55796e55bf43b9e25be9a30dc91c44b99b9a5242f7a69cfa9fad318653257;
  extracted vmlinuz SHA256 45c0fa35071b8cadbd56fb5392dd446a14e54ff4ff9e0ae627a51f99ceb6555d.
- bpftrace v0.23.5 upstream x86_64 AppImage SHA256
  1f70273dcc629ce0a7c9b449defb60c72fcccca23fd042700c0bba9338eaff7d.
  Extracted AppImage on host with --appimage-extract; guest mounted the
  read-only disk and symlinked /nix to /mnt/nix; no FUSE used.

Files:

- reclaim.c: six-run latency comparison worker. reclaim-bpf.c: same worker
  with distinct diagnostic thread names for the separate measured BPF run.
- init, init-memcg, init-bpf: verbatim PID 1 guest launchers. The failed
  /dev/sda fallback in raw logs precedes successful /dev/vda mount.
- reclaim.bt: exact memcg-specific eBPF program.
- results.csv and run5.log: six runs, alternating blocks A B B A A B,
  separate untouched 96 MiB zero-valued ext4 files, sequential warmup plus
  12,000 predictable random 4 KiB preads each. Cgroup memory.max 160 MiB,
  swap.max 0 for both. memory.high max vs 40 MiB. Counter/PSI differences
  include warmup; latency samples exclude warmup. Ordinary global direct
  reclaim event pair instrumented in this run, but did not fire.
- run-memcg.log is a separate ftrace confirmation using the memcg-specific
  pair. Do not rely on displayed comm to precisely bound warmup on old
  formatted ftrace events; prefer the event-time eBPF result.
- run-bpf2.log: separate BPF run, A and B, same synthetic workload. Named
  command is applied after warmup. No matching baseline samples and 113 BPF
  pairs in treatment. The per-TID aggregate measures intervals, not the
  share of a particular read's latency. TCG scheduling/host storage can
  influence absolute latency; this is not a hardware or production claim.

Local reconstruction: provide QEMU 10.0.13, e2fsprogs, GCC with static libc,
Debian BusyBox static, Python 3, and the pinned package above. Put the
Alpine APK in inputs/linux-virt.apk; modules.py takes the experiment root,
extracts vmlinuz and necessary modules to guest. Place init in guest/init
and static BusyBox in guest/lab/bin/busybox; mark both executable. Compile
the C source with gcc -O2 -Wall -Wextra -Werror -static into guest/reclaim.
Create six materialized 96 MiB files named base-1.bin, high-1.bin and so on
under diskdir; use mke2fs -t ext4 -d diskdir lab.ext4 1024M for the guest.
newc.py packages the guest folder as overlay.gz. qemu.sh records exact boot
flags; it expects QEMU and its distro packages extracted under sys as in
the test, or adapt executable, firmware and library paths for your install.
For the BPF variant use the BPF init and C file, copy extracted Nix store
closure and probe into the disk, and put a symlink bpftrace on the disk to
the /nix/store executable. Raw logs and CSV are the measured data; the repository stores serial line endings as LF. `SHA256SUMS` covers those checked-in bytes.
