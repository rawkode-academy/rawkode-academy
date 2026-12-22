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
# the end of the previous run's logs on stderr so a crash loop's cause reaches `fly logs`.
engine_logs="${RIVETKIT_STORAGE_PATH:-$data}/.rivetkit/var/logs/rivet-engine"
if [[ -d "$engine_logs" ]]; then
	while IFS= read -r log; do
		[[ -n "$log" ]] || continue
		echo "--- previous rivet engine log: $(basename "$log") (last 100 lines)" >&2
		tail -n 100 "$log" >&2 || true
	done < <((find "$engine_logs" -maxdepth 1 -type f -printf '%T@ %p\n' 2>/dev/null | sort -rn | head -n 2 | cut -d' ' -f2-) || true)
fi

write_secret_b64() {
	local target="$1"
	local value="$2"
	local dir
	dir="$(dirname "$target")"
	mkdir -p "$dir"
	local tmp="${target}.tmp.$$"
	(umask 077 && printf '%s' "$value" | base64 -d >"$tmp") || { rm -f "$tmp"; return 1; }
	chown "$uid:$gid" "$tmp"
	chmod 0600 "$tmp"
	mv -f "$tmp" "$target"
}

if [[ -n "${TARTAN_OAUTH_KEYS_B64:-}" ]]; then
	keys="${TARTAN_OAUTH_KEYS_FILE:-$data/oauth-keys.json}"
	write_secret_b64 "$keys" "$TARTAN_OAUTH_KEYS_B64"
	export TARTAN_OAUTH_KEYS_FILE="$keys"
fi
unset TARTAN_OAUTH_KEYS_B64

# TARTAN_CI_OIDC_KEY_B64 (a Fly secret) is native CI's ES256 signing key, base64-encoded: the
# forge signs in to Namespace as its own OIDC issuer (forge.cue ci...provider "self_issuer").
# Like the OAuth keys it must be 0600 and owned by tartan.
if [[ -n "${TARTAN_CI_OIDC_KEY_B64:-}" ]]; then
	ci_key="${TARTAN_CI_OIDC_KEY_FILE:-$data/ci-oidc-key.json}"
	write_secret_b64 "$ci_key" "$TARTAN_CI_OIDC_KEY_B64"
	export TARTAN_CI_OIDC_KEY_FILE="$ci_key"
fi
unset TARTAN_CI_OIDC_KEY_B64

# Tells one Machine's metrics from another's while a deploy replaces it.
if [[ -n "${FLY_MACHINE_ID:-}" ]]; then
	export OTEL_RESOURCE_ATTRIBUTES="${OTEL_RESOURCE_ATTRIBUTES:+$OTEL_RESOURCE_ATTRIBUTES,}service.instance.id=$FLY_MACHINE_ID"
fi

# Hand off via exec so tini forwards SIGTERM/SIGINT directly to tartan-container (and its
# children) without an extra shell layer trapping signals.
exec setpriv --reuid="$uid" --regid="$gid" --init-groups -- /usr/local/bin/tartan-container "$@"
