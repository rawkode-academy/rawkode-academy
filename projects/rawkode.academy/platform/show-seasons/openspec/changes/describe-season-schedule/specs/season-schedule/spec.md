## Purpose

List numbered seasons and the times and optional viewing links of their scheduled episodes.

## ADDED Requirements

### Requirement: Sort by editorial number

`showSeasons` SHALL order by show ID and season number, and `ShowSeason.episodes` SHALL order by episode number.

#### Scenario: Recording order differs

- **WHEN** episode 2 has an earlier start than episode 1 in a season
- **THEN** episode 1 still appears first
- **AND** a season without episodes returns an empty list

### Requirement: Expose scheduled instants

The reader SHALL serialize stored Unix seconds to ISO UTC strings for `startsAt` and `endsAt` and preserve null watch, replay and lab URLs.

#### Scenario: Links pending

- **WHEN** a slot begins at Unix second 60 and has no assigned URLs
- **THEN** the start is `1970-01-01T00:01:00.000Z` and all three URL fields are null
