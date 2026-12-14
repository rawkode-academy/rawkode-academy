@extern(embed)

package cuenv

import (
	r2_bucket "registry.terraform.io/cloudflare/cloudflare/resources/cloudflare_r2_bucket"
	r2_data_catalog "registry.terraform.io/cloudflare/cloudflare/resources/cloudflare_r2_data_catalog"
	pipeline_stream "registry.terraform.io/cloudflare/cloudflare/resources/cloudflare_pipeline_stream"
	pipeline_sink "registry.terraform.io/cloudflare/cloudflare/resources/cloudflare_pipeline_sink"
	pipe "registry.terraform.io/cloudflare/cloudflare/resources/cloudflare_pipeline"
)

_errorSQL: string @embed(file=basin/001.sql, type=text)

// Deliberately inactive. Do not attach to infrastructure.resources until
// scoped sink credentials and secret-safe provider state have been verified.
#ErrorLake: {
	account: string
	retentionDays: *30 | (int & >0)
	resources: {
		bucket: r2_bucket.#Resource & {
			configuration: {
				account_id: account
				name: "rawkode-errors"
			}
		}
		catalog: r2_data_catalog.#Resource & {
			dependsOn: ["bucket"]
			configuration: {
				account_id: account
				bucket_name: "rawkode-errors"
			}
		}
		stream: pipeline_stream.#Resource & {
			configuration: {
				account_id: account
				name: "errors_ingress_v1"
				format: type: "json"
				schema: fields: [{name: "value", type: "json", required: true}]
				worker_binding: enabled: true
				http: {
					enabled: false
					authentication: false
					cors: {}
				}
			}
		}
		sink: pipeline_sink.#Resource & {
			dependsOn: ["catalog"]
			configuration: {
				account_id: account
				name: "errors_events_v1"
				type: "r2_data_catalog"
				format: {type: "parquet", compression: "zstd"}
				config: {
					account_id: account
					bucket: "rawkode-errors"
					namespace: "errors"
					table_name: "events_v1"
					token: pipeline_sink.#Secret
					rolling_policy: interval_seconds: 300
				}
				schema: fields: []
			}
		}
		pipeline: pipe.#Resource & {
			dependsOn: ["stream", "sink"]
			configuration: {
				account_id: account
				name: "errors_v1"
				sql: _errorSQL
			}
		}
	}
}
