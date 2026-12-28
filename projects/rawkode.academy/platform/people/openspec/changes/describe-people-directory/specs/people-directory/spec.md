## Purpose

Resolve Academy people by ID or GitHub username and supply the profile behind the signed-in member's page.

## ADDED Requirements

### Requirement: Look up a username in two passes

`personByGithub` SHALL trim and lowercase the input, collapse non-alphanumeric runs to hyphens and strip edge hyphens. It SHALL match the normalised ID before scanning normalised GitHub handles.

#### Scenario: Competing matches

- **WHEN** the ID `team-one` exists and a second profile has the handle `Team_One`, and the caller searches for `Team One`
- **THEN** the lookup selects the ID `team-one`

#### Scenario: Anonymous request

- **WHEN** `me` runs without a forwarded username
- **THEN** the field returns null

### Requirement: Project profile fields independently

`allPeople` SHALL order rows by ID. `personById` and entity resolution SHALL use the exact ID. GitHub-derived URLs SHALL be null when no handle exists.

#### Scenario: Sparse profile

- **WHEN** a seeded person has no GitHub value or update timestamp
- **THEN** the person still appears with names, a null avatar URL, a null GitHub URL and null `updatedAt`
