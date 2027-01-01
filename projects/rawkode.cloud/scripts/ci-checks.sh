#!/usr/bin/env bash
# Called by ci.sh in a clean, minimal export of HEAD.
set -euo pipefail
umask 077
fail() { echo "$1" >&2; exit 1; }
work=$1
cd "$work"
mkdir -p bin home tmp
export HOME="$work/home" TMPDIR="$work/tmp" KUBECONFIG=/dev/null
export DOCKER_CONFIG="$work/home/.docker" XDG_CONFIG_HOME="$work/home/.config"
export PATH="$work/bin:$PATH"
export NO_PROXY=localhost,127.0.0.1,::1 no_proxy=localhost,127.0.0.1,::1

fetch() {
	curl --proto '=https' --proto-redir '=https' --fail --silent --show-error \
		--location --connect-timeout 10 --max-time 180 --retry 2 "$1" -o "$2"
	printf '%s  %s\n' "$3" "$2" | sha256sum --check --status || fail 'Unexpected tool checksum'
}

fetch https://github.com/oven-sh/bun/releases/download/bun-v1.4.5/bun-linux-x64.zip bun.zip \
	94559b3b528995a49452f9f2404cec74f2efd7d06e0a000a8cd214b02c3666eb
unzip -q bun.zip bun-linux-x64/bun
install -m755 bun-linux-x64/bun bin/bun
bun install --filter id.rawkode.academy --ignore-scripts --frozen-lockfile >/dev/null
(cd projects/rawkode.academy/identity && bun test) >"$work/test.log" 2>&1 ||
	fail 'Identity client, migration or exchange tests failed'
grep -E '^[[:space:]]*[1-9][0-9]* pass$' "$work/test.log" || fail 'Missing identity test report'

fetch https://github.com/warp-tech/warpgate/releases/download/v0.32.0/warpgate-v0.32.0-x86_64-linux bin/warpgate \
	a38edbd7f4a60fb64d2924992cc575190ef918b76601997f6b6dc84e9200e257
chmod 755 bin/warpgate
cd projects/rawkode.cloud
kubectl kustomize gitops >"$work/cluster.yaml"
kubectl kustomize gitops/config >"$work/config.yaml"
# Warpgate creates a throwaway database, key and admin password. Keep even
# failure output inside the temporary directory.
bash scripts/warpgate-check.sh >"$work/warpgate.log" 2>&1 || fail 'Local Warpgate validation failed'
echo 'Both kustomizations and the local Warpgate checks passed'
