#!/usr/bin/env bash
# One part of Tartan's release, built on Tartan CI: see README.md. A rehearsal, so nothing goes to
# a name that anybody uses.
#
#   release.sh modules|image|tt|gitops
set -euo pipefail

part="${1:?usage: release.sh modules|image|tt|gitops}"
here="$(cd "$(dirname "$0")" && pwd)"
root="$(git -C "$here" rev-parse --show-toplevel)"
tartan="$root/projects/tartan"
# On the machine's disk: /tmp is small and in memory there.
work="$here/.work"
mkdir -p "$work"

live=ghcr.io/rawkode-academy/tartan
monorepo=https://code.rawkode.dev/rawkode-academy/monorepo

fail() { echo "FAILED: $*" >&2; exit 1; }
in_shell() { nix develop "path:$tartan" --command "$@"; }
# A tool from the packages that Tartan's flake.lock pins.
tool() { local name="$1"; shift; nix shell --inputs-from "path:$tartan" "nixpkgs#$name" --command "$@"; }

on_tartan() {
	: "${TARTAN_CI_IMAGE_PREFIX:?runs only on Tartan CI}" "${TARTAN_CI_REVISION:?runs only on Tartan CI}"
	names="$TARTAN_CI_IMAGE_PREFIX/tartan-release"
	revision="$TARTAN_CI_REVISION"
}

build() {
	# What BuildKit needs to run without root (projects/tartan/env.cue).
	export XDG_RUNTIME_DIR="$HOME/.run" BUILDKITD_FLAGS="--oci-worker-no-process-sandbox"
	mkdir -p "$XDG_RUNTIME_DIR"
	USER="$(id -un)"
	export USER
	buildctl-daemonless.sh build --progress plain --frontend dockerfile.v0 --opt platform=linux/amd64 "$@"
}

# Builds and pushes $1, and leaves its digest in $work/$1.digest.
build_and_push() {
	local name="$1"
	shift
	build "$@" --metadata-file "$work/$name.json" \
		--output "type=image,name=$names/$name:$revision,push=true,annotation-manifest.org.opencontainers.image.revision=$revision"
	grep -oE '"containerimage.digest": *"sha256:[0-9a-f]{64}"' "$work/$name.json" | grep -oE 'sha256:[0-9a-f]{64}' >"$work/$name.digest"
	echo "$name $(<"$work/$name.digest")"
}

# A registry on this machine, for as long as this script runs, at $local_registry.
start_registry() {
	local_registry=127.0.0.1:5077
	mkdir -p "$work/registry"
	cat >"$work/registry.yml" <<-YAML
		version: 0.1
		storage: {filesystem: {rootdirectory: $work/registry}}
		http: {addr: "$local_registry"}
	YAML
	in_shell bash -c 'exec "$REGISTRY_BIN" serve "$1"' - "$work/registry.yml" >"$work/registry.log" 2>&1 &
	registry=$!
	trap 'kill "$registry" 2>/dev/null || true' EXIT
	for _ in {1..120}; do
		! curl -fs "http://$local_registry/v2/" >/dev/null || return 0
		kill -0 "$registry" 2>/dev/null || break
		sleep 0.5
	done
	cat "$work/registry.log" >&2
	fail "the registry on this machine doesn't start"
}

# A token to read one of the public packages at ghcr.io.
ghcr_token() { curl -fsS --retry 3 "https://ghcr.io/token?scope=repository:$1:pull" | jq -r .token; }

