#!/usr/bin/env bash
# Install Talos on a Scaleway Elastic Metal server and join it to the cluster.
#
# The server must be in _scaleway.controlPlanes, with its ID in the comment above it. Needs
# NetBird, 1Password, cuenv, jq, kubectl, and talosctl or nix. Safe to run again: it carries on where it stopped.
#
#   scaleway-join.sh <node>                          check the server and plan, change nothing on it
#   scaleway-join.sh <node> --erase <server-name>    ERASE BOTH DISKS and join it, 30 to 45 minutes
set -euo pipefail
cd "$(dirname "$0")/.."

ZONE="${SCW_ZONE:-fr-par-1}"
REGION="${ZONE%-*}"
DOMAIN="rka.internal"
FILE="infrastructure.cue"
OPERATOR="operator.cue"
MARK="// Written by scripts/scaleway-join.sh, which removes it again."

key="${1:?Usage: $0 <node, such as 03> [--erase <server-name>]}"
erase=""
if [[ -n "${2:-}" ]]; then
  [[ "$2" == --erase ]] || { echo "Unknown option $2" >&2; exit 1; }
  erase="${3:?--erase needs the server name}"
fi

step() { printf '\n== %s\n' "$*"; }
stop() { echo "STOPPED: $*" >&2; exit 1; }

for tool in cuenv jq curl kubectl; do command -v "$tool" >/dev/null || stop "$tool is not installed."; done
if [[ -z "${SCW_SECRET_KEY:-}" ]]; then SCW_SECRET_KEY="$(op read op://rawkode.cloud/scaleway/password)"; fi
export SCW_SECRET_KEY

api() {
  local method="$1" path="$2"; shift 2
  curl -sS --fail-with-body --max-time 30 -X "$method" -H @<(printf 'X-Auth-Token: %s' "$SCW_SECRET_KEY") \
    -H 'Content-Type: application/json' "https://api.scaleway.com${path}" "$@"
}
answers() { timeout 5 bash -c "exec 3<>/dev/tcp/$1/$2" 2>/dev/null; }

if command -v talosctl >/dev/null; then
  talosctl=(talosctl)
elif command -v nix >/dev/null; then
  talosctl=("$(nix build --no-link --print-out-paths nixpkgs#talosctl | head -1)/bin/talosctl")
else
  stop "Neither talosctl nor nix is installed."
fi
# Without a certificate, which only works before the node is configured.
talos() { timeout 20 "${talosctl[@]}" get "$1" --insecure -n "$public" -o json 2>/dev/null || true; }
kube() { kubectl --kubeconfig kubeconfig.yaml "$@"; }

entry() { grep -E "^[[:space:]]*\"${key}\": \{name:" "$FILE"; }
field() { entry | sed -nE "s/.*[{ ]$1: \"?([^\",}]+)\"?.*/\1/p"; }
set_field() {
  local old; old="$(field "$1")"
  [[ "$old" == "$2" ]] && return
  echo "Correcting $1 in ${FILE}: ${old} -> $2. Commit this."
  sed -i.bak -E "/^[[:space:]]*\"${key}\": \{name:/s/([{ ]$1: \"?)[^\",}]+/\1$2/" "$FILE"
  rm -f "${FILE}.bak"
}
[[ "$(entry | wc -l)" -eq 1 ]] || stop "\"${key}\" is not in _scaleway.controlPlanes."
name="$(field name)"
public="$(field publicIP)"
server_id="$(grep -B1 -E "^[[:space:]]*\"${key}\": \{name:" "$FILE" | grep -oE '[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}')"
host="${name}.${DOMAIN}"

if [[ -e "$OPERATOR" ]] && ! grep -qF "$MARK" "$OPERATOR"; then
  stop "${OPERATOR} exists and this script did not write it. Remove it first."
fi

# Prints the digest of a plan that only adds this node. Refuses anything else.
checked_plan() {
  local plan bad
  plan="$(cuenv --json -e production i plan)" || { printf 'STOPPED: the plan failed.\n%s\n' "$plan" >&2; return 1; }
  jq -r '.data.changes[] | select(.action != "no-op") | "  \(.action) \(.address)"' <<<"$plan" >&2
  bad="$(jq -r --arg k "_${key}" '.data.changes[]
    | select(.action == "delete" or .action == "replace" or (.action == "create" and (.address | endswith($k) | not)))
    | "  \(.action) \(.address)"' <<<"$plan")"
  [[ -z "$bad" ]] || { printf 'STOPPED: the plan does more than add this node:\n%s\n' "$bad" >&2; return 1; }
  jq -er .data.reviewedPlanDigest <<<"$plan"
}
apply() {
  local digest
  digest="$(checked_plan)"
  cuenv -e production i apply --yes --expect-plan "$digest"
}

step "Check the server"
server="$(api GET "/baremetal/v1/zones/${ZONE}/servers/${server_id}")"
current="$(jq -r .name <<<"$server")"
status="$(jq -r .status <<<"$server")"
echo "${current} (${server_id}), $(jq -r .offer_name <<<"$server"), ${status}"
jq -e --arg ip "$public" 'any(.ips[]; .address == $ip)' <<<"$server" >/dev/null || stop "${public} is not this server's address."

# Signs in now, while someone is here to use the browser.
signed_in=yes
kube get nodes || { signed_in=no; echo "kubectl could not sign in. The last check will be skipped."; }

installed=no
if answers "$public" 50000 || answers "$host" 50000; then installed=yes; fi

