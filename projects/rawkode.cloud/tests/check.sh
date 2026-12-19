#!/usr/bin/env bash
# Run from projects/rawkode.cloud. Never invoke a live provider or cluster.
set -euo pipefail
umask 077
for script in ops/*.sh tests/*.sh ../../infrastructure/rawkode-cloud/quote.sh; do bash -n "$script"; done
unset CONFIRM_SERVER CONFIRM_RESTORE ISOLATED_MAINTENANCE_IP MOCK_ORDERED
lab=$(mktemp -d "$PWD/../../.cloud-test.XXXXXXXX")
trap 'rm -rf -- "$lab"' EXIT
# Never stage disposable PKI or test credentials, even during an interrupted run.
printf '*\n' >"$lab/.gitignore"
reject() {
  if "$@" >"$lab/output" 2>&1; then echo "Unexpected success: $*" >&2; exit 1; fi
}
infra=../../infrastructure/rawkode-cloud
cue export . -e tasks | jq -e 'has("build-provider") and (has("join-cp03")|not) and has("restore") and has("login") and (has("login-cp01")|not)' >/dev/null
cue export . -e env | jq -e 'has("NETBIRD_SETUP_KEY") | not' >/dev/null
cue export "$infra" -e infrastructure | jq -e '
  .providerEnvironment=="isolated" and .resources.private.configuration.vpc_id.cuenvOutput.name=="vpc" and
  ([.resources[]|select(.type=="scaleway_ipam_ip")]|length)==3 and
  all(.resources[]; .type!="scaleway_baremetal_server")' >/dev/null
cue export "$infra" -e env >/dev/null
cue export "$infra" -e tasks >/dev/null
cue export ./render -e cilium | jq -e '.kubeProxyReplacement and .k8sServicePort==7445' >/dev/null
cue export ./render -e bootstrap | jq -e '.items[0].spec.url==("oci://ghcr.io/rawkode-academy/rawkode-academy/cloud-platform")' >/dev/null
cue export ./render -e store | jq -e '.spec.conditions[0].namespaces==["tartan"] and .spec.provider.infisical.secretsScope.secretsPath=="/projects/tartan"' >/dev/null

# Independent test module paths, so a future reviewed order never becomes test input.
sandbox="$lab/infrastructure/rawkode-cloud"
project="$lab/projects/rawkode.cloud"
mkdir -p "$lab/bin" "$sandbox" "$project"
cp "$infra"/{env.cue,infrastructure.cue,quote.sh} "$sandbox/"
cp -r model render ops "$project/"
rm -f "$project/model/site.cue"
# A later deployment supplies this reviewed file. Fixtures must stay independent.
if [[ -f "$project/render/approved.cue" ]]; then mv "$project/render/approved.cue" "$lab/"; fi
cp tests/scw.sh "$lab/bin/scw"
chmod +x "$lab/bin/scw"
export PATH="$lab/bin:$PATH"
(
  cd "$sandbox"
  printf 'package cuenv\n_orders: {}\n' > orders.cue
  cue export . -e infrastructure.resources | jq -e 'length==8 and all(.[]; .type!="cloud_order")' >/dev/null
  reject env MOCK_NETWORK=ambiguous bash quote.sh cp01
  reject env MOCK_STOCK=empty bash quote.sh cp01
  reject env MOCK_ORDERED=yes bash quote.sh cp01
  bash quote.sh cp01 >"$lab/row" 2>"$lab/costs" || { cat "$lab/costs"; exit 1; }
  jq -e '.server.units==100 and .options[0].units==1' "$lab/costs" >/dev/null
  for replacement in 's/cp01/cp04/' 's/11111111-/BAD-/'; do
    sed "$replacement" "$lab/row" > invalid.cue
    sed -i '1i package cuenv' invalid.cue
    reject cue export . -e infrastructure
    rm invalid.cue
  done
  cat "$lab/row" >>orders.cue
  cue export . -e infrastructure.resources | jq -e 'length==9 and .cp01.type=="cloud_order" and
    .cp01.configuration.slot=="cp01" and .cp01.configuration.option_id!="included" and
    (.cp01.configuration.ipam_id|startswith("2222"))' >/dev/null
  reject bash quote.sh cp01
)
(
  cd "$project"
  export MOCK_ORDERED=yes
  # Supply only test inputs in the copy. Never turn a fixture into a default.
  reject cue export ./render -e patch -t slot=cp01 -t vlan=123
  reject bash ops/inspect.sh cp01
  reject bash ops/image.sh cp01
  grep -q 'Review gateway and recovery sources' "$lab/output"
  fixture() {
    printf 'package render\n#ApprovedSources: {gateway: "%s", recovery: "%s"}\n' "$1" "$2" >render/fixture.cue
  }
  for bad in '' 0.0.0.0/0 10.77.0.0/24 10.77.0.11 10.77.0.999 10.110.1.2 10.244.2.3 127.0.0.1 100.64.0.1 8.8.8.8 ::1; do
    fixture "$bad" 10.77.0.22
    reject cue export ./render -e patch -t slot=cp01 -t vlan=123
    fixture 10.77.0.21 "$bad"
    reject cue export ./render -e patch -t slot=cp01 -t vlan=123
  done
  fixture 10.77.0.21 10.77.0.21
  reject cue export ./render -e patch -t slot=cp01 -t vlan=123
  fixture 10.77.0.21 10.77.0.22
  reject cue export ./render -e patch -t slot=cp01 -t vlan=4095
  reject cue export ./render -e patch -t slot=cp04 -t vlan=123
  bash ops/inspect.sh cp01 >"$lab/inspect"
  grep -q 'VLAN=123' "$lab/inspect"
  reject env MOCK_VLAN=4095 bash ops/inspect.sh cp01
  reject bash ops/install.sh cp01
  grep -q CONFIRM_SERVER "$lab/output"
  reject env CONFIRM_SERVER=production-control-plane-01 DISK_SERIAL=fixture RESCUE_KNOWN_HOSTS=/dev/null bash ops/install.sh cp01
  grep -q 'into rescue first' "$lab/output"
  reject env CONFIRM_SERVER=production-control-plane-01 bash ops/restore.sh
  grep -q CONFIRM_RESTORE "$lab/output"
  reject env AGE_RECIPIENT=fixture BACKUP_FILE="$lab/row" bash ops/snapshot.sh
  grep -q 'overwrite' "$lab/output"
)
source tests/graph.sh
source tests/production-cue.sh
bash tests/gateway-install.sh
bash tests/bundle.sh
echo 'Checked zero servers, one explicit order and rejected unsafe inputs.'
talosctl gen secrets -o "$lab/bundle"
source tests/flux.sh
source tests/hardware.sh
for node in cp01 cp02 cp03; do
  (
    cd "$project"
    source ops/common.sh "$node"
    TALOS_SECRETS_YAML=$(cat "$lab/bundle")
    vlan=123
    schematic=$(printf %064d 0)
    machine
    grep -Fq "$name" "$tmp/node.yaml"
    grep -Fq "$ip/32" "$tmp/node.yaml"
    if grep -Eiq 'netbird|NB_SETUP_KEY|100\.64\.0\.0/10|oidc-' "$tmp/node.yaml"; then die "Legacy access remains"; fi
    # Only export non-sensitive firewall documents from the disposable config.
    cue export --list "$tmp/node.yaml" 2>"$tmp/parse-errors" |
      jq '[.[] | select(.kind=="NetworkRuleConfig")]' >"$lab/$node.json"
    echo "Validated $node metal configuration and extracted firewall rules."
    talos_access
    talosctl config info >"$tmp/info"
    grep -Fq "$ip" "$tmp/info"
  )
done
if command -v kubectl >/dev/null; then kubectl kustomize gitops >"$lab/platform.yaml"
else kustomize build gitops >"$lab/platform.yaml"; fi
grep -q 'kind: HelmRelease' "$lab/platform.yaml"
HOME="$lab/home" bash ops/login.sh
reject env HOME="$lab/home" bash ops/login.sh
(cd "$project" && bash ops/warpgate.sh)
cp "$project"/.tmp/warpgate.*/{resources,daemon-fragment}.yaml "$lab/"
python3 -I verify_identity.py "$lab"
if command -v warpgate >/dev/null; then
  [[ $(warpgate version) == "warpgate $(cue export ./model -e production.warpgate.version --out text)" ]]
  warpgate config validate "$lab/resources.yaml"
  # 'check' requires a complete daemon config and a TLS pair. Disposable only.
  openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -days 1 -subj /CN=localhost \
    -keyout "$lab/tls.key" -out "$lab/tls.crt" 2>/dev/null
  reject warpgate -c "$lab/daemon-fragment.yaml" check
  grep -q 'missing field .*client_secret' "$lab/output"
  cue export "$lab/daemon-fragment.yaml" |
    jq '.sso_providers[0].provider.client_secret="offline-fixture"' >"$lab/daemon.yaml"
  warpgate -c "$lab/daemon.yaml" check
  # Confirm the pinned parser actually consumes this field at this location.
  jq '.kubernetes.session_max_age="invalid"' "$lab/daemon.yaml" >"$lab/invalid-age.yaml"
  reject warpgate -c "$lab/invalid-age.yaml" check
  bash tests/warpgate-service.sh
  echo 'Warpgate offline checks passed with a 5m Kubernetes session and refused an invalid duration.'
else
  echo 'Warpgate binary absent. Skipped offline config validation.' >&2
fi
