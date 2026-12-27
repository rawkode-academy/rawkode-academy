#!/usr/bin/env bash
# Backs up and restores inside the image, against an S3 server beside it. The Dockerfile's `test`
# stages run it, each part on its own and at the same time. It looks at what must work and at what
# must fail. Plakar takes over a second to turn the passphrase into a key, every time it starts, so
# this takes a minute or two.
set -euo pipefail

part="${1:?usage: test.sh tartan|others}"
# The parts can share a network.
case "$part" in
tartan) port=7071 ;;
others) port=7072 ;;
*) echo "no such part: $part" >&2; exit 64 ;;
esac
dir=/work/test
mkdir -p "$dir/s3"

step() { echo "--- $part: $*"; }
fail() { echo "FAILED, $part: $*" >&2; exit 1; }

ROOT_ACCESS_KEY=test ROOT_SECRET_KEY=testtest versitygw --port "127.0.0.1:$port" posix "$dir/s3" >"$dir/server" 2>&1 &
server=$!
trap 'kill "$server"' EXIT

export PLAKAR_PASSPHRASE="a passphrase of this test" TARTAN_ARCHIVE_WAIT=0
for place in STORE TARTAN WARPGATE NOTES; do
	export "${place}_ENDPOINT=http://127.0.0.1:$port" "${place}_REGION=us-east-1" "${place}_BUCKET=${place,,}" \
		"${place}_ACCESS_KEY=test" "${place}_SECRET_KEY=testtest"
done
# Each job starts with an empty work volume.
fresh() { find /work -mindepth 1 -maxdepth 1 ! -path "$dir" -exec rm -rf {} +; }
backups() { fresh; command backups "$@" 2>"$dir/log"; }
must() { backups "$@" || { cat "$dir/log" >&2; fail "$*"; }; }
must_fail() {
	local says="$1"
	shift
	! backups "$@" >/dev/null || fail "$* should have failed"
	grep -qF -- "$says" "$dir/log" || { cat "$dir/log" >&2; fail "$* failed for another reason"; }
}
bucket() { (cd "$dir/s3" && sh -c "$1"); }
no_note() { ! bucket "test -e notes/$1" || fail "there is a note for $1"; }
has_note() { [[ "$(bucket "cat notes/$1")" =~ ^[0-9]{10}$ ]] || fail "no note for $1"; }

# What the engines do on the hour. Again before each backup, in case an hour begins during the test.
archives() {
	local engine
	for engine in 0 1 2; do
		bucket "mkdir -p tartan/engine-disks/tartan-engine-$engine"
		tar -C / -c test.sh | bucket "cat > tartan/engine-disks/tartan-engine-$engine/$(date -u +%H).tar"
	done
}

step "a store and what the services keep"
bucket "mkdir -p store tartan/engine-disks tartan/git/packs tartan/move warpgate notes"
until curl -s -o "$dir/out" "$STORE_ENDPOINT"; do
	kill -0 "$server" || { cat "$dir/server" >&2; fail "the server"; }
	sleep 0.2
done
must init
archives
bucket 'for i in 1 2 3; do head -c 50000 /dev/urandom > "tartan/git/packs/pack $i.pack"; done; echo old > tartan/move/leftover; echo x > tartan/config'

if [[ "$part" == tartan ]]; then

step "a clean backup of Tartan"
archives
must tartan
has_note backup/tartan
must plakar ls >"$dir/list"
[[ "$(wc -l <"$dir/list")" == 2 ]] || fail "not two backups: $(cat "$dir/list")"
id="$(must plakar ls -tag tartan-bucket | awk '{ print $2 }')"
must plakar ls -recursive "$id" >"$dir/files"
grep -q '/config$' "$dir/files" || fail "the bucket's files aren't there"
! grep -q 'move\|engine-disks' "$dir/files" || fail "it holds what it should leave out: $(cat "$dir/files")"

step "it can be restored, and the check covers every backup of the week"
archives
must tartan
must prove tartan
has_note proof/tartan
grep -q 'tartan-bucket: 2 backups checked' "$dir/log" || { cat "$dir/log" >&2; fail "it checked less"; }

step "a changed pack is noticed"
bucket 'cp "tartan/git/packs/pack 1.pack" ../kept; for i in 1 2 3; do echo changed > "tartan/git/packs/pack $i.pack"; done; rm notes/proof/tartan'
must_fail "differs" prove tartan
no_note proof/tartan

step "the proof pairs the newest disks only with a later bucket from their job"
(
	# Isolate this partial run from the good pairs above.
	export STORE_BUCKET=partial
	bucket 'mkdir partial'
	must init
	# Pin the timestamps within the previous hour so the test can cross :00.
	run="$(date -u -d '1 hour ago' +%Y-%m-%dT%H)"
	paths=()
	for engine in 0 1 2; do
		path="engine-disks/tartan-engine-$engine/${run: -2}.tar"
		tar -C / -c test.sh | bucket "cat > tartan/$path"
		paths+=("@tartan:$path")
	done
	must plakar backup -no-progress -force-timestamp "${run}:20:00Z" -tag tartan-disks -job "$run" "${paths[@]}"
	must plakar backup -no-progress -force-timestamp "${run}:21:00Z" -tag tartan-bucket -job 2000-01-01T00 -ignore /engine-disks -ignore /move @tartan
	must_fail "no backup of the bucket from $run" prove tartan
	no_note proof/tartan
	must plakar backup -no-progress -force-timestamp "${run}:22:00Z" -tag tartan-bucket -job "$run" -ignore /engine-disks -ignore /move @tartan
	must plakar backup -no-progress -force-timestamp "${run}:23:00Z" -tag tartan-disks -job "$run" "${paths[@]}"
	must_fail "no bucket snapshot after the disks" prove tartan
	no_note proof/tartan
	must plakar backup -no-progress -force-timestamp "${run}:24:00Z" -tag tartan-disks -job 2000-01-01T00 "${paths[@]}"
	must_fail "disk snapshot outside job $run" prove tartan
	no_note proof/tartan
)

