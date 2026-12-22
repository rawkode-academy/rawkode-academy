#!/usr/bin/env bash
# Runs once before each engine instance first starts: waits for the move from Fly.io
# (tartan-fly-move, action "export"), then unpacks one Fly Machine's disk as this instance's.
# move/ready lists the archives, one "<sha256>  <file>" per line, in instance order.
set -euo pipefail

log="$RIVET__STORAGE__LOG_DIRECTORY"
[[ ! -e "$log" ]] || exit 0

get() {
	printf 'user = "%s:%s"\n' "$TARTAN_S3_ACCESS_KEY" "$TARTAN_S3_SECRET_KEY" |
		curl -fsS -K - --aws-sigv4 "aws:amz:${TARTAN_S3_REGION}:s3" \
			-o "$2" "$TARTAN_S3_ENDPOINT/$TARTAN_S3_BUCKET/move/$1"
}

work="$(dirname "$log")/import"
rm -rf "$work"
mkdir -p "$work/log"
cd "$work"
echo "waiting for move/ready"
until get ready ready 2>/dev/null; do sleep 5; done
sed -n "$((${HOSTNAME##*-} + 1))p" ready >mine
read -r _ file <mine
get "$file" "$file"
sha256sum -c mine
tar -C log -xf "$file"
rm "$file"
# Last, so an interrupted import starts again.
mv log "$log"
echo "imported $file"
