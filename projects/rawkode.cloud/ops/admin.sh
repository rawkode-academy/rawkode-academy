#!/usr/bin/env bash
source ops/common.sh "${CONTROL_PLANE:-cp01}"
operator_access
echo "Temporary recovery shell on $name. Exit to remove local credentials."
bash --noprofile --norc -i
