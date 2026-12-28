## Purpose

Publish tagged links and discussions through Rawkode News, with distinct browser and machine-readable representations.

## ADDED Requirements

### Requirement: Negotiate article markup explicitly

An item request accepting ai/html with positive quality SHALL use the article representation. A zero quality for that type alone SHALL leave the ordinary item route in effect. The direct API SHALL default to JSON.

#### Scenario: Text resembling markup

- **WHEN** an existing post contains angle brackets and the client requests ai/html on its item path
- **THEN** the returned media type is ai/html and the body text appears escaped
- **AND** a request giving ai/html zero quality alongside text/html returns the discussion page

### Requirement: Enforce the publication category

Creation SHALL require exactly one recognised mandatory tag, at most four optional tags and an administrator for the rka tag.

#### Scenario: Reserved feed

- **WHEN** a non-admin user submits an otherwise valid post tagged only rka
- **THEN** creation fails with a forbidden result before the post insert

### Requirement: Keep replies on their thread

A new comment SHALL require an existing post and a supplied parent SHALL belong to that same post.

#### Scenario: Foreign parent

- **WHEN** a user submits a reply whose parent belongs to another item
- **THEN** the server returns a bad request without adding a comment or changing the target count

### Requirement: Bound public search

The index SHALL return an empty array for a normalised query shorter than two characters and constrain a finite result limit to 1–40.

#### Scenario: Broad query

- **WHEN** more than 40 posts match and the client asks for 100
- **THEN** at most 40 scored results are returned and a title prefix contributes more than a body-only match
