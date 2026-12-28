## Purpose

Serve the Academy's published architecture decisions, document bodies and ordered bylines.

## ADDED Requirements

### Requirement: Read by slug

`allAdrs` SHALL order by ascending ID. `adrById` SHALL return the stored rich-text body and adoption instant, with a nullable edit time, or null for an absent decision.

#### Scenario: Unedited record

- **WHEN** a seeded decision has a body and no update timestamp
- **THEN** the document is present and `updatedAt` is null

### Requirement: Respect the order in each direction

`Adr.authors` SHALL follow byline position. `Person.authoredAdrs` SHALL list associated decisions in ID order.

#### Scenario: A person writes two records

- **WHEN** a person is second on decision 0002 and first on 0003
- **THEN** the person's list orders 0002 before 0003 and the byline of 0002 retains its original order
