package cuenv

import "github.com/cuenv/cuenv/schema"

schema.#Project

// Alerts when the website's daily deploy has not succeeded in the last 26
// hours. The deploy is a scheduled GitHub Actions workflow (05:17 UTC, in
// projects/rawkode.academy/website/env.cue); both move to Tartan together
// with the website deploy.
//
// A project of its own because the website's flake.nix dev shell cannot be
// built in the monitoring environment, which has no secrets and few hosts.
// The alert is a scheduled run that exits 1; scheduleIssues in /tartan.cue opens,
// updates and closes the issue.
name:        "rawkode-academy-website-deploy-monitor"
displayName: "Website deploy monitor"

let _t = tasks

ci: pipelines: monitor: {
	providers:   ["tartan"]
	environment: "monitoring"
	when: {
		// After the 05:17 UTC deploy and its build (about 8 minutes).
		scheduled: "23 9 * * *"
		manual:    true
	}
	tasks: [_t.monitor]
}

tasks: monitor: schema.#Task & {
	description: "Fail when the daily website deploy has not succeeded in the last 26 hours"
	hermetic:    false
	command:     "bun"
	args: ["monitor.ts"]
	inputs: ["monitor.ts"]
}
