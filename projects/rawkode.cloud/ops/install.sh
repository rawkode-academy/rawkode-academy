#!/usr/bin/env bash
source ops/common.sh "$1"
confirm
: "${DISK_SERIAL:?Confirm the intended blank OS disk by serial number}"
: "${RESCUE_KNOWN_HOSTS:?Supply a verified rescue host key file}"
[[ $DISK_SERIAL =~ ^[a-zA-Z0-9._-]+$ ]] || die "Invalid serial"
inventory
[[ $(jq -r .boot_type <<<"$server") == rescue ]] || die "Boot the selected machine into rescue first"
public=$(jq -er '[.ips[].address | select(test("^[0-9.]+$"))] | select(length==1) | .[0]' <<<"$server")
image_path
sha256sum -c "$artifact.sha256"
[[ $(cat "$artifact.id") == "${REVIEWED_SCHEMATIC:?Missing reviewed schematic}" ]]
printf '%s  %s\n' "${REVIEWED_IMAGE_SHA256:?Missing reviewed image digest}" "$artifact.zst" | sha256sum -c -
disk=$(jq -er '.disk|select(test("^/dev/nvme[0-9]+n[0-9]+$"))' <<<"$fleet")
nic=$(jq -er '.uplink|select(test("^[a-z][a-z0-9]+$"))' <<<"$fleet")
ssh_opts=(-o BatchMode=yes -o StrictHostKeyChecking=yes -o UserKnownHostsFile="$RESCUE_KNOWN_HOSTS")
target="root@$public"
# Transfer before writing. A broken connection must not stream a partial image to disk.
remote=$(ssh "${ssh_opts[@]}" "$target" 'umask 077; mktemp /run/rawkode.XXXXXXXX')
[[ $remote =~ ^/run/rawkode\.[a-zA-Z0-9]+$ ]] || die "Unexpected rescue path"
ssh "${ssh_opts[@]}" "$target" "cat > $remote" <"$artifact.zst"
hash=$(sha256sum "$artifact.zst" | cut -d' ' -f1)
[[ $hash == "$REVIEWED_IMAGE_SHA256" ]]
[[ $DISK_SERIAL == "$REVIEWED_DISK_SERIAL" && $REVIEWED_WRITE_APPROVAL == "install-$id-$DISK_SERIAL" ]]
# Persist outside both the install disk and Cuenv state before any disk I/O.
python3 -I ops/journal.py disk claim >/dev/null
ssh "${ssh_opts[@]}" "$target" bash -s -- "$disk" "$DISK_SERIAL" "$nic" "$remote" "$hash" <<'RESCUE'
set -euo pipefail
disk=$1
trap 'rm -f "$4"' EXIT
[[ -e /sys/firmware/efi && -e /sys/class/net/$3/device && -b $disk ]]
[[ "$(lsblk -dnro SERIAL "$disk" | xargs)" == "$2" ]]
[[ $(lsblk -nr -o TYPE "$disk") == disk ]] || { echo 'Refusing a partitioned or busy disk' >&2; exit 1; }
mounts=$(lsblk -nr -o MOUNTPOINTS "$disk" | tr -d '[:space:]')
[[ -z $mounts ]]
signatures=$(wipefs -n --noheadings "$disk")
[[ -z $signatures ]] || { echo 'Refusing a disk with existing signatures' >&2; exit 1; }
echo "$5  $4" | sha256sum --check
zstd -t "$4"
zstd -dc "$4" | dd of="$disk" bs=4M conv=fsync status=progress
sync
bytes=$(zstd -dc "$4" | wc -c)
expected=$(zstd -dc "$4" | sha256sum)
[[ $bytes -gt 0 && $(head -c "$bytes" "$disk" | sha256sum) == "$expected" ]]
RESCUE
python3 -I ops/journal.py disk complete
scw baremetal server reboot "$id" zone="$zone" boot-type=normal
