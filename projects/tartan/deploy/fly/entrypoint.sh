#!/usr/bin/env bash
# Runs as root on the Fly Machine, then hands over to the image's own entrypoint as tartan.
#
# - Fly mounts the volume at /var/lib/tartan owned by root; the forge and walgit run as tartan.
# - TARTAN_OAUTH_KEYS_B64 (a Fly secret) is the forge's private JWKS, base64-encoded. The forge
#   refuses a key file anyone but its owner can read, so it is written 0600 and owned by tartan.
set -euo pipefail

data=/var/lib/tartan
uid="$(id -u tartan)"
gid="$(id -g tartan)"

if [[ "$(stat -c %u "$data")" != "$uid" ]]; then
	chown -R "$uid:$gid" "$data"
fi

if [[ -n "${TARTAN_OAUTH_KEYS_B64:-}" ]]; then
	keys="${TARTAN_OAUTH_KEYS_FILE:-$data/oauth-keys.json}"
	(umask 077 && printf '%s' "$TARTAN_OAUTH_KEYS_B64" | base64 -d >"$keys")
	chown "$uid:$gid" "$keys"
	export TARTAN_OAUTH_KEYS_FILE="$keys"
fi
unset TARTAN_OAUTH_KEYS_B64

exec setpriv --reuid="$uid" --regid="$gid" --init-groups -- /usr/local/bin/tartan-container "$@"
