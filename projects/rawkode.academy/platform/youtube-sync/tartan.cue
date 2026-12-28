package tartan

// A scheduled pipeline of this project that fails opens an issue linking to the run; later
// failures comment at most once a day, and the next pass closes it. The monitors print the
// problem as the last lines of their output, because the issue holds only the link.
extensions: "cuenv-build.tartan.rawkode.academy": {
	version: "0.12.0"
	settings: scheduleIssues: true
}
