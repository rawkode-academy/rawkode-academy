#!/usr/bin/env bash
source ops/common.sh "${CONTROL_PLANE:-cp01}"
confirm
operator_access
talosctl upgrade-k8s --to "$(jq -r .versions.kubernetes <<<"$fleet")"
