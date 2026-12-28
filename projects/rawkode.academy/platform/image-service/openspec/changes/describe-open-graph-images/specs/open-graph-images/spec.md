## Purpose

Turn share-card text and an optional image URL into a cacheable PNG or a template preview.

## ADDED Requirements

### Requirement: Parse the two card inputs

The service SHALL use default content for an omitted GET payload and reject malformed encoded data, relative image locations or a POST without JSON content type with a 400 response.

#### Scenario: Invalid image

- **WHEN** the POST body is a JSON object whose image is a relative path
- **THEN** the response contains a payload error and no browser is started

### Requirement: Reuse rendered PNGs

Equivalent card inputs on one origin SHALL use the same versioned GET cache key. A rendered response SHALL advertise PNG, public and CDN cache lifetimes of 259200 seconds, a quoted ETag and no indexing.

#### Scenario: Alternate transport

- **WHEN** a POST with padded title text populated the cache and a GET supplies the trimmed equivalent
- **THEN** the cached response is reused before launching Playwright
- **AND** changing the title changes the canonical key
