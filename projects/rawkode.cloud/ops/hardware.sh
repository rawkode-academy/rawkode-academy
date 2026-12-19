# Called only by the provider. Bind every operation to live provider identity.
scw version | grep -Eq '(^|[[:space:]])v?2[.]69[.]0([[:space:]]|$)'
inventory
image_path
boot=$(jq -er .boot_type <<<"$server")
source ops/verify-machine.sh
schematic=$REVIEWED_SCHEMATIC
disk=$(jq -er .disk <<<"$fleet")
export REVIEWED_DISK_PATH="$disk"
verify_disk() {
  timeout 15 talosctl get disks "${disk##*/}" "$@" -o json |
    jq -e --arg serial "$REVIEWED_DISK_SERIAL" '.spec.serial==$serial'
}
verify_running() {
  verify_disk
  timeout 15 talosctl get extensions -o json |
    jq -se --arg id "$schematic" '[.[] | .spec.metadata | select(.name=="schematic") | .version]==[$id]'
  machine
  verify_machine
}
case "$kind/$action" in
  install/apply)
    [[ $boot == rescue ]]
    known="$HOME/.ssh/rawkode-rescue-known-hosts"
    [[ -s $known ]]
    if [[ ! -s $artifact.zst || ! -s $artifact.id || ! -s $artifact.sha256 ]]; then
      bash ops/image.sh "$slot"
    fi
    [[ $(cat "$artifact.id") == "$REVIEWED_SCHEMATIC" ]]
    CONFIRM_SERVER="$name" DISK_SERIAL="$REVIEWED_DISK_SERIAL" RESCUE_KNOWN_HOSTS="$known" \
      bash ops/install.sh "$slot"
    status applied ;;
  install/preflight|install/read)
    if [[ $boot == rescue && $action == preflight ]]; then
      python3 -I ops/journal.py disk available
      status absent
    fi
    [[ $boot == normal ]]
    python3 -I ops/journal.py disk verify
    if authenticated; then
      verify_running
    else
      maintenance
      verify_disk --insecure -n "$ip" -e "$ip"
    fi
    status ready ;;
  machine/preflight|machine/read)
    [[ $boot == normal ]]
    python3 -I ops/journal.py disk verify
    if authenticated; then
      verify_running
      status ready
    fi
    if [[ $action == preflight ]] && maintenance; then status absent; fi ;;
  machine/apply)
    [[ $boot == normal && $REVIEWED_FINGERPRINT =~ ^[A-Za-z0-9+/]{43}=$ ]]
    python3 -I ops/journal.py disk verify
    maintenance
    verify_disk --insecure -n "$ip" -e "$ip"
    machine
    source ops/pin.sh
    apply_pinned "$tmp/node.yaml"
    status applied ;;
esac
exit 1
