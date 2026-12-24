#!/usr/bin/env bash
# The alarm: fails when a clean backup, or a proof that one can be restored, is too long ago or was
# never made. It runs outside the cluster and reads only the notes (backups.sh), with a key that can
# do nothing else. Takes the sources as arguments, such as `check-notes.sh tartan warpgate`.
set -euo pipefail

(($# > 0)) || { echo "usage: check-notes.sh <source>..." >&2; exit 64; }

hour=3600
late=0

# age <note> <hours that it may be old>
age() {
	local at hours
	if ! at="$(curl -fsS --retry 3 --aws-sigv4 "aws:amz:$NOTES_REGION:s3" \
		-K <(printf 'user = "%s:%s"\n' "$NOTES_ACCESS_KEY" "$NOTES_SECRET_KEY") "$NOTES_ENDPOINT/$NOTES_BUCKET/$1")"; then
		echo "LATE  $1: no note"
		late=1
		return
	fi
	[[ "$at" =~ ^[0-9]{10}$ ]] || { echo "LATE  $1: the note isn't a time"; late=1; return; }
	hours=$((($(date +%s) - at) / hour))
	if ((hours >= $2)); then
		echo "LATE  $1: $hours hours ago, and it may be $2"
		late=1
	else
		echo "ok    $1: $hours hours ago"
	fi
}

for source in "$@"; do
	age "backup/$source" 3
	age "proof/$source" $((8 * 24))
done
# Without it nothing is lost, but the store grows.
age backup/retention $((3 * 24))
exit "$late"
