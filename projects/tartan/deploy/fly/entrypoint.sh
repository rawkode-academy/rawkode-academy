#!/usr/bin/env bash
# Runs as root on the Fly Machine, then hands over to the image's own entrypoint as tartan.
#
# - Fly mounts a volume (the engine's, engine.toml) at /var/lib/tartan owned by root; the forge,
#   walgit and the engine run as tartan. Without a volume the directory is already tartan's.
# - TARTAN_OAUTH_KEYS_B64 (a Fly secret) is the forge's private JWKS, base64-encoded. The forge
#   refuses a key file anyone but its owner can read, so it is written 0600 and owned by tartan.
# - Fly's machine API socket (/.fly/api) stays root-only; native CI authenticates via its own
#   self_issuer ES256 key (TARTAN_CI_OIDC_KEY_B64) rather than exposing the Fly socket to tartan.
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
	while IFS= read -r log; do
		[[ -n "$log" ]] || continue
		echo "--- previous rivet engine log: $(basename "$log") (last 40 lines)"
		tail -n 40 "$log" || true
	done < <(find "$engine_logs" -maxdepth 1 -type f -printf '%T@ %p\n' 2>/dev/null | sort -rn | head -n 2 | cut -d' ' -f2-)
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
