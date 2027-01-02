package cuenv

import (
	"encoding/json"
	"list"

	"github.com/cuenv/cuenv/schema"
	"registry.terraform.io/cloudflare/cloudflare:cloudflare_provider"
	"registry.terraform.io/dnsimple/dnsimple:dnsimple_provider"
	"registry.terraform.io/infisical/infisical:infisical_provider"
	"registry.terraform.io/integrations/github:github_provider"
	account_token "registry.terraform.io/cloudflare/cloudflare/resources/cloudflare_account_token"
	permission_groups "registry.terraform.io/cloudflare/cloudflare/data/cloudflare_account_api_token_permission_groups_list"
	"registry.terraform.io/dnsimple/dnsimple/resources/dnsimple_domain_delegation"
	github_actions_variable "registry.terraform.io/integrations/github/resources/github_actions_variable"
	github_repository_environment "registry.terraform.io/integrations/github/resources/github_repository_environment"
	github_repository_environment_deployment_policy "registry.terraform.io/integrations/github/resources/github_repository_environment_deployment_policy"
	infisical_identity_jwt_auth "registry.terraform.io/infisical/infisical/resources/infisical_identity_jwt_auth"
	infisical_identity_oidc_auth "registry.terraform.io/infisical/infisical/resources/infisical_identity_oidc_auth"
	infisical_project_role "registry.terraform.io/infisical/infisical/resources/infisical_project_role"
	infisical_project_scoped_identity "registry.terraform.io/infisical/infisical/resources/infisical_project_scoped_identity"
	infisical_secret "registry.terraform.io/infisical/infisical/resources/infisical_secret"
	infisical_secret_folder "registry.terraform.io/infisical/infisical/resources/infisical_secret_folder"
)

// What CI needs before it can run infrastructure, and nothing more:
//
// - github-read-write, the Infisical identity GitHub Actions infrastructure
//   applies log in as. Its login only works from an apply workflow on main, in
//   the `infrastructure` GitHub environment, where a reviewer approves each run.
//   It reads the github-read-write Cloudflare token (CLOUDFLARE_ROOT_TOKEN)
//   and the state bucket credentials.
// - tartan-read-write, the Infisical identity Tartan infrastructure applies
//   log in as via OIDC Auth on main, in the approval-gated `infrastructure`
//   environment. It shares `read_write_role` so existing GitHub Actions stacks
//   keep using github-read-write untouched until retired.
// - github-read-only, the identity for infrastructure plans. It reads
//   /infrastructure/github-read-only: a Cloudflare token and a state key
//   that can only read. It also reads the folders projects' infrastructure
//   writes secrets into, except Tartan's. No CI job can log in as it now.
// - tartan-read-only, the Infisical identity Tartan `infrastructure-plan`
//   pipelines log in as via OIDC Auth from trusted branch pushes in the
//   `infrastructure-plan` environment. It shares `read_only_role` (which
//   reads /infrastructure/github-read-only and every stack's secret folder
//   except Tartan's /projects/tartan) and pins `repository_id`,
//   `environment: "infrastructure-plan"`, and `pipeline: "infrastructure-plan"`.
// - github-actions, the identity deploys on main log in as, in the
//   `production` GitHub environment. It reads project secrets only.
// - sough-release, dern-release, slog-release and tartan-release, the
//   identities those apps' releases log in as, from their own repositories on
//   Tartan. Each reads its app's folder and no other.
// - eloquawk-release, flipper-release, chinstrap-release and
//   rockhopper-release, the identities the Korora Tech websites' deploys log
//   in as. They read the Workers token and nothing else.
//
// Trusted branch `infrastructure-plan` runs use tartan-read-only; every other
// pull request job gets no identity and no secrets. Only main can enter the
// `infrastructure` environment. Tartan's main takes pull requests only, and
// its mirror moves GitHub's.
//
// github-actions trusts two CIs: GitHub Actions over OIDC Auth, and Tartan over
// JWT Auth, because an identity holds one configuration of each kind. The
// GitHub half goes once the deploys have moved to Tartan. github-read-write
// trusts GitHub Actions only, tartan-read-write and tartan-read-only trust
// Tartan OIDC only, and the releases trust Tartan only.
//
// The DNSimple delegations live here too. DNSimple has no read-only tokens,
// so its token stays in 1Password and only this project, run by hand, holds
// it.

_account: env.CLOUDFLARE_ACCOUNT_ID

_infisical: {
	projectId:   "6575a392d7a5ef0555ade86b"
	environment: "production"
}

