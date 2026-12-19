#!/usr/bin/env bash
# Run the pinned service against disposable credentials only.
set -euo pipefail
umask 077
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
here=$(cd "$(dirname "$0")" && pwd)
wg=$(command -v warpgate)
[[ $(warpgate version) == 'warpgate v0.32.0' ]]
reject() {
  if "$@" >"$work/refusal" 2>&1; then echo "Expected refusal" >&2; exit 1; fi
}
export HOME="$work"
mkdir "$work/credentials" "$work/data" "$work/run"
export CREDENTIALS_DIRECTORY="$work/credentials" STATE_DIRECTORY="$work/data" RUNTIME_DIRECTORY="$work/run"
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -days 1 -subj /CN=access.rawkode.cloud \
  -keyout "$work/credentials/tls.key" -out "$work/credentials/tls.crt" 2>/dev/null
reject bash "$here/stage.sh" "$work/credentials/tls.key" "$work/edge"
[[ ! -e $work/edge ]]
bash "$here/stage.sh" "$work/credentials/tls.crt" "$work/edge"
cd "$work/edge"
for script in *.sh; do bash -n "$script"; done
ln -s "$wg" warpgate
warpgate config validate resources.yaml
jq -e '
 .http.listen=="127.0.0.1:443" and .external_host=="access.rawkode.cloud" and
 .kubernetes.session_max_age=="5m" and .kubernetes.listen=="127.0.0.1:8443" and
 (.sso_providers|length)==1 and (.sso_providers[0] |
 .match_by=="subject" and .auto_create_users==false and .return_url_prefix=="@" and
 .return_url_domain=="external_host" and .kubernetes.client_id=="rawkode-cloud-kubectl" and
 (.provider|.issuer_url=="https://id.rawkode.academy" and .client_id=="rawkode-cloud-warpgate" and
 (has("client_secret")|not) and .additional_trusted_audiences==["rawkode-cloud-kubectl"] and
 .trust_unknown_audiences==false and .role_mappings=={} and .admin_role_mappings=={}))' fragment.json
openssl rand -base64 32 >"$CREDENTIALS_DIRECTORY/admin-password"
openssl rand -base64 32 >"$CREDENTIALS_DIRECTORY/encryption-key"
reject bash warpgate-start.sh check-only
openssl rand -base64 32 >"$CREDENTIALS_DIRECTORY/academy-secret"
cp fragment.json closed
for value in '.http.listen="0.0.0.0:443"' '.kubernetes.listen="[::]:8443"' '.kubernetes.session_max_age="invalid"'; do
  jq "$value" closed >fragment.json
  reject bash warpgate-start.sh check-only
  [[ ! -e $STATE_DIRECTORY/db ]]
done
mv closed fragment.json
bash warpgate-start.sh check-only
[[ -s $STATE_DIRECTORY/db && $(stat -c %a "$RUNTIME_DIRECTORY/daemon.yaml") == 600 ]]
bash warpgate-start.sh check-only
jq -e 'length==2 and all(.[];.action=="unchanged")' "$RUNTIME_DIRECTORY/plan" >/dev/null
echo 'Warpgate offline checks passed. SQLite bootstrap and second reconciliation opened no listeners.'
