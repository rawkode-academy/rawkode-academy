#!/usr/bin/env bash
source ops/common.sh "${CONTROL_PLANE:-cp01}"
confirm
[[ ${CONFIRM_RESTORE:-} == "$(jq -r .name <<<"$fleet")" ]] || die "Disaster recovery only. Confirm the isolated cluster name with CONFIRM_RESTORE"
age -d -i "${AGE_IDENTITY:?Missing age key file}" -o "$tmp/etcd" "${BACKUP_FILE:?Missing encrypted snapshot}"
[[ -s $tmp/etcd ]] || die "Empty snapshot"
talos_access
talosctl bootstrap --recover-from "$tmp/etcd"
