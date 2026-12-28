## Purpose

Turn a game result into shareable text and a public SVG that the Academy site can serve again.

## ADDED Requirements

### Requirement: Normalise the displayed result

The generator SHALL choose names from its enemy and rank maps, using `api-server` and `SCRIPT_KIDDIE` for unknown values. It SHALL floor finite counts and clamp moves to 0–9,999 and seconds to 0–3,600.

#### Scenario: Out of range

- **WHEN** an unknown enemy and rank accompany 10000.5 moves and −3 seconds
- **THEN** the 1200 × 630 image and share text show API Server, Script Kiddie, 9999 moves and 0 seconds

### Requirement: Publish only after storage

Generation SHALL await the R2 put. `GET /cards/<id>.svg` SHALL return the stored body as `image/svg+xml` with public caching for 31,536,000 seconds, or 404 if absent.

#### Scenario: Follow the returned image URL

- **WHEN** a reader requests the site's image URL for a successfully stored card
- **THEN** the site proxies the ID to the Worker and returns the image with immutable public caching

#### Scenario: Write failure

- **WHEN** the put throws during an HTTP generation request
- **THEN** the Worker responds with status 400 and `Invalid request` without a success payload
