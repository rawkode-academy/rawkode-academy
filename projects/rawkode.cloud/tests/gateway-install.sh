#!/usr/bin/env bash
set -euo pipefail
source ops/warpgate-install.sh
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
cd "$work"
ss() { printf '%s\n' "$listeners"; }
listeners=$'LISTEN 0 128 127.0.0.1:443 *:*\nLISTEN 0 128 127.0.0.1:8443 *:*'
check_listeners running
for wrong in 0.0.0.0 '[::]' 10.77.0.21 '*'; do
  if (listeners=${listeners/127.0.0.1/$wrong}; check_listeners empty); then exit 1; fi
done
printf 'binary\n' >fixture
digest=$(sha256sum fixture | cut -d' ' -f1)
group=$(id -gn)
echo ours >owner
echo release >revision
curl() { cp fixture "${!#}"; }
# Kill the installer just before the atomic directory rename. A retry must
# succeed despite the abandoned staging directory and reject another owner.
mv() { kill -KILL "$BASHPID"; }
set +e
stage_gateway "$work/dest" "$group" "$digest" owner revision 2>/dev/null
code=$?
set -e
[[ $code == 137 && ! -e dest ]]
unset -f mv
stage_gateway "$work/dest" "$group" "$digest" owner revision
cmp dest/owner owner
cmp dest/revision revision
echo foreign >owner
set +e
stage_gateway "$work/dest" "$group" "$digest" owner revision >/dev/null 2>&1
code=$?
set -e
[[ $code != 0 && $(cat dest/owner) == ours ]]
echo 'Refused public listeners and foreign gateway ownership. Recovered an interrupted atomic install.'
