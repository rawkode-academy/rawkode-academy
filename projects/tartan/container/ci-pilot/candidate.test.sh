#!/usr/bin/env bash
# Exercise the real archive and arguments without registry or BuildKit access.
set -euo pipefail
umask 077
cd "$(git rev-parse --show-toplevel)"
candidate=projects/tartan/container/ci-pilot/candidate.sh
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
export TMPDIR="$tmp" DOCKER_CONFIG="$tmp/login" RECORD="$tmp/record"
mkdir "$DOCKER_CONFIG" "$tmp/bin"
printf '{}\n' >"$DOCKER_CONFIG/config.json"
export PATH="$tmp/bin:$PATH"
export TARTAN_CI_IMAGE_PREFIX=code.rawkode.dev/rawkode-academy/monorepo/ci/att_fixture
TARTAN_CI_REVISION=$(git rev-parse HEAD)
export TARTAN_CI_REVISION
# This checkout stands in for the Academy monorepo.
TARTAN_MONOREPO_URL="file://$(git rev-parse --absolute-git-dir)"
export TARTAN_MONOREPO_URL TARTAN_MONOREPO_COMMIT="$TARTAN_CI_REVISION"

cat >"$tmp/bin/buildctl-daemonless.sh" <<'MOCK'
#!/usr/bin/env bash
set -euo pipefail
printf '%s\n' "$@" >"$RECORD"
root=$(sed -n 's/^context=//p' "$RECORD")
dockerfile=$(sed -n 's/^dockerfile=//p' "$RECORD")
test "$dockerfile" = "$root/projects/tartan/container/ci-pilot"
test -f "$dockerfile/Dockerfile"
test -d "$XDG_RUNTIME_DIR"
test -f "$root/projects/tartan/crates/tartan-attempt-bootstrap/Cargo.toml"
test -f "$root/projects/tartan/docs/package-lock.json"
monorepo=$(sed -n 's/^monorepo=//p' "$RECORD")
for file in cue.mod/module.cue cuenv.lock env.cue; do
  test ! -e "$root/$file"
  git show "$TARTAN_MONOREPO_COMMIT:$file" | cmp - "$monorepo/$file"
done
test "$(find "$monorepo" -type f | wc -l)" = 3
test ! -e "$root/.git"
test ! -e "$root/projects/tartan/gitops"
test ! -e "$root/.github"
test -z "$(find "$root" -name config.json -print -quit)"
test ! -e "$dockerfile/candidate.sh"
# Independently check all COPY sources from the committed Dockerfile. The
# stage `monorepo` gives way to the context of that name.
while read -r line; do
  read -ra paths <<<"$line"
  for ((i=1; i<${#paths[@]}-1; i++)); do
    test -e "$root/${paths[i]}" || test -e "$monorepo/${paths[i]}"
  done
done < <(grep '^COPY ' "$dockerfile/Dockerfile" | grep -v '^COPY --from=')
exit "${BUILD_STATUS:-0}"
MOCK
chmod +x "$tmp/bin/buildctl-daemonless.sh"

reject() {
  if env "$@" bash "$candidate" >"$tmp/output" 2>&1; then
    echo "Invalid request unexpectedly succeeded" >&2
    exit 1
  fi
  test ! -e "$RECORD"
}
reject -u TARTAN_CI_REVISION
reject TARTAN_CI_REVISION=0000000000000000000000000000000000000000
reject -u DOCKER_CONFIG
reject DOCKER_CONFIG="$tmp/missing"
reject -u TARTAN_CI_IMAGE_PREFIX
reject TARTAN_CI_IMAGE_PREFIX=code.rawkode.dev/rawkode-academy/monorepo
reject TARTAN_CI_IMAGE_PREFIX=code.rawkode.dev/other/repo/ci/att_fixture
reject TARTAN_CI_IMAGE_PREFIX="$TARTAN_CI_IMAGE_PREFIX,push=false"
reject -u TARTAN_MONOREPO_COMMIT
reject TARTAN_MONOREPO_COMMIT=main
reject TARTAN_MONOREPO_COMMIT=0000000000000000000000000000000000000000
reject TARTAN_CI_IMAGE_PREFIX="evil.example/rawkode-academy/monorepo/ci/att_fixture"

bash "$candidate"
grep -Fxq 'platform=linux/amd64' "$RECORD"
grep -Fxq 'context:monorepo=local:monorepo' "$RECORD"
grep -Fxq "type=image,name=$TARTAN_CI_IMAGE_PREFIX/tartan/ci-pilot:$TARTAN_CI_REVISION,push=true,annotation-manifest.org.opencontainers.image.revision=$TARTAN_CI_REVISION" "$RECORD"
if grep -Eq 'latest|ghcr.io|config.json|password|Bearer|--secret|--allow|--ssh' "$RECORD"; then
  echo 'Unexpected privilege, credential or mutable tag in BuildKit request' >&2
  exit 1
fi
test ! -e "$(sed -n 's/^context=//p' "$RECORD")"
result=0
BUILD_STATUS=17 bash "$candidate" || result=$?
test "$result" -eq 17
test ! -e "$(sed -n 's/^context=//p' "$RECORD")"
printf 'Pilot input, revision, quarantine, failure and cleanup checks passed\n'
