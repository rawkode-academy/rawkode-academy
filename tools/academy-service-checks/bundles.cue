package cuenv

import (
	"list"
	"strings"

	"github.com/cuenv/cuenv/schema"
	"github.com/rawkode-academy/rawkode-academy/tools/check-inputs:check_inputs"
	linkProject "github.com/rawkode-academy/rawkode-academy/projects/rawkode.link:cuenv"
	collector "github.com/rawkode-academy/rawkode-academy/projects/rawkode.tools/observability-collector:cuenv"
	transcripts "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/transcriptions:cuenv"
)

// Check these Workers independently from Academy services.
// They share a pinned toolchain, installation helper and trust boundary.
let _bundleTasks = tasks

ci: pipelines: bundles: {
	providers: ["tartan"]
	when: {
		branch:      ["main"]
		pullRequest: true
		manual:      true
		// Every task in full, every night: a push runs only what its files changed.
		scheduled: "37 1 * * *"
	}
	continueOnError: true
	tasks:           [_bundleTasks."bundle-link", _bundleTasks."bundle-observability", _bundleTasks."bundle-transcriptions"]
}

// Only the reviewed command arguments cross the project boundary. A change
// to an owner's deploy command must not silently turn this into a publisher.
let _bundleLink = linkProject.tasks.deploy & {command: "bun", args: ["x", "cf", "deploy", "--no-provision"]}
let _bundleTest = collector.tasks.test & {command: "sh", args: ["../../../infrastructure/deploys/in-workspace.sh", "bun", "test"]}
let _bundleCollector = collector.tasks.deploy & {command: "sh", args: ["../../../infrastructure/deploys/in-workspace.sh", "bun", "x", "wrangler", "deploy"]}
let _bundleRuntime = "nix shell nixpkgs#bun nixpkgs#nodejs_24 -c bun x "
let _bundleTranscribe = transcripts.tasks.deploy & {command: "/bin/sh", args: ["-lc", "\(_bundleRuntime)wrangler deploy --config ./wrangler.jsonc"]}

// Only Wrangler accepts --outdir. Confirm it actually emitted JavaScript.
_bundleEnd: {
	cf: "--dry-run"
	wrangler: #"""
		--dry-run --outdir "$work/worker"
		test -n "$(find "$work/worker" -type f \( -name '*.js' -o -name '*.mjs' \) -size +0c -print -quit)"
		"""#
}

_bundleWorkers: [string]: {
	root:    string
	binary:  "cf" | "wrangler"
	inputs:  [...string]
	check:   "bun test" | "bun run test"
	command: "cf deploy --no-provision" | "wrangler deploy" | "wrangler deploy --config ./wrangler.jsonc"
}

_bundleWorkers: {
	link: {
		root:    "projects/rawkode.link"
		binary:  "cf"
		inputs:  ["{projects/env.cue,.github/workflows/\(linkProject.name)-default.yml}"]
		check:   "bun run test"
		command: strings.Join(_bundleLink.args[1:], " ")
	}
	observability: {
		root:    "projects/rawkode.tools/observability-collector"
		binary:  "wrangler"
		inputs:  ["projects/rawkode.tools/env.cue"]
		check:   strings.Join(_bundleTest.args[1:], " ")
		command: strings.Join(_bundleCollector.args[3:], " ")
	}
	transcriptions: {
		root:   "projects/rawkode.academy/platform/transcriptions"
		binary: "wrangler"
		inputs: [
			"projects/rawkode.academy/env.cue",
			"{projects/rawkode.academy/platform/env.cue,.github/workflows/\(transcripts.name)-default.yml}",
		]
		check:   "bun test"
		command: strings.TrimPrefix(_bundleTranscribe.args[1], _bundleRuntime)
	}
}

tasks: {
	bundleWorkspace: schema.#Task & {
		hermetic: false
		dir: from: "module"
		command: "bash"
		args: ["-euo", "pipefail", "-c", """
			cd "$(git rev-parse --show-toplevel)"
			source tools/academy-service-checks/bundles/isolated.sh "$@"
			sh tools/academy-service-checks/workspace.sh "$@"
			""", "workspace", for _, worker in _bundleWorkers {"\(worker.root):\(worker.binary)"}]
		inputs: [schema.#ModuleFiles & {
			paths: [
				for path in check_inputs.#EveryProject {path},
				for path in check_inputs.#Install {path},
				"tools/academy-service-checks/bundles/\(check_inputs.#Code)",
				"tools/academy-service-checks/bundles.cue", "tools/academy-service-checks/bundles.test.ts",
				"tools/academy-service-checks/env.cue", "tools/academy-service-checks/workspace.sh",
				"cue.mod/**", "env.cue", "projects/env.cue", "cuenv.lock",
				"packages/\(check_inputs.#Code)", "flakes/**", "flake.nix", "flake.lock",
			]
		}]
	}
	for name, worker in _bundleWorkers {
		("bundle-\(name)"): schema.#Task & {
			hermetic: false
			dir: from: "module"
			dependsOn: [_bundleTasks.bundleWorkspace]
			command:   "bash"
			args: ["-euo", "pipefail", "-c", """
				cd "$(git rev-parse --show-toplevel)"
				source tools/academy-service-checks/bundles/isolated.sh "\(worker.root)"
				cd "\(worker.root)"
				\(worker.check)
				./node_modules/.bin/\(worker.command) \(_bundleEnd[worker.binary])
				"""]
			inputs: [schema.#ModuleFiles & {paths: list.Concat([["\(worker.root)/\(check_inputs.#Code)"], worker.inputs])}]
		}
	}
}
