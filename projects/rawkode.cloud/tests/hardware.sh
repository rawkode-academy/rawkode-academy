# Exercise the actual disk and machine adapters. Stub only the transports.
(
  cd "$project"
  export CUE_CACHE_DIR="${CUE_CACHE_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}/cue}"
  export HOME="$lab/hardware" MOCK_ORDERED=yes
  mkdir -p "$HOME/.local/state/rawkode-cloud" "$HOME/bin" .tmp
  source ops/common.sh cp01
  inventory
  image_path
  echo "$project" >"$HOME/.local/state/rawkode-cloud/authority"
  # common.sh sets project to the provider project UUID.
  export REVIEWED_SLOT=cp01 REVIEWED_SERVER_ID="$id" REVIEWED_PRIVATE_IP="$ip" REVIEWED_VLAN="$vlan"
  export REVIEWED_DISK_PATH=/dev/nvme0n1 REVIEWED_DISK_SERIAL=BLANK REVIEWED_WRITE_APPROVAL="install-$id-BLANK"
  export REVIEWED_SCHEMATIC="$(printf 'd%.0s' {1..64})" REVIEWED_ISOLATION=external-acl-confirmed
  export TALOS_SECRETS_YAML="$(cat "$lab/bundle")"
  export CONFIRM_SERVER="$name" DISK_SERIAL=BLANK RESCUE_KNOWN_HOSTS="$HOME/keys"
  echo test >"$RESCUE_KNOWN_HOSTS"
  echo "$REVIEWED_SCHEMATIC" >"$artifact.id"
  echo mock-image >"$artifact.zst"
  sha256sum "$artifact.zst" >"$artifact.sha256"
  export REVIEWED_IMAGE_SHA256="$(cut -d' ' -f1 "$artifact.sha256")"
  cat >"$HOME/bin/ssh" <<'MOCK'
#!/usr/bin/env bash
set -eu
case "$*" in
  *mktemp*) echo /run/rawkode.fakedisk ;;
  *'cat >'*) cat >/dev/null ;;
  *'bash -s --'*)
    cat >"$HOME/remote"
    grep -q 'dd of=' "$HOME/remote"
    grep -q 'head -c' "$HOME/remote"
    echo write >>"$HOME/effects"
    [[ ! -f $HOME/lose-write ]] ;;
  *) exit 1 ;;
esac
MOCK
  cat >"$HOME/bin/talosctl" <<'MOCK'
#!/usr/bin/env bash
set -eu
case "$*" in
  'get disks nvme0n1 -o json') echo '{"spec":{"serial":"BLANK"}}' ;;
  'get extensions -o json') jq -cn --arg v "${LIVE_SCHEMATIC:-$REVIEWED_SCHEMATIC}" '{spec:{metadata:{name:"schematic",version:$v}}}' ;;
  'get machineconfig '*' -o json') jq -Rn --rawfile yaml "$HOME/$3" '{spec:$yaml}' ;;
  *) exec "$REAL_TALOS" "$@" ;;
esac
MOCK
  chmod +x "$HOME/bin/"*
  export REAL_TALOS="$(command -v talosctl)" PATH="$HOME/bin:$PATH"
  schematic=$REVIEWED_SCHEMATIC
  machine
  cp "$tmp/node.yaml" "$HOME/v1alpha1"
  cp "$tmp/node.yaml" "$HOME/persistent"
  read_node='set -euo pipefail; source ops/common.sh cp01; authenticated(){ return 0; }; status(){ [[ $1 == ready ]]; exit 0; }; kind=$1; action=read; source ops/hardware.sh'
  reject bash -c "$read_node" _ install
  # A lost response during the write leaves permanent ambiguity. No receipt.
  touch "$HOME/lose-write"
  reject env MOCK_RESCUE=yes bash ops/install.sh cp01
  reject env MOCK_RESCUE=yes bash ops/install.sh cp01
  reject bash -c "$read_node" _ install
  [[ $(wc -l <"$HOME/effects") == 1 ]]
  # Independent disposable authority for a successful readback, lost reboot reply.
  mv "$HOME/.local/state/rawkode-cloud" "$HOME/interrupted-test"
  mkdir "$HOME/.local/state/rawkode-cloud"
  cp "$HOME/interrupted-test/authority" "$HOME/.local/state/rawkode-cloud/"
  unlink "$HOME/lose-write"
  reject env MOCK_RESCUE=yes bash ops/install.sh cp01
  reject env MOCK_RESCUE=yes bash ops/install.sh cp01
  [[ $(wc -l <"$HOME/effects") == 2 ]]
  bash -c "$read_node" _ install >/dev/null
  bash -c "$read_node" _ machine >/dev/null
  reject env REVIEWED_IMAGE_SHA256="$(printf '0%.0s' {1..64})" bash -c "$read_node" _ install
  reject env LIVE_SCHEMATIC=wrong bash -c "$read_node" _ machine
  for change in 's/10.77.0.21/10.77.0.99/' 's/nvme0n1/nvme1n1/' 's/metal-installer/other-installer/' 's/eno1.123/eno1.124/'; do
    sed "$change" "$HOME/v1alpha1" >"$HOME/persistent"
    reject bash -c "$read_node" _ machine
  done
  echo 'Verified single disk-write intent, readback receipt, running schematic and active/persisted config refusal paths'
)
