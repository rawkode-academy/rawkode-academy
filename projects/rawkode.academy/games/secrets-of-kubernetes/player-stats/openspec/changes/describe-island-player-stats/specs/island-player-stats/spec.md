## Purpose

Carry a player's game totals, personal bests and rank from one battle to the next.

## ADDED Requirements

### Requirement: Create a record on demand

`getPlayerStats` SHALL return null before creation. `initializePlayer` SHALL create zero counters and a null fastest time once, and `recordGameResult` SHALL also support a first result without initialisation.

#### Scenario: A first loss

- **WHEN** a new player loses after 20 seconds and reports a defeated enemy
- **THEN** the row has one loss, one enemy, 20 elapsed seconds, zero wins, no streak and a null fastest time

### Requirement: Track runs and cumulative totals

A win SHALL advance the current streak and keep the record streak and shortest positive winning time. A loss SHALL clear the current streak and preserve both bests. Every result SHALL add its elapsed time.

#### Scenario: Two wins and a loss

- **WHEN** a new player wins in 45 and 35 seconds and loses in 10
- **THEN** the result has two wins, one loss, 90 seconds, a zero current streak, a best streak of two and a fastest breach of 35 seconds

### Requirement: Assign the highest earned rank

The Worker SHALL start at `SCRIPT_KIDDIE` and advance at 5, 10, 25 and 50 total wins to `PENTESTER`, `RED_TEAMER`, `SECURITY_RESEARCHER` and `CISO_SLAYER` respectively.

#### Scenario: Cross a threshold

- **WHEN** a player on nine wins wins once and then loses
- **THEN** both results show `RED_TEAMER`
