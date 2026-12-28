## Purpose

Convert authoring formats to a shared document tree, check stored documents and render them for HTML, text and Markdown consumers.

## ADDED Requirements

### Requirement: Reject unsupported source at conversion

The converter SHALL reject unsupported imported bindings and unresolved relative images with source context. Empty input SHALL yield a document with an empty paragraph.

#### Scenario: Unknown component

- **WHEN** a named MDX file imports and uses a component outside the supported imports
- **THEN** conversion fails with the source file and location instead of running the imported code

### Requirement: Check stored nodes

Validation SHALL parse against the shared schema and check structure, marks and declared attribute constraints.

#### Scenario: Unsupported heading

- **WHEN** a document contains a heading at level seven
- **THEN** validation raises an error before the document can be accepted as valid

### Requirement: Render conservatively by default

The HTML renderer SHALL escape text and omit unsafe javascript, vbscript and data URLs even when the scheme contains tabs or line breaks. Promise-returning hooks SHALL require the asynchronous API.

#### Scenario: Unsafe link target

- **WHEN** a link contains visible text and a script URL with an embedded tab
- **THEN** the default HTML retains the text without an actionable href

#### Scenario: Deferred code formatting

- **WHEN** a code renderer returns a promise
- **THEN** the synchronous entrypoint reports the async mismatch and the asynchronous entrypoint can await the output