// Secret paths mirror the repository layout, with dots in directory names
// written as dashes (Infisical folder names allow no dots).
// BASIN_SQL_TOKEN is written to each project that reads it, by the
// collector's infrastructure.cue.
_projectSecretPaths: {
	collector: "/projects/rawkode-tools/observability-collector"
	// The telemetry lake's catalog and read tokens, written by its own infrastructure.cue.
	telemetryCollector: "/projects/rawkode-tools/telemetry-collector"
	// Read/write R2 S3 credentials for rawkode-telemetry-symbols (source maps and native .sym tables).
	telemetrySymbols: "/projects/rawkode-tools/telemetry-symbols"
	mcp:              "/projects/rawkode-tools/mcp"
	website:          "/projects/rawkode-academy/website"
	youtube:          "/projects/rawkode-academy/platform/youtube-control"
	// Write credential for the YouTube metadata sync; separate from youtube-control's read-only one.
	youtubeSync: "/projects/rawkode-academy/platform/youtube-sync"
	// The partner portal's S3 credentials for its private drafts bucket.
	collab: "/projects/collab-rawkode-academy"
	// Tartan's old Fly.io deploy. Nothing reads it any more.
	codeRawkodeAcademy: "/projects/code-rawkode-academy"
	// Sough's Android upload keystore and Play publisher service account (set by hand).
	sough: "/projects/sough"
	// What several projects' deploys share. Only deploys on main read it. The cache token isn't in
	// the website's folder, because the role for plans reads that one.
	deploys: "/projects/deploys"
	// Holds nothing secret: a job reads it to show that its login works.
	loginCheck: "/projects/login-check"
	// Dern's Android upload keystore and Play publisher service account (set by hand).
	dern: "/projects/dern"
	// Slog's Android upload key is managed outside bootstrap.
	slog: "/projects/slog"
}
// Tartan's own credentials. The cluster reads them and infrastructure/tartan writes them. Not in
// _projectSecretPaths, because no deploy uses them.
_tartanSecretPath: "/projects/tartan"

// Every folder the collector's infrastructure writes BASIN_SQL_TOKEN into
// (youtube-control's verify tasks query Basin too).
_basinWritePaths: [_projectSecretPaths.collector, _projectSecretPaths.mcp, _projectSecretPaths.website, _projectSecretPaths.youtube]
// Every folder a project's infrastructure writes secrets into.
_infrastructureWritePaths: list.Concat([_basinWritePaths, [_projectSecretPaths.collab, _tartanSecretPath, _projectSecretPaths.telemetryCollector, _projectSecretPaths.telemetrySymbols]])
// What a plan reads of those: Tartan's are for applies only.
_infrastructureReadPaths: list.Concat([_basinWritePaths, [_projectSecretPaths.collab, _projectSecretPaths.telemetryCollector, _projectSecretPaths.telemetrySymbols]])

_github: {
	issuer:     "https://token.actions.githubusercontent.com"
	owner:      "rawkode-academy"
	repository: "rawkode-academy"
	repo:       "\(owner)/\(repository)"
	// IDs survive a rename; a recreated repository with the same name gets
	// new ones.
	repositoryId: "464263102"
	ownerId:      "88555011"
	// The audience GitHub issues when a job doesn't request one.
	audience: "https://github.com/rawkode-academy"
	// The GitHub environment deploys run in, and the one infrastructure
	// applies run in.
	deployEnvironment:         "production"
	infrastructureEnvironment: "infrastructure"
	// The one infrastructure plans on pull requests run in.
	planEnvironment: "infrastructure-plan"
	// Who approves infrastructure applies: github.com/rawkode, by id.
	reviewerId: 145816
}

// The forge signs a token for each CI job, which says what the job is. It adds
// `environment` only after the Environments rules in the root tartan.cue let
// the run start, so those rules decide who may be a deploy here.
_tartan: {
	issuer: "https://code.rawkode.academy"
	jwks:   "\(issuer)/-/oidc/jwks.json"
	// The repository's id, which survives a rename and is never used again.
	repositoryId: "01m9rnqh7xpjn7v7rm8d6a8tsp"
	// Apps with a repository of their own, and the folder each one's release reads.
	apps: {
		sough: {title: "Sough", repositoryId: "01mam6v8q8zcw14sj4xg6ewd9k", folder: _projectSecretPaths.sough}
		dern:  {title: "Dern", repositoryId: "01mam6vqbmsrwrbhzed2yszshz", folder: _projectSecretPaths.dern}
		slog:  {title: "Slog", repositoryId: "01maprnx9wcrxx6rd30cc1zzp8", folder: _projectSecretPaths.slog}
		// The token that publishes to ghcr.io, set by hand because only GitHub's website makes one.
		// Not in _projectSecretPaths, so this repository's own deploys can't read it, and not in
		// the forge's folder, so a release can't read the forge's keys.
		tartan: {title: "Tartan", repositoryId: "01marzzawcvsqxgfnvg8kacy47", folder: "/projects/tartan-release"}
		// Korora Tech's websites on Tartan, deployed with the Workers token. They share one folder that
		// holds that token and nothing else, so a deploy can't read the cache invalidation token.
		eloquawk:   {title: "Eloquawk", repositoryId: "01majcr7he0gk2cavg4xxem2sd", folder: "/projects/korora-deploys"}
		flipper:    {title: "Flipper", repositoryId: "01majcrjb2yyh46wpp3d6h3a6x", folder: "/projects/korora-deploys"}
		chinstrap:  {title: "Chinstrap", repositoryId: "01majcqv776h3mzg57xdvxsd2b", folder: "/projects/korora-deploys"}
		rockhopper: {title: "Rockhopper", repositoryId: "01m9h4xz7fb5vnqwzcft0gewt8", folder: "/projects/korora-deploys"}
	}
	// cuenv asks for a token meant for the Infisical API it logs in to.
	audience: "https://app.infisical.com"
}

