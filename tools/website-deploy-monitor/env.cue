package cuenv

import "github.com/cuenv/cuenv/schema"

schema.#Project

// Alerts when the website's daily Tartan deploy (`rawkode-academy-website-deploy / daily`,
// 05:17 UTC in tools/website-deploy/env.cue) has not succeeded in the last 26
// hours, failed, or shows only a skipped push (`passed_no_work`).
//
// A project of its own because the website's flake.nix dev shell cannot be
// built in the monitoring environment, which has no secrets and few hosts.
// It reads Tartan's public /-/ci/checks endpoint (no secrets, no GitHub API).
// The alert is a scheduled run that exits 1; scheduleIssues in /tartan.cue opens,
// updates and closes the issue.
name:        "rawkode-academy-website-deploy-monitor"
displayName: "Website deploy monitor"

let _t = tasks

ci: pipelines: {
	monitor: {
		providers:   ["tartan"]
		environment: "monitoring"
		when: {
			// Check at 05:47 UTC (30m after the 05:17 UTC daily deploy) and again at
			// 06:47 UTC so an active deploy still running at 05:47 UTC is verified
			// the same morning rather than waiting 24 hours.
			scheduled: "47 5,6 * * *"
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
		}
		tasks: [_t.test]
	}
}

tasks: {
	monitor: schema.#Task & {
		description: "Fail when the daily website deploy has not succeeded in the last 26 hours"
		hermetic:    false
		command:     "bun"
		args:        ["monitor.ts"]
		inputs:      ["monitor.ts", "env.cue"]
	}
	test: schema.#Task & {
		description: "Run website deploy monitor unit tests"
		hermetic:    false
		command:     "bun"
		args:        ["test", "monitor.test.ts"]
		inputs:      ["monitor.ts", "monitor.test.ts", "env.cue"]
	}
}
