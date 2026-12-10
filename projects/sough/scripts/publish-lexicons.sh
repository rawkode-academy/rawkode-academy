#!/usr/bin/env bash
# Publishes lexicons/ as com.atproto.lexicon.schema records in one account's
# repo, so atproto lexicon resolution can find them. That account's DID goes
# in a DNS TXT record:  _lexicon.sough.rawkode.academy  "did=<DID>"
#
# Usage: SOUGH_PDS=https://pds.example SOUGH_HANDLE=you.example \
#          SOUGH_APP_PASSWORD=xxxx-xxxx-xxxx-xxxx scripts/publish-lexicons.sh
set -euo pipefail

: "${SOUGH_PDS:?PDS base URL}" "${SOUGH_HANDLE:?handle}" "${SOUGH_APP_PASSWORD:?app password}"
cd "$(dirname "$0")/../lexicons"

session=$(jq -n --arg id "$SOUGH_HANDLE" --arg pw "$SOUGH_APP_PASSWORD" \
  '{identifier: $id, password: $pw}' |
  curl -fsS -X POST "$SOUGH_PDS/xrpc/com.atproto.server.createSession" \
    -H 'content-type: application/json' --data-binary @-)
did=$(jq -r .did <<<"$session")
token=$(jq -r .accessJwt <<<"$session")

for file in $(find . -name '*.json' | sort); do
  nsid=$(jq -r .id "$file")
  jq --arg did "$did" --arg nsid "$nsid" \
    '{repo: $did, collection: "com.atproto.lexicon.schema", rkey: $nsid,
      record: (. + {"$type": "com.atproto.lexicon.schema"})}' "$file" |
    curl -fsS -X POST "$SOUGH_PDS/xrpc/com.atproto.repo.putRecord" \
      -H "authorization: Bearer $token" -H 'content-type: application/json' \
      --data-binary @- >/dev/null
  echo "published $nsid"
done

echo
echo "Now set this DNS record, if it is not there yet:"
echo "  _lexicon.sough.rawkode.academy  TXT  \"did=$did\""
