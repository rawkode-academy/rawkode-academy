package cuenv

import "github.com/cuenv/cuenv/schema"

// The app lives in applications/sough. Its Google Cloud project stays here,
// because cuenv finds the state of an apply by this module and project name:
// keep the name "sough", or the next apply starts from nothing.
schema.#Project & {
	name:        "sough"
	displayName: "Sough infrastructure"
}
