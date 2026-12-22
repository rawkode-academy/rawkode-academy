#!/usr/bin/env bash
# Runs on each of the engine's Fly Machines in place of the engine (tartan-fly-move, action
# "export"): uploads what the engine keeps only on its own disk to move/<machine>.tar in the
# bucket, then its checksum, and waits. The volume isn't changed.
set -euo pipefail

archive=/var/lib/tartan/move.tar
# cold-cache holds copies of what the bucket already has.
tar -C /var/lib/tartan/engine/log --exclude=./cold-cache -cf "$archive" .
sum="$(sha256sum "$archive" | cut -d' ' -f1)"

put() {
	printf 'user = "%s:%s"\n' "$TARTAN_S3_ACCESS_KEY" "$TARTAN_S3_SECRET_KEY" |
		curl -fsS --retry 5 --retry-all-errors -K - --aws-sigv4 "aws:amz:${TARTAN_S3_REGION}:s3" \
			-H "x-amz-content-sha256: $2" -T "$1" "$TARTAN_S3_ENDPOINT/$TARTAN_S3_BUCKET/move/$3"
}
put "$archive" "$sum" "$FLY_MACHINE_ID.tar"
printf '%s\n' "$sum" >"$archive.sha256"
put "$archive.sha256" "$(sha256sum "$archive.sha256" | cut -d' ' -f1)" "$FLY_MACHINE_ID.sha256"
rm "$archive" "$archive.sha256"
echo "exported $FLY_MACHINE_ID ($sum)"
exec sleep infinity
