package cuenv

import (
	"strings"
	"github.com/cuenv/cuenv/schema"
	"github.com/rawkode-academy/rawkode-academy/tools/check-inputs:check_inputs"
	publisher "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/collaboration-publisher:cuenv"
	email "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/email-service:cuenv"
	images "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/image-service:cuenv"
	notifications "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/notifications:cuenv"
	ingest "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/studio-recording-ingest:cuenv"
	thumbnails "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/video-thumbnails:cuenv"
	updates "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/video-updates:cuenv"
)

// These projects have their own pull tasks. Use their commands in the
// repository's locked runtime. Never run a second nixpkgs channel, a queue
// creation, a remote migration, a backfill or a publishing task.
let _runtime = "nix shell nixpkgs#bun nixpkgs#nodejs_24 -c "
let _platform = "projects/rawkode.academy/platform"
let _workspace = tasks.workspace
let _dry = email.tasks.dryRun & {command: "bun", args: ["x", "cf", "deploy", "--no-provision", "--dry-run"]}

_workers: [string]~(name,_): {
	root:     "\(_platform)/\(name)"
	project:  "rawkode-academy-platform-\(name)"
	binary:   "cf" | "tsc" | "astro" | "wrangler"
	extra:    *[] | [...string]
	commands: [string, ...string]
	commands: [...("bun run check" | "bun run test" | "bun run build" | "bun run deploy:dry-run" | "./node_modules/.bin/cf deploy --no-provision --dry-run")]
}

_workers: {
	"collaboration-publisher": {
		project: publisher.name
		binary:  "tsc"
		commands: [
			strings.TrimPrefix(publisher.tasks.check.args[1], _runtime),
			strings.TrimPrefix(publisher.tasks.test.args[1], _runtime),
		]
		extra: [
			"\(_platform)/collaboration-reviews/data-model/migrations/**",
			"\(_platform)/studio-recording-ingest/{src/contracts.ts,tsconfig.json,package.json}",
		]
	}
	"email-service": {
		project:  email.name
		binary:   "cf"
		commands: ["./node_modules/.bin/\(strings.Join(_dry.args[1:], " "))"]
	}
	"image-service": {
		project:  images.name
		binary:   "astro"
		commands: [images.tasks.test.args[1], images.tasks.build.args[1]]
	}
	"notifications": {
		project: notifications.name
		binary:  "tsc"
		commands: [
			strings.TrimPrefix(notifications.tasks.check.args[1], _runtime),
			strings.TrimPrefix(notifications.tasks.test.args[1], _runtime),
		]
	}
	"studio-recording-ingest": {
		project: ingest.name
		binary:  "wrangler"
		commands: [
			strings.TrimPrefix(ingest.tasks.check.args[1], _runtime),
			strings.TrimPrefix(ingest.tasks.test.args[1], _runtime),
			strings.TrimPrefix(ingest.tasks.deploy."dry-run".args[1], _runtime),
		]
		// tests/contracts.test.ts verifies deploy wiring in tools/custom-deploy/env.cue.
		extra: ["tools/custom-deploy/env.cue"]
	}
	"video-thumbnails": {
		project: thumbnails.name
		binary:  "tsc"
		commands: [
			strings.TrimPrefix(thumbnails.tasks.check.args[1], _runtime),
			strings.TrimPrefix(thumbnails.tasks.test.args[1], _runtime),
		]
	}
	"video-updates": {
		project: updates.name
		binary:  "tsc"
		commands: [
			strings.Join([updates.tasks.check.command, for arg in updates.tasks.check.args {arg}], " "),
			strings.Join([updates.tasks.test.command, for arg in updates.tasks.test.args {arg}], " "),
		]
		// test/env.ts builds the databases from these services' own migrations.
		extra: [for service in [
			"videos", "people", "people-links", "technologies", "shows", "episodes", "courses",
			"casting-credits", "video-guests", "video-technologies", "chapters",
			"video-collaborations", "video-channels",
		] {"\(_platform)/\(service)/data-model/migrations/**"}]
	}
}

tasks: {
	for name, worker in _workers {
		(name): schema.#Task & {
			hermetic:  false
			dir:       {from: "module", path: worker.root}
			dependsOn: [_workspace]
			env:       {ASTRO_TELEMETRY_DISABLED: "1", WRANGLER_SEND_METRICS: "false"}
			command:   "sh"
			args: ["-eu", "-c", """
				cd "$(git rev-parse --show-toplevel)/\(worker.root)"
				\(strings.Join(worker.commands, "\n"))
				"""]
			inputs: [schema.#ModuleFiles & {
				paths: [
					"\(worker.root)/\(check_inputs.#Code)",
					// Each cuenv file glob must match. The parent still exists
					// after a verified mirror workflow is retired.
					"{\(_platform)/env.cue,.github/workflows/\(worker.project)-pullrequest.yml}",
					for input in worker.extra {input},
				]
			}]
		}
	}
}