# The digests of a module's files at a registry: nothing if it doesn't have that version.
module_files() {
	local url="$1" module="$2" version="$3" auth=()
	if [[ "$url" == https://ghcr.io/* ]]; then
		auth=(-H "authorization: Bearer $(ghcr_token "${url#https://ghcr.io/v2/}/$module")")
	fi
	local status
	status="$(curl -sS --retry 3 -o "$work/manifest" -w '%{http_code}' "${auth[@]}" \
		-H 'accept: application/vnd.oci.image.manifest.v1+json' "$url/$module/manifests/$version")"
	case "$status" in
	200) jq -r '.layers[].digest' "$work/manifest" ;;
	404) ;;
	*) fail "$url/$module@$version answers $status" ;;
	esac
}

modules() {
	start_registry
	: >"$work/new-modules"
	# rustup reads the version from Tartan's rust-toolchain.toml, and the machine has no default.
	in_shell bash -euo pipefail -c 'cd "$1"; rustup target add wasm32-unknown-unknown; "$2" "$3"' - "$tartan" \
		"$tartan/scripts/publish-modules.sh" "$local_registry/modules"

	# Each version is published once, so the live registry keeps what it has. This says whether a
	# build here gives the same files.
	local module version here_files live_files new=0 same=0 different=0
	while read -r module; do
		version="$(curl -fsS "http://$local_registry/v2/modules/$module/tags/list" | jq -r '.tags[0]')"
		here_files="$(module_files "http://$local_registry/v2/modules" "$module" "$version")"
		[[ -n "$here_files" ]] || fail "$module@$version can't be read back"
		live_files="$(module_files "https://ghcr.io/v2/${live#ghcr.io/}/modules" "$module" "$version")"
		if [[ -z "$live_files" ]]; then
			new=$((new + 1)) && echo "$module@$version: not published yet"
			echo "$module@$version" >>"$work/new-modules"
		elif [[ "$here_files" == "$live_files" ]]; then
			same=$((same + 1)) && echo "$module@$version: the same as the published one"
		else
			different=$((different + 1)) && echo "$module@$version: differs from the published one"
		fi
	done < <(curl -fsS "http://$local_registry/v2/_catalog?n=1000" | jq -r '.repositories[] | ltrimstr("modules/")')
	((new + same + different > 1)) || fail "no extension was built"
	echo "Modules: $same the same, $different different, $new new"
}

# The types of the infrastructure providers in the Academy monorepo's cuenv.lock, which the forge
# reads that repository's projects with. The lock comes from the commit in TARTAN_MONOREPO_COMMIT, so
# this also works from a repository of Tartan's own. The machine brings the types, so this needs no
# other host, but its image can be older than the lock.
provider_types() {
	local out="$1" types=/opt/tartan-cache/cue-gen source digest count=0
	[[ -d "$types" ]] || types="$root/cue.mod/gen"
	[[ "${TARTAN_MONOREPO_COMMIT:?}" =~ ^[0-9a-f]{40}$ ]] || fail "TARTAN_MONOREPO_COMMIT isn't a full commit"
	rm -rf "$work/monorepo"
	git init -q "$work/monorepo"
	git -C "$work/monorepo" fetch -q --depth 1 --filter=blob:none "$monorepo.git" "$TARTAN_MONOREPO_COMMIT"
	mkdir -p "$out/cue.mod"
	git -C "$work/monorepo" remote add origin "$monorepo.git"
	git -C "$work/monorepo" show "$TARTAN_MONOREPO_COMMIT:cuenv.lock" >"$out/cuenv.lock"
	git -C "$work/monorepo" show "$TARTAN_MONOREPO_COMMIT:cue.mod/module.cue" >"$out/cue.mod/module.cue"
	while IFS=$'\t' read -r source digest; do
		grep -rqF "$digest" "$types/$source" 2>/dev/null ||
			fail "this machine's types of $source aren't the ones in cuenv.lock: build the runner image first"
		mkdir -p "$out/cue.mod/gen/$source"
		cp -R "$types/$source/." "$out/cue.mod/gen/$source/"
		count=$((count + 1))
	done < <(awk -F'"' '
		/^\[/ { source = "" }
		/^\[infrastructure_providers\."[^"]*"\]$/ { source = $2 }
		source != "" && /^schema_digest = / { print source "\t" $2 }' "$out/cuenv.lock")
	((count > 0)) || fail "cuenv.lock names no provider"
	chmod -R u+w "$out"
	echo "Types of $count providers"
}

image() {
	on_tartan
	rm -rf "$work/source"
	mkdir -p "$work/source"
	git -C "$root" archive "HEAD:projects/tartan" | tar -x -C "$work/source"
	provider_types "$work/source/container/provider-types"
	build_and_push forge --local "context=$work/source" --local "dockerfile=$work/source" \
		--opt "build-arg:SOURCE_URL=$monorepo/-/tree/main/projects/tartan"
	# From the registry again, by its digest.
	build --local "context=$work/source/container/provider-types" --local "dockerfile=$here" --opt filename=look.Dockerfile --no-cache \
		--opt "build-arg:IMAGE=$names/forge@$(<"$work/forge.digest")"
}

tt() {
	on_tartan
	[[ -d "$work/source" ]] || fail "the image comes first"
	build_and_push tt --local "context=$work/source" --local "dockerfile=$here" --opt filename=tt.Dockerfile
}

gitops() {
	on_tartan
	local digest settings="$work/gitops" pulled="$work/pulled" image
	digest="$(<"$work/forge.digest")"
	image="$names/forge:$revision@$digest"
	rm -rf "$settings" "$pulled"
	mkdir -p "$pulled"
	cp -R "$tartan/gitops" "$settings"
	sed -i "s|image: $live:latest\$|image: $image|; s|value: latest\$|value: $revision|" "$settings/deployment.yaml"
	! grep -n 'latest$' "$settings/deployment.yaml" || fail "something in deployment.yaml still follows latest"

	# Builds get exactly one runner image, whatever is published later. Tartan doesn't build it yet.
	local runner="${live#ghcr.io/}/ci-pilot" runner_digest
	runner_digest="$(curl -fsSI --retry 3 -H "authorization: Bearer $(ghcr_token "$runner")" \
		-H 'accept: application/vnd.oci.image.index.v1+json, application/vnd.oci.image.manifest.v1+json' \
		"https://ghcr.io/v2/$runner/manifests/latest" | tr -d '\r' | awk 'tolower($1) == "docker-content-digest:" { print $2 }')"
	[[ "$runner_digest" =~ ^sha256:[0-9a-f]{64}$ ]] || fail "the runner image has no digest"
	sed -i "s|$live/ci-pilot:latest|$live/ci-pilot@$runner_digest|" "$settings/forge.cue"
	grep -E 'runner_image: "[^"]+@sha256:[0-9a-f]{64}"' "$settings/forge.cue" || fail "forge.cue doesn't name the runner image's digest"

	# Every version that the forge lists has to be readable. Only what this run built may be new.
	if ! in_shell "$tartan/scripts/check-module-pins.sh" "$settings/forge.cue" 2>"$work/pins.log"; then
		cat "$work/pins.log" >&2
		! grep '^Unreadable module' "$work/pins.log" || fail "the registry gives no clear answer"
		local absent
		absent="$(sed -n 's/^Missing module \([^ ]*\) on .*/\1/p' "$work/pins.log")"
		[[ -n "$absent" ]] || fail "the check of the listed modules didn't run"
		! grep -vxFf "$work/new-modules" <<<"$absent" || fail "forge.cue lists modules that exist nowhere"
	fi

	tool kustomize kustomize build "$settings" >"$work/rendered.yaml"
	[[ "$(grep -cF "image: $image" "$work/rendered.yaml")" == "$(grep -cF "image: $live:latest" "$tartan/gitops/deployment.yaml")" ]] ||
		fail "the rendered settings don't name the new image everywhere"

	# Its revision is Flux's (branch@sha1:commit), not the plain commit that Tartan looks for, so a
	# passing run doesn't publish it.
	local artifact="oci://$names/gitops:$revision"
	tool fluxcd flux push artifact "$artifact" --path="$settings" \
		--source="$monorepo" --revision="main@sha1:$revision"
	tool fluxcd flux pull artifact "$artifact" --output "$pulled"
	diff -r "$settings" "$pulled" || fail "the settings came back changed"
	echo "gitops: ${image#"$TARTAN_CI_IMAGE_PREFIX/"}"
}

case "$part" in
modules | image | tt | gitops) "$part" ;;
*) fail "no such part: $part" ;;
esac
