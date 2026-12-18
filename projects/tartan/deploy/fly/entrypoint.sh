#!/usr/bin/env bash
# Runs as root on the Fly Machine, then hands over to the image's own entrypoint as tartan.
#
# - Fly mounts a volume (the engine's, engine.toml) at /var/lib/tartan owned by root; the forge,
#   walgit and the engine run as tartan. Without a volume the directory is already tartan's.
# - TARTAN_OAUTH_KEYS_B64 (a Fly secret) is the forge's private JWKS, base64-encoded. The forge
#   refuses a key file anyone but its owner can read, so it is written 0600 and owned by tartan.
# - Fly's machine API socket (/.fly/api) is root's alone. Native CI signs in to Namespace with
#   the machine's OIDC token from it (ci.backend.namespace.auth.provider.kind "fly"), so the
#   socket is handed to tartan's group. walgit and the Rivet engine run as tartan too.
set -euo pipefail

data=/var/lib/tartan
uid="$(id -u tartan)"
gid="$(id -g tartan)"

if [[ "$(stat -c %u "$data")" != "$uid" ]]; then
	chown -R "$uid:$gid" "$data"
fi

# The Rivet engine writes its output to files on the volume, not to the machine's log. Show
# the end of the previous run's, so a crash loop's cause reaches `fly logs`.
engine_logs="$data/.rivetkit/var/logs/rivet-engine"
if [[ -d "$engine_logs" ]]; then
	for log in $(ls -t "$engine_logs" 2>/dev/null | head -n 2); do
		echo "--- previous rivet engine log: $log (last 40 lines)"
		tail -n 40 "$engine_logs/$log" || true
	done
fi

fly_api=/.fly/api
if [[ -S "$fly_api" ]]; then
	chmod o+x "$(dirname "$fly_api")"
	chgrp "$gid" "$fly_api"
	chmod g+rw "$fly_api"
fi

if [[ -n "${TARTAN_OAUTH_KEYS_B64:-}" ]]; then
	keys="${TARTAN_OAUTH_KEYS_FILE:-$data/oauth-keys.json}"
	(umask 077 && printf '%s' "$TARTAN_OAUTH_KEYS_B64" | base64 -d >"$keys")
	chown "$uid:$gid" "$keys"
	export TARTAN_OAUTH_KEYS_FILE="$keys"
fi
unset TARTAN_OAUTH_KEYS_B64

# TARTAN_CI_OIDC_KEY_B64 (a Fly secret) is native CI's ES256 signing key, base64-encoded: the
# forge signs in to Namespace as its own OIDC issuer (forge.cue ci...provider "self_issuer").
# Like the OAuth keys it must be 0600 and owned by tartan.
if [[ -n "${TARTAN_CI_OIDC_KEY_B64:-}" ]]; then
	ci_key="${TARTAN_CI_OIDC_KEY_FILE:-$data/ci-oidc-key.json}"
	(umask 077 && printf '%s' "$TARTAN_CI_OIDC_KEY_B64" | base64 -d >"$ci_key")
	chown "$uid:$gid" "$ci_key"
	export TARTAN_CI_OIDC_KEY_FILE="$ci_key"
fi
unset TARTAN_CI_OIDC_KEY_B64

exec setpriv --reuid="$uid" --regid="$gid" --init-groups -- /usr/local/bin/tartan-container "$@"
