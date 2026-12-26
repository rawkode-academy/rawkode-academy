package cuenv

import (
	"list"

	"github.com/cuenv/cuenv/schema"
)

schema.#Project

// Tartan: a Git forge configured as code, extended with WebAssembly. Tasks run
// in this directory's flake.nix dev shell (rustup, node, cue, wasm-tools,
// protoc, rustfs, rclone and the CNCF registry).
name:        "tartan"
displayName: "Tartan"
group:       "Applications"

let _t = tasks

// The published container image and module publishing stay in
// .github/workflows/tartan-container.yml, which builds each architecture on a
// native runner, and that is the image Tartan runs. The `image` pipeline is
// Tartan CI's own build of the same Dockerfile, started by hand: nothing
// deploys its image, and it held a build slot for 14 minutes at every landing.

// The forge's tests start actors on a local Rivet engine (scripts/rivet-engine.sh).
let _engine = "RIVET_ENGINE_BINARY_PATH=\"$(scripts/rivet-engine.sh)\" "

// On a failed run, the engine's warnings and the runner's disk, which the test output lacks.
let _engineLogs = "df -h . \"${RIVETKIT_STORAGE_PATH:-$HOME}\"; grep -hE 'level=(warn|error)' \"${RIVETKIT_STORAGE_PATH:-$HOME}\"/.rivetkit/var/logs/rivet-engine/*-stdout.log | grep -v 'Envoy connection closed' | cut -c1-400 | tail -n 200"

// Debug info fills the runner's disk across the workspace, the extensions and walgit.
let _env = {
	CARGO_TERM_COLOR:         "always"
	CARGO_PROFILE_DEV_DEBUG:  "0"
	CARGO_PROFILE_TEST_DEBUG: "0"
}

// The dev shell, the toolchain and its formatting.
let _shell = ["flake.nix", "flake.lock", "rust-toolchain.toml", "rustfmt.toml"]

// The inputs of a task are everything it reads. Tartan compares a push with them to see whether the
// task has anything to do, so a file that is missing here can break a task unnoticed.
let _rust = list.Concat([_shell, ["Cargo.toml", "Cargo.lock", "crates/**", "lexicons/**", "cue/**", "scripts/**", "sdk/tartan-ui.schema.json", "wit/**", "extensions/*/tartan.json"]])

// Pull request jobs run code anyone with write access can change, so they get a read-only
// token.
let _readOnly = {
	provider: github: permissions: {
		contents: "read"
		packages: "none"
		actions:  "none"
		issues:   "none"
	}
}

let _onPullRequestAndMain = {
	when: {
		pullRequest:   true
		branch:        ["main"]
		defaultBranch: true
		manual:        true
	}
}

// The checks are quick; the workspace's tests and the end-to-end suites take the longest, so
// each gets a job (workflow) of its own and the three run side by side.
ci: pipelines: {
	integration: _readOnly & _onPullRequestAndMain & {
		tasks: [_t.integration]
	}
	e2e: _readOnly & _onPullRequestAndMain & {
		tasks: [_t.e2e]
	}
	// Run by Tartan CI on Namespace, not GitHub: the attempt pushes the image to its registry
	// quarantine and the forge promotes it when the attempt passes (docs "Images from CI").
	image: {
		providers: ["tartan"]
		when: manual: true
		tasks: [_t.image]
	}
	// The quick checks, on Tartan CI. Main requires them (`checks` in the repository's
	// tartan.cue).
	test: {
		providers: ["tartan"]
		tasks:     [_t.rust, _t.extensions, _t.web, _t.docs]
	}
}

tasks: [string]: hermetic: false

