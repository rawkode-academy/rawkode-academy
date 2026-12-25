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
	version:  "0.10.0"
	settings: #Settings
}

// Cuenv Build's settings.
#Settings: {
	// Whether to report scheduled runs that fail, and the run that passes after them, so that
	// Issues beside it keeps one issue per failing pipeline. False unless set. Set it on the
	// repository or on the project, not on both: each would report the same run.
	scheduleIssues?: bool

	// The pipelines, by project and name, whose runs may have nothing to do because a push changes
	// nothing they read. Set it on the repository.
	//
	//	"watch"  Every run still gets its machine. A page compares what Cuenv Build would have
	//	         said with what cuenv then ran.
	//	"skip"   Such a run passes without a machine. One in ten still gets one, to check, and
	//	         after one wrong answer all of them do until this setting changes.
	//
	// Pipelines that name an environment are never asked about.
	unaffected?: [project=string]: [pipeline=string]: "watch" | "skip"
}
