#!/usr/bin/env bash
# Run from projects/rawkode.cloud. Never invoke a live provider or cluster.
set -euo pipefail
umask 077
for script in ops/*.sh tests/*.sh ../../infrastructure/rawkode-cloud/quote.sh; do bash -n "$script"; done
unset CONFIRM_SERVER CONFIRM_RESTORE ISOLATED_MAINTENANCE_IP MOCK_ORDERED
lab=$(mktemp -d "$PWD/../../.cloud-test.XXXXXXXX")
trap 'rm -rf -- "$lab"' EXIT
reject() {
  if "$@" >"$lab/output" 2>&1; then echo "Unexpected success: $*" >&2; exit 1; fi
}
infra=../../infrastructure/rawkode-cloud
cue export . -e tasks | jq -e 'has("join-cp03") and has("restore")' >/dev/null
cue export . -e env >/dev/null
cue export "$infra" -e infrastructure | jq -e '
  .providerEnvironment=="isolated" and .resources.private.configuration.vpc_id.cuenvOutput.name=="vpc" and
  ([.resources[]|select(.type=="scaleway_ipam_ip")]|length)==3 and
  all(.resources[]|select(.type=="scaleway_baremetal_server"); .configuration.protected==true)' >/dev/null
cue export "$infra" -e env >/dev/null
cue export "$infra" -e tasks >/dev/null
cue export ./render -e cilium | jq -e '.kubeProxyReplacement and .k8sServicePort==7445' >/dev/null
cue export ./render -e bootstrap | jq -e '.items[0].spec.url==("oci://ghcr.io/rawkode-academy/rawkode-academy/cloud-platform")' >/dev/null
cue export ./render -e store | jq -e '.spec.conditions[0].namespaces==["tartan"] and .spec.provider.infisical.secretsScope.secretsPath=="/projects/tartan"' >/dev/null
reject cue export ./render -e patch -t slot=cp01 -t vlan=4095
reject cue export ./render -e patch -t slot=cp04 -t vlan=123

# Independent test module paths, so a future reviewed order never becomes test input.
sandbox="$lab/infrastructure/rawkode-cloud"
project="$lab/projects/rawkode.cloud"
mkdir -p "$lab/bin" "$sandbox" "$project"
cp "$infra"/{env.cue,infrastructure.cue,quote.sh} "$sandbox/"
if [[ -d ../../cue.mod/gen/registry.terraform.io/scaleway ]]; then cp tests/providers.cue.txt "$sandbox/providers.cue"; fi
cp -r model render ops "$project/"
cp tests/scw.sh "$lab/bin/scw"
chmod +x "$lab/bin/scw"
export PATH="$lab/bin:$PATH"
(
  cd "$sandbox"
  printf 'package cuenv\n_orders: {}\n' > orders.cue
  cue export . -e infrastructure.resources | jq -e 'length==8 and all(.[]; .type!="scaleway_baremetal_server")' >/dev/null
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
  cue export . -e infrastructure.resources | jq -e 'length==9 and .cp01.configuration.protected and
    .cp01.configuration.install_config_afterward and (.cp01.configuration.options|length)==1 and
    (.cp01.configuration.private_network[0].ipam_ip_ids[0]|startswith("2222"))' >/dev/null
  reject bash quote.sh cp01
)
(
  cd "$project"
  export MOCK_ORDERED=yes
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
echo 'Checked zero servers, one explicit order and rejected unsafe inputs.'
talosctl gen secrets -o "$lab/bundle"
for node in cp01 cp02 cp03; do
  (
    source ops/common.sh "$node"
    TALOS_SECRETS_YAML=$(cat "$lab/bundle")
    NETBIRD_SETUP_KEY='fixture-only:# with spaces'
    vlan=123
    schematic=$(printf %064d 0)
    machine
    grep -Fq "$name" "$tmp/node.yaml"
    grep -Fq "$ip/32" "$tmp/node.yaml"
    grep -Fq "NB_SETUP_KEY=$NETBIRD_SETUP_KEY" "$tmp/node.yaml"
    talos_access
    talosctl config info >"$tmp/info"
    grep -Fq "$ip" "$tmp/info"
  )
done
python3 verify_identity.py
if command -v kubectl >/dev/null; then kubectl kustomize gitops >"$lab/platform.yaml"
else kustomize build gitops >"$lab/platform.yaml"; fi
grep -q 'kind: HelmRelease' "$lab/platform.yaml"
echo 'Checked Talos metal, Academy OIDC and Flux manifests.'