if [[ "$installed" == no ]]; then
  [[ "$status" == ready ]] || stop "The server is ${status}, not ready."

  step "Attach the private network"
  attachment="$(api GET "/baremetal/v3/zones/${ZONE}/server-private-networks?server_id=${server_id}" |
    jq -c 'first(.server_private_networks[]) // empty')"
  if [[ -z "$attachment" ]]; then
    [[ -n "$erase" ]] || stop "Not attached yet. Run scripts/scaleway-network.sh ${server_id} $(field ip)"
    scripts/scaleway-network.sh "$server_id" "$(field ip)"
    attachment="$(api GET "/baremetal/v3/zones/${ZONE}/server-private-networks?server_id=${server_id}" |
      jq -ce 'first(.server_private_networks[])')"
  fi
  # Scaleway chose the address if the network was attached in the console.
  while read -r id; do
    [[ -n "$id" ]] || continue
    ip="$(api GET "/ipam/v1/regions/${REGION}/ips/${id}")"
    address="$(jq -r '.address | split("/")[0]' <<<"$ip")"
    [[ "$address" == 10.78.0.* ]] || continue
    echo "Private address ${address}"
    set_field ip "$address"
  done < <(jq -r '.ipam_ip_ids[]?' <<<"$attachment")
  set_field vlan "$(jq -er .vlan <<<"$attachment")"
fi
for other in $(grep -E '^[[:space:]]*"[0-9]+": \{name:' "$FILE" | sed -nE 's/.* ip: "([^"]+)".*/\1/p' | sort | uniq -d); do
  stop "Two nodes have the address ${other}."
done

step "Plan"
checked_plan >/dev/null

if [[ "$installed" == no ]]; then
  step "Install Talos"
  if [[ -z "$erase" ]]; then
    scripts/scaleway-install.sh "$server_id" | tail -1
    printf '\nNothing changed. To ERASE BOTH DISKS of %s and join it:\n  %s %s --erase %s\n' "$current" "$0" "$key" "$current"
    exit 0
  fi
  [[ "$erase" == "$current" ]] || stop "The server is called ${current}, not ${erase}."
  if [[ "$current" != "$name" ]]; then
    jq -n --arg n "$name" '{name: $n}' |
      api PATCH "/baremetal/v1/zones/${ZONE}/servers/${server_id}" --data-binary @- >/dev/null
    echo "Renamed ${current} to ${name}"
  fi
  scripts/scaleway-install.sh "$server_id" --erase "$name"
  for ((i = 0; i < 270; i++)); do
    answers "$public" 50000 && break
    if ((i % 12 == 0)); then
      echo "$(date +%H:%M) waiting for Talos on ${public}:50000"
      # Only this field shows a failed install. The first pass may still see the previous one's.
      if ((i > 0)); then
        install="$(api GET "/baremetal/v1/zones/${ZONE}/servers/${server_id}" 2>/dev/null | jq -r '.install.status // empty' || true)"
        [[ "$install" != error ]] || stop "Scaleway's installer failed, so Talos was not written. Run this again."
      fi
    fi
    sleep 10
  done
  answers "$public" 50000 || stop "Talos did not answer in 45 minutes. If the server runs Ubuntu, run this again."
elif [[ -z "$erase" ]]; then
  echo "Talos already answers. To carry on: $0 ${key} --erase ${current}"
  exit 0
fi

# The configuration matches the network card by MAC address. A wrong one would leave the node
# without a network, so read it from the server while it still answers without a certificate.
if ! answers "$host" 50000; then
  link="$(talos addresses | jq -rs --arg ip "$public" \
    'first(.[] | select(.spec.address // "" | startswith($ip + "/")).spec.linkName) // empty' || true)"
  mac="$(talos links | jq -rs --arg l "$link" \
    'first(.[] | select(.metadata.id == $l).spec.hardwareAddr) // empty | ascii_downcase' || true)"
  if [[ -n "$mac" ]]; then
    echo "MAC address ${mac}"
    set_field mac "$mac"
  else
    echo "Could not read the MAC address. Using $(field mac) from ${FILE}."
  fi
fi

if ! answers "$host" 50000; then
  step "Join the cluster"
  mine="$(curl -4 -fsS --max-time 10 https://checkip.amazonaws.com)"
  [[ "$mine" =~ ^[0-9]+(\.[0-9]+){3}$ ]] || stop "Could not find this computer's public address."
  printf '%s\npackage cuenv\n\n_operatorCIDRs: ["%s/32"]\n_operatorNodes: ["%s"]\n' "$MARK" "$mine" "$key" >"$OPERATOR"
  apply
  for ((i = 0; i < 60; i++)); do answers "$host" 50000 && break; sleep 5; done
  answers "$host" 50000 || stop "${host} does not answer over NetBird. ${OPERATOR} is still there, so this computer can reach ${public}."
fi

step "Close the public Talos API"
rm -f "$OPERATOR"
apply
if answers "$public" 50000; then stop "${public}:50000 still answers from here."; fi

step "Check the node"
if [[ "$signed_in" == no ]]; then stop "The node is configured, but kubectl could not sign in, so its state is not checked."; fi
kube wait --for=condition=Ready "node/${name}" --timeout=10m
# This asks the API server on the new node, which reads from the etcd on the same node.
kube --server="https://${public}:6443" get --raw '/readyz?verbose' | grep -E 'etcd|readyz check'
kube get nodes -o wide
git --no-pager diff --stat -- "$FILE"
printf '\n%s has joined the cluster.\n' "$name"
