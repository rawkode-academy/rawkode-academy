## Purpose

Credit active Academy supporters across the site, on selected seasons and on individual technologies.

## ADDED Requirements

### Requirement: Apply a half-open support period

`supporters` and `ShowSeason.supporters` SHALL include rows with start at or before now and no end or an end strictly after now, ordered by ascending start then ID.

#### Scenario: At expiry

- **WHEN** a credited supporter's end time is reached
- **THEN** it leaves the site and season lists while its stored entity remains addressable by ID

### Requirement: Resolve a single technology sponsor

`Technology.supporter` SHALL return the active linked supporter or null. A second stored assignment to the same technology SHALL conflict.

#### Scenario: Old assignment remains

- **WHEN** an expired supporter is still linked to a technology
- **THEN** the technology field returns null and the existing link continues to reserve its technology ID
