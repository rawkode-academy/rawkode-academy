## Purpose

Keep each game's awards and weekly performance separate while letting clients read a player's progress.

## ADDED Requirements

### Requirement: Return only new awards

`unlockAchievements` SHALL return `unlocked` in insertion order, omitting conflicts. `playerAchievements` SHALL return IDs and dates for the requested namespace and person.

#### Scenario: Award twice

- **WHEN** a new player receives IDs A, A, B and then the same batch again
- **THEN** the first response lists A and B once and the second lists none
- **AND** another namespace can grant A independently

### Requirement: Accumulate weekly play

`recordWeeklyStats` SHALL increment play and category totals for a changed week key, extend a streak for consecutive indices and restart at one across gaps. It SHALL retain the best score, longest streak, perfect-week count and union of correct logos.

#### Scenario: Repeat and skip

- **WHEN** the same result for week 4 is sent twice, then week 6 is played with the same two correct logos
- **THEN** weeks played is two, the current streak is one and `correctCount` is two
- **AND** a player without a stats row has null `playerStats`

### Requirement: Credit a competition separately

A supplied rank and a credit week different from the last credited week SHALL update the best rank, wins for first place and podiums for the top three, even when the play week is unchanged.

#### Scenario: Late podium

- **WHEN** this week's play was stored without credit and the same play is submitted with last week's rank 1 twice
- **THEN** wins and podiums increase once each and play totals do not increase