step "an old archive doesn't count"
archives
bucket "rm notes/backup/tartan; touch -d '2020-01-01 00:00' tartan/engine-disks/tartan-engine-1/*.tar"
must_fail "from this hour" tartan
no_note backup/tartan

step "the alarm"
alarm() { bash /check-notes.sh tartan >"$dir/log" 2>&1; }
now="$(date +%s)"
notes() { bucket "mkdir -p notes/backup notes/proof; printf $((now - $1 * 3600)) > notes/backup/tartan; printf $((now - $2 * 3600)) > notes/proof/tartan; printf $now > notes/backup/retention"; }
notes 2 190
alarm || { cat "$dir/log" >&2; fail "it rang for no reason"; }
notes 3 190
! alarm || fail "it missed a late backup"
notes 2 192
! alarm || fail "it missed a late proof"
notes 2 190
bucket 'rm notes/proof/tartan'
! alarm || fail "it missed a proof that was never made"

else

step "Warpgate has nothing yet"
must_fail "no matching backup files available" warpgate
no_note backup/warpgate

step "an object that can't be read fails the backup, though Plakar calls it a success"
broken="$dir/broken"
mkdir "$broken"
echo fine >"$broken/fine"
echo secret >"$broken/unreadable"
chmod 000 "$broken/unreadable"
before="$(must plakar ls | wc -l)"
fresh
! bash -c '
	source <(sed "/^case /,\$d" /usr/local/bin/backups)
	snapshot broken run "$1"' - "$broken" >"$dir/out" 2>&1 || fail "it passed"
grep -q '1 errors in' "$dir/out" || { cat "$dir/out" >&2; fail "it failed for another reason"; }
[[ "$(must plakar ls | wc -l)" == "$before" ]] || fail "the partial backup is still there"

step "Warpgate's database, from Litestream's copy"
fresh
bash -c '
	sqlite3 /work/db.sqlite3 "PRAGMA journal_mode=WAL; CREATE TABLE users (username); INSERT INTO users VALUES (\"rawkode\")"
	AWS_ACCESS_KEY_ID=test AWS_SECRET_ACCESS_KEY=testtest litestream replicate -exec "sleep 3" /work/db.sqlite3 \
		"s3://warpgate/warpgate?endpoint=$WARPGATE_ENDPOINT&region=us-east-1&force-path-style=true"' >"$dir/out" 2>&1 ||
	{ cat "$dir/out" >&2; fail "litestream"; }
must warpgate
has_note backup/warpgate
must prove warpgate
has_note proof/warpgate

step "retention keeps the newest and tidies"
must warpgate
must retention
has_note backup/retention
[[ -n "$(must plakar ls -latest -tag warpgate)" ]] || fail "it deleted the newest"

step "a backup waits for the lock that tidying may leave"
for _ in $(seq 10); do
	[[ -z "$(bucket 'ls store/locks 2>/dev/null')" ]] || break
	must plakar maintenance >/dev/null
done
if [[ -n "$(bucket 'ls store/locks 2>/dev/null')" ]]; then
	(sleep 8; bucket 'rm -f store/locks/*') &
	must warpgate
	grep -q "waiting for the store's lock" "$dir/log" || fail "it didn't wait"
else
	echo "tidying never left its lock, so this wasn't tried"
fi

step "another passphrase opens nothing"
export PLAKAR_PASSPHRASE=wrong
must_fail "failed to unlock" plakar ls
export PLAKAR_PASSPHRASE="a passphrase of this test"

step "damage to the newest backup is noticed"
bucket 'rm notes/proof/warpgate; find store/packfiles -type f | sort > ../before'
must warpgate
packs="$(bucket 'find store/packfiles -type f | sort | comm -13 ../before -')"
[[ -n "$packs" ]] || fail "it wrote nothing"
# One of them may hold only an index that no restore reads, and then the proof rightly passes.
noticed=0
for pack in $packs; do
	bucket "cp $pack ../kept && head -c \$(stat -c %s $pack) /dev/urandom > $pack"
	if ! backups prove warpgate; then
		grep -qE 'is damaged|can be read' "$dir/log" || { cat "$dir/log" >&2; fail "it failed for another reason"; }
		noticed=$((noticed + 1))
	fi
	bucket "cat ../kept > $pack"
done
((noticed > 1)) || fail "only $noticed noticed"
bucket 'rm -f notes/proof/warpgate; for f in $(find store/packfiles -type f); do echo damaged > $f; done'
must_fail "can be read" prove warpgate
no_note proof/warpgate

fi

echo "$part: all passed"
