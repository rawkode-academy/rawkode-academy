#!/usr/bin/env bash
# Start the pinned Warpgate with the settings and apps the cluster gets, on a new database and made-up
# secrets, and check that it accepts all of them. Needs warpgate, kubectl, openssl and yq in PATH.
set -euo pipefail
cd "$(dirname "$0")/.."
work=$(mktemp -d)
trap 'kill "${pid:-}" 2>/dev/null || true; rm -rf -- "$work"' EXIT

kubectl kustomize gitops/config >"$work/all.yaml"
if grep -n REPLACE_WITH "$work/all.yaml"; then echo "gitops/config/secrets.yaml needs the ID of the identity that infrastructure/openclaw makes" >&2; exit 1; fi
image=$(yq 'select(.kind == "StatefulSet") | .spec.template.spec.containers[0].image' "$work/all.yaml")
version=$(warpgate version)
[[ $image == *":${version#warpgate v}@sha256:"* ]] || { echo "$image is not $version" >&2; exit 1; }

yq 'select(.kind == "ConfigMap" and .metadata.name == "warpgate-apps-*") | .data."apps.yaml"' "$work/all.yaml" >"$work/apps.yaml"
yq 'select(.kind == "ExternalSecret" and .metadata.name == "warpgate") | .spec.target.template.data."warpgate.yaml"' "$work/all.yaml" |
	sed -e 's/{{ .clientSecret | quote }}/"made-up"/' -e "s#/data/#$work/#" -e "s#/tls/#$work/#" -e 's/0\.0\.0\.0:8888/127.0.0.1:18888/' >"$work/warpgate.yaml"
[[ -s $work/apps.yaml && -s $work/warpgate.yaml ]]
if grep -n '{{' "$work/warpgate.yaml"; then echo "A value has no stand-in here" >&2; exit 1; fi

openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -days 1 -subj /CN=rawkode.cloud \
	-keyout "$work/tls.key" -out "$work/tls.crt" 2>/dev/null
WARPGATE_ENCRYPTION_KEY=$(openssl rand -base64 32)
WARPGATE_ADMIN_PASSWORD=$(openssl rand -hex 32)
export WARPGATE_ENCRYPTION_KEY WARPGATE_ADMIN_PASSWORD WARPGATE_CONFIG="$work/warpgate.yaml"

# Warpgate only warns about a setting it doesn't know, which would then have no effect.
warpgate check 2>&1 | tee "$work/check"
if grep -i 'ignoring unknown' "$work/check"; then exit 1; fi
warpgate unattended-setup --data-path "$work" --http-port 8888 --if-config-exists bootstrap
warpgate config apply --yes "$work/apps.yaml"
warpgate config plan "$work/apps.yaml" | tee "$work/plan"
grep -q '0 to create, 0 to update, 0 to adopt, 0 to delete, 4 unchanged' "$work/plan"

warpgate run >"$work/log" 2>&1 &
pid=$!
answer() { curl -ksS --noproxy '*' --connect-to "$1:443:127.0.0.1:18888" -o /dev/null -w '%{http_code}' "https://$1$2"; }
for _ in {1..30}; do
	[[ $(answer rawkode.cloud /@warpgate/api/info 2>/dev/null) == 200 ]] && break
	sleep 1
done
[[ $(answer rawkode.cloud /@warpgate/api/info) == 200 ]] || { cat "$work/log"; exit 1; }
# Nobody gets to an app without signing in.
for app in hubble openclaw; do [[ $(answer "$app.rawkode.cloud" /) == 401 ]]; done
echo "Warpgate accepts its settings and apps."
