## Purpose

Compare players' best times, streaks, wins and defeated enemy counts on the island's four boards.

## ADDED Requirements

### Requirement: Accept only an improvement in a sequential update

`recordScore` SHALL prefer smaller `fastest_breach` values and larger `win_streak`, `total_wins` and `enemies_defeated` values. A non-improvement SHALL preserve the previous value, name and date.

#### Scenario: A slower attempt

- **WHEN** a recorded 32-second player submits 40 seconds with a different name
- **THEN** the result still shows 32 and the original name and time

#### Scenario: A better streak

- **WHEN** a player with streak 3 records streak 4 without a new name
- **THEN** the stored streak becomes 4 and the name is retained

### Requirement: List positions and personal ranks

`getLeaderboard` SHALL sort in the board's preferred direction, default to 100 rows and number them from one. `getPlayerRank` SHALL count strictly better rows and add one, returning null for no entry.

#### Scenario: A tie for second

- **WHEN** the only total win counts are 9, 5 and 5
- **THEN** the list shows positions 1, 2, 3 without a specified tie order
- **AND** both players on 5 get personal rank 2

#### Scenario: Missing rank

- **WHEN** a signed-in player asks the site's rank route for a valid board with no personal score
- **THEN** the site maps null to HTTP 404
