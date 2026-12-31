package cuenv

import "github.com/cuenv/cuenv/schema"

schema.#Project

// Alerts when the telemetry collector's public /status endpoint is degraded
// or unreachable.
//
// A project of its own because telemetry-collector's flake.nix dev shell
// cannot be built in the monitoring environment, which has no secrets and few
// hosts. The alert is a scheduled run that exits 1; scheduleIssues in
// /tartan.cue opens, updates and closes the issue.
name:        "rawkode-tools-telemetry-collector-monitor"
displayName: "Telemetry collector monitor"

let _t = tasks

ci: pipelines: {
	monitor: {
		providers:   ["tartan"]
		environment: "monitoring"
		when: {
			scheduled: "*/15 * * * *"
			manual:    true
		}
		tasks: [_t.monitor]
	}

	check: {
		providers: ["tartan"]
		when: {
			branch:      ["main"]
			pullRequest: true
			manual:      true
			scheduled:   "27 1 * * *"
		}
		tasks: [_t.test]
	}
}

tasks: {
	monitor: schema.#Task & {
		description: "Fail when https://telemetry.rawkode.tools/status is not healthy"
		hermetic:    false
		command:     "bun"
		args:        ["monitor.ts"]
		inputs:      ["monitor.ts"]
	}

	test: schema.#Task & {
		description: "Run telemetry collector monitor unit tests"
		hermetic:    false
		command:     "bun"
		args:        ["test", "monitor.test.ts"]
		inputs:      ["env.cue", "monitor.ts", "monitor.test.ts"]
	}
}
