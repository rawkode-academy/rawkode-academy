#!/usr/bin/env bash
# Runs before each engine instance starts. With TARTAN_ENGINE_RESTORE set to an hour (UTC, 00 to
# 23), an instance without a disk starts from its copy of that hour (engine-backup.sh). Otherwise
# it changes nothing.
set -euo pipefail

log="$RIVET__STORAGE__LOG_DIRECTORY"
[[ -n "${TARTAN_ENGINE_RESTORE:-}" && ! -e "$log" ]] || exit 0

work="$(dirname "$log")/restore"
rm -rf "$work"
mkdir -p "$work/log"
printf 'user = "%s:%s"\n' "$TARTAN_S3_ACCESS_KEY" "$TARTAN_S3_SECRET_KEY" |
	curl -fsS --retry 5 -K - --aws-sigv4 "aws:amz:${TARTAN_S3_REGION}:s3" -o "$work/disk.tar" \
		"$TARTAN_S3_ENDPOINT/$TARTAN_S3_BUCKET/engine-disks/$HOSTNAME/$TARTAN_ENGINE_RESTORE.tar"
tar -C "$work/log" -xf "$work/disk.tar"
rm "$work/disk.tar"
# Last, so an interrupted restore starts again.
mv "$work/log" "$log"
echo "restored engine-disks/$HOSTNAME/$TARTAN_ENGINE_RESTORE.tar"
