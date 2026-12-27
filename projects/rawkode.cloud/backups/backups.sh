#!/usr/bin/env bash
# Backs up Rawkode Cloud to one Plakar store, and proves that the backups can be read.
#
#   backups tartan      what Tartan's engines and its bucket hold
#   backups warpgate    Warpgate's database, from Litestream's copy
#   backups retention   delete what is older than we keep, and tidy the store
#   backups prove tartan|warpgate   restore the newest backup into an empty place and check it
#   backups init        make the store, once
#   backups plakar ...  any Plakar command on the store, for a restore by hand
#
# A clean backup or proof leaves a note in a bucket of its own: its time in seconds. The alarm
# (check-notes.sh) reads those, so a job that fails, or never runs, needs no other way to say so.
set -euo pipefail

work=/work
mkdir -p "$XDG_CONFIG_HOME" "$XDG_CACHE_HOME" "$TMPDIR"

say() { echo "$(date -u +%T) $*" >&2; }
die() { say "$*"; exit 1; }

# s3 <prefix of the variables> <path in the bucket> [curl's arguments]
s3() {
	local endpoint="$1_ENDPOINT" bucket="$1_BUCKET" region="$1_REGION" key="$1_ACCESS_KEY" secret="$1_SECRET_KEY" path="$2"
	shift 2
	curl -fsS --retry 5 --retry-all-errors --max-time 600 --aws-sigv4 "aws:amz:${!region}:s3" \
		-K <(printf 'user = "%s:%s"\n' "${!key}" "${!secret}") "$@" "${!endpoint}/${!bucket}/$path"
}

# What Plakar calls the bucket of these variables.
location() {
	local endpoint="$1_ENDPOINT" bucket="$1_BUCKET"
	echo "s3://${!endpoint#*://}/${!bucket}"
}

