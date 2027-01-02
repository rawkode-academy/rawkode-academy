# stack-symbolication Specification

## Purpose

Private R2 storage for JS/TS source maps and stripped native/Rust debug symbols with 180-day expiry, ASLR-safe offset normalization, JS debug_meta resolution before scrubbing, and path-traversal-safe read-time symbolication.

## Requirements

### Requirement: Store symbols in a dedicated private R2 bucket
JS/TS source maps and stripped native/Rust symbol tables SHALL live in a dedicated private R2 bucket (`rawkode-telemetry-symbols`) provisioned with `cloudflare_r2_bucket` and 180-day `cloudflare_r2_bucket_lifecycle` in `observability-collector/infrastructure.cue`, with Infisical folder `/projects/rawkode-tools/telemetry-symbols` in `infrastructure/bootstrap/infrastructure.cue`. `rawkode-analytics` SHALL NEVER receive an R2 lifecycle rule.

#### Scenario: Bucket separation and lifecycle IaC preserved
- **WHEN** `rawkode-telemetry-symbols` is provisioned
- **THEN** it has private access and a 180-day `cloudflare_r2_bucket_lifecycle` rule, objects use `<kind>/<project>/<release>/<debug_id>`, and `rawkode-analytics` has no R2 lifecycle rule

### Requirement: Strip source content and local paths before upload
CI symbol uploads SHALL strip `sourcesContent` from JS/TS source maps before compression and upload, retaining only VLQ mappings, repo-relative `sources`, `names`, and `debugId`. Native/Rust builds SHALL compile with `--remap-path-prefix` so local build directories do not appear in uploaded `.sym.gz` tables.

#### Scenario: Source map uploaded with inline source content
- **WHEN** the CI upload helper processes a generated JS/TS `.map` file containing `sourcesContent`
- **THEN** `sourcesContent` is removed before compression and upload, leaving only VLQ mappings, repo-relative `sources`, `names`, and `debugId`

### Requirement: Normalize ASLR offsets and resolve JS debug IDs at ingest
For native frames, `errorRow()` SHALL match `instruction_addr` in `[image_addr, image_addr + image_size)` via `BigInt` and store `rel_addr` (no raw ASLR addr). `scrubEvent()` SHALL attach `frame.debug_id` from `debug_meta.images[].code_file` before `templatePath` and delete `event.debug_meta`. `errorRow()` SHALL resolve `debug_meta.images` or accept re-validated `frame.debug_id` (lowercase non-zero UUID with optional `-<hex_age>`, or 16-64 hex).

#### Scenario: Stripped Rust frame with PIE/ASLR image mapping
- **WHEN** an authenticated error contains `image_addr: "0x55a000"`, `image_size: 1048576`, `instruction_addr: "0x55c420"`, uppercase `debug_id`, and disallowed `vars`
- **THEN** `frames` stores lowercase `debug_id` and `rel_addr: "0x2420"`, and omits raw `0x55c420` and `vars`

#### Scenario: JS Worker frame matched before abs_path and debug_meta removal
- **WHEN** `@sentry/cloudflare` emits a frame with `abs_path` matching `debug_meta.images[].code_file`
- **THEN** `scrubEvent` attaches its validated lowercase `debug_id` before stripping `abs_path` and templating `filename`, then deletes `event.debug_meta` so raw `code_file` paths never cross the wire
- **AND** `errorRow()` accepts the pre-attached `frame.debug_id` only after re-validating it against the strict non-zero lowercase `debug_id` regex

### Requirement: Resolve stack traces safely at read time
Stack trace resolution SHALL run in a Bun/TS CLI at `projects/rawkode.tools/telemetry-collector/tools/symbolicate/` (using `@jridgewell/trace-mapping` and a Breakpad `.sym` parser), wired into `env.cue` and `package.json`, without loading symbols inside the ingest Worker. It SHALL re-validate every R2 key segment (`kind`, `project`, `release`, `debug_id`) before fetch, mark missing artifacts `unresolved`, and Workers SHALL enable `upload_source_maps: true`.

#### Scenario: Path traversal blocked and missing symbol degrades gracefully
- **WHEN** `tools/symbolicate` receives a frame with `release: ".."` or `debug_id: "----------------"`, or a valid `debug_id` absent from R2
- **THEN** invalid segments are rejected without issuing an R2 request, and missing valid artifacts output the sanitized raw frame marked `unresolved`
