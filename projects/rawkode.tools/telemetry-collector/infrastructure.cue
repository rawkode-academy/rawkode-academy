@extern(embed)

package cuenv

import (
	"encoding/json"
	"strings"

	"github.com/cuenv/cuenv/schema"
	"registry.terraform.io/cloudflare/cloudflare:cloudflare_provider"
	"registry.terraform.io/infisical/infisical:infisical_provider"
	r2_bucket "registry.terraform.io/cloudflare/cloudflare/resources/cloudflare_r2_bucket"
	r2_data_catalog "registry.terraform.io/cloudflare/cloudflare/resources/cloudflare_r2_data_catalog"
	account_token "registry.terraform.io/cloudflare/cloudflare/resources/cloudflare_account_token"
	pipeline_stream "registry.terraform.io/cloudflare/cloudflare/resources/cloudflare_pipeline_stream"
	pipeline_sink "registry.terraform.io/cloudflare/cloudflare/resources/cloudflare_pipeline_sink"
	pipeline "registry.terraform.io/cloudflare/cloudflare/resources/cloudflare_pipeline"
	infisical_secret "registry.terraform.io/infisical/infisical/resources/infisical_secret"
	permission_groups "registry.terraform.io/cloudflare/cloudflare/data/cloudflare_account_api_token_permission_groups_list"
)

// The telemetry lake: errors and logs from every Worker, in their own R2
// bucket and Basin Catalog, apart from the analytics lake. One namespace per
// environment (staging first, production later), each with an `errors` and a
// `logs` table. Retention is a row delete by the retention task (errors 180
// days, logs 7 days) plus Cloudflare's own snapshot expiry, which also removes
// the data files nothing references any more. Never put an R2 lifecycle rule
// on this bucket: it would delete Iceberg files the catalog still references.
//
// Each stream takes the collector's rows as JSON and is never replaced, so its
// ID in wrangler.jsonc never changes. A pipeline's SQL, a sink and a stream
// cannot be edited in place: changing one replaces it. Read the plan before
// merging.

_account: env.CLOUDFLARE_ACCOUNT_ID
_bucket:  "rawkode-observability"

// The environments that have a lake. Add "production" with its collector.
_environments: ["staging"]

// The sink refuses a bucket-scoped token ("the provided token is not authorized
// the provided bucket or account_id"), the same as the analytics lake, so the
// sink's token is scoped to the account. Reads stay bucket-scoped.
_accountResources: json.Marshal({
	"com.cloudflare.api.account.\(_account)": "*"
})
_bucketResources: json.Marshal({
	"com.cloudflare.edge.r2.bucket.\(_account)_default_\(_bucket)": "*"
})

// Cloudflare API token permission groups, looked up by name so no ID is
// hardcoded. A lookup that matches nothing fails the plan.
_permissionNames: {
	workersR2DataCatalogWrite:       "Workers R2 Data Catalog Write"
	workersR2DataCatalogRead:        "Workers R2 Data Catalog Read"
	workersR2StorageBucketItemWrite: "Workers R2 Storage Bucket Item Write"
	workersR2StorageBucketItemRead:  "Workers R2 Storage Bucket Item Read"
	workersR2SQLRead:                "Workers R2 SQL Read"
}

_permissions: {
	for k, _ in _permissionNames {
		(k): schema.#Select & {
			from: infrastructure.data[k].outputs.result
			path: [0, "id"]
			type: "string"
		}
	}
}

_errorsSql: string @embed(file=basin/errors.sql, type=text)
_logsSql:   string @embed(file=basin/logs.sql, type=text)

// One stream, sink and pipeline per table and environment.
_tables: {
	errors: sql: _errorsSql
	logs: sql:   _logsSql
}

