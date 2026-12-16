package cuenv

import (
	"registry.terraform.io/hashicorp/google:google_provider"
	"registry.terraform.io/hashicorp/google/resources/google_project"
	"registry.terraform.io/hashicorp/google/resources/google_project_service"
	"registry.terraform.io/hashicorp/google/resources/google_project_iam_member"
)

// Choose an available ID before the first apply. Changing it replaces the project.
_notebookProject: "rawkode-sough-notebook"

// Keep builds local-only until the installed signing certificates and OAuth
// audience are configured. Both build tasks use the same project as the API.
_notebookBuild: "preview"
_notebookBuildProject: {
	preview:    ""
	configured: _notebookProject
}[_notebookBuild]

// Stable labels keep each grant independent. Only allow individual users.
_notebookTesters: {
	[=~"^[a-zA-Z][a-zA-Z0-9_]*$"]: string & =~"^[^@[:space:]:]+@[^@[:space:]:]+$"
}

infrastructure: {
	// Operator-run only. No infrastructure workflows on push or pull request.
	state: s3: {
		bucket:          "cuenv-state"
		region:          "auto"
		endpoint:        "https://0aeb879de8e3cdde5fb3d413025222ce.r2.cloudflarestorage.com"
		accessKeyId:     _readOnly & {secretName: "CUENV_STATE_ACCESS_KEY_ID"}
		secretAccessKey: _readOnly & {secretName: "CUENV_STATE_SECRET_ACCESS_KEY"}
		context: apply: {
			accessKeyId:     _readWrite & {secretName: "CUENV_STATE_ACCESS_KEY_ID"}
			secretAccessKey: _readWrite & {secretName: "CUENV_STATE_SECRET_ACCESS_KEY"}
		}
	}

	providers: google: google_provider.#Provider

	resources: {
		notebook: google_project.#Resource & {
			configuration: {
				name:            "Sough Notebook"
				project_id:      _notebookProject
				deletion_policy: "PREVENT"
			}
		}
		notebook_api: google_project_service.#Resource & {
			configuration: {
				project:            infrastructure.resources.notebook.outputs.project_id
				service:            "notebook.googleapis.com"
				disable_on_destroy: false
			}
		}
		for label, email in _notebookTesters {
			"notebook_tester_\(label)": google_project_iam_member.#Resource & {
				configuration: {
					project: infrastructure.resources.notebook_api.outputs.project
					role:    "roles/serviceusage.serviceUsageConsumer"
					member:  "user:\(email)"
				}
			}
		}
	}
}
