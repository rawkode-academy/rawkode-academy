// Package releases is the settings schema of Releases (`releases.tartan.rawkode.academy`).
//
// Install it on a repository, on its cuenv projects, or on both; each has its own releases:
//
//	extensions: "releases.tartan.rawkode.academy": releases.#Extension & {settings: tag: "{version}"}
package releases

// An installation of Releases on a repository or a project.
#Extension: {
	id:       "releases.tartan.rawkode.academy"
	version:  "0.3.0"
	settings: #Settings
}

// Releases' settings.
#Settings: {
	// The Git tag of a version. `{version}` stands for the version, such as 1.2.0, and
	// `{project}` for the project's name. The usual tags are "v{version}" on a repository and
	// "{project}/v{version}" on a project.
	tag?: =~"^[^{}]*(\\{project\\}[^{}]*)?\\{version\\}[^{}]*$"
	// The branch releases are made from, "main" unless named.
	branch?: string & !=""
	// Signing uses stable DIDs. A positive threshold requires an explicit list.
	signatures?: {
		signers:  [...(string & =~"^did:(plc|web):.+$")]
		required: *0 | (int & >=0 & <=8 & <=len(signers))
	}
}
