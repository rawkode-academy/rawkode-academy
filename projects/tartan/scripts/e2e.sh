#!/usr/bin/env bash
# Runs every test, the end-to-end ones against a local Rivet engine and real CUE registries.
# Everything is built with the `dev-identity` feature, so identity runs against tartan-devnet
# on localhost and nothing reaches the public network.
#
#   scripts/e2e.sh [part...]
#
# With no part it runs checks, tests and suites in order. CI can run them separately.
#
#   checks   the documentation site, formatting and lints (with and without dev-identity) and
#            the extensions' own checks and tests
#   tests    the workspace's tests, built with dev-identity
#   suites   the suites that need the extension packages, the module registries, walgit and
#            RustFS (each run with --include-ignored)
#
# The Tartan PR check runs `routes`, a subset of tests and suites that covers the repository
# image and project endpoints. It builds only Issues and Kanban and needs no Git server.
#
# `routes` and `suites` publish modules to a local CNCF distribution registry and sync them
# into the test forge. REGISTRY_BIN and CUE_BIN default to registry and cue on PATH.
# Both need the wasm32-unknown-unknown target. Only `suites` needs WALGIT_BIN and
# rustfs, rclone, git and nix on PATH. Building the
# extensions needs jq and wasm-tools (or WASM_TOOLS).
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
parts=("$@")
[[ ${#parts[@]} -gt 0 ]] || parts=(checks tests suites)
for part in "${parts[@]}"; do
	case "$part" in
		checks | tests | routes | suites) ;;
		*) echo "unknown part: $part (expected checks, tests, routes or suites)" >&2; exit 2 ;;
	esac
done
runs() { [[ " ${parts[*]} " == *" $1 "* ]]; }

cd "$root"
features=(--features tartan/dev-identity,tt/dev-identity)

if runs checks; then
	# The documentation site builds and its pages lint clean.
	[[ -d docs/node_modules ]] || npm --prefix docs ci --silent
	npm --prefix docs run --silent build >/dev/null
	npm --prefix docs run --silent lint:docs

	# The identity switches compile only with `dev-identity` (design D12); the release build must
	# stay clean without them too.
	cargo fmt --check
	cargo clippy --all-targets -- -D warnings
	cargo clippy --all-targets "${features[@]}" -- -D warnings

	# The SDK and all first-party extensions, including the fixture.
	"$root/scripts/check-extensions.sh"

	# The admin token is gone: nothing outside the change's own design history mentions it.
	if git grep -n dev-admin-token -- ':!openspec/' ':!scripts/e2e.sh' ':!env.cue'; then
		echo "dev-admin-token is still referenced" >&2
		exit 1
	fi
fi

runs tests || runs routes || runs suites || exit 0

RIVET_ENGINE_BINARY_PATH="$("$root/scripts/rivet-engine.sh")"
export RIVET_ENGINE_BINARY_PATH
if runs tests || runs suites; then
	# Only the full runs drive the CLI.
	cargo build --quiet -p tt --features dev-identity
	TT_BIN="${CARGO_TARGET_DIR:-$root/target}/debug/tt"
	export TT_BIN
fi

if runs tests; then
	cargo test "${features[@]}"
elif runs routes; then
	cargo test --locked --workspace "${features[@]}" --test images
fi

runs routes || runs suites || exit 0

REGISTRY_BIN="${REGISTRY_BIN:-registry}"
CUE_BIN="${CUE_BIN:-cue}"
export CUE_BIN
tools=("$REGISTRY_BIN" "$CUE_BIN" jq)
if runs suites; then
	: "${WALGIT_BIN:?set WALGIT_BIN to a walgit binary for the git tests}"
	tools+=(rustfs rclone git nix)
fi
for tool in "${tools[@]}"; do
	command -v "$tool" >/dev/null || { echo "$tool is not on PATH" >&2; exit 1; }
done

# The registries: a fresh source registry, and the address the forge under test serves its own
# registry on. The CUE evaluator in each test process reads CUE_REGISTRY when it starts, so the
# forge's address is fixed here, before the tests run.
work="$(mktemp -d)"
pids=()
cleanup() {
	kill "${pids[@]}" 2>/dev/null || true
	wait "${pids[@]}" 2>/dev/null || true
	# CUE extracts modules into its cache read only.
	chmod -R u+w "$work"
	rm -rf "$work"
}
trap cleanup EXIT

port_in_use() { (exec 3<>"/dev/tcp/127.0.0.1/$1") 2>/dev/null; }
free_port() {
	local port
	for _ in $(seq 100); do
		port=$((20000 + RANDOM % 40000))
		port_in_use "$port" || { echo "$port"; return; }
	done
	echo "no free port" >&2
	return 1
}

source_port="$(free_port)"
cat >"$work/registry.yml" <<YAML
version: 0.1
log:
  level: warn
storage:
  filesystem:
    rootdirectory: $work/registry
http:
  addr: 127.0.0.1:$source_port
YAML
"$REGISTRY_BIN" serve "$work/registry.yml" >"$work/registry.log" 2>&1 &
pids+=($!)
for _ in $(seq 50); do port_in_use "$source_port" && break; sleep 0.2; done
port_in_use "$source_port" || { cat "$work/registry.log" >&2; exit 1; }
export TARTAN_MODULE_SOURCE="127.0.0.1:$source_port"
export CUE_REGISTRY="127.0.0.1:$(free_port)+insecure"
export CUE_CACHE_DIR="$work/cue-cache"

# The extensions' module directories, for the host's tests.
TARTAN_ISSUES_PACKAGE="$("$root/scripts/build-extension.sh" "$root/extensions/issues" "$root/.dev/packages/issues")"
export TARTAN_ISSUES_PACKAGE
TARTAN_KANBAN_PACKAGE="$("$root/scripts/build-extension.sh" "$root/extensions/kanban" "$root/.dev/packages/kanban")"
export TARTAN_KANBAN_PACKAGE

# The first-party modules, published to the source registry as a deployment's would be:
# tartan.rawkode.academy/types, then Issues and Kanban with their packages inside. Tests that configure
# repositories with them list them in their forge's deployment (TARTAN_EXTENSION_MODULES).
publish_module() {
	local dir="$1" version="$2" path
	path="$(sed -n 's/^module: *"\([^"@]*\).*/\1/p' "$dir/cue.mod/module.cue")"
	(cd "$dir" && CUE_REGISTRY="$TARTAN_MODULE_SOURCE+insecure" "$CUE_BIN" mod publish "$version" >/dev/null) || return 1
	echo "$path@$version"
}
extension_modules=("$(publish_module "$root/cue/types" v0.2.1)")
for dir in "$TARTAN_ISSUES_PACKAGE" "$TARTAN_KANBAN_PACKAGE"; do
	extension_modules+=("$(publish_module "$dir" "v$(jq -r .version "$dir/tartan.json")")")
done
export TARTAN_EXTENSION_MODULES="${extension_modules[*]}"

# Projects normally runs in the full suites below. A focused check still needs the real
# modules and must opt into the ignored test, otherwise cargo reports success for zero tests.
if ! runs suites; then
	cargo test --locked --workspace "${features[@]}" --test projects -- --include-ignored
	exit 0
fi

TARTAN_OPENSPEC_PACKAGE="$("$root/scripts/build-extension.sh" "$root/extensions/openspec" "$root/.dev/packages/openspec")"
export TARTAN_OPENSPEC_PACKAGE
TARTAN_ADR_PACKAGE="$("$root/scripts/build-extension.sh" "$root/extensions/adr" "$root/.dev/packages/adr")"
export TARTAN_ADR_PACKAGE
TARTAN_REVIEWS_PACKAGE="$("$root/scripts/build-extension.sh" "$root/extensions/reviews" "$root/.dev/packages/reviews")"
export TARTAN_REVIEWS_PACKAGE
TARTAN_DELIVERY_PACKAGE="$("$root/scripts/build-extension.sh" "$root/extensions/delivery" "$root/.dev/packages/delivery")"
export TARTAN_DELIVERY_PACKAGE
TARTAN_PULLS_PACKAGE="$("$root/scripts/build-extension.sh" "$root/extensions/pulls" "$root/.dev/packages/pulls")"
export TARTAN_PULLS_PACKAGE
TARTAN_RELEASES_PACKAGE="$("$root/scripts/build-extension.sh" "$root/extensions/releases" "$root/.dev/packages/releases")"
export TARTAN_RELEASES_PACKAGE
TARTAN_MIRRORS_PACKAGE="$("$root/scripts/build-extension.sh" "$root/extensions/mirrors" "$root/.dev/packages/mirrors")"
export TARTAN_MIRRORS_PACKAGE
TARTAN_NIX_CACHE_PACKAGE="$("$root/scripts/build-extension.sh" "$root/extensions/nix-cache" "$root/.dev/packages/nix-cache")"
export TARTAN_NIX_CACHE_PACKAGE
TARTAN_TASK_CACHE_PACKAGE="$("$root/scripts/build-extension.sh" "$root/extensions/task-cache" "$root/.dev/packages/task-cache")"
export TARTAN_TASK_CACHE_PACKAGE
TARTAN_ENVIRONMENTS_PACKAGE="$("$root/scripts/build-extension.sh" "$root/extensions/environments" "$root/.dev/packages/environments")"
export TARTAN_ENVIRONMENTS_PACKAGE
TARTAN_CUENV_BUILD_PACKAGE="$("$root/scripts/build-extension.sh" "$root/extensions/cuenv-build" "$root/.dev/packages/cuenv-build")"
export TARTAN_CUENV_BUILD_PACKAGE
TARTAN_FIXTURE_PACKAGE="$("$root/scripts/build-extension.sh" "$root/extensions/fixture" "$root/.dev/packages/fixture")"
export TARTAN_FIXTURE_PACKAGE

# The last v0.1.0 of the types module, kept as a fixture beside v0.2.1 so configurations written
# for it stay testable; it is not in TARTAN_EXTENSION_MODULES, whose modules a test repository
# depends on all at once.
TARTAN_TYPES_V0_1_MODULE="$(publish_module "$root/cue/types/testdata/v0.1.0" v0.1.0)"
export TARTAN_TYPES_V0_1_MODULE

# The modules' own CUE checks: the property types, and Kanban's boards against Issues'
# properties, evaluated natively from the source registry.
"$root/cue/types/test.sh"
"$root/extensions/kanban/cue/test.sh" "$TARTAN_MODULE_SOURCE"

cargo test -p tartan-extensions -- --include-ignored
# Alongside the regular webhook lifecycle, exercise Pull requests and Cuenv Build with the
# packages and source registry set up above.
cargo test -p tartan --features dev-identity --lib authenticated_webhooks_over_durable_feeds
cargo test -p tartan --features dev-identity --test extensions -- --include-ignored
cargo test -p tartan --features dev-identity --test subscriptions -- --include-ignored
cargo test -p tartan --features dev-identity --test kanban -- --include-ignored
cargo test -p tartan --features dev-identity --test moves_issues -- --include-ignored
cargo test -p tartan --features dev-identity --test projects -- --include-ignored
cargo test -p tartan --features dev-identity --test environments -- --include-ignored
cargo test -p tartan --features dev-identity --test release_tags -- --include-ignored
cargo test -p tartan --features dev-identity --test schedules -- --include-ignored
cargo test -p tartan --features dev-identity --test run_selection -- --include-ignored
cargo test -p tartan --features dev-identity --test delivery -- --include-ignored
cargo test -p tartan --features dev-identity --test many_projects -- --include-ignored
cargo test -p tartan --features dev-identity --test nix_cache -- --include-ignored
cargo test -p tartan --features dev-identity --test task_cache -- --include-ignored

# The full stack: RustFS, walgit, the git CLI and, for signing, `tt` against tartan-devnet.
cargo test -p tartan --features dev-identity --test git -- --include-ignored
cargo test -p tartan --features dev-identity --test e2e -- --include-ignored
echo "e2e: every check and suite passed"
