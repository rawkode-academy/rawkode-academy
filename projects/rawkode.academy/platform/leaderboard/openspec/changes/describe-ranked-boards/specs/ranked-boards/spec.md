## Purpose

Record a score within a game's named board and expose competition ranks to GraphQL clients.

## ADDED Requirements

### Requirement: Keep the accepted attempt

`recordScore` SHALL insert a first score and otherwise update only on a strict improvement, preferring higher scores by default. With `onlyIfAbsent` it SHALL return an existing entry with its recomputed rank without modifying it.

#### Scenario: First submission wins

- **WHEN** a player posts 20 then 90 with first-attempt mode on the same weekly board
- **THEN** the second response retains 20, the original name and date
- **AND** another week can accept 90

### Requirement: Rank ties as a competition

`leaderboard` SHALL return up to 100 entries by default in descending order with equal scores sharing a rank. `leaderboardEntry` SHALL return null for an absent person.

#### Scenario: Two winners

- **WHEN** three players on the same board score 8, 8 and 3
- **THEN** their displayed ranks are 1, 1 and 3
- **AND** scores from another namespace do not change them

### Requirement: Expose the ordering difference

`higherIsBetter: false` SHALL prefer a smaller stored value and calculate the write response accordingly. The GraphQL rank SHALL still count larger values as better.

#### Scenario: Timed contest

- **WHEN** one player has 60 and another records 30 on that board with lower preferred
- **THEN** the response for 30 has rank 1 and the GraphQL entry for 30 has rank 2
