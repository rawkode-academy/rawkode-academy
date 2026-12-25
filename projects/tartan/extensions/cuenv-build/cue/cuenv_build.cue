// Package cuenv_build is the settings schema of Cuenv Build
// (`cuenv-build.tartan.rawkode.academy`).
//
// Install it on the repository, on its projects or on both:
//
//	extensions: "cuenv-build.tartan.rawkode.academy": cuenv_build.#Extension & {
//		settings: scheduleIssues: true
//	}
package cuenv_build

// An installation of Cuenv Build on a repository or a project.
#Extension: {
	id:       "cuenv-build.tartan.rawkode.academy"
	version:  "0.8.1"
	settings: #Settings
}

// Cuenv Build's settings.
#Settings: {
	// Whether to report scheduled runs that fail, and the run that passes after them, so that
	// Issues beside it keeps one issue per failing pipeline. False unless set. Set it on the
	// repository or on the project, not on both: each would report the same run.
	scheduleIssues?: bool
}
