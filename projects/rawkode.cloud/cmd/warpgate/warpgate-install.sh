# Sourced on the gateway. Never expose the final path without its owner.
stage_gateway() (
  set -euo pipefail
  dest=$1 group=$2 digest=$3
  shift 3
  stage=$(mktemp -d "$dest.stage.XXXXXXXX")
  trap 'rm -rf -- "$stage"' EXIT
  if [[ -d $dest ]]; then
    [[ ! -L $dest && -O $dest && ! -L $dest/owner ]]
    cmp owner "$dest/owner"
  else
    [[ ! -e $dest && ! -L $dest ]]
  fi
  if echo "$digest  $dest/warpgate" | sha256sum --check --status 2>/dev/null; then
    cp "$dest/warpgate" "$stage/warpgate"
  else
    curl -q --proto '=https' --proto-redir '=https' --connect-timeout 10 --max-time 150 -fsSL \
      https://github.com/warp-tech/warpgate/releases/download/v0.32.0/warpgate-v0.32.0-x86_64-linux -o "$stage/warpgate"
  fi
  echo "$digest  $stage/warpgate" | sha256sum --check --status
  install -g "$group" -m 0640 "$@" "$stage/"
  chgrp "$group" "$stage" "$stage/warpgate"
  chmod 0750 "$stage" "$stage/warpgate"
  if [[ ! -d $dest ]]; then
    mv -Tn -- "$stage" "$dest"
    [[ ! -e $stage ]]
  else
    # The committed ownership marker survives every update. An interrupted
    # update is detected by cmp on the next read and can be reconciled.
    cmp owner "$dest/owner"
    for item in warpgate "$@"; do
      if [[ $item != owner ]]; then mv -Tf -- "$stage/$item" "$dest/$item"; fi
    done
  fi
)

# Commission public TCP forwarding separately. The managed service always
# stays on loopback, including on reboots. Refuse conflicting host listeners.
check_listeners() {
  local addresses
  addresses=$(ss -H -ltn '( sport = :443 or sport = :8443 )' | awk '{print $4}' | LC_ALL=C sort) || return 1
  [[ $addresses == $'127.0.0.1:443\n127.0.0.1:8443' || ( $1 == empty && -z $addresses ) ]]
}
