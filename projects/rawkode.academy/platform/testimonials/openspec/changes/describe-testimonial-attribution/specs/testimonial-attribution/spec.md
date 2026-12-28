## Purpose

Supply a quote and its display attribution as one editorial record.

## ADDED Requirements

### Requirement: List records consistently

`allTestimonials` SHALL return every record in ascending ID order with type `maintainer`, `partner` or `viewer`.

#### Scenario: Older attribution

- **WHEN** a viewer record without an edit timestamp is requested
- **THEN** its original ID and type remain present and `updatedAt` is null

### Requirement: Preserve the attribution with the quote

The entity SHALL return the stored quote and embedded author without requiring a Person record.

#### Scenario: No external author link

- **WHEN** a testimonial with a name, title and image has no author link
- **THEN** entity resolution returns the stored fields and null for the link
