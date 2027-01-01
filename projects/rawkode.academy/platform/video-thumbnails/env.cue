package cuenv

import "github.com/cuenv/cuenv/schema"

schema.#Project

name:        "rawkode-academy-platform-video-thumbnails"
displayName: "Video Thumbnails"

let _taskPath = "/home/runner/.bun/bin:/Users/rawkode/.bun/bin:/run/current-system/sw/bin:/nix/var/nix/profiles/default/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin"

env: {
	SERVICE_NAME: "video-thumbnails"
}

tasks: {
	check: schema.#Task & {
		hermetic: false
		command:  "sh"
		args:     ["-lc", "nix shell nixpkgs#bun nixpkgs#nodejs_24 -c bun run check"]
		env: PATH: _taskPath
		inputs: [
			"package.json",
			"scripts/**",
			"src/**",
			"tests/**",
			"tsconfig.json",
			"wrangler.jsonc",
		]
	}

	test: schema.#Task & {
		hermetic: false
		command:  "sh"
		args:     ["-lc", "nix shell nixpkgs#bun nixpkgs#nodejs_24 -c bun run test"]
		env: PATH: _taskPath
		inputs: [
			"package.json",
			"scripts/**",
			"src/**",
			"tests/**",
			"tsconfig.json",
		]
	}

	deploy: schema.#TaskGroup & {
		type: "group"
		main: schema.#Task & {
			hermetic: false
			command:  "sh"
			args:     ["-lc", "nix shell nixpkgs#bun nixpkgs#nodejs_24 -c bun run deploy"]
			env: PATH: _taskPath
			inputs: [
				"env.cue",
				"package.json",
				"src/**",
				"wrangler.jsonc",
			]
		}

		"dry-run": schema.#Task & {
			hermetic: false
			command:  "sh"
			args:     ["-lc", "nix shell nixpkgs#bun nixpkgs#nodejs_24 -c bun run deploy:dry-run"]
			env: PATH: _taskPath
			inputs: [
				"env.cue",
				"package.json",
				"src/**",
				"wrangler.jsonc",
			]
		}
	}

	"check-missing": schema.#Task & {
		hermetic: false
		command:  "sh"
		args:     ["-lc", "nix shell nixpkgs#bun nixpkgs#nodejs_24 -c bun run trigger:missing:dry-run"]
		env: PATH: _taskPath
		inputs: [
			"env.cue",
			"package.json",
			"scripts/**",
			"src/**",
			"wrangler.jsonc",
		]
	}

	"schedule-missing": schema.#Task & {
		hermetic: false
		command:  "sh"
		args:     ["-lc", "nix shell nixpkgs#bun nixpkgs#nodejs_24 -c bun run trigger:missing"]
		env: PATH: _taskPath
		inputs: [
			"env.cue",
			"package.json",
			"scripts/**",
			"src/**",
			"wrangler.jsonc",
		]
	}

}
