#!/bin/sh
# Exchanges a Tartan CI job's workload identity for an Infisical-audience OIDC
# JWT, strips Tartan's lease credentials and ambient Infisical auth variables
# from the environment, and execs the child command with INFISICAL_AUTH_JWT and
# INFISICAL_MACHINE_IDENTITY_ID set:
#
#   with-tartan-infisical.sh <identity-id> [--] <command> [args...]
#
# Fails closed on missing/invalid arguments or environment variables, non-2xx
# HTTP status (including 3xx redirects), curl failures, malformed or multi-value
# JSON, or tokens containing whitespace, control bytes, or non-ASCII bytes.
# Never prints secrets or raw response bodies.
set -eu

audience="https://app.infisical.com"

fail() {
	printf 'with-tartan-infisical: %s\n' "$2" >&2
	exit "$1"
}

[ $# -ge 1 ] || fail 2 "usage: with-tartan-infisical.sh <identity-id> [--] <command> [args...]"
identity=$1
shift

case "$identity" in
	"" | -* | *[!A-Za-z0-9-]*)
		fail 2 "invalid identity id"
		;;
esac

if [ $# -ge 1 ] && [ "$1" = "--" ]; then
	shift
fi

[ $# -ge 1 ] && [ -n "$1" ] || fail 2 "missing command"

[ -n "${TARTAN_ID_TOKEN_URL:-}" ] || fail 10 "TARTAN_ID_TOKEN_URL is not set"
[ -n "${TARTAN_ID_TOKEN_SECRET:-}" ] || fail 10 "TARTAN_ID_TOKEN_SECRET is not set"

# Reject whitespace or control characters in URL and secret (prevents header injection).
nl='
'
cr=$(printf '\r')
case "$TARTAN_ID_TOKEN_URL" in
	*"$nl"* | *"$cr"* | *[[:space:]]* | *[[:cntrl:]]*)
		fail 10 "invalid TARTAN_ID_TOKEN_URL"
		;;
	https://*)
		scheme="https"
		url_rest=${TARTAN_ID_TOKEN_URL#https://}
		;;
	http://*)
		scheme="http"
		url_rest=${TARTAN_ID_TOKEN_URL#http://}
		;;
	*)
		fail 10 "TARTAN_ID_TOKEN_URL must use https or loopback http"
		;;
esac

authority=${url_rest%%/*}
authority=${authority%%\?*}
authority=${authority%%#*}
case "$authority" in
	"" | :* | *@* | *'\'*)
		fail 10 "invalid TARTAN_ID_TOKEN_URL"
		;;
esac

port=""
if [ "$scheme" = "http" ]; then
	case "$authority" in
		127.0.0.1:*)
			port=${authority#127.0.0.1:}
			;;
		localhost:*)
			port=${authority#localhost:}
			;;
		"[::1]:"*)
			port=${authority#"[::1]:"}
			;;
		*)
			fail 10 "TARTAN_ID_TOKEN_URL must use https or loopback http"
			;;
	esac
	case "$port" in
		"" | *[!0-9]*)
			fail 10 "invalid TARTAN_ID_TOKEN_URL"
			;;
	esac
fi

case "$TARTAN_ID_TOKEN_SECRET" in
	*"$nl"* | *"$cr"* | *[[:space:]]* | *[[:cntrl:]]*)
		fail 10 "invalid TARTAN_ID_TOKEN_SECRET"
		;;
esac

# Pass the bearer token via stdin so it never appears in process arguments, and
# refuse redirects by omitting -L, setting --max-redirs 0, and checking for 2xx.
response=$(
	printf 'Authorization: Bearer %s' "$TARTAN_ID_TOKEN_SECRET" |
		curl --silent --max-time 30 --max-redirs 0 \
			--request POST \
			--write-out '\n%{http_code}' \
			--header @- \
			--header 'Content-Type: application/json' \
			--data "{\"audience\":\"$audience\"}" \
			-- "$TARTAN_ID_TOKEN_URL" 2>/dev/null
) || fail 11 "failed to fetch Tartan OIDC token"

http_code=${response##*"$nl"}
if [ "$http_code" = "$response" ]; then
	body=""
else
	body=${response%"$nl$http_code"}
fi

case "$http_code" in
	2[0-9][0-9])
		;;
	3[0-9][0-9])
		fail 11 "token endpoint returned redirect HTTP $http_code"
		;;
	*)
		fail 11 "token endpoint returned HTTP $http_code"
		;;
esac

# Validate single-document JSON and printable ASCII token bytes inside jq
# before command substitution can trim trailing newlines.
jwt=$(
	printf '%s' "$body" |
		jq --slurp --exit-status --raw-output \
			'if length == 1 and (.[0] | type == "object") and (.[0].token | type == "string") and (.[0].token | explode | length > 0 and all(. >= 33 and . <= 126)) then .[0].token else empty end' \
			2>/dev/null
) || fail 12 "malformed or empty OIDC token response"

case "$jwt" in
	"" | *"$nl"* | *"$cr"* | *[[:space:]]* | *[[:cntrl:]]*)
		fail 12 "invalid OIDC token value"
		;;
esac

unset TARTAN_ID_TOKEN_SECRET TARTAN_ID_TOKEN_URL
unset INFISICAL_CLIENT_ID INFISICAL_CLIENT_SECRET INFISICAL_TOKEN \
	INFISICAL_UNIVERSAL_AUTH_CLIENT_ID INFISICAL_UNIVERSAL_AUTH_CLIENT_SECRET
export INFISICAL_AUTH_JWT="$jwt"
export INFISICAL_MACHINE_IDENTITY_ID="$identity"
unset jwt identity response body http_code audience nl cr scheme url_rest authority port

exec "$@"
