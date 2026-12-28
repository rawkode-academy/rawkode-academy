## Purpose

Supply the show directory, publication metadata, artwork and podcast details used by the Academy.

## ADDED Requirements

### Requirement: Keep lifecycle and visibility distinct

`allShows` SHALL list every row by ascending ID. `showById` and the entity resolver SHALL look up the supplied ID. The stored status `coming-soon` SHALL appear as `coming_soon`.

#### Scenario: Before launch

- **WHEN** a show exists with publication false and status `coming-soon`
- **THEN** its list entry and direct lookup expose `published: false` and `status: coming_soon`
- **AND** a missing ID gives null from `showById`

### Requirement: Return partial presentation data

An absent podcast SHALL resolve to null and absent subscription links to an empty list. Cover and logo fields SHALL be independently nullable.

#### Scenario: Description awaiting conversion

- **WHEN** a show has Markdown, no document, no podcast and only cover art
- **THEN** `descriptionDoc`, `podcast` and logo URL are null, `subscribeLinks` is empty and the old description and cover are still available
