## Purpose

Extend a federated Person with the stored biography in legacy Markdown and structured rich text.

## ADDED Requirements

### Requirement: Preserve the string reader

`Person.biography` SHALL remain deprecated and return the stored Markdown or an empty string when no row exists.

#### Scenario: No biography

- **WHEN** a known person has no biography record
- **THEN** `biography` is the empty string and `biographyDoc` is null

### Requirement: Expose only a stored document

`biographyDoc` SHALL return the nullable `RichTextDocument` JSON value and leave the Markdown field unchanged.

#### Scenario: Staged conversion

- **WHEN** a row initially contains only Markdown and later receives a structured document
- **THEN** the document changes from null to the supplied object and the legacy string remains available