tasks: {
	// Run unit tests with the release feature set. Two HTTP suites also exercise the
	// dev-identity gateway before landing. The full integration and e2e jobs stay separate.
	rust: schema.#Task & {
		description: "Formatting, lints, unit tests and repository and project HTTP checks"
		env:         _env
		command:     "bash"
		args: ["-euo", "pipefail", "-c", """
			cargo fmt --check
			node --test scripts/module-registry.test.mjs
			cargo clippy --all-targets --locked -- -D warnings
			cargo clippy --all-targets --locked --features tartan/dev-identity,tt/dev-identity -- -D warnings
			if git grep -n dev-admin-token -- crates lexicons cue scripts ':!scripts/e2e.sh'; then
			  echo "dev-admin-token is still referenced" >&2
			  exit 1
			fi
			\(_engine)cargo test --locked --lib --bins || { \(_engineLogs); exit 1; }
			rustup target add wasm32-unknown-unknown
			scripts/e2e.sh routes || { \(_engineLogs); exit 1; }
			"""]
		inputs: list.Concat([_rust, ["extensions/issues/**", "extensions/kanban/**", "sdk/**", "wit/**"]])
	}

	extensions: schema.#Task & {
		description: "Formatting, lints and tests for the Rust extension SDK and first-party guests"
		env:         _env
		command:     "bash"
		args:        ["scripts/check-extensions.sh"]
		inputs: list.Concat([_shell, ["extensions/**", "sdk/**", "wit/**", "scripts/check-extensions.sh"]])
	}

	web: schema.#Task & {
		description: "The design system, web interface, browser flows and sandbox extensions built from source"
		env:         _env
		command:     "bash"
		args: ["-euo", "pipefail", "-c", """
			rustup target add wasm32-unknown-unknown
			cd design-system
			npm ci --no-audit --no-fund
			npm run check
			npm test -- --maxWorkers=2
			npm run build
			if command -v chromium >/dev/null; then
			  export TARTAN_CHROMIUM="$(command -v chromium)"
			fi
			npm run test:browser -- --workers=2
			cd ../web
			npm ci --no-audit --no-fund
			scripts/sandbox-extensions.sh
			npm run check
			npm test -- --maxWorkers=2
			npm run build
			cd ../design-system
			npm run test:web -- --workers=2
			"""]
		// Its tests read every specification in `openspec`.
		inputs: list.Concat([_shell, ["design-system/**", "web/**", "extensions/**", "sdk/**", "wit/**", "scripts/**", "openspec/**"]])
	}

	image: schema.#Task & {
		description: "The forge's container image, pushed to the CI attempt's registry quarantine (Tartan CI only)"
		// The runner hands the registry login to cuenv in its environment. cuenv clears a
		// task's environment, so each variable is passed through by name. A pushed image is
		// not a cacheable result.
		hermetic: false
		env: {
			DOCKER_CONFIG: cuenvPassthrough:          true
			TARTAN_CI_IMAGE_PREFIX: cuenvPassthrough: true
			TARTAN_CI_REVISION: cuenvPassthrough:     true
		}
		command: "bash"
		args: ["-euo", "pipefail", "-c", """
			: "${TARTAN_CI_IMAGE_PREFIX:?the image task runs only on Tartan CI}"
			export XDG_RUNTIME_DIR="$HOME/.run"
			mkdir -p "$XDG_RUNTIME_DIR"
			# buildkitd takes its rootless defaults (state under $HOME, sockets under
			# $XDG_RUNTIME_DIR) only when $USER names a user other than root, and cuenv clears it.
			export USER="$(id -un)"
			export BUILDKITD_FLAGS="--oci-worker-no-process-sandbox"
			buildctl-daemonless.sh build \\
			  --frontend dockerfile.v0 --local context=. --local dockerfile=. \\
			  --opt platform=linux/amd64 \\
			  --opt build-arg:SOURCE_URL=https://github.com/rawkode-academy/rawkode-academy/tree/main/projects/tartan \\
			  --output "type=image,name=$TARTAN_CI_IMAGE_PREFIX/tartan:$TARTAN_CI_REVISION,push=true,annotation-manifest.org.opencontainers.image.revision=$TARTAN_CI_REVISION"
			"""]
		inputs: list.Concat([_rust, ["Dockerfile", ".dockerignore", "design-system/**", "web/**", "extensions/**", "sdk/**", "wit/**", "dev/**"]])
	}

	docs: schema.#Task & {
		description: "The documentation site"
		command:     "bash"
		args:        ["-euo", "pipefail", "-c", "cd docs && npm ci --no-audit --no-fund && npm run build && npm run lint:docs"]
		inputs:      list.Concat([_shell, ["docs/**"]])
	}

	integration: schema.#Task & {
		description: "The workspace's tests, built with dev-identity (scripts/e2e.sh tests)"
		env:         _env
		command:     "bash"
		args:        ["-euo", "pipefail", "-c", "scripts/e2e.sh tests || { \(_engineLogs); exit 1; }"]
		inputs:      list.Concat([_rust, ["extensions/**", "sdk/**", "wit/**"]])
	}

	e2e: schema.#Task & {
		description: "The end-to-end suites (scripts/e2e.sh suites), with walgit at dev/walgit-rev and dev/walgit.patch"
		env:         _env
		command:     "bash"
		args: ["-euo", "pipefail", "-c", """
			rustup target add wasm32-unknown-unknown
			bin="$HOME/.local/bin/walgit-server"
			rev="$(cat dev/walgit-rev dev/walgit.patch | sha256sum)"
			if [ ! -x "$bin" ] || [ "$(cat "$bin.rev" 2>/dev/null)" != "$rev" ]; then
			  src="$(mktemp -d)"
			  git -C "$src" init -q
			  git -C "$src" fetch -q --depth 1 https://github.com/tobi/walgit "$(cat dev/walgit-rev)"
			  git -C "$src" checkout -q FETCH_HEAD
			  git -C "$src" apply "$PWD/dev/walgit.patch"
			  (cd "$src" && cargo build --release --locked -p walgit-cli --bin walgit-server)
			  install -D -m 0755 "$src/target/release/walgit-server" "$bin"
			  echo "$rev" > "$bin.rev"
			  rm -rf "$src"
			fi
			WALGIT_BIN="$bin" scripts/e2e.sh suites || { \(_engineLogs); exit 1; }
			"""]
		inputs: list.Concat([_rust, ["extensions/**", "sdk/**", "wit/**", "dev/**", "web/**"]])
	}

}

