#!/usr/bin/env bash
# systemd supplies the credentials on the external host. Never print config,
# bootstrap output, credential contents, diffs or the setup command trace.
set -euo pipefail
umask 077
: "${CREDENTIALS_DIRECTORY:?}" "${STATE_DIRECTORY:?}" "${RUNTIME_DIRECTORY:?}"
jq -e '.http.listen=="127.0.0.1:443" and .kubernetes.enable==true and
  .kubernetes.listen=="127.0.0.1:8443"' fragment.json >/dev/null
bin=$PWD/warpgate
config=$RUNTIME_DIRECTORY/daemon.yaml
export SSL_CERT_FILE="$RUNTIME_DIRECTORY/trust.pem"
cat /etc/ssl/certs/ca-certificates.crt kubernetes.crt >"$SSL_CERT_FILE"
export WARPGATE_ENCRYPTION_KEY
WARPGATE_ENCRYPTION_KEY=$(<"$CREDENTIALS_DIRECTORY/encryption-key")
[[ $(printf '%s' "$WARPGATE_ENCRYPTION_KEY" | base64 -d | wc -c) == 32 ]]
jq --arg dir "$CREDENTIALS_DIRECTORY" --arg db "sqlite://$STATE_DIRECTORY/db?mode=rwc" \
  --rawfile secret "$CREDENTIALS_DIRECTORY/academy-secret" '
  .database_url=$db | .ssh.enable=false | .mysql.enable=false | .postgres.enable=false |
  .rdp.enable=false | .vnc.enable=false |
  .sso_providers[0].provider.client_secret=($secret|rtrimstr("\n")|select(length>=32)) |
  (.http,.kubernetes) |= (.certificate=($dir+"/tls.crt") | .key=($dir+"/tls.key"))' fragment.json >"$config.new"
[[ -s $config.new ]]
mv "$config.new" "$config"
wg() { "$bin" -c "$config" "$@"; }
wg check >/dev/null 2>&1
export WARPGATE_ADMIN_PASSWORD
WARPGATE_ADMIN_PASSWORD=$(<"$CREDENTIALS_DIRECTORY/admin-password")
[[ ${#WARPGATE_ADMIN_PASSWORD} -ge 32 ]]
wg unattended-setup --data-path "$STATE_DIRECTORY" --http-port 443 \
  --if-config-exists bootstrap >/dev/null 2>&1
unset WARPGATE_ADMIN_PASSWORD
rc=0
wg config plan --format json resources.yaml >"$RUNTIME_DIRECTORY/plan" 2>/dev/null || rc=$?
[[ $rc == 0 || $rc == 3 ]]
# Refuse deletes, adoption of foreign rows or changes to other resources.
jq -e 'length==2 and all(.[]; (.action|IN("create","update","unchanged")) and
  ((.kind=="Role" and .name=="rawkode-cloud-observer") or
   (.kind=="Target" and .name=="rawkode-cloud-production")))' "$RUNTIME_DIRECTORY/plan" >/dev/null
wg config apply --yes resources.yaml >/dev/null 2>&1
wg config plan resources.yaml >/dev/null 2>&1
if [[ ${1:-} == check-only ]]; then exit 0; fi
exec "$bin" -c "$config" run
