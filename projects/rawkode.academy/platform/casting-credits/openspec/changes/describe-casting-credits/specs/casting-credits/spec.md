## Purpose

List who appeared on a particular subject and where a person has been credited, with role and billing position.

## ADDED Requirements

### Requirement: Filter a bill by subject and role

`castingCredits` on Video, Show or Course SHALL match both subject type and ID, optionally restrict role, and sort by position then person ID.

#### Scenario: Equal position

- **WHEN** people B and A have guest credits at position 2 on a video and C has a guest credit on a show of the same ID
- **THEN** the video's guest list contains A then B and excludes C

### Requirement: Follow a person's work

`Person.castingCredits` SHALL support optional subject-type and role filters and return matches ordered by subject type then ID.

#### Scenario: Two roles

- **WHEN** a person has host and author credits on one course
- **THEN** the unfiltered person view contains both and the course author filter returns one
- **AND** the same host credit cannot be inserted twice
