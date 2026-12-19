# Isolated `memory.high` reclaim lab evidence

This directory holds the scripts, C workers, `bpftrace` probe, CSV summary, and raw QEMU serial logs behind the cgroup v2 memory-reclaim article. Everything ran against a synthetic buffered-read workload inside a disposable Linux VM, not on a Kubernetes cluster.

> **Safety note:** Do not modify cgroup files on a live cluster. The `init*` scripts in this directory are guest PID 1 scripts — they mount filesystems, write cgroups, and power off the machine. Run them only inside an isolated VM.

## Environment

- **Guest:** x86_64 QEMU 10.0.13 TCG (`q35`, `-cpu max`, 2 vCPUs, 512 MiB RAM, networking disabled)
- **Kernel:** Alpine `linux-virt` `6.12.121-0-virt`, unified cgroup v2, boot flag `psi=1`
- **Storage:** read-only ext4 image over `virtio-blk`
- **Toolchain:** GCC Debian `14.2.0-19`

## Pinned inputs

- Alpine v3.22 `linux-virt-6.12.121-r0.apk`
  - APK SHA256: `9fb55796e55bf43b9e25be9a30dc91c44b99b9a5242f7a69cfa9fad318653257`
  - Extracted `vmlinuz` SHA256: `45c0fa35071b8cadbd56fb5392dd446a14e54ff4ff9e0ae627a51f99ceb6555d`
- `bpftrace` v0.23.5 upstream x86_64 AppImage
  - AppImage SHA256: `1f70273dcc629ce0a7c9b449defb60c72fcccca23fd042700c0bba9338eaff7d`
  - Extracted on the host with `--appimage-extract`; the guest mounts the read-only disk and symlinks `/nix` to `/mnt/nix` (no FUSE used).

## Files

- `reclaim.c` — six-run latency comparison worker.
- `reclaim-bpf.c` — same worker with distinct post-warmup thread names (`reclaim-base` / `reclaim-high`) for the separate `bpftrace` pass.
- `init`, `init-memcg`, `init-bpf` — verbatim guest PID 1 launchers. The failed `/dev/sda` mount in the serial logs is expected and immediately falls back to `/dev/vda`.
- `reclaim.bt` — `bpftrace` probe attached to `mm_vmscan_memcg_reclaim_begin/end`.
- `results.csv` and `run5.log` — six interleaved runs (`base-1`, `high-1`, `high-2`, `base-2`, `base-3`, `high-3`) on separate untouched 96 MiB zero-filled ext4 files (sequential warmup plus 12,000 deterministic random 4 KiB `pread` calls each). Both sets use `memory.max=160 MiB` and `memory.swap.max=0`; `memory.high` is `max` vs `40 MiB`. Counters and PSI totals include warmup; latency percentiles exclude warmup. This pass traced global `mm_vmscan_direct_reclaim_begin/end`, which did not fire.
- `run-memcg.log` — separate six-run ftrace pass tracing `mm_vmscan_memcg_reclaim_begin/end`. Because ftrace resolves PID names lazily when formatting the trace buffer, use the event-time `bpftrace` pass (`run-bpf2.log`) to separate warmup from timed reads.
- `run-bpf2.log` — separate two-run `bpftrace` pass (`base-1` and `high-1`, same workload). Thread renaming happens after warmup, producing 0 baseline pairs and 113 `reclaim-high` pairs. Per-TID reclaim intervals measure time inside `try_to_free_mem_cgroup_pages()`, not the exact share of any single `pread`. TCG scheduling and host storage affect absolute latencies, so these numbers demonstrate the kernel mechanism rather than hardware or production performance.
- `modules.py`, `newc.py`, `qemu.sh` — helper scripts to extract kernel modules, build the initramfs overlay, and boot QEMU with the exact recorded flags.
- `SHA256SUMS` — SHA-256 checksums for the checked-in files (serial logs are stored with LF line endings).

## Rebuilding the lab locally

1. Install QEMU 10.0.13, `e2fsprogs`, GCC with static libc, static Debian BusyBox, and Python 3.
2. Save the pinned Alpine APK as `inputs/linux-virt.apk`, then run `python3 modules.py <experiment-root>` to extract `vmlinuz-apk` and the required kernel modules (`virtio_blk`, `ext4`, `crc32c_generic`) into `guest/`.
3. Copy `init` to `guest/init` and static BusyBox to `guest/lab/bin/busybox`, marking both executable.
4. Build the worker: `gcc -O2 -Wall -Wextra -Werror -static reclaim.c -o guest/reclaim`.
5. Create six materialized 96 MiB files (`base-1.bin` .. `base-3.bin`, `high-1.bin` .. `high-3.bin`) under `diskdir/`, then build the image with `mke2fs -t ext4 -d diskdir lab.ext4 1024M`.
6. Package `guest/` into `overlay.gz` with `python3 newc.py guest overlay.gz`.
7. Boot via `qemu.sh` (which expects QEMU and its libraries under `sys/`, or adjust the binary, BIOS, and `LD_LIBRARY_PATH` paths for your host install).
8. For the `bpftrace` variant, use `init-bpf` and `reclaim-bpf.c`, copy the extracted Nix store closure and `reclaim.bt` into `diskdir/`, and add a `bpftrace` symlink on the disk pointing to the `/nix/store/...` executable.
