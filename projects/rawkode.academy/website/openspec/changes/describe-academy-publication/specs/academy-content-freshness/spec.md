## Purpose

Manage shared cache safety, graceful degradation and recovery after content writes.

## ADDED Requirements

### Requirement: Keep personalised responses out of shared storage

For a response advertising shareable Cloudflare cache control, the Worker SHALL set that header to no-store and remove Cache-Tag on errors of 400 or above, Set-Cookie responses or requests with a recognised nonempty personalising cookie.

#### Scenario: Anonymous subscription

- **WHEN** a request with an encoded newsletter flag gets a page that would otherwise be public
- **THEN** the outgoing Cloudflare cache control is no-store and no Cache-Tag remains

### Requirement: Reuse the last good payload on a failed refresh

A cache miss followed by a failed fetch SHALL return a matching last good payload with its original fetch time and stale flag when available. A rejected promise without fallback SHALL be evicted.

#### Scenario: Temporary outage

- **WHEN** a generation change causes a miss and the gateway fails but the previous copy remains
- **THEN** callers get stale data and a warning is logged
- **AND** a subsequent request after the short stale memo can retry

### Requirement: Expose partial invalidation to the writer

The POST handler SHALL validate the bearer and payload before advancing the generation. A purge failure after the write SHALL report HTTP 502 with the advanced generation and no claimed purged tags.

#### Scenario: Second pass fails

- **WHEN** a valid writer sends an entity tag and the second purge fails
- **THEN** the response reports failure even though KV has changed and the first pass succeeded

### Requirement: Preserve retryable manifest differences

Change detection SHALL persist its new manifest only after required reads and any necessary purges succeed.

#### Scenario: Unavailable CDN

- **WHEN** the hourly comparison finds a deleted item but its purge throws
- **THEN** the previous manifest is retained so a later comparison can detect the deletion again
