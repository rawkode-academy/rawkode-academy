## Purpose

Turn reviewed repository articles and series into the website's static content collections.

## ADDED Requirements

### Requirement: Derive a unique publication key

The loader SHALL reject invalid and duplicate slugs, including a collision between a file and an index in a directory of the same name.

#### Scenario: Two ways to name a guide

- **WHEN** both guide.mdx and guide/index.md occur under articles
- **THEN** the second entry fails loading with a message identifying the first source

### Requirement: Validate the authoring contract

An article SHALL have nonempty title and description, a valid publication date and at least one nonempty author ID. Unknown fields, absent referenced series and unresolved local media SHALL fail loading.

#### Scenario: Unpublished typo

- **WHEN** a draft references a series for which there is no source document
- **THEN** validation reports the article and missing series before the production filter can omit the draft

### Requirement: Build navigable series only from published parts

A series with no published parts SHALL be absent from the published series list. Published parts SHALL retain numeric file-name order.

#### Scenario: Next instalment planned

- **WHEN** a series has published parts 2 and 10 and a planned third title
- **THEN** part 2 precedes part 10 and the planned title is not another published article
