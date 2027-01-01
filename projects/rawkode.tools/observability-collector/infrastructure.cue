@extern(embed)

package cuenv

import (
	"encoding/json"

	"github.com/cuenv/cuenv/schema"
	"registry.terraform.io/cloudflare/cloudflare:cloudflare_provider"
	"registry.terraform.io/hashicorp/random:random_provider"
	"registry.terraform.io/infisical/infisical:infisical_provider"
	r2_bucket "registry.terraform.io/cloudflare/cloudflare/resources/cloudflare_r2_bucket"
	r2_bucket_lifecycle "registry.terraform.io/cloudflare/cloudflare/resources/cloudflare_r2_bucket_lifecycle"
	r2_managed_domain "registry.terraform.io/cloudflare/cloudflare/resources/cloudflare_r2_managed_domain"
	r2_data_catalog "registry.terraform.io/cloudflare/cloudflare/resources/cloudflare_r2_data_catalog"
	account_token "registry.terraform.io/cloudflare/cloudflare/resources/cloudflare_account_token"
	pipeline_stream "registry.terraform.io/cloudflare/cloudflare/resources/cloudflare_pipeline_stream"
	pipeline_sink "registry.terraform.io/cloudflare/cloudflare/resources/cloudflare_pipeline_sink"
	pipeline "registry.terraform.io/cloudflare/cloudflare/resources/cloudflare_pipeline"
	cloudflare_ruleset "registry.terraform.io/cloudflare/cloudflare/resources/cloudflare_ruleset"
	random_bytes "registry.terraform.io/hashicorp/random/resources/random_bytes"
	infisical_secret "registry.terraform.io/infisical/infisical/resources/infisical_secret"
	permission_groups "registry.terraform.io/cloudflare/cloudflare/data/cloudflare_account_api_token_permission_groups_list"
	cloudflare_zone "registry.terraform.io/cloudflare/cloudflare/data/cloudflare_zone"
)

// The analytics lake: an R2 bucket with Basin Catalog, the stream the
// collector writes to, the Iceberg sinks and the pipelines between them, plus
// the two API tokens that read and write it. The root token in Infisical
// creates all of it, and the two tokens are copied to Infisical for the tasks
// and the website that need them. infrastructure/bootstrap creates the folders
// and the identity CI logs in with.
//
// The stream takes any CloudEvent as JSON and is never replaced, so its ID in
// wrangler.jsonc never changes. Two pipelines read it: the archive keeps every
// event as sent and never changes; the typed pipeline turns events into typed
// tables and is replaced whenever a table changes.
//
// Streams, sinks and pipelines can't be changed after creation: changing
// their configuration (including the SQL or the sink token) replaces them.
// Read the plan before merging.

_account: env.CLOUDFLARE_ACCOUNT_ID

_bucket: "rawkode-analytics"

// Bucket-scoped resource key for account token policies.
_bucketResources: json.Marshal({
	"com.cloudflare.edge.r2.bucket.\(_account)_default_\(_bucket)": "*"
})

// The sink refuses a bucket-scoped token ("the provided token is not authorized
// the provided bucket or account_id"), so its token is scoped to the account, as
// in Cloudflare's Pipelines Terraform guide.
_accountResources: json.Marshal({
	"com.cloudflare.api.account.\(_account)": "*"
})

// Private R2 bucket for read-time stack symbolication (JS/TS .map.gz and
// Breakpad native .sym.gz). Never share lifecycle rules with rawkode-analytics.
_symbolsBucket:        "rawkode-telemetry-symbols"
_symbolsRetentionDays: 180
_symbolsSecretFolder:  "/projects/rawkode-tools/telemetry-symbols"

_symbolsBucketResources: json.Marshal({
	"com.cloudflare.edge.r2.bucket.\(_account)_default_\(_symbolsBucket)": "*"
})

_symbolsSecret: {
	workspace_id: _infisicalSecret.projectId
	env_slug:     _infisicalSecret.environment
	folder_path:  _symbolsSecretFolder
}

