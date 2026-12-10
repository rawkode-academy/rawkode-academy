package cuenv

import (
	"encoding/json"

	gen "github.com/cuenv/cuenv/schema/codegen"
)

// Both Wrangler configs are generated from ids.cue by `cuenv sync` and are not
// committed (see .gitignore), so an id exists in exactly one place.

codegen: files: {
	"wrangler.jsonc": gen.#JSONCFile & {
		mode:    "managed"
		content: json.Indent(json.Marshal(_wrangler), "", "\t")
	}
	"wrangler.preview-migrations.jsonc": gen.#JSONCFile & {
		mode:    "managed"
		content: json.Indent(json.Marshal(_previewMigrationsWrangler), "", "\t")
	}
}

_pdsVars: {
	PDS_DID:           "did:web:rawkode.dev"
	PDS_HANDLE:        "rawkode.dev"
	PDS_HOSTNAME:      "rawkode.dev"
	PDS_CORS_ORIGIN:   "https://rawkode.dev,https://bsky.app"
	PDS_EMAIL:         "david@rawkode.dev"
	PDS_CONTACT_EMAIL: "david@rawkode.dev"
}

_alteranMigrations: "./node_modules/@alteran-social/astro/migrations"

_wrangler: {
	"$schema": "./node_modules/wrangler/config-schema.json"
	name:                "rawkode-dev"
	compatibility_date:  "2025-09-27"
	compatibility_flags: ["nodejs_compat"]
	assets: {
		directory: "./dist"
		binding:   "ASSETS"
	}
	routes: [{
		custom_domain: true
		pattern:       "rawkode.dev"
	}]
	observability: enabled: true

	// Worker Previews need preview URLs. They are off by default once a custom
	// domain is routed, and Cloudflare applies this on `wrangler deploy`.
	preview_urls: true

	// Drives Alteran's scheduled() handler: ATProto Spaces notification retries
	// every minute and maintenance GC every few minutes.
	triggers: crons: ["* * * * *"]

	vars: _pdsVars

	// No database_id: Wrangler looks the database up by name.
	d1_databases: [{
		binding:        "ALTERAN_DB"
		database_name:  _pdsDbName
		migrations_dir: _alteranMigrations
	}]

	r2_buckets: [{
		binding:     "ALTERAN_BLOBS"
		bucket_name: "rawkode-dev-pds"
	}]

	kv_namespaces: [{
		binding: "SESSION"
		id:      _sessionKvId
	}]

	durable_objects: bindings: [{
		name:       "ALTERAN_SEQUENCER"
		class_name: "Sequencer"
	}]

	// P-256 key behind did:web:rawkode.dev#atproto_kem, managed by
	// infrastructure.cue, which uses the same store and secret name. Production
	// only: the previews block does not bind it.
	secrets_store_secrets: [{
		binding:     "REPO_KEM_KEY"
		store_id:    _secretsStoreId
		secret_name: _repoKemKeySecretName
	}]

	migrations: [{
		tag: "v1"
		new_classes: ["Sequencer"]
	}]

	// Worker Previews (`wrangler preview`), one per pull request.
	// Previews inherit nothing from the top level, and every storage binding
	// points at a preview-only resource so no preview can read or write the
	// production PDS. Previews get no secrets, so they cannot sign as
	// did:web:rawkode.dev. Durable Objects get a fresh namespace per preview
	// automatically; the binding still has to be declared here.
	previews: {
		vars: _pdsVars

		// Previews do not look resources up by name, so the ids are required.
		d1_databases: [{
			binding:       "ALTERAN_DB"
			database_name: _previewPdsDbName
			database_id:   _previewPdsDbId
		}]

		r2_buckets: [{
			binding:     "ALTERAN_BLOBS"
			bucket_name: "rawkode-dev-pds-preview"
		}]

		kv_namespaces: [{
			binding: "SESSION"
			id:      _previewSessionKvId
		}]

		durable_objects: bindings: [{
			name:       "ALTERAN_SEQUENCER"
			class_name: "Sequencer"
		}]
	}
}

// Applies Alteran's D1 migrations to the shared preview database before
// `wrangler preview` runs. It names the database, and Wrangler finds it.
// See https://developers.cloudflare.com/workers/previews/resources/#d1-migrations
_previewMigrationsWrangler: {
	"$schema":          "./node_modules/wrangler/config-schema.json"
	name:               "rawkode-dev"
	compatibility_date: "2025-09-27"
	d1_databases: [{
		binding:        "ALTERAN_DB"
		database_name:  _previewPdsDbName
		migrations_dir: _alteranMigrations
	}]
}
