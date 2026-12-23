#!/usr/bin/env bash
# Replace everything on a Scaleway Elastic Metal server with Talos.
#
# Scaleway has no Talos image, so this reinstalls Ubuntu with a cloud-init script
# that writes Talos over it and reboots into maintenance mode. ERASES BOTH DISKS.
#
#   scaleway-install.sh <server-id>                    show what would happen
#   scaleway-install.sh <server-id> --erase <name>     do it
set -euo pipefail

TALOS_VERSION="v1.13.14"
SCHEMATIC="93d1d036e8f4651323cbcb6cf28f1811a0111e7ccb7ec1194cf4599593039230"
IMAGE_URL="https://factory.talos.dev/image/${SCHEMATIC}/${TALOS_VERSION}/metal-amd64.raw.zst"
ZONE="${SCW_ZONE:-fr-par-1}"

server_id="${1:?Usage: $0 <server-id> [--erase <server-name>]}"
confirm=""
if [[ "${2:-}" == --erase ]]; then confirm="${3:?--erase needs the server name}"; fi
: "${SCW_SECRET_KEY:?Set SCW_SECRET_KEY}"

api() {
  local method="$1" path="$2"; shift 2
  curl -sS --fail-with-body --max-time 30 -X "$method" -H @<(printf 'X-Auth-Token: %s' "$SCW_SECRET_KEY") \
    -H 'Content-Type: application/json' "https://api.scaleway.com/baremetal/v1/zones/${ZONE}${path}" "$@"
}

server="$(api GET "/servers/${server_id}")"
name="$(jq -r .name <<<"$server")"
ip="$(jq -r 'first(.ips[] | select(.version == "IPv4")).address' <<<"$server")"
echo "Server: ${name} (${server_id}), $(jq -r .offer_name <<<"$server"), ${ip}, $(jq -r .status <<<"$server")"

if timeout 5 bash -c "exec 3<>/dev/tcp/${ip}/50000" 2>/dev/null; then
  echo "Port 50000 answers, so this server already runs Talos. Refusing." >&2
  exit 1
fi
[[ "$(jq -r .status <<<"$server")" == ready ]] || { echo "Server is not ready." >&2; exit 1; }

os_id="$(api GET "/os?offer_id=$(jq -r .offer_id <<<"$server")&page_size=100" |
  jq -er 'first(.os[] | select(.enabled and .cloud_init_supported and .custom_partitioning_supported
    and .name == "Ubuntu" and (.version | startswith("24.04")))).id')"

user_data="$(cat <<PIVOT
#!/usr/bin/env bash
set -xeuo pipefail
# In a function so bash holds all of it in memory before the disk is overwritten.
main() {
  export DEBIAN_FRONTEND=noninteractive
  apt-get -o DPkg::Lock::Timeout=300 update -qq
  apt-get -o DPkg::Lock::Timeout=300 install -y -qq zstd gdisk efibootmgr
  test -d /sys/firmware/efi

  stage=/dev/shm/talos
  mkdir -p \$stage/lib
  for bin in sgdisk efibootmgr; do
    cp "\$(command -v \$bin)" \$stage/
    ldd "\$(command -v \$bin)" | awk '/=>/{print \$3}' | xargs -I{} cp -n {} \$stage/lib/
  done
  curl -fSL --retry 5 -o \$stage/talos.raw.zst "${IMAGE_URL}"
  zstd -t \$stage/talos.raw.zst

  # Stale entries make the firmware boot the old system.
  for entry in /sys/firmware/efi/efivars/Boot0*; do
    [ -e "\$entry" ] || continue
    chattr -i "\$entry" || true
    rm -f "\$entry" || true
  done

  swapoff -a
  wipefs -a -f /dev/nvme1n1p* /dev/nvme1n1 || true
  # The running system is gone after this line. Only /dev/shm is safe to use.
  zstd -dc \$stage/talos.raw.zst | dd of=/dev/nvme0n1 bs=4M conv=fsync
  LD_LIBRARY_PATH=\$stage/lib \$stage/sgdisk -e /dev/nvme0n1 || true
  LD_LIBRARY_PATH=\$stage/lib \$stage/efibootmgr --create --disk /dev/nvme0n1 --part 1 \
    --label Talos --loader '\EFI\BOOT\BOOTX64.EFI' || true
  echo b > /proc/sysrq-trigger
}
main
PIVOT
)"
bash -n <<<"$user_data"
# Scaleway only accepts #cloud-config documents.
cloud_config="#cloud-config
write_files:
  - path: /usr/local/bin/talos-install
    permissions: '0755'
    encoding: b64
    content: $(base64 -w0 <<<"$user_data")
runcmd:
  - [/usr/local/bin/talos-install]
"

# Ubuntu goes on the first disk only, without RAID, so it can be overwritten.
install="$(jq --arg os "$os_id" '
  def part($label; $number; $size): {label: $label, number: $number, size: $size, use_all_available_space: ($size == 0)};
  {
    os_id: $os,
    hostname: "talos-install",
    ssh_key_ids: .install.ssh_key_ids,
    partitioning_schema: {
      disks: [
        {device: "/dev/nvme0n1", partitions: [
          part("uefi"; 1; 536870912), part("swap"; 2; 4294967296),
          part("boot"; 3; 536870912), part("root"; 4; 0)]},
        {device: "/dev/nvme1n1", partitions: [part("data"; 1; 0)]}
      ],
      raids: [],
      filesystems: [
        {device: "/dev/nvme0n1p1", format: "fat32", mountpoint: "/boot/efi"},
        {device: "/dev/nvme0n1p3", format: "ext4", mountpoint: "/boot"},
        {device: "/dev/nvme0n1p4", format: "ext4", mountpoint: "/"}
      ],
      zfs: {pools: []}
    }
  }' <<<"$server")"

jq -e '.ssh_key_ids | length > 0' <<<"$install" >/dev/null ||
  { echo "The server has no SSH key, and Scaleway needs one to install. Start any install of it in the console with a key first." >&2; exit 1; }

if [[ -z "$confirm" ]]; then
  jq . <<<"$install"
  echo "Nothing changed. To erase both disks and install Talos ${TALOS_VERSION}: $0 ${server_id} --erase ${name}"
  exit 0
fi
[[ "$confirm" == "$name" ]] || { echo "The server is called ${name}, not ${confirm}." >&2; exit 1; }

jq -n --arg data "$(base64 -w0 <<<"$cloud_config")" '{user_data: $data}' |
  api PATCH "/servers/${server_id}" --data-binary @- >/dev/null
api POST "/servers/${server_id}/install" --data-binary "$install" >/dev/null
echo "Reinstalling. Talos should answer on ${ip}:50000 in 15 to 30 minutes."
echo "Until it is configured, anyone can configure it: run the apply as soon as it answers."
