# CLAUDE.md - Infrastructure

This directory contains infrastructure-as-code configurations for DNS, GitHub organization and Cloudflare resources.

## Directory Structure

| Directory | Tool | Purpose |
|-----------|------|---------|
| `backups/` | cuenv infrastructure | Where Rawkode Cloud's backups go: the locked bucket at Scaleway, the notes' R2 bucket, their keys, the Infisical folders and the identity the cluster reads them with; run by hand |
| `bootstrap/` | cuenv infrastructure | Identity access and credentials CI uses, for GitHub Actions and Tartan jobs (the two that deploys share are copied from 1Password), and the `production`, `infrastructure` and `infrastructure-plan` GitHub environments; run by hand |
| `dns/` | cuenv infrastructure | DNS records for all domains |
| `github-copies/` | cuenv infrastructure | Turns off issues and pull requests on the GitHub copies of the repositories that live on Tartan; run by hand |
| `google-play/` | cuenv infrastructure | The Google service accounts that release apps to Google Play, which jobs on Tartan sign in as without a key; run by hand |
| `login-check/` | Tartan pipeline | Reads a harmless test secret from Infisical as a Tartan job, to prove the login before deploys use it; started by hand from Builds |
| `nix-cache-signing/` | cuenv infrastructure | The Google project with the key that signs Tartan's shared Nix cache, a test key, and Tartan's login to use them, without a stored secret; run by hand |
| `openclaw/` | cuenv infrastructure | The R2 bucket for OpenClaw's copies, its Infisical folder and secrets, and the identity the cluster reads them with; run by hand |
| `review-drafts/` | cuenv infrastructure | The partner portal's private R2 drafts bucket (lifecycle, CORS, no public URL) and its read and write tokens, written to Infisical |
| `warpgate/` | cuenv infrastructure | Warpgate's R2 bucket, its Infisical folder and secrets, and the identity the cluster reads them with; run by hand |
| `website-turnstile/` | cuenv infrastructure | The Turnstile widget on the website partnership enquiry form; its site and secret keys are written to Infisical for the website |
| `github/` | Terraform | GitHub organization and repository settings |

## dns/

Manages DNS with cuenv infrastructure (`cuenv infrastructure`, alias `cuenv i`), which drives the Cloudflare Terraform provider directly. Delegations of domains registered with DNSimple are in `bootstrap/`, since DNSimple has no read-only tokens. State lives in the `rawkode-academy-cuenv-infrastructure` Cloudflare D1 database.

**Layout:**
- `env.cue` - the cuenv project. Its credentials come from the root `env.cue`, which chooses them by context: read-only for `plan`, read-write for `apply`, `import`, `destroy` and `state-remove`
- `infrastructure.cue` - state, providers, and every zone's resources flattened together
- `zone/` - package `zone`: `#Zone` (records, settings) and one file per mixin: registrars (`cloudflare_registrar.cue`, `dnsimple_registrar.cue`) and services (`gmail.cue`, `fastmail.cue`, `cloudflare_email_routing.cue`, `no_email.cue`, `transistor.cue`)
- `domains/` - package `domains`: one file per domain, named after it, composing mixins

```cue
zones: "rawkode.com": zone.#CloudflareRegistrar & zone.#Gmail & {
	id: "<zone id>"
	gmail: domainKey: "<key>"
	mx: "@": "smtp.google.com": ttl: 3600
	txt: "@": "google-site-verification": {value: "google-site-verification=…", ttl: 300}
}
```

Records are keyed by DNS identity (`a`, `cname`, `mx`, `ns`, `txt`, `srv`), so conflicting values fail to unify. Every record takes the zone's `ttl` (default `1`, Cloudflare's auto) unless it sets its own. Every zone takes exactly one registrar mixin (`registrar!` is required, and two conflict). Email mixins all claim `txt: "@": spf`, so a zone can use at most one. Variation is expressed with mixins, never `if`.

The config replicates production. Records that Cloudflare marks read-only are owned by other products and are left out: Workers custom domains (proxied `AAAA 100::`), R2 custom domains, and Email Routing's MX and DKIM records. A mixin with parameters declares them on `#Zone` in its own file (`#Zone: gmail?: {...}`).

Validate with CUE 0.16 (the version cuenv embeds): `cue vet -c ./...`. CUE 0.17 rejects the cuenv schema.

**Commands:**
```bash
cd infrastructure/dns
cuenv i plan
cuenv i apply
```

**Adding a domain:** add its zone to Cloudflare first, then create `domains/<domain>.cue` with its zone `id`. Zones themselves are not managed here.

**Importing:** bring an existing object under management with `cuenv i import <type>.<name> <provider id>` (DNS records take `<zone id>/<record id>`), then `cuenv i plan`.

**CI** — After the bootstrap changes are applied, DNS pushes to `main` use `github-read-write` in the main-only `infrastructure` GitHub environment. Each apply needs reviewer approval. Pull requests can still start the plan workflow, but bootstrap no longer configures a CI login for `github-read-only`. Run `cuenv i plan` locally from `infrastructure/dns` before merging.

**Provider types:** pinned in the root `cuenv.lock`; generated into `cue.mod/gen` (gitignored). Run `cuenv sync infrastructure` after cloning.

## github/

Standard Terraform configuration for GitHub organization management.

**Files:**
- `organization.tf` - Organization settings
- `monorepo.tf` - Repository configuration
- `providers.tf` - GitHub provider config

**Applying changes:**
```bash
cd infrastructure/github
terraform init
terraform plan
terraform apply
```

## Environment Variables

DNS infrastructure reads these secrets (`CLOUDFLARE_API_TOKEN` chosen in the root `env.cue`, state credentials in `dns/infrastructure.cue`), written to Infisical by `bootstrap/`:

| Secret | Plan (`/infrastructure/github-read-only`) | Apply (`/infrastructure`) |
|--------|------------------------------------|---------------------------|
| `CLOUDFLARE_API_TOKEN` | `CLOUDFLARE_API_TOKEN`, reads zones | `CLOUDFLARE_ROOT_TOKEN` |
| State bucket credentials | `CUENV_STATE_ACCESS_KEY_ID`, `CUENV_STATE_SECRET_ACCESS_KEY`, read only | the same names, read and write |