infrastructure: {
	// The cuenv-state R2 bucket, which holds all cuenv state keyed by module
	// path.
	state: s3: {
		bucket:   "cuenv-state"
		region:   "auto"
		endpoint: "https://0aeb879de8e3cdde5fb3d413025222ce.r2.cloudflarestorage.com"
		// Used by plans and state commands: this key can't write.
		accessKeyId: _readOnly & {secretName: "CUENV_STATE_ACCESS_KEY_ID"}
		secretAccessKey: _readOnly & {secretName: "CUENV_STATE_SECRET_ACCESS_KEY"}
		context: apply: {
			accessKeyId: _readWrite & {secretName: "CUENV_STATE_ACCESS_KEY_ID"}
			secretAccessKey: _readWrite & {secretName: "CUENV_STATE_SECRET_ACCESS_KEY"}
		}
	}

	providers: {
		cloudflare: cloudflare_provider.#Provider
		// OIDC Auth: the identity ID and JWT come from INFISICAL_MACHINE_IDENTITY_ID
		// and INFISICAL_AUTH_JWT, which env.cue passes through.
		infisical: infisical_provider.#Provider & {
			configuration: {
				host: "https://app.infisical.com"
				auth: oidc: {}
			}
		}
	}

	// Plan (and comment the plan) on pull requests with the read-only
	// credentials; apply on pushes to main.
	workflows: {
		plan: environment:  "infrastructure-plan"
		apply: environment: "infrastructure"
	}

	data: {
		for k, n in _permissionNames {
			(k): permission_groups.#DataSource & {
				configuration: {
					account_id: _account
					name:       n
				}
				outputs: result: type: "list"
			}
		}
	}

	resources: {
		bucket: r2_bucket.#Resource & {
			configuration: {
				account_id: _account
				name:       _bucket
			}
		}

		catalog: r2_data_catalog.#Resource & {
			configuration: {
				account_id:  _account
				bucket_name: infrastructure.resources.bucket.outputs.name
			}
		}

		// Used by the sinks to commit to the Iceberg tables, and by the retention
		// task.
		catalog_token: account_token.#Resource & {
			configuration: {
				account_id: _account
				name:       "telemetry-catalog-writer"
				policies: [{
					effect:    "allow"
					resources: _accountResources
					permission_groups: [
						{id: _permissions.workersR2DataCatalogWrite},
						{id: _permissions.workersR2StorageBucketItemWrite},
					]
				}]
			}
		}

		// For people and tools that query the lake (Basin SQL, DuckDB). Read-only.
		sql_read_token: account_token.#Resource & {
			configuration: {
				account_id: _account
				name:       "telemetry-sql-reader"
				policies: [{
					effect:    "allow"
					resources: _bucketResources
					permission_groups: [
						{id: _permissions.workersR2SQLRead},
						{id: _permissions.workersR2DataCatalogRead},
						{id: _permissions.workersR2StorageBucketItemRead},
					]
				}]
			}
		}

		for e in _environments for t, spec in _tables {
			"\(t)_stream_\(e)": pipeline_stream.#Resource & {
				configuration: {
					account_id: _account
					name:       "telemetry_\(t)_\(e)"
					format: type: "json"
					// One JSON column, so the schema never has to change.
					schema: fields: [{
						name:     "value"
						type:     "json"
						required: true
					}]
					worker_binding: enabled: true
					// Cloudflare stores a disabled endpoint this way; anything else
					// plans an update that the API rejects.
					http: {
						enabled:        false
						authentication: false
						cors: {}
					}
				}
			}

			"\(t)_sink_\(e)": pipeline_sink.#Resource & {
				dependsOn: ["catalog"]
				configuration: {
					account_id: _account
					name:       "telemetry_\(t)_\(e)_sink"
					type:       "r2_data_catalog"
					format: {
						type:        "parquet"
						compression: "zstd"
					}
					config: {
						account_id: _account
						bucket:     infrastructure.resources.catalog.outputs.bucket_name
						namespace:  e
						table_name: t
						token:      infrastructure.resources.catalog_token.outputs.value
						rolling_policy: interval_seconds: 300
					}
					// The pipeline's SQL shapes the rows, so the sink declares no fields.
					// Leaving it unset makes every plan replace the sink.
					schema: fields: []
				}
			}

			"\(t)_pipeline_\(e)": pipeline.#Resource & {
				dependsOn: ["\(t)_stream_\(e)", "\(t)_sink_\(e)"]
				configuration: {
					account_id: _account
					name:       "telemetry_\(t)_\(e)_pipeline"
					sql:        strings.Replace(strings.Replace(spec.sql, "{{sink}}", "telemetry_\(t)_\(e)_sink", -1), "{{stream}}", "telemetry_\(t)_\(e)", -1)
				}
			}
		}

		// Secret paths mirror the repository layout (dots in directory names
		// become dashes).
		catalog_token_secret: infisical_secret.#Resource & {
			configuration: {
				workspace_id: _infisicalSecret.projectId
				env_slug:     _infisicalSecret.environment
				folder_path:  "/projects/rawkode-tools/telemetry-collector"
				name:         "BASIN_CATALOG_TOKEN"
				value:        infrastructure.resources.catalog_token.outputs.value
			}
		}
		sql_read_token_secret: infisical_secret.#Resource & {
			configuration: {
				workspace_id: _infisicalSecret.projectId
				env_slug:     _infisicalSecret.environment
				folder_path:  "/projects/rawkode-tools/telemetry-collector"
				name:         "BASIN_SQL_TOKEN"
				value:        infrastructure.resources.sql_read_token.outputs.value
			}
		}
	}
}
