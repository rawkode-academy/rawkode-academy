#!/usr/bin/env bash
# Backs up and restores with the image given as the first argument, against an S3 server in Docker.
# Needs docker. It looks at what must work and at what must fail. Each part has its own server, and
# without a second argument all of them run at once. Plakar takes over a second to turn the
# passphrase into a key, every time it starts, so this takes a minute or two.
set -euo pipefail

image="${1:?usage: test.sh <image> [tartan|others]}"
part="${2:-}"
if [[ -z "$part" ]]; then
	"$0" "$image" tartan & first=$!
	"$0" "$image" others & second=$!
	failed=0
	wait "$first" || failed=1
	wait "$second" || failed=1
	exit "$failed"
fi
name="backups-test-$$"
dir="$(mktemp -d)"
trap 'docker rm -f "$name" >/dev/null 2>&1; docker network rm "$name" >/dev/null 2>&1; rm -rf "$dir"' EXIT

step() { echo "--- $part: $*"; }
fail() { echo "FAILED, $part: $*" >&2; exit 1; }

docker network create "$name" >/dev/null
docker run -d --name "$name" --network "$name" -e ROOT_ACCESS_KEY=test -e ROOT_SECRET_KEY=testtest \
	versity/versitygw:v1.12.0 posix /tmp >/dev/null

variables=(-e PLAKAR_PASSPHRASE="a passphrase of this test" -e TARTAN_ARCHIVE_WAIT=0)
for place in STORE TARTAN WARPGATE NOTES; do
	variables+=(-e "${place}_ENDPOINT=http://$name:7070" -e "${place}_REGION=us-east-1" -e "${place}_BUCKET=${place,,}"
		-e "${place}_ACCESS_KEY=test" -e "${place}_SECRET_KEY=testtest")
done
# As in the cluster: no rights, nothing writable but the work volume, which is new each time.
in_image() { docker run --rm -i --network "$name" --read-only --cap-drop ALL --tmpfs /work:exec,mode=1777 "${variables[@]}" "$@"; }
backups() { in_image "$image" "$@" 2>"$dir/log"; }
must() { backups "$@" || { cat "$dir/log" >&2; fail "$*"; }; }
must_fail() {
	local says="$1"
	shift
	! backups "$@" >/dev/null || fail "$* should have failed"
	grep -qF -- "$says" "$dir/log" || { cat "$dir/log" >&2; fail "$* failed for another reason"; }
}
bucket() { docker exec -i "$name" sh -c "cd /tmp && $1"; }
no_note() { ! bucket "test -e notes/$1" || fail "there is a note for $1"; }
has_note() { [[ "$(bucket "cat notes/$1")" =~ ^[0-9]{10}$ ]] || fail "no note for $1"; }

# What the engines do on the hour. Again before each backup, in case an hour begins during the test.
archives() {
	local engine
	for engine in 0 1 2; do
		bucket "mkdir -p tartan/engine-disks/tartan-engine-$engine"
		tar -C "$(dirname "$0")" -c backups.sh | bucket "cat > tartan/engine-disks/tartan-engine-$engine/$(date -u +%H).tar"
	done
}

step "a store and what the services keep"
until bucket "mkdir -p store tartan/engine-disks tartan/git/packs tartan/move warpgate notes" 2>/dev/null; do sleep 0.2; done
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
bucket 'cp "tartan/git/packs/pack 1.pack" /tmp/kept; for i in 1 2 3; do echo changed > "tartan/git/packs/pack $i.pack"; done; rm notes/proof/tartan'
must_fail "differs" prove tartan
no_note proof/tartan

step "an old archive doesn't count"
archives
bucket "rm notes/backup/tartan; touch -d '2020-01-01 00:00' tartan/engine-disks/tartan-engine-1/*.tar"
must_fail "from this hour" tartan
no_note backup/tartan

step "the alarm"
alarm() { in_image -v "$(cd "$(dirname "$0")" && pwd)/check-notes.sh:/check-notes.sh:ro" --entrypoint bash "$image" /check-notes.sh tartan >"$dir/log" 2>&1; }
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
chmod 755 "$dir"
echo fine >"$broken/fine"
echo secret >"$broken/unreadable"
chmod 000 "$broken/unreadable"
before="$(must plakar ls | wc -l)"
! in_image -v "$broken:/broken:ro" --entrypoint bash "$image" -c '
	source <(sed "/^case /,\$d" /usr/local/bin/backups)
	snapshot broken run /broken' >"$dir/out" 2>&1 || fail "it passed"
grep -q '1 errors in' "$dir/out" || { cat "$dir/out" >&2; fail "it failed for another reason"; }
[[ "$(must plakar ls | wc -l)" == "$before" ]] || fail "the partial backup is still there"

step "Warpgate's database, from Litestream's copy"
in_image --entrypoint bash "$image" -c '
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
variables+=(-e PLAKAR_PASSPHRASE=wrong)
must_fail "failed to unlock" plakar ls
variables+=(-e PLAKAR_PASSPHRASE="a passphrase of this test")

step "damage to the newest backup is noticed"
bucket 'rm notes/proof/warpgate; find store/packfiles -type f | sort > /tmp/before'
must warpgate
packs="$(bucket 'find store/packfiles -type f | sort | comm -13 /tmp/before -')"
[[ -n "$packs" ]] || fail "it wrote nothing"
# One of them may hold only an index that no restore reads, and then the proof rightly passes.
noticed=0
for pack in $packs; do
	bucket "cp $pack /tmp/kept && head -c \$(stat -c %s $pack) /dev/urandom > $pack"
	if ! backups prove warpgate; then
		grep -qE 'is damaged|can be read' "$dir/log" || { cat "$dir/log" >&2; fail "it failed for another reason"; }
		noticed=$((noticed + 1))
	fi
	bucket "cat /tmp/kept > $pack"
done
((noticed > 1)) || fail "only $noticed noticed"
bucket 'rm -f notes/proof/warpgate; for f in $(find store/packfiles -type f); do echo damaged > $f; done'
must_fail "can be read" prove warpgate
no_note proof/warpgate

fi

echo "$part: all passed"
