#!/usr/bin/env bash
# Execute the real service setup twice without opening any listeners.
set -euo pipefail
umask 077
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
[[ $(warpgate version) == 'warpgate v0.32.0' ]]
cue export ./render -e resources --out text >"$work/resources.yaml"
cue export ./render -e warpgate >"$work/fragment.json"
cp ops/warpgate-start.sh "$work"
ln -s "$(command -v warpgate)" "$work/warpgate"
cd "$work"
export CREDENTIALS_DIRECTORY="$work/credentials" STATE_DIRECTORY="$work/data" RUNTIME_DIRECTORY="$work/run"
mkdir credentials data run
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -days 1 -subj /CN=access.rawkode.cloud \
  -keyout credentials/tls.key -out credentials/tls.crt 2>/dev/null
cp credentials/tls.crt kubernetes.crt
openssl rand -base64 32 >credentials/admin-password
openssl rand -base64 32 >credentials/encryption-key
if bash warpgate-start.sh check-only >/dev/null 2>&1; then exit 1; fi
openssl rand -base64 32 >credentials/academy-secret
cp fragment.json closed
for value in '.http.listen="0.0.0.0:443"' '.kubernetes.listen="[::]:8443"'; do
  jq "$value" closed >fragment.json
  if bash warpgate-start.sh check-only >/dev/null 2>&1; then exit 1; fi
  [[ ! -e data/db ]]
done
mv closed fragment.json
bash warpgate-start.sh check-only
[[ -s data/db && $(stat -c %a run/daemon.yaml) == 600 ]]
bash warpgate-start.sh check-only
jq -e 'length==2 and all(.[];.action=="unchanged")' run/plan >/dev/null
echo 'Warpgate SQLite bootstrap and role/target reconciliation passed twice without listeners.'