// How an identity trusts Tartan's jobs: this repository's, unless it names
// another. Each one adds its environment and ref.
_tartanLogin: infisical_identity_jwt_auth.#Resource & {
	configuration: {
		configuration_type: "jwks"
		jwks_url:           _tartan.jwks
		bound_issuer:       _tartan.issuer
		bound_audiences:    [_tartan.audience]
		bound_claims: repository_id: string | *_tartan.repositoryId
		access_token_ttl:     3600
		access_token_max_ttl: 3600
	}
}

// Cloudflare API token permission groups, looked up by name so no ID is
// hardcoded. A lookup that matches nothing fails the plan.
_permissionNames: {
	workersR2StorageBucketItemWrite: "Workers R2 Storage Bucket Item Write"
	workersR2StorageBucketItemRead:  "Workers R2 Storage Bucket Item Read"
	zoneRead:                        "Zone Read"
	zoneSettingsRead:                "Zone Settings Read"
	dNSRead:                         "DNS Read"
	sSLandCertificatesRead:          "SSL and Certificates Read"
	botManagementRead:               "Bot Management Read"
	workersR2StorageRead:            "Workers R2 Storage Read"
	workersR2DataCatalogRead:        "Workers R2 Data Catalog Read"
	pipelinesRead:                   "Pipelines Read"
	accountAPITokensRead:            "Account API Tokens Read"
	massURLRedirectsRead:            "Mass URL Redirects Read"
	dynamicURLRedirectsRead:         "Dynamic URL Redirects Read"
	secretsStoreRead:                "Secrets Store Read"
	d1Read:                          "D1 Read"
	workersScriptsRead:              "Workers Scripts Read"
	turnstileSitesRead:              "Turnstile Sites Read"
	zoneWAFRead:                     "Zone WAF Read"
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

_stateBucket: "cuenv-state"

infrastructure: {
	state: s3: {
		bucket:          _stateBucket
		region:          "auto"
		endpoint:        "https://0aeb879de8e3cdde5fb3d413025222ce.r2.cloudflarestorage.com"
		accessKeyId:     schema.#OnePasswordRef & {ref: "op://sa.rawkode.academy/cuenv-state/username"}
		secretAccessKey: schema.#OnePasswordRef & {ref: "op://sa.rawkode.academy/cuenv-state/password"}
	}

	providers: {
		cloudflare: cloudflare_provider.#Provider
		// The token comes from GITHUB_TOKEN in env.cue.
		github: github_provider.#Provider & {
			configuration: owner: _github.owner
		}
		// The token comes from DNSIMPLE_TOKEN in env.cue.
		dnsimple: dnsimple_provider.#Provider & {
			configuration: account: "126046"
		}
		// Universal Auth: the client ID and secret come from env.cue.
		infisical: infisical_provider.#Provider & {
			configuration: {
				host: "https://app.infisical.com"
				auth: universal: {}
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
	}

	resources: {
		// Domains registered with DNSimple, delegated to the name servers
		// Cloudflare assigns every zone in the account. infrastructure/dns
		// manages their zones.
		// The names infrastructure/dns gave them, so imports keep their address.
		for slug, registered in {"rawko-de": "rawko.de", "rawkode-link": "rawkode.link"} {
			"\(slug)_delegation": dnsimple_domain_delegation.#Resource & {
				configuration: {
					domain:       registered
					name_servers: ["curt.ns.cloudflare.com", "miki.ns.cloudflare.com"]
				}
			}
		}

		// For deploys on main. No infrastructure credentials: those need a
		// reviewed apply.
		ci_role: infisical_project_role.#Resource & {
			configuration: {
				project_id: _infisical.projectId
				name:       "CI"
				slug:       "ci"
				permissions_v2: [
					// Each project's deploy reads its own folder.
					for _name, path in _projectSecretPaths {
						subject: "secrets"
						action:  ["describeSecret", "readValue"]
						conditions: json.Marshal({
							environment: "$eq": _infisical.environment
							secretPath: "$eq":  path
						})
					},
				]
			}
		}

		ci_identity: infisical_project_scoped_identity.#Resource & {
			configuration: {
				project_id: _infisical.projectId
				name:       "github-actions"
				roles:      [{role_slug: infrastructure.resources.ci_role.outputs.slug}]
			}
		}

		ci_oidc_login: infisical_identity_oidc_auth.#Resource & {
			configuration: {
				identity_id:        infrastructure.resources.ci_identity.outputs.id
				oidc_discovery_url: _github.issuer
				bound_issuer:       _github.issuer
				bound_audiences:    [_github.audience]
				// Claims rather than a subject, because a job in a GitHub environment
				// has that environment as its subject instead of its branch.
				// Infisical splits each value on commas and matches any part.
				bound_claims: {
					repository:          _github.repo
					repository_id:       _github.repositoryId
					repository_owner_id: _github.ownerId
					ref:                 "refs/heads/main"
					environment:         _github.deployEnvironment
					event_name:          "push,workflow_dispatch"
				}
				access_token_ttl:     3600
				access_token_max_ttl: 3600
			}
		}

		ci_tartan_login: _tartanLogin & {
			configuration: {
				identity_id: infrastructure.resources.ci_identity.outputs.id
				bound_claims: {
					ref:         "refs/heads/main"
					environment: _github.deployEnvironment
				}
			}
		}

		// For the apps' releases, each from its own repository.
		for app, about in _tartan.apps {
			"\(app)_role": infisical_project_role.#Resource & {
				configuration: {
					project_id: _infisical.projectId
					name:       "\(about.title) release"
					slug:       "\(app)-release"
					permissions_v2: [{
						subject: "secrets"
						action:  ["describeSecret", "readValue"]
						conditions: json.Marshal({
							environment: "$eq": _infisical.environment
							secretPath: "$eq":  about.folder
						})
					}]
				}
			}

			"\(app)_identity": infisical_project_scoped_identity.#Resource & {
				configuration: {
					project_id: _infisical.projectId
					name:       "\(app)-release"
					roles:      [{role_slug: infrastructure.resources["\(app)_role"].outputs.slug}]
				}
			}

			"\(app)_tartan_login": _tartanLogin & {
				configuration: {
					identity_id: infrastructure.resources["\(app)_identity"].outputs.id
					bound_claims: {
						repository_id: about.repositoryId
						ref:           "refs/heads/main"
						environment:   _github.deployEnvironment
					}
				}
			}
		}

		// The tokens infrastructure runs with, for reviewed applies only.
		read_write_role: infisical_project_role.#Resource & {
			configuration: {
				project_id: _infisical.projectId
				name:       "github-read-write"
				slug:       "github-read-write"
				permissions_v2: [
					// The Cloudflare token and the state credentials.
					{
						subject: "secrets"
						action:  ["describeSecret", "readValue"]
						conditions: json.Marshal({
							environment: "$eq": _infisical.environment
							secretPath: "$eq":  "/infrastructure"
						})
					},
					for path in _infrastructureWritePaths {
						subject: "secrets"
						action:  ["describeSecret", "readValue", "create", "edit", "delete"]
						conditions: json.Marshal({
							environment: "$eq": _infisical.environment
							secretPath: "$eq":  path
						})
					},
				]
			}
		}

		read_write_identity: infisical_project_scoped_identity.#Resource & {
			configuration: {
				project_id: _infisical.projectId
				name:       "github-read-write"
				roles:      [{role_slug: infrastructure.resources.read_write_role.outputs.slug}]
			}
		}

		// Only an apply workflow on main, in the `infrastructure` environment,
		// can log in. Pull requests,
		// pull_request_target and workflow_run runs can't: their event,
		// environment or ref doesn't match.
		read_write_oidc_login: infisical_identity_oidc_auth.#Resource & {
			configuration: {
				identity_id:        infrastructure.resources.read_write_identity.outputs.id
				oidc_discovery_url: _github.issuer
				bound_issuer:       _github.issuer
				bound_audiences:    [_github.audience]
				bound_claims: {
					repository:          _github.repo
					repository_id:       _github.repositoryId
					repository_owner_id: _github.ownerId
					ref:                 "refs/heads/main"
					environment:         _github.infrastructureEnvironment
					event_name:          "push,workflow_dispatch"
					workflow_ref:        "\(_github.repo)/.github/workflows/*-infrastructure-apply.yml@refs/heads/main"
				}
				access_token_ttl:     3600
				access_token_max_ttl: 3600
			}
		}

		// Separate identity for Tartan infrastructure applies on main. Infisical
		// allows one OIDC Auth configuration per identity, and both cuenv's
		// Infisical secret resolver and the Infisical Terraform provider log in
		// through OIDC Auth (INFISICAL_AUTH_JWT + INFISICAL_MACHINE_IDENTITY_ID).
		// Its non-secret UUID is exposed via `tartan_read_write_identity.outputs.id`
		// in cuenv state (`cuenv infrastructure state pull --path infrastructure/bootstrap`),
		// matching the Tartan-only release identities above (cuenv's #Infrastructure
		// schema has no top-level outputs block, and Tartan jobs do not use GitHub
		// Actions repository variables).
		tartan_read_write_identity: infisical_project_scoped_identity.#Resource & {
			configuration: {
				project_id: _infisical.projectId
				name:       "tartan-read-write"
				roles:      [{role_slug: infrastructure.resources.read_write_role.outputs.slug}]
			}
		}

		// Only a Tartan run on main that passed the `infrastructure` environment
		// approval gate in tartan.cue receives the `environment: "infrastructure"`
		// claim and may log in here.
		tartan_read_write_oidc_login: infisical_identity_oidc_auth.#Resource & {
			configuration: {
				identity_id:        infrastructure.resources.tartan_read_write_identity.outputs.id
				oidc_discovery_url: _tartan.issuer
				bound_issuer:       _tartan.issuer
				bound_audiences:    [_tartan.audience]
				bound_claims: {
					repository_id: _tartan.repositoryId
					ref:           "refs/heads/main"
					environment:   _github.infrastructureEnvironment
				}
				access_token_ttl:     3600
				access_token_max_ttl: 3600
			}
		}

		// What a plan may read. Nothing here can change Cloudflare or the state.
		read_only_role: infisical_project_role.#Resource & {
			configuration: {
				project_id: _infisical.projectId
				name:       "github-read-only"
				slug:       "github-read-only"
				permissions_v2: [
					{
						subject: "secrets"
						action:  ["describeSecret", "readValue"]
						conditions: json.Marshal({
							environment: "$eq": _infisical.environment
							secretPath: "$eq":  "/infrastructure/github-read-only"
						})
					},
					for path in _infrastructureReadPaths {
						subject: "secrets"
						action:  ["describeSecret", "readValue"]
						conditions: json.Marshal({
							environment: "$eq": _infisical.environment
							secretPath: "$eq":  path
						})
					},
				]
			}
		}

		read_only_identity: infisical_project_scoped_identity.#Resource & {
			configuration: {
				project_id: _infisical.projectId
				name:       "github-read-only"
				roles:      [{role_slug: infrastructure.resources.read_only_role.outputs.slug}]
			}
		}

		// Separate identity for Tartan infrastructure plans on trusted branches.
		// Infisical allows one OIDC Auth configuration per identity, and both
		// cuenv's Infisical secret resolver and the Infisical Terraform provider
		// log in through OIDC Auth (INFISICAL_AUTH_JWT + INFISICAL_MACHINE_IDENTITY_ID).
		// Its non-secret UUID is exposed via `tartan_read_only_identity.outputs.id`
		// in cuenv state (`cuenv infrastructure state pull --path infrastructure/bootstrap`).
		tartan_read_only_identity: infisical_project_scoped_identity.#Resource & {
			configuration: {
				project_id: _infisical.projectId
				name:       "tartan-read-only"
				roles:      [{role_slug: infrastructure.resources.read_only_role.outputs.slug}]
			}
		}

		// Only a trusted Tartan run of an `infrastructure-plan` pipeline cleared
		// for the `infrastructure-plan` environment in tartan.cue receives the
		// `environment: "infrastructure-plan"` claim and may log in here. `ref` is
		// intentionally omitted so pull request branches can plan; Tartan's
		// UNTRUSTED_TIER prevents untrusted contributors and forks from entering
		// the environment or minting an OIDC token.
		tartan_read_only_oidc_login: infisical_identity_oidc_auth.#Resource & {
			configuration: {
				identity_id:        infrastructure.resources.tartan_read_only_identity.outputs.id
				oidc_discovery_url: _tartan.issuer
				bound_issuer:       _tartan.issuer
				bound_audiences:    [_tartan.audience]
				bound_claims: {
					repository_id: _tartan.repositoryId
					environment:   _github.planEnvironment
					pipeline:      "infrastructure-plan"
				}
				access_token_ttl:     3600
				access_token_max_ttl: 3600
			}
		}

		// Deploys, and website previews on pull requests. Any branch can enter
		// it and it holds no secrets: github-actions only logs in from main.
		production_environment: github_repository_environment.#Resource & {
			configuration: {
				repository:        _github.repository
				environment:       _github.deployEnvironment
				can_admins_bypass: false
			}
		}

		// Infrastructure applies. Only main can enter it, and each apply waits
		// for a reviewer. A reviewer may approve a change they merged.
		infrastructure_environment: github_repository_environment.#Resource & {
			configuration: {
				repository:        _github.repository
				environment:       _github.infrastructureEnvironment
				can_admins_bypass: false
				reviewers:         [{users: [_github.reviewerId]}]
				deployment_branch_policy: [{
					protected_branches:     false
					custom_branch_policies: true
				}]
			}
		}

		infrastructure_from_main: github_repository_environment_deployment_policy.#Resource & {
			dependsOn: ["infrastructure_environment"]
			configuration: {
				repository:     _github.repository
				environment:    _github.infrastructureEnvironment
				branch_pattern: "main"
			}
		}

		// Infrastructure plans on pull requests. Any branch can enter it and it
		// holds no secrets, and no login accepts it.
		plan_environment: github_repository_environment.#Resource & {
			configuration: {
				repository:  _github.repository
				environment: _github.planEnvironment
			}
		}

		// Identity IDs aren't secret; the root env.cue picks one per workflow.
		ci_identity_variable: github_actions_variable.#Resource & {
			configuration: {
				repository:    _github.repository
				variable_name: "INFISICAL_MACHINE_IDENTITY_ID"
				value:         infrastructure.resources.ci_identity.outputs.id
			}
		}

		read_write_identity_variable: github_actions_variable.#Resource & {
			configuration: {
				repository:    _github.repository
				variable_name: "INFISICAL_READ_WRITE_IDENTITY_ID"
				value:         infrastructure.resources.read_write_identity.outputs.id
			}
		}

		read_only_identity_variable: github_actions_variable.#Resource & {
			configuration: {
				repository:    _github.repository
				variable_name: "INFISICAL_READ_ONLY_IDENTITY_ID"
				value:         infrastructure.resources.read_only_identity.outputs.id
			}
		}

		infrastructure_folder: infisical_secret_folder.#Resource & {
			configuration: {
				project_id:       _infisical.projectId
				environment_slug: _infisical.environment
				folder_path:      "/"
				name:             "infrastructure"
			}
		}

		read_only_folder: infisical_secret_folder.#Resource & {
			configuration: {
				project_id:       _infisical.projectId
				environment_slug: _infisical.environment
				folder_path:      infrastructure.resources.infrastructure_folder.outputs.path
				name:             "github-read-only"
			}
		}

		// The folders below mirror the repository. /projects already exists:
		// rawkode.cloud keeps its secrets under it.
		projects_rawkode_academy_folder: infisical_secret_folder.#Resource & {
			configuration: {
				project_id:       _infisical.projectId
				environment_slug: _infisical.environment
				folder_path:      "/projects"
				name:             "rawkode-academy"
			}
		}
		projects_rawkode_academy_platform_folder: infisical_secret_folder.#Resource & {
			configuration: {
				project_id:       _infisical.projectId
				environment_slug: _infisical.environment
				folder_path:      infrastructure.resources.projects_rawkode_academy_folder.outputs.path
				name:             "platform"
			}
		}
		youtube_control_folder: infisical_secret_folder.#Resource & {
			configuration: {
				project_id:       _infisical.projectId
				environment_slug: _infisical.environment
				folder_path:      infrastructure.resources.projects_rawkode_academy_platform_folder.outputs.path
				name:             "youtube-control"
			}
		}
		youtube_sync_folder: infisical_secret_folder.#Resource & {
			configuration: {
				project_id:       _infisical.projectId
				environment_slug: _infisical.environment
				folder_path:      infrastructure.resources.projects_rawkode_academy_platform_folder.outputs.path
				name:             "youtube-sync"
			}
		}
		collab_folder: infisical_secret_folder.#Resource & {
			configuration: {
				project_id:       _infisical.projectId
				environment_slug: _infisical.environment
				folder_path:      "/projects"
				name:             "collab-rawkode-academy"
			}
		}
		tartan_folder: infisical_secret_folder.#Resource & {
			configuration: {
				project_id:       _infisical.projectId
				environment_slug: _infisical.environment
				folder_path:      "/projects"
				name:             "tartan"
			}
		}
		tartan_release_folder: infisical_secret_folder.#Resource & {
			configuration: {
				project_id:       _infisical.projectId
				environment_slug: _infisical.environment
				folder_path:      "/projects"
				name:             "tartan-release"
			}
		}
		dern_folder: infisical_secret_folder.#Resource & {
			configuration: {
				project_id:       _infisical.projectId
				environment_slug: _infisical.environment
				folder_path:      "/projects"
				name:             "dern"
			}
		}
		slog_folder: infisical_secret_folder.#Resource & {
			configuration: {
				project_id:       _infisical.projectId
				environment_slug: _infisical.environment
				folder_path:      "/projects"
				name:             "slog"
			}
		}
		sough_folder: infisical_secret_folder.#Resource & {
			configuration: {
				project_id:       _infisical.projectId
				environment_slug: _infisical.environment
				folder_path:      "/projects"
				name:             "sough"
			}
		}
		deploys_folder: infisical_secret_folder.#Resource & {
			configuration: {
				project_id:       _infisical.projectId
				environment_slug: _infisical.environment
				folder_path:      "/projects"
				name:             "deploys"
			}
		}
		// Copied from 1Password, which stays the source. Write-only, as CLOUDFLARE_ROOT_TOKEN is:
		// after changing one in 1Password, bump its version and apply.
		deploys_cloudflare_token_secret: infisical_secret.#Resource & {
			configuration: {
				workspace_id:     _infisical.projectId
				env_slug:         _infisical.environment
				folder_path:      infrastructure.resources.deploys_folder.outputs.path
				name:             "CLOUDFLARE_API_TOKEN"
				value_wo:         schema.#WriteOnly & _workersToken
				value_wo_version: 1
			}
		}
		// The Korora Tech websites' deploys read this copy, not the folder above.
		korora_deploys_folder: infisical_secret_folder.#Resource & {
			configuration: {
				project_id:       _infisical.projectId
				environment_slug: _infisical.environment
				folder_path:      "/projects"
				name:             "korora-deploys"
			}
		}
		korora_deploys_cloudflare_token_secret: infisical_secret.#Resource & {
			configuration: {
				workspace_id:     _infisical.projectId
				env_slug:         _infisical.environment
				folder_path:      infrastructure.resources.korora_deploys_folder.outputs.path
				name:             "CLOUDFLARE_API_TOKEN"
				value_wo:         schema.#WriteOnly & _workersToken
				value_wo_version: 1
			}
		}
		// The website and video-updates deploy with it.
		deploys_cache_invalidation_token_secret: infisical_secret.#Resource & {
			configuration: {
				workspace_id:     _infisical.projectId
				env_slug:         _infisical.environment
				folder_path:      infrastructure.resources.deploys_folder.outputs.path
				name:             "CACHE_INVALIDATION_TOKEN"
				value_wo:         schema.#WriteOnly & _cacheInvalidationToken
				value_wo_version: 1
			}
		}
		login_check_folder: infisical_secret_folder.#Resource & {
			configuration: {
				project_id:       _infisical.projectId
				environment_slug: _infisical.environment
				folder_path:      "/projects"
				name:             "login-check"
			}
		}
		login_check_secret: infisical_secret.#Resource & {
			configuration: {
				workspace_id: _infisical.projectId
				env_slug:     _infisical.environment
				folder_path:  infrastructure.resources.login_check_folder.outputs.path
				name:         "LOGIN_CHECK"
				value:        "this job may read production secrets"
			}
		}
		website_folder: infisical_secret_folder.#Resource & {
			configuration: {
				project_id:       _infisical.projectId
				environment_slug: _infisical.environment
				folder_path:      infrastructure.resources.projects_rawkode_academy_folder.outputs.path
				name:             "website"
			}
		}
		projects_rawkode_tools_folder: infisical_secret_folder.#Resource & {
			configuration: {
				project_id:       _infisical.projectId
				environment_slug: _infisical.environment
				folder_path:      "/projects"
				name:             "rawkode-tools"
			}
		}
		mcp_folder: infisical_secret_folder.#Resource & {
			configuration: {
				project_id:       _infisical.projectId
				environment_slug: _infisical.environment
				folder_path:      infrastructure.resources.projects_rawkode_tools_folder.outputs.path
				name:             "mcp"
			}
		}
		observability_collector_folder: infisical_secret_folder.#Resource & {
			configuration: {
				project_id:       _infisical.projectId
				environment_slug: _infisical.environment
				folder_path:      infrastructure.resources.projects_rawkode_tools_folder.outputs.path
				name:             "observability-collector"
			}
		}
		telemetry_collector_folder: infisical_secret_folder.#Resource & {
			configuration: {
				project_id:       _infisical.projectId
				environment_slug: _infisical.environment
				folder_path:      infrastructure.resources.projects_rawkode_tools_folder.outputs.path
				name:             "telemetry-collector"
			}
		}
		telemetry_symbols_folder: infisical_secret_folder.#Resource & {
			configuration: {
				project_id:       _infisical.projectId
				environment_slug: _infisical.environment
				folder_path:      infrastructure.resources.projects_rawkode_tools_folder.outputs.path
				name:             "telemetry-symbols"
			}
		}

		// What CI runs infrastructure with. Write-only keeps it out of state.
		// Changing the secret doesn't plan an update, so bump the version to
		// rotate it.
		root_token_secret: infisical_secret.#Resource & {
			configuration: {
				workspace_id:     _infisical.projectId
				env_slug:         _infisical.environment
				folder_path:      infrastructure.resources.infrastructure_folder.outputs.path
				name:             "CLOUDFLARE_ROOT_TOKEN"
				value_wo:         schema.#WriteOnly & _rootToken
				value_wo_version: 1
			}
		}

		// R2 credentials for the cuenv state bucket.
		state_token: account_token.#Resource & {
			configuration: {
				account_id: _account
				name:       "infrastructure-ci-state"
				policies: [{
					effect:    "allow"
					resources: json.Marshal({"com.cloudflare.edge.r2.bucket.\(_account)_default_\(_stateBucket)": "*"})
					permission_groups: [
						{id: _permissions.workersR2StorageBucketItemWrite},
						{id: _permissions.workersR2StorageBucketItemRead},
					]
				}]
			}
		}

		// R2's S3 credentials derive from an API token: the access key is its
		// ID, and the secret key is the SHA-256 of its value.
		state_access_key_id_secret: infisical_secret.#Resource & {
			configuration: {
				workspace_id: _infisical.projectId
				env_slug:     _infisical.environment
				folder_path:  infrastructure.resources.infrastructure_folder.outputs.path
				name:         "CUENV_STATE_ACCESS_KEY_ID"
				value:        infrastructure.resources.state_token.outputs.id
			}
		}

		state_secret_access_key_secret: infisical_secret.#Resource & {
			configuration: {
				workspace_id: _infisical.projectId
				env_slug:     _infisical.environment
				folder_path:  infrastructure.resources.infrastructure_folder.outputs.path
				name:         "CUENV_STATE_SECRET_ACCESS_KEY"
				value:        schema.#Sha256 & {of: infrastructure.resources.state_token.outputs.value}
			}
		}

		// What plans read Cloudflare with: every zone's records and settings,
		// the zones' redirect rulesets, Worker scripts (the DNS stack manages some), Turnstile widgets (the website's enquiry form), and the collector's analytics lake. R2 read is account-wide, so a
		// plan can read every bucket's objects, the analytics events included.
		read_only_token: account_token.#Resource & {
			configuration: {
				account_id: _account
				name:       "infrastructure-ci-read-only"
				policies: [{
					effect:    "allow"
					resources: json.Marshal({"com.cloudflare.api.account.\(_account)": "*"})
					permission_groups: [
						{id: _permissions.zoneRead},
						{id: _permissions.zoneSettingsRead},
						{id: _permissions.dNSRead},
						{id: _permissions.sSLandCertificatesRead},
						{id: _permissions.botManagementRead},
						{id: _permissions.workersR2StorageRead},
						{id: _permissions.workersR2DataCatalogRead},
						{id: _permissions.pipelinesRead},
						{id: _permissions.accountAPITokensRead},
						{id: _permissions.massURLRedirectsRead},
						{id: _permissions.dynamicURLRedirectsRead},
						{id: _permissions.secretsStoreRead},
						{id: _permissions.d1Read},
						{id: _permissions.workersScriptsRead},
						{id: _permissions.turnstileSitesRead},
						{id: _permissions.zoneWAFRead},
					]
				}]
			}
		}

		read_only_token_secret: infisical_secret.#Resource & {
			configuration: {
				workspace_id: _infisical.projectId
				env_slug:     _infisical.environment
				folder_path:  infrastructure.resources.read_only_folder.outputs.path
				name:         "CLOUDFLARE_API_TOKEN"
				value:        infrastructure.resources.read_only_token.outputs.value
			}
		}

		// R2 credentials that read the state bucket and can't write it. The
		// bucket holds every project's state.
		state_read_only_token: account_token.#Resource & {
			configuration: {
				account_id: _account
				name:       "infrastructure-ci-state-read-only"
				policies: [{
					effect:            "allow"
					resources:         json.Marshal({"com.cloudflare.edge.r2.bucket.\(_account)_default_\(_stateBucket)": "*"})
					permission_groups: [{id: _permissions.workersR2StorageBucketItemRead}]
				}]
			}
		}

		state_read_only_access_key_id_secret: infisical_secret.#Resource & {
			configuration: {
				workspace_id: _infisical.projectId
				env_slug:     _infisical.environment
				folder_path:  infrastructure.resources.read_only_folder.outputs.path
				name:         "CUENV_STATE_ACCESS_KEY_ID"
				value:        infrastructure.resources.state_read_only_token.outputs.id
			}
		}

		state_read_only_secret_access_key_secret: infisical_secret.#Resource & {
			configuration: {
				workspace_id: _infisical.projectId
				env_slug:     _infisical.environment
				folder_path:  infrastructure.resources.read_only_folder.outputs.path
				name:         "CUENV_STATE_SECRET_ACCESS_KEY"
				value:        schema.#Sha256 & {of: infrastructure.resources.state_read_only_token.outputs.value}
			}
		}
	}
}