// Cloudflare API token permission groups, from the Basin Catalog and Basin SQL
// docs, looked up by name so no ID is hardcoded. A lookup that matches
// nothing fails the plan.
_permissionNames: {
	workersR2DataCatalogWrite:       "Workers R2 Data Catalog Write"
	workersR2DataCatalogRead:        "Workers R2 Data Catalog Read"
	workersR2StorageBucketItemWrite: "Workers R2 Storage Bucket Item Write"
	workersR2StorageBucketItemRead:  "Workers R2 Storage Bucket Item Read"
	workersR2SQLRead:                "Workers R2 SQL Read"
}

// Permission group IDs by name, read from Cloudflare.
_permissions: {
	for k, _ in _permissionNames {
		(k): schema.#Select & {
			from: infrastructure.data[k].outputs.result
			path: [0, "id"]
			type: "string"
		}
	}
}

_archiveSql: string @embed(file=basin/archive.sql, type=text)
_typedSql:   string @embed(file=basin/typed.sql, type=text)

// Errors and logs from the Workers, and OpenTelemetry metrics and spans from
// services outside Cloudflare, written by the telemetry collector
// (projects/rawkode.tools/telemetry-collector). Their own namespace, tables and
// streams in this lake; the catalog token is the one above.
_telemetryErrorsSql:  string @embed(file=basin/telemetry_errors.sql, type=text)
_telemetryLogsSql:    string @embed(file=basin/telemetry_logs.sql, type=text)
_telemetryMetricsSql: string @embed(file=basin/telemetry_metrics.sql, type=text)
_telemetrySpansSql:   string @embed(file=basin/telemetry_spans.sql, type=text)

// Every sink writes Parquet into the analytics namespace of the catalog.
_icebergSink: {
	account_id: _account
	type:       "r2_data_catalog"
	format: {
		type:        "parquet"
		compression: "zstd"
	}
	config: {
		account_id: _account
		bucket:     infrastructure.resources.catalog.outputs.bucket_name
		namespace:  *"analytics" | string
		token:      infrastructure.resources.catalog_token.outputs.value
		rolling_policy: interval_seconds: 300
	}
	// The pipeline's SQL shapes the rows, so the sink declares no fields.
	// Cloudflare reports an empty field list, and leaving it unset makes every
	// plan replace the sink.
	schema: fields: []
}

