## Purpose

Provide dated Academy change entries with a short rich-text description, optional detail and author reference.

## ADDED Requirements

### Requirement: Use a stable reverse timeline

`allChangelogEntries` SHALL order by date descending and then ID descending. `changelogEntryById` SHALL give null for an unknown ID.

#### Scenario: Same date

- **WHEN** the only entries are A and B with equal dates
- **THEN** B precedes A

### Requirement: Expose the entry as published

A `ChangelogEntry` SHALL expose its type as `feature`, `fix`, `improvement` or `breaking`, its stored description, an author reference and optional detail.

#### Scenario: Summary only

- **WHEN** an improvement has no body or pull request number
- **THEN** the entry still supplies the description and author and returns null for both absent values