// The commit of the Academy monorepo whose infrastructure providers the runner's image knows. Move
// it with the one in tools/tartan-release/env.cue when cuenv.lock gets another provider or version.
_monorepoCommit: "7cf10931db1ba6b5e33189602e01d7afda7f7ca5"

// A manual candidate for the runner, separate from the forge image. No
// production environment or GitHub credentials. A build can only promote
// the attempt revision, and no running forge follows this tag.
ci: pipelines: {
	pilotcheck: {
		providers: ["tartan"]
		when: manual: true
		tasks: [_t.pilotCheck]
	}
	pilot: {
		providers:   ["tartan"]
		environment: "pilot-build"
		when: manual: true
		tasks: [_t.pilotImage]
	}
}

tasks: {
	pilotCheck: schema.#Task & {
		description: "Check the pilot input boundary and BuildKit invocation without pushing"
		command:     "bash"
		args:        ["container/ci-pilot/candidate.test.sh"]
	}
	pilotImage: schema.#Task & {
		description: "Build a revision-tagged pilot in this attempt's registry quarantine"
		hermetic:    false
		env: {
			DOCKER_CONFIG: cuenvPassthrough:          true
			TARTAN_CI_IMAGE_PREFIX: cuenvPassthrough: true
			TARTAN_CI_REVISION: cuenvPassthrough:     true
			TARTAN_MONOREPO_COMMIT: _monorepoCommit
		}
		command: "bash"
		args:    ["container/ci-pilot/candidate.sh"]
		inputs: [
			"container/ci-pilot/**", "env.cue", "flake.nix", "flake.lock",
			"Cargo.toml", "Cargo.lock", "rust-toolchain.toml", "crates/**",
			"docs/package.json", "docs/package-lock.json",
		]
	}
}
