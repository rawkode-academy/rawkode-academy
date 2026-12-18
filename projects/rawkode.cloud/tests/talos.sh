#!/usr/bin/env bash
# Stateful Talos transport double. Validate that the production etcd adapter
# targets only the disposable context and will not accept a learner on import.
set -euo pipefail
[[ ${TALOSCONFIG:-} == "$PWD/controller" || $* == 'version --client --short' ]]
case "$*" in
  'version --client --short') echo 'Talos v1.13.14' ;;
  'etcd members')
    [[ -f observed/etcd-cluster ]]
    echo 'NODE ID HOSTNAME PEER URLS CLIENT URLS LEARNER'
    for n in 1 2 3; do
      learner=false
      if [[ $n == 3 && -f observed/learner ]]; then learner=true; fi
      echo "10.5.0.11 $n lab-$n https://10.5.0.1$n:2380 https://10.5.0.1$n:2379 $learner"
    done ;;
  '-n 10.5.0.1'[123]' -e 10.5.0.1'[123]' service')
    [[ $2 == "$4" && ! -f observed/etcd-cluster ]]
    echo "$2 etcd Preparing" ;;
  '-n 10.5.0.1'[123]' -e 10.5.0.1'[123]' ls /var/lib/etcd')
    [[ $2 == "$4" && ! -f observed/etcd-cluster ]]
    printf '.\nNODE NAME\n' ;;
  bootstrap)
    [[ -f observed/machine-cp01 && -f observed/machine-cp02 && -f observed/machine-cp03 ]]
    echo etcd-cluster >>observed/events
    touch observed/etcd-cluster
    if [[ -f observed/crash-etcd-cluster ]]; then exit 79; fi ;;
  *) exit 1 ;;
esac
