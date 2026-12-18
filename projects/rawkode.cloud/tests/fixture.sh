#!/usr/bin/env bash
# Replacement for ops/resource.sh in a temporary module. No cloud clients.
set -euo pipefail
if [[ $1 == etcd ]]; then
  export PATH="$PWD/bin:$PATH"
  exec bash ops/etcd.sh "$@"
fi
resource=$1-${REVIEWED_SLOT:-cluster}
record=observed/$resource
case $2 in
  preflight|read)
    [[ ! -f observed/unreachable ]] || exit 3
    if [[ ! -f $record ]]; then
      echo absent
    elif [[ $(cat "$record") != "$REVIEWED_REVISION" ]]; then
      echo drift
    else
      echo ready
    fi
    ;;
  apply)
    case $1 in
      install) [[ ! -e $record ]] ;;
      machine) [[ -f observed/install-$REVIEWED_SLOT ]] ;;
      gateway) [[ -f observed/etcd-cluster ]] ;;
      cilium) [[ -f observed/gateway-cluster ]] ;;
      platform) [[ -f observed/cilium-cluster ]] ;;
      *) exit 1 ;;
    esac
    echo "$resource" >>observed/events
    echo "$REVIEWED_REVISION" >"$record"
    if [[ -f observed/crash-$resource ]]; then exit 79; fi
    echo applied
    ;;
  *) exit 1 ;;
esac
