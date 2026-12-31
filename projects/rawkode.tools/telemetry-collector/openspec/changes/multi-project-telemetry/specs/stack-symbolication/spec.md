## ADDED Requirements

### Requirement: Store symbols in a dedicated private R2 bucket
JS/TS source maps and stripped native/Rust symbol tables SHALL live in a dedicated private R2 bucket (`rawkode-telemetry-symbols`) with a 180-day object lifecycle rule, separate from `rawkode-analytics` (which SHALL NEVER receive an R2 lifecycle rule). Objects SHALL be keyed by `<kind>/<project>/<release>/<debug_id>` (`js/.../*.map.gz`, `native/.../*.sym.gz`).

#### Scenario: Bucket separation preserved
- **WHEN** `rawkode-telemetry-symbols` is provisioned in `infrastructure.cue`
- **THEN** it has private access and a 180-day expiry lifecycle rule, and `rawkode-analytics` has no R2 lifecycle rule

### Requirement: Strip source content and local paths before upload
CI symbol uploads SHALL strip `sourcesContent` from JS/TS source maps before compression and upload, retaining only VLQ mappings, repo-relative `sources`, `names`, and `debugId`. Native/Rust builds SHALL compile with `--remap-path-prefix` so local build directories do not appear in uploaded `.sym.gz` tables.

#### Scenario: Source map uploaded with inline source content
- **WHEN** the CI upload helper processes a generated JS/TS `.map` file containing `sourcesContent`
- **THEN** `sourcesContent` is removed before compression and upload, leaving only VLQ mappings, repo-relative `sources`, `names`, and `debugId`

### Requirement: Preserve bounded frame debug metadata at ingest
`errorRow()` SHALL retain validated per-frame `debug_id` (UUID or 16-64 lowercase hex build-id resolved from frame metadata or `debug_meta.images`) and `instruction_addr` (matching `^0x[0-9a-f]{1,16}$`) inside the existing `frames` JSON column while continuing to strip `vars`, `pre_context`, `context_line`, `post_context`, and raw filesystem paths via `templatePath`.

#### Scenario: Stripped Rust frame with debug_meta image
- **WHEN** an authenticated error envelope contains a frame referencing a `debug_meta.images` entry with a valid `debug_id` and `instruction_addr: "0x104a2c"` plus disallowed `vars`
- **THEN** the stored `frames` JSON retains `debug_id` and `instruction_addr` and omits `vars` and raw local paths

### Requirement: Resolve stack traces at read time
Stack trace resolution for bundled JS/TS and stripped native/Rust frames SHALL run in a read-time CLI (`tools/symbolicate`) reading `telemetry.errors` and `rawkode-telemetry-symbols`, without loading symbol files inside the edge ingest Worker. Workers SHALL also enable `upload_source_maps: true` for Cloudflare native logs.

#### Scenario: Missing symbol artifact degrades gracefully
- **WHEN** `tools/symbolicate` processes an error frame whose `debug_id` has no matching object in `rawkode-telemetry-symbols`
- **THEN** it outputs the original sanitized frame with an `unresolved` marker and continues processing remaining frames without error