infrastructure: {
	// The cuenv-state R2 bucket, which holds all cuenv state keyed by module
	// path.
	state: s3: {
		bucket:   "cuenv-state"
		region:   "auto"
		endpoint: "https://0aeb879de8e3cdde5fb3d413025222ce.r2.cloudflarestorage.com"
		// Used by plans and state commands: this key can't write.
		accessKeyId:     _readOnly & {secretName: "CUENV_STATE_ACCESS_KEY_ID"}
		secretAccessKey: _readOnly & {secretName: "CUENV_STATE_SECRET_ACCESS_KEY"}
		context: apply: {
			accessKeyId:     _readWrite & {secretName: "CUENV_STATE_ACCESS_KEY_ID"}
			secretAccessKey: _readWrite & {secretName: "CUENV_STATE_SECRET_ACCESS_KEY"}
		}
	}

	providers: {
		cloudflare: cloudflare_provider.#Provider
		random:     random_provider.#Provider
		// OIDC Auth: the identity ID and JWT come from INFISICAL_MACHINE_IDENTITY_ID
		// and INFISICAL_AUTH_JWT, which env.cue passes through.
		infisical: infisical_provider.#Provider & {
			configuration: {
				host: "https://app.infisical.com"
				auth: oidc: {}
			}
		}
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

		rawkode_tools_zone: cloudflare_zone.#DataSource & {
			configuration: filter: {
				account: id: _account
				match:  "all"
				name:   "rawkode.tools"
				status: "active"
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

		// Used by the sink to commit to the Iceberg table, and by the
		// maintenance task.
		catalog_token: account_token.#Resource & {
			configuration: {
				account_id: _account
				name:       "basin-catalog-writer"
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

		// Used by the website's /internal/analytics.
		sql_read_token: account_token.#Resource & {
			configuration: {
				account_id: _account
				name:       "basin-sql-reader"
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

		stream: pipeline_stream.#Resource & {
			configuration: {
				account_id: _account
				name:       "analytics_events"
				format: type: "json"
				// One JSON column, so the schema never has to change. The
				// collector sends each CloudEvent as { value: event }.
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
					cors:           {}
				}
			}
		}

		archive_sink: pipeline_sink.#Resource & {
			configuration: _icebergSink & {
				name: "analytics_events_archive"
				config: table_name: "events_archive"
			}
		}

		// Rows before 23 November 2026. No pipeline writes to it any more; the
		// sink stays so the table and its history are left untouched.
		short_links_sink: pipeline_sink.#Resource & {
			configuration: _icebergSink & {
				name: "short_links"
				config: table_name: "short_links"
			}
		}

		// short_links plus the bot labels. A sink can't change its table's
		// columns, so the labelled table has a new name.
		short_link_redirects_sink: pipeline_sink.#Resource & {
			configuration: _icebergSink & {
				name: "short_link_redirects"
				config: table_name: "short_link_redirects"
			}
		}

		// Typed browser events (rawkode-academy-browser), one table per event
		// family. Rows are at-least-once: deduplicate on event_id.
		web_page_views_sink: pipeline_sink.#Resource & {
			configuration: _icebergSink & {
				name: "web_page_views"
				config: table_name: "web_page_views"
			}
		}
		web_clicks_sink: pipeline_sink.#Resource & {
			configuration: _icebergSink & {
				name: "web_clicks"
				config: table_name: "web_clicks"
			}
		}
		web_page_leaves_sink: pipeline_sink.#Resource & {
			configuration: _icebergSink & {
				name: "web_page_leaves"
				config: table_name: "web_page_leaves"
			}
		}
		web_exceptions_sink: pipeline_sink.#Resource & {
			configuration: _icebergSink & {
				name: "web_exceptions"
				config: table_name: "web_exceptions"
			}
		}
		web_vitals_sink: pipeline_sink.#Resource & {
			configuration: _icebergSink & {
				name: "web_vitals"
				config: table_name: "web_vitals"
			}
		}

		// Each pipeline's SQL names the stream and its sinks, so it has to wait
		// for them.
		archive_pipeline: pipeline.#Resource & {
			dependsOn: ["stream", "archive_sink"]
			configuration: {
				account_id: _account
				name:       "analytics_archive"
				sql:        _archiveSql
			}
		}

		typed_pipeline: pipeline.#Resource & {
			dependsOn: [
				"stream",
				"short_link_redirects_sink",
				"web_page_views_sink",
				"web_clicks_sink",
				"web_page_leaves_sink",
				"web_exceptions_sink",
				"web_vitals_sink",
			]
			configuration: {
				account_id: _account
				name:       "analytics_typed"
				sql:        _typedSql
			}
		}

		// Errors, logs, metrics and spans: one stream each in the `telemetry`
		// namespace. Rows are at least once: deduplicate on event_id, log_id,
		// point_id and span_id. Retention (errors 180 days, logs 7, metrics 90,
		// spans 14) is the telemetry collector's retention task, which deletes
		// rows; this catalog's snapshot expiry then removes the files.
		//
		// telemetry_errors_stream stays intact so wrangler.jsonc's stream ID
		// never changes. telemetry_errors_sink and telemetry_errors_pipeline are
		// omitted temporarily while the empty legacy 16-column telemetry.errors
		// table is dropped before recreating them with the 19-column SQL in
		// basin/telemetry_errors.sql.
		for t in ["errors", "logs", "metrics", "spans"] {
			"telemetry_\(t)_stream": pipeline_stream.#Resource & {
				configuration: {
					account_id: _account
					name:       "telemetry_\(t)"
					format: type: "json"
					schema: fields: [{
						name:     "value"
						type:     "json"
						required: true
					}]
					worker_binding: enabled: true
					http: {
						enabled:        false
						authentication: false
						cors:           {}
					}
				}
			}
		}

		for t, _query in {
			logs:    _telemetryLogsSql
			metrics: _telemetryMetricsSql
			spans:   _telemetrySpansSql
		} {
			"telemetry_\(t)_sink": pipeline_sink.#Resource & {
				configuration: _icebergSink & {
					name: "telemetry_\(t)_sink"
					config: {
						namespace:  "telemetry"
						table_name: t
					}
				}
			}

			"telemetry_\(t)_pipeline": pipeline.#Resource & {
				dependsOn: ["telemetry_\(t)_stream", "telemetry_\(t)_sink"]
				configuration: {
					account_id: _account
					name:       "telemetry_\(t)_pipeline"
					sql:        _query
				}
			}
		}

		// The telemetry collector's retention task reads the catalog token from
		// its own folder.
		telemetry_catalog_token_secret: infisical_secret.#Resource & {
			configuration: {
				workspace_id: _infisicalSecret.projectId
				env_slug:     _infisicalSecret.environment
				folder_path:  "/projects/rawkode-tools/telemetry-collector"
				name:         "BASIN_CATALOG_TOKEN"
				value:        infrastructure.resources.catalog_token.outputs.value
			}
		}

		// Secret paths mirror the repository layout (dots in directory names
		// become dashes). Each project that reads a Basin token gets its own
		// copy, so no project reads another's folder.
		collector_catalog_token_secret: infisical_secret.#Resource & {
			configuration: {
				workspace_id: _infisicalSecret.projectId
				env_slug:     _infisicalSecret.environment
				folder_path:  "/projects/rawkode-tools/observability-collector"
				name:         "BASIN_CATALOG_TOKEN"
				value:        infrastructure.resources.catalog_token.outputs.value
			}
		}

		for project, path in {
			"collector": "/projects/rawkode-tools/observability-collector"
			"mcp":       "/projects/rawkode-tools/mcp"
			"website":   "/projects/rawkode-academy/website"
			"youtube":   "/projects/rawkode-academy/platform/youtube-control"
		} {
			"\(project)_sql_read_token_secret": infisical_secret.#Resource & {
				configuration: {
					workspace_id: _infisicalSecret.projectId
					env_slug:     _infisicalSecret.environment
					folder_path:  path
					name:         "BASIN_SQL_TOKEN"
					value:        infrastructure.resources.sql_read_token.outputs.value
				}
			}
		}

		// Dedicated private R2 bucket for source maps and Breakpad native .sym
		// tables (180-day expiry matching telemetry.errors). Keep rawkode-analytics
		// strictly free of R2 lifecycle rules.
		telemetry_symbols_bucket: r2_bucket.#Resource & {
			configuration: {
				account_id: _account
				name:       _symbolsBucket
			}
		}

		// No public r2.dev URL. A new bucket has none; this keeps it that way.
		telemetry_symbols_no_public_url: r2_managed_domain.#Resource & {
			dependsOn: ["telemetry_symbols_bucket"]
			configuration: {
				account_id:  _account
				bucket_name: _symbolsBucket
				enabled:     false
			}
		}

		telemetry_symbols_lifecycle: r2_bucket_lifecycle.#Resource & {
			dependsOn: ["telemetry_symbols_bucket"]
			configuration: {
				account_id:  _account
				bucket_name: _symbolsBucket
				rules: [{
					id:      "expire-telemetry-symbols"
					enabled: true
					conditions: prefix: ""
					delete_objects_transition: condition: {
						type:    "Age"
						max_age: _symbolsRetentionDays * 24 * 60 * 60
					}
					abort_multipart_uploads_transition: condition: {
						type:    "Age"
						max_age: 24 * 60 * 60
					}
				}]
			}
		}

		// Read-only token for operators running tools/symbolicate resolve.
		telemetry_symbols_read_token: account_token.#Resource & {
			configuration: {
				account_id: _account
				name:       "telemetry-symbols-read"
				policies: [{
					effect:            "allow"
					resources:         _symbolsBucketResources
					permission_groups: [{id: _permissions.workersR2StorageBucketItemRead}]
				}]
			}
		}

		// Read/write token for CI uploading stripped .map.gz and .sym.gz artifacts.
		telemetry_symbols_write_token: account_token.#Resource & {
			configuration: {
				account_id: _account
				name:       "telemetry-symbols-write"
				policies: [{
					effect:    "allow"
					resources: _symbolsBucketResources
					permission_groups: [
						{id: _permissions.workersR2StorageBucketItemWrite},
						{id: _permissions.workersR2StorageBucketItemRead},
					]
				}]
			}
		}

		// R2's S3 credentials derive from an API token: the access key is its
		// ID, and the secret key is the SHA-256 of its value.
		telemetry_symbols_read_access_key_id: infisical_secret.#Resource & {
			configuration: _symbolsSecret & {
				name:  "SYMBOLS_READ_ACCESS_KEY_ID"
				value: infrastructure.resources.telemetry_symbols_read_token.outputs.id
			}
		}
		telemetry_symbols_read_secret_access_key: infisical_secret.#Resource & {
			configuration: _symbolsSecret & {
				name:  "SYMBOLS_READ_SECRET_ACCESS_KEY"
				value: schema.#Sha256 & {of: infrastructure.resources.telemetry_symbols_read_token.outputs.value}
			}
		}
		telemetry_symbols_write_access_key_id: infisical_secret.#Resource & {
			configuration: _symbolsSecret & {
				name:  "SYMBOLS_WRITE_ACCESS_KEY_ID"
				value: infrastructure.resources.telemetry_symbols_write_token.outputs.id
			}
		}
		telemetry_symbols_write_secret_access_key: infisical_secret.#Resource & {
			configuration: _symbolsSecret & {
				name:  "SYMBOLS_WRITE_SECRET_ACCESS_KEY"
				value: schema.#Sha256 & {of: infrastructure.resources.telemetry_symbols_write_token.outputs.value}
			}
		}

		// Telemetry collector Worker secrets written to /projects/rawkode-tools/telemetry-collector.
		// random_bytes marks outputs.hex sensitive so plan and apply logs mask values; omitting
		// keepers keeps generated values stable across applies.
		telemetry_ip_hash_salt_bytes: random_bytes.#Resource & {
			configuration: length: 32
		}
		telemetry_cf_otlp_token_primary_bytes: random_bytes.#Resource & {
			configuration: length: 32
		}

		telemetry_ip_hash_salt: infisical_secret.#Resource & {
			configuration: {
				workspace_id: _infisicalSecret.projectId
				env_slug:     _infisicalSecret.environment
				folder_path:  "/projects/rawkode-tools/telemetry-collector"
				name:         "IP_HASH_SALT"
				value:        infrastructure.resources.telemetry_ip_hash_salt_bytes.outputs.hex
			}
		}
		telemetry_cf_otlp_token_primary: infisical_secret.#Resource & {
			configuration: {
				workspace_id: _infisicalSecret.projectId
				env_slug:     _infisicalSecret.environment
				folder_path:  "/projects/rawkode-tools/telemetry-collector"
				name:         "CF_OTLP_TOKEN_PRIMARY"
				value:        infrastructure.resources.telemetry_cf_otlp_token_primary_bytes.outputs.hex
			}
		}
		telemetry_cf_otlp_tokens: infisical_secret.#Resource & {
			configuration: {
				workspace_id: _infisicalSecret.projectId
				env_slug:     _infisicalSecret.environment
				folder_path:  "/projects/rawkode-tools/telemetry-collector"
				name:         "CF_OTLP_TOKENS"
				value: schema.#Format & {
					parts: [
						"[\"",
						infrastructure.resources.telemetry_cf_otlp_token_primary_bytes.outputs.hex,
						"\"]",
					]
				}
			}
		}

		// Free-plan IP-only WAF rate-limiting entrypoint ruleset for rawkode.tools.
		// Free-plan http_ratelimit rules only support http.request.uri.path (not
		// http.host), so this rule applies zone-wide across rawkode.tools and uses
		// the zone's single Free-plan rate-limiting rule. Provides edge
		// defense-in-depth ahead of per-colo Workers rate-limit bindings while
		// excluding /status and /v1/metrics and avoiding overlap with
		// mcp.rawkode.tools (/mcp, /health, /oauth/*).
		telemetry_collector_waf_ratelimit: cloudflare_ruleset.#Resource & {
			configuration: {
				zone_id:     infrastructure.data.rawkode_tools_zone.outputs.id
				kind:        "zone"
				phase:       "http_ratelimit"
				name:        "rawkode.tools HTTP rate limiting"
				description: "Zone HTTP rate-limiting rules for rawkode.tools telemetry intake paths"
				rules: [{
					ref:         "telemetry_collector_ratelimit"
					action:      "block"
					enabled:     true
					description: "Rate-limit /api/* and /v1/traces intake paths on rawkode.tools (30 req / 10s / IP)"
					expression:  "(starts_with(http.request.uri.path, \"/api/\") or http.request.uri.path eq \"/v1/traces\")"
					ratelimit: {
						characteristics:     ["cf.colo.id", "ip.src"]
						period:              10
						requests_per_period: 30
						mitigation_timeout:  10
					}
				}]
			}
		}
	}
}
