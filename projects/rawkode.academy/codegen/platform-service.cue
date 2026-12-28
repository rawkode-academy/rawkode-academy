package codegen

import (
	"encoding/json"
	"list"
	"strings"
	"github.com/cuenv/cuenv/schema"
	gen "github.com/cuenv/cuenv/schema/codegen"
)

// #PlatformService generates a Cloudflare Workers service with GraphQL Federation
#PlatformService: {
	// Service name in kebab-case (e.g., "user-profiles")
	serviceName!: string & =~"^[a-z][a-z0-9-]*$"

	// Prefix for Cloudflare Worker names (default: "platform")
	servicePrefix: string | *"platform"

	// Feature toggles
	includeDataModel:  bool | *true
	includeReadModel:  bool | *true
	includeWriteModel: bool | *false
	includeHttp:       bool | *false
	// Set false for a service whose tests don't pass under bun test yet.
	ciTests: bool | *true
	// Also hand the read model the gateway's verified roles and organisations
	// (context.roles, context.orgs). Only for services that authorise by role.
	forwardGatewayAuth: bool | *false

	// Cloudflare bindings
	bindings: #CloudflareBindings

	// Additional npm dependencies
	additionalDependencies: {[string]: string} | *{}
	additionalDevDependencies: {[string]: string} | *{}

	// Computed values
	_nameParts: strings.Split(serviceName, "-")
	_pascalName: strings.Join([for p in _nameParts {strings.ToTitle(p)}], "")

	// Auto-inject ANALYTICS service binding
	_analyticsBinding: #ServiceBinding & {
		binding: "ANALYTICS"
		service: "rawkode-tools-observability-collector"
	}
	_allServices: list.Concat([[_analyticsBinding], bindings.services])
	_bindings: {
		d1Databases:        bindings.d1Databases
		secretStoreSecrets: bindings.secretStoreSecrets
		kvNamespaces:       bindings.kvNamespaces
		r2Buckets:          bindings.r2Buckets
		workflows:          bindings.workflows
		sendEmail:          bindings.sendEmail
		routes:             bindings.routes
		vars:               bindings.vars
		crons:              bindings.crons
		if bindings.ai != _|_ {
			ai: bindings.ai
		}
		services: _allServices
	}

	// Generate the codegen configuration
	codegen: schema.#Codegen & {
		context: {
			"serviceName":   serviceName
			"servicePrefix": servicePrefix
			"pascalName":    _pascalName
		}

		files: {
			// Core config files - always managed
			"package.json": gen.#JSONFile & {
				mode:    "managed"
				content: json.Indent(json.Marshal(_packageJson), "", "  ")
			}

			"tsconfig.json": gen.#JSONFile & {
				mode:    "managed"
				content: json.Indent(json.Marshal(_tsconfigJson), "", "  ")
			}

			"biome.json": gen.#JSONFile & {
				mode:    "managed"
				content: json.Indent(json.Marshal(_biomeJson), "", "  ")
			}

			"README.md": gen.#MarkdownFile & {
				mode:    "managed"
				content: _readme
			}

			// Data model
			if includeDataModel {
				"drizzle.config.ts": gen.#TypeScriptFile & {
					mode:     "managed"
					language: "typescript"
					content: """
						import type { Config } from "drizzle-kit";

						export default {
							schema: "./data-model/schema.ts",
							out: "./data-model/migrations",
							dialect: "sqlite",
							driver: "d1-http",
						} satisfies Config;
						"""
				}
			}

			// One config per service: cf reads cloudflare.config.ts from the project
			// root and `-m <component>` picks the read-model, write-model or http
			// worker. (cf checks for a wrangler dependency in the config's own
			// directory, so per-component configs would each need a package.json.)
			"cloudflare.config.ts": gen.#TypeScriptFile & {
				mode:    "managed"
				content: _configTs
			}

			// D1 migrations still go through Wrangler: `cf d1 migrations apply` takes
			// a database ID, and these databases are addressed by name. This config
			// holds only what `wrangler d1 migrations apply` reads.
			if _hasMigrations {
				"data-model/wrangler.jsonc": gen.#JSONCFile & {
					mode:    "managed"
					content: json.Indent(json.Marshal(_migrationsWrangler), "", "\t")
				}
			}

			// Read model
			if includeReadModel {
				"read-model/main.ts": gen.#TypeScriptFile & {
					mode:    "managed"
					content: _readModelMainTs
				}

				"read-model/publish.ts": gen.#TypeScriptFile & {
					mode: "managed"
					content: """
						import { writeFileSync } from "node:fs";
						import { printSubgraphSchema } from "@apollo/subgraph";
						import { lexicographicSortSchema } from "graphql";
						import { getSchema } from "./schema";

						const mockEnv = {} as Parameters<typeof getSchema>[0];
						const sdl = printSubgraphSchema(lexicographicSortSchema(getSchema(mockEnv)));
						writeFileSync("./read-model/schema.gql", sdl);
						console.log("Schema written to ./read-model/schema.gql");
						"""
				}
			}

			// Write model
			if includeWriteModel {
				"write-model/main.ts": gen.#TypeScriptFile & {
					mode:    "scaffold"
					content: _writeModelMainTs
				}
			}

			// HTTP service
			if includeHttp {
				"http/main.ts": gen.#TypeScriptFile & {
					mode:    "scaffold"
					content: _httpMainTs
				}

				"http/http-service.ts": gen.#TypeScriptFile & {
					mode:    "scaffold"
					content: _httpServiceTs
				}
			}
		}
	}

	let _t = tasks
	// Tools come from the project's Nix flake runtime (bun, Node 24), which
	// cuenv activates for every task. The cf CLI itself is a workspace
	// dependency, so `bun x cf` runs the version pinned in bun.lock. `cf deploy`
	// reads the service's cloudflare.config.ts; `-m` picks the worker.
	let _cf = "bun x cf"
	let _wranglerMigrate = "bun x wrangler d1 migrations apply DB --remote --config ./data-model/wrangler.jsonc"
	let _ciDeployCommands = [
		if _hasMigrations {_wranglerMigrate},
		if includeReadModel {"\(_cf) deploy -m read-model --no-provision"},
		if includeWriteModel {"\(_cf) deploy -m write-model --no-provision"},
		if includeHttp {"\(_cf) deploy -m http --no-provision"},
	]
	let _ciDryRunCommands = [
		if includeReadModel {"\(_cf) deploy -m read-model --dry-run"},
		if includeWriteModel {"\(_cf) deploy -m write-model --dry-run"},
		if includeHttp {"\(_cf) deploy -m http --dry-run"},
	]
	let _serviceDefinitionInputs = ["env.cue", "service.cue", schema.#ModuleFiles & {paths: ["projects/rawkode.academy/codegen/platform-service.cue"]}]
	let _ciDeployInputSets = [
		_serviceDefinitionInputs,
		if includeDataModel {["data-model/**"]},
		if includeReadModel {["read-model/**"]},
		if includeWriteModel {["write-model/**"]},
		if includeHttp {["http/**"]},
		["package.json"],
	]

	// CI pipeline with workflow_dispatch enabled. Use one named task here so
	// cuenv's affected-task detection has a concrete task with globbed inputs.
	ci: pipelines: {
		default: {
			environment: "production"
			when: {
				branch: ["main"]
				defaultBranch: true
				manual:        true
			}
			tasks: [
				_t.ciDeploy,
			]
		}

		// Pull requests run the service's tests and a deploy dry run (build plus
		// config checks, no upload) without credentials. cuenv only runs the tasks
		// for services whose files the pull request touched.
		pullRequest: {
			when: pullRequest: true
			tasks: [
				if ciTests {_t.ciTest},
				_t.ciDryRun,
			]
		}
	}

	// A service owns migrations when it has a data-model, a "DB" D1 binding, and
	// at least one deployable worker (read-model or http) to apply them through.
	_dbBindings: [for db in _bindings.d1Databases if db.binding == "DB" {db}]
	_hasMigrations: includeDataModel && len(_dbBindings) > 0 && (includeReadModel || includeHttp)

	// Auto-generated deploy tasks based on enabled features. Services that own a
	// D1 schema also get a `migrate` task, ordered before deploy in the pipeline.
	// `hermetic: false` so tasks inherit the activated environment and secrets.
	// `inputs` drive cuenv change-detection: without them the deploy/migrate
	// tasks are never "affected" and CI skips them. data-model/** is shared by
	// the read and write workers (and gates migrations).
	tasks: {
		// Runs the service's bun:test suite; services without a tests/ directory pass.
		ciTest: schema.#Task & {
			description: "service-tests"
			hermetic: false
			dir: from: "caller"
			command: "sh"
			args: ["-c", "[ -d tests ] || exit 0\nbun test"]
			inputs: list.Concat([list.Concat(_ciDeployInputSets), ["tests/**"]])
		}

		ciDeploy: schema.#Task & {
			hermetic: false
			dir: from: "caller"
			command: "sh"
			args: ["-c", strings.Join(_ciDeployCommands, "\n")]
			inputs: list.Concat(_ciDeployInputSets)
		}

		ciDryRun: schema.#Task & {
			description: "deploy-dry-run"
			hermetic:    false
			dir: from: "caller"
			command: "sh"
			args: ["-c", strings.Join(_ciDryRunCommands, "\n")]
			inputs: list.Concat(_ciDeployInputSets)
		}

		if _hasMigrations {
			migrate: schema.#Task & {
				hermetic: false
				dir: from: "caller"
				command: "sh"
				args: ["-c", _wranglerMigrate]
				inputs: list.Concat([_serviceDefinitionInputs, ["data-model/**"]])
			}
		}

		deploy: {
			type: "group"

			if includeReadModel {
				read: schema.#Task & {
					hermetic: false
					dir: from: "caller"
					command: "sh"
					args: ["-c", "\(_cf) deploy -m read-model --no-provision"]
					inputs: list.Concat([_serviceDefinitionInputs, ["read-model/**", "data-model/**", "package.json"]])
				}
			}
			if includeWriteModel {
				write: schema.#Task & {
					hermetic: false
					dir: from: "caller"
					command: "sh"
					args: ["-c", "\(_cf) deploy -m write-model --no-provision"]
					inputs: list.Concat([_serviceDefinitionInputs, ["write-model/**", "data-model/**", "package.json"]])
				}
			}
			if includeHttp {
				http: schema.#Task & {
					hermetic: false
					dir: from: "caller"
					command: "sh"
					args: ["-c", "\(_cf) deploy -m http --no-provision"]
					inputs: list.Concat([_serviceDefinitionInputs, ["http/**", "data-model/**", "package.json"]])
				}
			}
		}
	}

	// ========================================================================
	// Package.json
	// ========================================================================

	_packageJson: {
		name:    serviceName
		private: true
		type:    "module"
		dependencies: {
			if includeDataModel {
				"@paralleldrive/cuid2":  "^2.2.2"
				"@sindresorhus/slugify": "^2.2.1"
				"drizzle-kit":           "^0.30.6"
				"drizzle-orm":           "^0.38.4"
				"drizzle-zod":           "^0.6.1"
				"zod":                   "^3.24.3"
			}
			if includeReadModel {
				"@apollo/subgraph":          "^2.10.2"
				"@graphql-tools/utils":      "^10.8.6"
				"@pothos/core":              "^4.6.0"
				"@pothos/plugin-directives": "^4.2.0"
				"@pothos/plugin-drizzle":    "^0.8.1"
				"@pothos/plugin-federation": "^4.3.2"
				"graphql":                   "^16.10.0"
				"graphql-scalars":           "^1.24.2"
				"graphql-yoga":              "^5.13.4"
			}
			if includeWriteModel {
				"hono": "^4.8.3"
			}
			for k, v in additionalDependencies {
				"\(k)": v
			}
		}
		devDependencies: {
			"@biomejs/biome":            "^1.9.4"
			"@cloudflare/workers-types": "^4.20250426.0"
			"@types/bun":                "^1.4.4"
			"@types/node":               "^22.15.2"
			"vitest":                    "^4.1.8"
			"cf":                        "^1.1.0"
			"wrangler":                  "^4.163.0"
			for k, v in additionalDevDependencies {
				"\(k)": v
			}
		}
	}

	// ========================================================================
	// Config files
	// ========================================================================

	_tsconfigJson: {
		compilerOptions: {
			lib: ["ESNext"]
			target:                           "ESNext"
			module:                           "NodeNext"
			moduleDetection:                  "force"
			jsx:                              "react-jsx"
			allowJs:                          true
			moduleResolution:                 "nodenext"
			allowImportingTsExtensions:       true
			verbatimModuleSyntax:             true
			noEmit:                           true
			skipLibCheck:                     true
			strict:                           true
			noFallthroughCasesInSwitch:       true
			forceConsistentCasingInFileNames: true
		}
		fileNames: []
		errors: []
	}

	_biomeJson: {
		"$schema": "./node_modules/@biomejs/biome/configuration_schema.json"
		vcs: {
			enabled:       true
			clientKind:    "git"
			useIgnoreFile: true
		}
		formatter: {
			enabled:         true
			useEditorconfig: true
			indentStyle:     "tab"
			indentWidth:     2
		}
		linter: {
			enabled: true
			rules: recommended: true
		}
		javascript: formatter: quoteStyle: "double"
		assist: {
			enabled: true
			actions: source: organizeImports: "on"
		}
	}

	// List of enabled components for README
	_components: strings.Join([
		if includeDataModel {"data-model"},
		if includeReadModel {"read-model"},
		if includeWriteModel {"write-model"},
		if includeHttp {"http"},
	], ", ")

	_readme: """
		# \(serviceName)

		A platform service for the Rawkode Academy.

		## Components

		This service includes: \(_components)

		## Development

		```bash
		# Install dependencies
		bun install

		# Run development server (read-model)
		bun x cf dev -m read-model

		# Generate database migrations
		bunx drizzle-kit generate

		# Apply migrations
		bun x wrangler d1 migrations apply DB --local --config ./data-model/wrangler.jsonc
		```

		## Deployment

		```bash
		bun x cf deploy -m read-model
		```
		"""

	// ========================================================================
	// cloudflare.config.ts (cf CLI)
	// ========================================================================

	// One cloudflare.config.ts per service. Binding values are the plain objects
	// cf's `bindings.*` helpers return, so the file needs only defineConfig. The
	// mode (`cf deploy -m read-model`) selects which worker the service builds.
	_workerModes: {
		if includeReadModel {"read-model": _readModelWorker}
		if includeWriteModel {"write-model": _writeModelWorker}
		if includeHttp {"http": _httpWorker}
	}
	_modeCases: [for m, w in _workerModes {
		"\tcase \"\(m)\":\n\t\treturn \(strings.Replace(json.Indent(json.Marshal({worker: w}), "", "\t"), "\n", "\n\t", -1));"
	}]
	_configTs: """
		// Generated by cuenv codegen (projects/rawkode.academy/codegen/platform-service.cue). Do not edit.
		// Select the worker with the mode: cf build|deploy -m \(strings.Join([for m, _ in _workerModes {m}], "|")).
		import { defineConfig } from "cf/config";

		export default defineConfig(({ mode }) => {
			switch (mode) {
		\(strings.Join(_modeCases, "\n"))
			default:
				throw new Error(`Unknown mode "${mode}"; use \(strings.Join([for m, _ in _workerModes {m}], ", "))`);
			}
		});

		"""

	_domains: [for r in _bindings.routes if r.customDomain != _|_ if r.customDomain {r.pattern}]
	_fetchTriggers: [for r in _bindings.routes if r.customDomain == _|_ || !r.customDomain {
		type:    "fetch"
		pattern: r.pattern
		if r.zoneName != _|_ {
			zone: r.zoneName
		}
	}]
	_cronTriggers: [for c in _bindings.crons {
		type:     "scheduled"
		schedule: c
	}]
	_triggers: list.Concat([_cronTriggers, _fetchTriggers])

	_baseWorker: {
		compatibilityDate:  "2025-04-05"
		compatibilityFlags: ["nodejs_compat"]
		// Platform workers are reached through service bindings only. They trust
		// the identity headers the gateway sets, so they must have no public
		// address of their own.
		workersDev:         false
		previewUrls:        false
		placement: mode: "smart"
		observability: {
			enabled:         true
			headSamplingRate: 1
			traces: {
				enabled: true
				destinations: ["grafana-traces"]
			}
			logs: {
				enabled:         true
				invocationLogs:  true
				headSamplingRate: 1
				destinations: ["grafana-logs"]
			}
		}

		if len(_domains) > 0 {
			domains: _domains
		}
		if len(_triggers) > 0 {
			triggers: _triggers
		}

		// Workflows are intentionally NOT bound in the shared base. A Cloudflare
		// Workflow can only be owned by a single worker, and in our CQRS layout
		// the write-model owns and invokes them (read models never mutate). The
		// binding is emitted only when _writeModelWorker sets _ownsWorkflows. They
		// are declared here, in the single env/exports comprehension, rather than
		// unified in from the write model: CUE (closed definitions) rejects
		// merging two structs of dynamic fields.
		_ownsWorkflows: bool | *false
		if _ownsWorkflows && len(_bindings.workflows) > 0 {
			exports: {
				for wf in _bindings.workflows {
					(wf.className): {type: "workflow", name: wf.name}
				}
			}
		}
		env: {
			if _ownsWorkflows {
				for wf in _bindings.workflows {
					(wf.binding): {
						type:       "workflow"
						name:       wf.name
						worker:     wf.scriptName | *_writeModelWorkerName
						exportName: wf.className
					}
				}
			}
			for db in _bindings.d1Databases {
				(db.binding): {
					type: "d1"
					name: db.databaseName
					if db.databaseId != _|_ {
						id: db.databaseId
					}
				}
			}
			for kv in _bindings.kvNamespaces {
				(kv.binding): {type: "kv", id: kv.id}
			}
			for bucket in _bindings.r2Buckets {
				(bucket.binding): {type: "r2", name: bucket.bucketName}
			}
			for svc in _bindings.services {
				(svc.binding): {type: "worker", worker: svc.service}
			}
			for email in _bindings.sendEmail {
				(email.name): {
					type: "send-email"
					if email.destinationAddress != _|_ {
						destinationAddress: email.destinationAddress
					}
					if email.allowedDestinationAddresses != _|_ {
						allowedDestinationAddresses: email.allowedDestinationAddresses
					}
				}
			}
			for secret in _bindings.secretStoreSecrets {
				(secret.binding): {
					type:       "secrets-store-secret"
					storeId:    secret.storeId
					secretName: secret.secretName
				}
			}
			for k, v in _bindings.vars {
				(k): {type: "text", value: v}
			}
			if _bindings.ai != _|_ {
				(_bindings.ai.binding): {type: "ai"}
			}
		}
	}

	_readModelWorker: _baseWorker & {
		name:       "\(servicePrefix)-\(serviceName)-read-model"
		entrypoint: "./read-model/main.ts"
	}

	// The write-model is the sole owner of any Workflows. Read models never
	// mutate, so they neither bind nor export workflow classes.
	_writeModelWorkerName: "\(servicePrefix)-\(serviceName)-write-model"
	_writeModelWorker: _baseWorker & {
		name:       _writeModelWorkerName
		entrypoint: "./write-model/main.ts"
		_ownsWorkflows: true
	}

	_httpWorker: _baseWorker & {
		name:       "\(servicePrefix)-\(serviceName)-rpc"
		entrypoint: "./http/main.ts"
	}

	// Migrations-only Wrangler config (see data-model/wrangler.jsonc above).
	_migrationsWrangler: {
		name:               "\(servicePrefix)-\(serviceName)-migrations"
		compatibility_date: "2025-04-05"
		d1_databases: [for db in _dbBindings {
			binding:        db.binding
			database_name:  db.databaseName
			if db.databaseId != _|_ {
				database_id: db.databaseId
			}
			migrations_dir: "./migrations"
		}]
	}

	// ========================================================================
	// TypeScript files
	// ========================================================================

	// Base Env bindings shared by every worker. Workflows are deliberately
	// excluded here: only the write-model owns them (see _writeEnvInterface).
	_envBindings: [
		for db in _bindings.d1Databases {"\(db.binding): D1Database;"},
		for secret in _bindings.secretStoreSecrets {"\(secret.binding): SecretsStoreSecret;"},
		for kv in _bindings.kvNamespaces {"\(kv.binding): KVNamespace;"},
		for bucket in _bindings.r2Buckets {"\(bucket.binding): R2Bucket;"},
		for svc in _bindings.services {"\(svc.binding): Service;"},
		if _bindings.ai != _|_ {"\(_bindings.ai.binding): Ai;"},
		for k, _ in _bindings.vars {"\(k): string;"},
	]

	// Env for read-model/http: no workflow bindings. list.Concat materializes the
	// comprehension list into a concrete [...string]; passing _envBindings straight
	// to strings.Join leaves it non-concrete (vars is an open struct).
	_envInterface: strings.Join(list.Concat([_envBindings]), "\n\t")

	// Env for the write-model: base bindings plus the Workflow handles it owns.
	_workflowEnvBindings: [for wf in _bindings.workflows {"\(wf.binding): Workflow;"}]
	_writeEnvInterface: strings.Join(list.Concat([_envBindings, _workflowEnvBindings]), "\n\t")

	// Workflow class re-exports for write-model/main.ts. The owning worker must
	// export each Workflow class referenced by its Workflow export.
	_writeWorkflowExports: strings.Join([
		for wf in _bindings.workflows {"export { \(wf.className) } from \"./\(wf.binding)\";"},
	], "\n")

	_gatewayAuthContext: string | *""
	if forwardGatewayAuth {
		_gatewayAuthContext: "\n" + """
			\t\t\t\t\tusername: request.headers.get("X-Gateway-User-Username"),
			\t\t\t\t\troles: (request.headers.get("X-Gateway-Roles") ?? "").split(",").filter(Boolean),
			\t\t\t\t\torgs: JSON.parse(request.headers.get("X-Gateway-Orgs") ?? "[]") as { id: string; role: string }[],
			"""
	}

	_readModelMainTs: """
		import { createYoga } from "graphql-yoga";
		import { getSchema } from "./schema";

		export interface Env {
			\(_envInterface)
		}

		// Building the schema costs more than most queries, and every federated
		// hop pays it, so build it once per isolate rather than per request.
		let yoga: ReturnType<typeof createYoga> | undefined;
		let yogaEnv: Env | undefined;

		export default {
			fetch(request: Request, env: Env, ctx: ExecutionContext) {
				if (!yoga || yogaEnv !== env) {
					yogaEnv = env;
					yoga = createYoga({
						schema: getSchema(env),
						graphqlEndpoint: "/",
						context: ({ request }) => ({
							// The gateway forwards the authenticated member id for
							// per-user participation queries.
							userId: request.headers.get("X-Gateway-User-Id"),\(_gatewayAuthContext)
						}),
					});
				}

				return yoga.fetch(request, env, ctx);
			},
		};
		"""

	_httpMainTs: """
		import { \(_pascalName) } from "./http-service.js";

		export interface Env {
			\(_envInterface)
		}

		export default \(_pascalName);
		"""

	_httpServiceTs: """
		import { WorkerEntrypoint } from "cloudflare:workers";
		import type { Env } from "./main.js";

		export class \(_pascalName) extends WorkerEntrypoint<Env> {
			async fetch(request: Request): Promise<Response> {
				if (new URL(request.url).pathname === "/health") {
					return new Response("ok", { headers: { "Content-Type": "text/plain" } });
				}

				return new Response("Not Found", { status: 404 });
			}

			// Add your HTTP methods here
		}
		"""

	_writeModelMainTs: """
		import { WorkerEntrypoint } from "cloudflare:workers";
		\(_writeWorkflowExports)

		export interface Env {
			\(_writeEnvInterface)
		}

		export class \(_pascalName)WriteModel extends WorkerEntrypoint<Env> {
			async fetch(request: Request): Promise<Response> {
				return new Response("Not Found", { status: 404 });
			}

			// Add your workflow handlers here
		}

		export default \(_pascalName)WriteModel;
		"""
}

