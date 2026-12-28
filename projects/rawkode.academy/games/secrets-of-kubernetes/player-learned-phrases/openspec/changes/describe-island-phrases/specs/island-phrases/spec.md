## Purpose

Remember which insults and comebacks the player can use across game sessions.

## ADDED Requirements

### Requirement: Seed only when no insult exists

`getPlayerPhrases` SHALL return null when both collections are empty. `initializePlayer` SHALL pick two random entries from each catalogue when it finds no learned insults, and otherwise return the existing collections.

#### Scenario: First session

- **WHEN** a player with no rows initialises against the current catalogues
- **THEN** the response contains two insult IDs and two comeback IDs from their respective catalogues
- **AND** a second successful initialisation returns the same sets

#### Scenario: Interrupted seed

- **WHEN** a person has one learned insult and no learned comeback
- **THEN** initialisation returns one insult and an empty comeback list

### Requirement: Validate the kind and ID

`learnInsult` and `learnComeback` SHALL reject an ID absent from the corresponding catalogue and treat a repeated valid lesson as successful without creating a second row.

#### Scenario: Replay a lesson

- **WHEN** the same player learns a known insult twice
- **THEN** both calls return true and their collection includes that ID once

#### Scenario: Unknown phrase

- **WHEN** an authenticated player posts a valid type and an unknown nonempty ID to the website
- **THEN** the response is HTTP 200 with `success` false and the collection stays unchanged
