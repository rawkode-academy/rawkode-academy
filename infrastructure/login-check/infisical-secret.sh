#!/bin/sh
# Prints one Infisical secret, read with a Tartan job's own identity:
#
#   infisical-secret.sh <identity id> <folder> <secret name>
#
# With only an identity, it signs in, reads nothing and prints "signed in".
#
# For schema.#ExecSecret, until a cuenv release signs Tartan's jobs in itself.
# cuenv hides this script's error output, because it could hold a secret, and
# shows only the exit status:
#
#   10  not a Tartan job, or a job that gets no identity
#   11  Tartan gave no token
#   12  Infisical refused the login
#   13  Infisical refused the secret, or it doesn't exist
set -eu

identity=$1
folder=${2:-}
name=${3:-}
api=https://app.infisical.com
project=6575a392d7a5ef0555ade86b

[ -n "${TARTAN_ID_TOKEN_URL:-}" ] && [ -n "${TARTAN_ID_TOKEN_SECRET:-}" ] || exit 10

# Tokens go through standard input, never the command line, where every process
# on the machine could read them. A blocked host never answers, hence the limit.
request() {
	curl --fail --silent --show-error --max-time 30 "$@"
}

jwt=$(printf 'Authorization: Bearer %s' "$TARTAN_ID_TOKEN_SECRET" |
	request --header @- --header 'Content-Type: application/json' \
		--data "{\"audience\":\"$api\"}" "$TARTAN_ID_TOKEN_URL" |
	jq --exit-status --raw-output .token) || exit 11

access=$(printf '{"identityId":"%s","jwt":"%s"}' "$identity" "$jwt" |
	request --header 'Content-Type: application/json' --data @- \
		"$api/api/v1/auth/jwt-auth/login" |
	jq --exit-status --raw-output .accessToken) || exit 12

if [ -z "$name" ]; then
	echo "signed in"
	exit 0
fi

printf 'Authorization: Bearer %s' "$access" |
	request --header @- --get \
		--data-urlencode "projectId=$project" \
		--data-urlencode "environment=production" \
		--data-urlencode "secretPath=$folder" \
		"$api/api/v4/secrets/$name" |
	jq --exit-status --raw-output .secret.secretValue || exit 13