// ============================================================================
// Cloudflare Bindings Types
// ============================================================================

#CloudflareBindings: {
	d1Databases: [...#D1DatabaseBinding] | *[]
	secretStoreSecrets: [...#SecretStoreSecretBinding] | *[]
	kvNamespaces: [...#KVNamespaceBinding] | *[]
	r2Buckets: [...#R2BucketBinding] | *[]
	services: [...#ServiceBinding] | *[]
	workflows: [...#WorkflowBinding] | *[]
	sendEmail: [...#SendEmailBinding] | *[]
	routes: [...#RouteBinding] | *[]
	ai?: #AiBinding
	vars: {[string]: string} | *{}
	crons: [...string] | *[]
}

#D1DatabaseBinding: {
	binding!:       string
	databaseName!:  string
	// Required: databases are provisioned as code (infrastructure/platform-
	// databases) and deploys run `cf deploy --no-provision`, which fails on a
	// binding without an id instead of letting cf create a database.
	databaseId!:    string
	migrationsDir?: string
}

#SecretStoreSecretBinding: {
	binding!:    string
	storeId!:    string
	secretName!: string
}

#KVNamespaceBinding: {
	binding!: string
	id!:      string
}

#R2BucketBinding: {
	binding!:    string
	bucketName!: string
}

#ServiceBinding: {
	binding!: string
	service!: string
}

#WorkflowBinding: {
	binding!:    string
	name!:       string
	className!:  string
	scriptName?: string
}

#SendEmailBinding: {
	name!:               string
	destinationAddress?: string
	allowedDestinationAddresses?: [...string]
}

#RouteBinding: {
	pattern!:      string
	customDomain?: bool
	zoneName?:     string
}

#AiBinding: {
	binding!: string
}
