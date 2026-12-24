#!/usr/bin/env bash
# Run after an apply that made or rotated the client's secret. Copies the secret from Infisical to
# Academy's identity Worker, which turns the Warpgate client on, and prints the ID of the identity the
# cluster reads Infisical with. Needs op, curl and jq. Never prints a secret.
set -euo pipefail

infisical=https://app.infisical.com/api
cloudflare=https://api.cloudflare.com/client/v4/accounts/0aeb879de8e3cdde5fb3d413025222ce

client_id=$(op read op://Employee/Infisical/machine-identity/client-id)
client_secret=$(op read op://Employee/Infisical/machine-identity/client-secret)
cloudflare_token=$(op read op://Employee/Cloudflare/api-tokens/all-access)

# Secrets go through standard input and file descriptors, so they are never in a process's arguments.
infisical_token=$(jq -n --rawfile id <(printf %s "$client_id") --rawfile secret <(printf %s "$client_secret") \
	'{clientId: $id, clientSecret: $secret}' |
	curl -fsS "$infisical/v1/auth/universal-auth/login" -H 'Content-Type: application/json' --data-binary @- |
	jq -er .accessToken)

read_secret() {
	curl -fsS -G "$infisical/v3/secrets/raw/$1" -H @<(printf 'Authorization: Bearer %s' "$infisical_token") \
		-d workspaceId=6575a392d7a5ef0555ade86b -d environment=production \
		--data-urlencode secretPath=/projects/rawkode-cloud/warpgate |
		jq -er .secret.secretValue
}

name=RAWKODE_CLOUD_WARPGATE_SECRET
secret=$(read_secret "$name")
[[ $secret =~ ^[0-9a-f]{64}$ ]] || { echo "$name in Infisical is not what the apply makes" >&2; exit 1; }
jq -n --arg name "$name" --rawfile text <(printf %s "$secret") '{name: $name, text: $text, type: "secret_text"}' |
	curl -fsS -X PUT "$cloudflare/workers/scripts/rawkode-academy-identity/secrets" \
		-H @<(printf 'Authorization: Bearer %s' "$cloudflare_token") -H 'Content-Type: application/json' --data-binary @- |
	jq -e .success >/dev/null
echo "Academy has the secret."
echo "Identity ID: $(read_secret CLUSTER_IDENTITY_ID)"
