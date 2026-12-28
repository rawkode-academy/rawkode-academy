## Purpose

Supply ordered spelling hints for transcription from the video and its related entities.

## ADDED Requirements

### Requirement: Keep separate vocabularies

The reader SHALL restrict every terms query to the selected kind and ID and return null when there are no rows.

#### Scenario: Same ID across types

- **WHEN** only a video has terms under ID A
- **THEN** the video exposes its terms while a show with ID A returns null

### Requirement: Keep insertion order

The field SHALL return term strings by ascending row ID and preserve the stored text.

#### Scenario: Nonalphabetical hints

- **WHEN** the terms Z and A are inserted in that order for one technology
- **THEN** Z precedes A and a second identical Z for that key conflicts
