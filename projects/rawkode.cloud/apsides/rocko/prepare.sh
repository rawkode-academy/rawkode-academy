#!/usr/bin/env bash
# Generates the ignored .aps directory: the authoring SDK for editors and the custom resource types.
# The versions here decide the digests in apsides.lock.json.
set -euo pipefail
cd "$(dirname "$0")"

kagent=v0.10.7 # The last release that serves kagent.dev/v1alpha2.
external_secrets=v2.15.0

scratch="$(mktemp -d)"
trap 'rm -rf "$scratch"' EXIT
aps init --directory "$scratch/project"
mkdir -p .aps
rm -rf .aps/sdk
cp -R "$scratch/project/.aps/sdk" .aps/sdk

raw=https://raw.githubusercontent.com
aps crds fetch --kind Agent --version v1alpha2 --output .aps/crds/agent.ts \
	--url "$raw/kagent-dev/kagent/$kagent/helm/kagent-crds/templates/kagent.dev_agents.yaml"
aps crds fetch --kind ModelConfig --version v1alpha2 --output .aps/crds/model-config.ts \
	--url "$raw/kagent-dev/kagent/$kagent/helm/kagent-crds/templates/kagent.dev_modelconfigs.yaml"
aps crds fetch --kind ExternalSecret --version v1 --output .aps/crds/external-secret.ts \
	--url "$raw/external-secrets/external-secrets/$external_secrets/config/crds/bases/external-secrets.io_externalsecrets.yaml"