# remote store|source <name> <prefix of the variables>
remote() {
	local endpoint="$3_ENDPOINT" key="$3_ACCESS_KEY" secret="$3_SECRET_KEY" tls=true
	[[ "${!endpoint}" == https://* ]] || tls=false
	plakar "$1" add "$2" "$(location "$3")" "access_key=${!key}" "secret_access_key=${!secret}" use_tls=$tls
}

on_store() { plakar at @store "$@"; }

# Tidying needs the store for itself, and backups wait for it. Plakar gives up instead of waiting,
# and may leave its lock behind, which counts for ten more minutes.
#   when_free <file for the output> <arguments for plakar>
when_free() {
	local out="$1" until=$((SECONDS + 900)) status
	shift
	while true; do
		status=0
		on_store "$@" >"$out" 2>&1 || status=$?
		if ((status == 0)) || ! grep -q 'already locked' "$out" || ((SECONDS > until)); then return "$status"; fi
		say "waiting for the store's lock"
		sleep 10
	done
}

# Plakar ends with 0 even when it couldn't read a file, so the count that it recorded decides.
#   snapshot <tag> <run> <what> [options]
snapshot() {
	local tag="$1" run="$2" out="$TMPDIR/snapshot" id errors
	shift 2
	when_free "$out" backup -no-progress -tag "$tag" -job "$run" "$@" || { tail -n 20 "$out" >&2; return 1; }
	id="$(sed -nE 's/^([0-9a-f]+): backup completed .*/\1/p' "$out" | tail -n 1)"
	[[ -n "$id" ]] || { tail -n 20 "$out" >&2; return 1; }
	errors="$(on_store info "$id" | sed -nE 's/^ - Errors: ([0-9]+)$/\1/p')"
	if [[ "$errors" != 0 ]]; then
		grep -F ' KO ' "$out" | head -n 20 >&2 || true
		say "$tag: ${errors:-unknown} errors in $id"
		# A partial backup must never be the newest one.
		on_store rm -apply "$id" >&2
		return 1
	fi
	say "$(grep "^$id: backup completed" "$out")"
	echo "$id"
}

# A running service deletes objects between Plakar's list and its read. The next try only reads what
# is new, so it is short.
snapshot_live() {
	local try
	for try in 1 2 3; do
		snapshot "$@" && return
		say "$1: try $try failed"
	done
	return 1
}

note() {
	local file="$TMPDIR/note"
	date -u +%s >"$file"
	s3 NOTES "$1" -H "x-amz-content-sha256: $(sha256sum "$file" | cut -d' ' -f1)" -T "$file"
	say "noted $1"
}

# Plakar 1.1.8 lists the UTC timestamp and full ID with -uuid. Its info output
# omits the job. Only -job can confirm which run a snapshot belongs to.
latest_tartan() {
	local row at id
	row="$(on_store ls -latest -uuid -tag "$1" ${2:+-job "$2"})" || return 1
	[[ -n "$row" ]] || return 0
	read -r at id _ <<<"$row"
	[[ "$at" =~ ^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}Z$ &&
		"$id" =~ ^[0-9a-f]{64}$ && "$row" != *$'\n'* ]] || die "unexpected snapshot listing for $1"
	echo "$at $id"
}

tartan() {
	# Each engine puts an archive in the bucket on the hour, named after it (engine-backup.sh).
	local now hour start engine path modified run paths=()
	now="$(date -u +%s)"
	start=$((now - now % 3600))
	hour="$(date -u -d "@$start" +%H)"
	run="$(date -u -d "@$start" +%Y-%m-%dT%H)"
	for engine in ${TARTAN_ENGINES:-tartan-engine-0 tartan-engine-1 tartan-engine-2}; do
		path="engine-disks/$engine/$hour.tar"
		until modified="$(s3 TARTAN "$path" -I | tr -d '\r' | sed -nE 's/^last-modified: //Ip')" &&
			(($(date -u -d "${modified:-1970-01-01}" +%s) >= start)); do
			(($(date -u +%s) - start < ${TARTAN_ARCHIVE_WAIT:-1800})) || die "no $path from this hour"
			sleep 30
		done
		paths+=("@tartan:$path")
	done
	# First the archives, then the rest: what an archive refers to was written before it.
	snapshot tartan-disks "$run" "${paths[@]}" >/dev/null
	# move/ is left over from Fly. Everything else is included, also what is added later.
	snapshot_live tartan-bucket "$run" -ignore /engine-disks -ignore /move @tartan >/dev/null
	note backup/tartan
}

warpgate() {
	local db="$work/warpgate/warpgate.sqlite3"
	mkdir -p "$(dirname "$db")"
	cat >"$TMPDIR/litestream.yml" <<-EOF
		dbs:
		  - path: $db
		    replica:
		      type: s3
		      bucket: $WARPGATE_BUCKET
		      path: ${WARPGATE_PATH:-warpgate}
		      endpoint: $WARPGATE_ENDPOINT
		      region: $WARPGATE_REGION
		      force-path-style: true
	EOF
	LITESTREAM_ACCESS_KEY_ID="$WARPGATE_ACCESS_KEY" LITESTREAM_SECRET_ACCESS_KEY="$WARPGATE_SECRET_KEY" \
		litestream restore -config "$TMPDIR/litestream.yml" "$db" >&2
	sound "$db"
	snapshot warpgate "$(date -u +%Y-%m-%dT%H)" "$db" >/dev/null
	note backup/warpgate
}

sound() {
	[[ "$(sqlite3 "$1" 'PRAGMA integrity_check')" == ok ]] || die "$1 is damaged"
	(($(sqlite3 "$1" 'SELECT count(*) FROM users') > 0)) || die "$1 has no accounts"
}

retention() {
	local tag out="$TMPDIR/maintenance"
	for tag in tartan-disks tartan-bucket warpgate cluster; do
		on_store prune -apply -tag "$tag" -hours 48 -days 30 -per-day 1 -months 12 -per-month 1 >&2
	done
	when_free "$out" maintenance || { cat "$out" >&2; die "tidying failed"; }
	tail -n 1 "$out" >&2
	note backup/retention
}

# Plakar's lists silently leave out a backup whose own record is damaged, and `check` then passes
# without it. Only an ID that fits all of them makes it count every one: "(matches 12 snapshots)".
all_listed() {
	local try listed all
	for try in 1 2; do
		# Perhaps a backup ended in between.
		((try == 1)) || sleep 5
		listed="$(on_store ls 2>/dev/null | wc -l)"
		all="$(on_store info : 2>&1 | sed -nE 's/.*\(matches ([0-9]+) snapshots\).*/\1/p')" || true
		((listed == ${all:-1})) && return
	done
	die "the store has ${all:-1} backups, but only $listed can be read"
}

# The whole week's backups of a tag. Plakar reads a piece that several of them share only once.
check_week() {
	on_store check -days 7 -tag "$1" >"$TMPDIR/check" 2>&1 || { tail -n 20 "$TMPDIR/check" >&2; die "$1 is damaged"; }
	say "$1: $(cut -d: -f1 "$TMPDIR/check" | grep -xE '[0-9a-f]{8}' | sort -u | wc -l) backups checked"
}

prove_tartan() {
	all_listed
	local disks bucket run archive count=0 path live copy checked=0 row disk_at bucket_at
	row="$(latest_tartan tartan-disks)"
	read -r disk_at disks <<<"$row"
	[[ -n "$disks" ]] || die "no backup of the engines"
	# The hourly job takes the disks first. Derive a candidate from the time,
	# then require the exact same record under that job before pairing it.
	run="${disk_at:0:13}"
	[[ "$(latest_tartan tartan-disks "$run")" == "$row" ]] || die "disk snapshot outside job $run"
	row="$(latest_tartan tartan-bucket "$run")"
	read -r bucket_at bucket <<<"$row"
	[[ -n "$bucket" ]] || die "no backup of the bucket from $run"
	# A retry within the same hour can leave newer disks and an older bucket.
	[[ "$bucket_at" > "$disk_at" ]] || die "no bucket snapshot after the disks from $run"
	say "proving $run: $disks and $bucket"
	check_week tartan-disks
	check_week tartan-bucket

	on_store restore -to "$work/restored" "$disks" >"$TMPDIR/restore" 2>&1 || { tail -n 20 "$TMPDIR/restore" >&2; die "restore failed"; }
	while read -r archive; do
		tar -tf "$archive" >"$TMPDIR/files"
		[[ -s "$TMPDIR/files" ]] || die "$archive is empty"
		count=$((count + 1))
	done < <(find "$work/restored" -name '*.tar')
	((count == ${TARTAN_ENGINE_COUNT:-3})) || die "$count archives"

	# Git's packs never change once written, so the backup must have the same bytes as the live bucket.
	on_store ls -recursive "$bucket" | sed -nE 's,.* (/.*\.pack)$,\1,p' | shuf -n 20 >"$TMPDIR/sample"
	while read -r path; do
		live="$(s3 TARTAN "$(jq -rn --arg p "${path#/}" '$p | split("/") | map(@uri) | join("/")')" 2>/dev/null | sha256sum)" || continue
		copy="$(on_store cat "$bucket:$path" | sha256sum)"
		[[ "$live" == "$copy" ]] || die "$path differs"
		checked=$((checked + 1))
	done <"$TMPDIR/sample"
	((checked > 0)) || die "nothing to compare"
	say "$count archives unpack, $checked packs match"
	note proof/tartan
}

prove_warpgate() {
	all_listed
	local id
	id="$(on_store ls -latest -tag warpgate | awk 'NR == 1 { print $2 }')"
	[[ -n "$id" ]] || die "no backup of Warpgate"
	check_week warpgate
	on_store restore -to "$work/restored" "$id" >&2
	sound "$(find "$work/restored" -name warpgate.sqlite3)"
	note proof/warpgate
}

# Both print something the first time, which would end up in the output of the commands below: a
# welcome, and the list of files in the S3 integration.
plakar -disable-security-check >/dev/null 2>&1
plakar pkg list >/dev/null
remote store store STORE
[[ -z "${TARTAN_BUCKET:-}" ]] || remote source tartan TARTAN

case "${1:-}" in
	init) on_store create ;;
	tartan | warpgate | retention) "$1" ;;
	prove) case "${2:-}" in tartan | warpgate) "prove_$2" ;; *) die "prove tartan or warpgate" ;; esac ;;
	plakar) shift; on_store "$@" ;;
	*) sed -n '2,/^[^#]/s/^# \{0,1\}//p' "$0"; exit 64 ;;
esac
