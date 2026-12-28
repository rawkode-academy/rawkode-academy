## Purpose

Supply the Academy video graph and separate catalogue, latest, upcoming, search and lesson lookups.

## ADDED Requirements

### Requirement: Keep course-only videos addressable

`videoByID` SHALL accept course-only records. `videoBySlug` and `getVideoVersions` SHALL exclude them. `getAllVideos` SHALL include them only when `includeCourseVideos` is true, ordering by publication descending then ID ascending.

#### Scenario: A lesson with a slug

- **WHEN** the only matching video is marked course-only
- **THEN** the ID lookup succeeds and the slug lookup gives null
- **AND** the full list with explicit inclusion contains the lesson

### Requirement: Split by publication instant

`getLatestVideos` SHALL return listed videos published at or before now, newest first. `getUpcomingVideos` SHALL return only future listed live videos, soonest first. Each defaults to 15 with offset zero.

#### Scenario: Broadcast starts

- **WHEN** a listed live video's publication instant equals now
- **THEN** it qualifies for latest and no longer qualifies for upcoming

### Requirement: Constrain discovery to published items

`simpleSearch` SHALL escape SQL pattern metacharacters and match the title, description or subtitle of published listed rows with default limit 15. `getRandomVideos` SHALL draw up to five by default from that same published population.

#### Scenario: Literal percent

- **WHEN** a search term contains only a percent sign
- **THEN** only published listed videos with that literal character in a searched field can match
