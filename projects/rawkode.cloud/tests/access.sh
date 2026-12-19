#!/usr/bin/env bash
# Run the built CLI and pinned service against disposable credentials only.
set -euo pipefail
umask 077
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
rkc=$(realpath "${1:?path to built rkc}")
wg=$(command -v warpgate)
[[ $(warpgate version) == 'warpgate v0.32.0' ]]
reject() {
  if "$@" >"$work/refusal" 2>&1; then echo "Expected refusal" >&2; exit 1; fi
}
unset INFISICAL_CLIENT_ID INFISICAL_CLIENT_SECRET SCW_ACCESS_KEY SCW_SECRET_KEY
export HOME="$work" KUBECONFIG="$work/login"
"$rkc" cluster status --config clusters/production.yaml
"$rkc" cluster kubeconfig --output "$KUBECONFIG"
[[ $(stat -c %a "$KUBECONFIG") == 600 ]]
reject "$rkc" cluster kubeconfig --output "$KUBECONFIG"
reject "$rkc" cluster kubeconfig --slot 2
reject "$rkc" cluster access --cluster production
grep -q -- '--break-glass' "$work/refusal"
for mode in create plan; do
  flags=()
  if [[ $mode == plan ]]; then flags+=(--plan); fi
  reject "$rkc" cluster create -e production "${flags[@]}"
  for required in cluster.gatewayIP cluster.recoveryIP orderApproval INFISICAL_CLIENT_ID 'order journal'; do
    grep -Fq "$required" "$work/refusal"
  done
  [[ $(grep -c '^Error:' "$work/refusal") == 1 ]]
  if grep -q 'Usage:' "$work/refusal"; then exit 1; fi
  [[ ! -e $HOME/.local/state/rawkode-cloud ]]
done
reject "$rkc" cluster create -e production --plan --confirm-order production-control-plane-01
grep -q 'without --confirm-order' "$work/refusal"
reject "$rkc" node add --cluster production --role control-plane
grep -q 'cluster.gatewayIP' "$work/refusal"
kubectl config view --minify -o json | jq -e '
  .clusters[0].cluster == {server:"https://access.rawkode.cloud:8443/rawkode-cloud-production"} and
  .users[0].user.exec.args == ["oidc-login","get-token","--oidc-issuer-url=https://id.rawkode.academy",
    "--oidc-client-id=rawkode-cloud-kubectl","--listen-address=127.0.0.1:18000",
    "--oidc-redirect-url=http://127.0.0.1:18000/","--oidc-pkce-method=S256","--token-cache-storage=keyring"]'
mkdir "$work/credentials" "$work/data" "$work/run"
export CREDENTIALS_DIRECTORY="$work/credentials" STATE_DIRECTORY="$work/data" RUNTIME_DIRECTORY="$work/run"
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -days 1 -subj /CN=access.rawkode.cloud \
  -keyout "$work/credentials/tls.key" -out "$work/credentials/tls.crt" 2>/dev/null
stage=("$rkc" cluster warpgate --output-dir "$work/edge")
reject "${stage[@]}" --ca-file "$work/credentials/tls.crt"
grep -q 'cluster.gatewayIP' "$work/refusal"
sed -e 's/gatewayIP: ""/gatewayIP: 10.77.0.21/' -e 's/recoveryIP: ""/recoveryIP: 10.77.0.22/' clusters/production.yaml >"$work/site"
reject "${stage[@]}" --config "$work/site" --ca-file "$work/credentials/tls.key"
[[ ! -e $work/edge ]]
"${stage[@]}" --config "$work/site" --ca-file "$work/credentials/tls.crt"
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
echo 'rkc and Warpgate offline checks passed. SQLite bootstrap and second reconciliation opened no listeners.'
