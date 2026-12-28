## Purpose

Connect a recorded video to its show and make the show's episode codes addressable.

## ADDED Requirements

### Requirement: Resolve by video or public ID

`episodeByVideoId` and `Video.episode` SHALL resolve the same membership or null. An `Episode` reference SHALL use the show ID joined to the video ID with a hyphen.

#### Scenario: Video with a hyphen

- **WHEN** the video `part-two` belongs to show `demo`
- **THEN** its public episode ID is `demo-part-two` and resolving that ID returns the same video and show

### Requirement: Look up codes within a show

`episodeByShowCode` SHALL compare codes without regard to case within the selected show. `episodesForShow` and `Show.episodes` SHALL sort by ascending code.

#### Scenario: Code reused

- **WHEN** two shows each have an episode coded `S01E02` and a client asks for `s01e02` in the second
- **THEN** the result belongs to the second show
- **AND** a show with no rows yields an empty episode list
