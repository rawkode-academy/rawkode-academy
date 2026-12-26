#!/usr/bin/env bash
# Shared by the publisher and the release check. A failed registry request is
# never permission to publish. Only an OCI missing-name/tag reply means absent.
module_state() {
	local registry="${1%+*}" module="$2" tag="$3" token="" reply status body
	local host="${registry%%/*}" repository="$module" scheme=https
	local curl_args=(-q -gsS --connect-timeout 10 --max-time 30 --retry 2 --retry-max-time 45 --max-filesize 1048576)
	if [[ "$registry" == */* ]]; then
		repository="${registry#*/}/$module"
	fi
	case "$1" in
	*+insecure) scheme=http ;;
	*+secure) ;;
	*+*) echo "Unsupported registry scheme" >&2; return 1 ;;
	*)
		case "$host" in
		localhost | localhost:* | 127.0.0.1 | 127.0.0.1:* | "[::1]" | "[::1]:"*) scheme=http ;;
		esac
		;;
	esac
	if [[ "$host" == ghcr.io && "$scheme" == https ]]; then
		local auth=() answer code
		if [[ -n "${GITHUB_TOKEN:-}" ]]; then
			auth=(-u "token:$GITHUB_TOKEN")
		fi
		answer="$(curl "${curl_args[@]}" "${auth[@]}" -w $'\n%{http_code}' \
			"https://ghcr.io/token?service=ghcr.io&scope=repository:$repository:pull")" || return 1
		code="${answer##*$'\n'}"
		# GHCR gives no token for a package that doesn't exist yet, so a new extension's first release
		# gets this answer. A publisher without access gets it too, and its push then fails.
		if [[ "$code" == 403 && -n "${GITHUB_TOKEN:-}" ]]; then
			echo missing
			return
		fi
		token="$([[ "$code" == 200 ]] && jq -er '.token | select(type == "string" and length > 0)' <<<"${answer%$'\n'*}")" || {
			echo "Cannot sign in to read $module@$tag on $host (HTTP $code)" >&2
			return 1
		}
	fi
	local headers=(-H "accept: application/vnd.oci.image.manifest.v1+json")
	if [[ -n "$token" ]]; then
		headers+=(-H "authorization: Bearer $token")
	fi
	reply="$(curl "${curl_args[@]}" "${headers[@]}" -w $'\n%{http_code}' \
		"$scheme://$host/v2/$repository/manifests/$tag")" || return 1
	status="${reply##*$'\n'}"
	body="${reply%$'\n'*}"
	case "$status" in
	200)
		if jq -se 'length == 1 and (.[0] | .schemaVersion == 2 and
			(.layers | type == "array" and any(.[]; .mediaType == "application/zip")))' \
			>/dev/null 2>&1 <<<"$body"; then
			echo present
			return
		fi
		;;
	404)
		if jq -se 'length == 1 and (.[0].errors | type == "array" and length > 0 and
			all(.[]; .code == "MANIFEST_UNKNOWN" or .code == "NAME_UNKNOWN"))' \
			>/dev/null 2>&1 <<<"$body"; then
			echo missing
			return
		fi
		;;
	esac
	echo "Cannot verify $module@$tag on $host (HTTP $status)" >&2
	return 1
}
