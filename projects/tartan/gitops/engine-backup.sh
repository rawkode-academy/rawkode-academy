#!/usr/bin/env bash
# Runs beside each engine instance: every hour, on the hour, so that the three copies are of about
# the same moment, it copies what the engine keeps only on its own disk to
# engine-disks/<instance>/<hour>.tar in the bucket. A day's copies are kept.
#
# The bucket alone can't bring the engine back: with two of the three disks gone it doesn't serve
# again (rivet-dev/rivet#5994). With these copies put back it does; see engine-restore.sh.
set -euo pipefail

log="$RIVET__STORAGE__LOG_DIRECTORY"
archive="$(dirname "$log")/backup.tar"

put() {
	printf 'user = "%s:%s"\n' "$TARTAN_S3_ACCESS_KEY" "$TARTAN_S3_SECRET_KEY" |
		curl -fsS --retry 5 --retry-all-errors -K - --aws-sigv4 "aws:amz:${TARTAN_S3_REGION}:s3" \
			-H "x-amz-content-sha256: $(sha256sum "$1" | cut -d' ' -f1)" \
			-T "$1" "$TARTAN_S3_ENDPOINT/$TARTAN_S3_BUCKET/$2"
}

backup() {
	# An engine that doesn't serve may have lost its disk: keep the older copies.
	curl -fsS -m 10 -o /dev/null "http://127.0.0.1:${RIVET__GUARD__PORT:-6420}/ready" || return 1
	# The engine keeps writing meanwhile, which tar reports with status 1. cold-cache holds copies
	# of what the bucket already has.
	tar -C "$log" --exclude=./cold-cache --warning=no-file-changed --warning=no-file-removed \
		-cf "$archive" . || [[ $? == 1 ]] || return 1
	put "$archive" "engine-disks/$HOSTNAME/$1.tar" || return 1
	rm "$archive"
}

# As the container's first process, bash would otherwise ignore the signal to stop, and hold up the
# instance's restart for as long as it may take.
trap 'exit 0' TERM
while true; do
	sleep "$((3600 - $(date +%s) % 3600))" & wait $!
	hour="$(date -u +%H)"
	if backup "$hour"; then
		echo "backed up to engine-disks/$HOSTNAME/$hour.tar"
	else
		echo "backup $hour failed; trying again in an hour" >&2
	fi
done
