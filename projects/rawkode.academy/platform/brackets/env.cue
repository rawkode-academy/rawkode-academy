package cuenv

#AcademyProject

name:        "rawkode-academy-platform-brackets"
displayName: "Brackets"

ci:      _service.ci
tasks:   _service.tasks
codegen: _service.codegen

// Keep the default CI deploy task affected when shared generator/runtime wiring
// changes but GitHub only reports this project path to the workflow.
