# Called only by the provider. Bind every operation to live provider identity.
scw version | grep -Eq '(^|[[:space:]])v?2[.]69[.]0([[:space:]]|$)'
inventory
image_path
boot=$(jq -er .boot_type <<<"$server")
case "$kind/$action" in
  install/apply)
    [[ $boot == rescue ]]
    known="$HOME/.ssh/rawkode-rescue-known-hosts"
    [[ -s $known ]]
    bash ops/image.sh "$slot"
    [[ $(cat "$artifact.id") == "$REVIEWED_SCHEMATIC" ]]
    CONFIRM_SERVER="$name" DISK_SERIAL="$REVIEWED_DISK_SERIAL" RESCUE_KNOWN_HOSTS="$known" \
      bash ops/install.sh "$slot"
    status applied ;;
  install/preflight|install/read)
    if [[ $boot == rescue && $action == preflight ]]; then status absent; fi
    [[ $boot == normal ]]
    auth=()
    if ! authenticated; then
      maintenance
      auth=(--insecure -n "$ip" -e "$ip")
    fi
    disk=$(jq -er .disk <<<"$fleet")
    timeout 15 talosctl get disks "${disk##*/}" "${auth[@]}" -o json |
      jq -e --arg serial "$REVIEWED_DISK_SERIAL" '.spec.serial==$serial'
    status ready ;;
  machine/preflight|machine/read)
    [[ $boot == normal ]]
    if authenticated; then status ready; fi
    if [[ $action == preflight ]] && maintenance; then status absent; fi ;;
  machine/apply)
    [[ $boot == normal ]]
    maintenance
    schematic=$REVIEWED_SCHEMATIC
    [[ $schematic =~ ^[0-9a-f]{64}$ ]]
    machine
    talosctl apply-config --insecure -n "$ip" -e "$ip" --file "$tmp/node.yaml"
    status applied ;;
esac
exit 1
