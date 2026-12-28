## Purpose

Take a competition from season applications and team formation to a seeded schedule, live matches and a final winner.

## ADDED Requirements

### Requirement: Apply while registration is open

`selfRegisterCompetitor` SHALL require an active bracket whose closing time is absent or still ahead. Team applications SHALL require a team before approval can create the entry.

#### Scenario: Registration closes

- **WHEN** a bracket reaches its registration deadline
- **THEN** it drops out of `openBrackets` and a new self-registration is refused

#### Scenario: Application without a team

- **WHEN** a reviewer approves a team application with no associated team
- **THEN** entry creation fails before the approval status is written

### Requirement: Respect team membership

`joinTeamViaInvite` SHALL refuse a revoked invite, a different existing team or a full team for a new member. A captain SHALL remain while other members belong to the team.

#### Scenario: Captain tries to leave

- **WHEN** a team has a captain and one member and its captain requests departure
- **THEN** the command fails and both memberships remain

### Requirement: Generate a seeded first round

The workflow SHALL require a bracket with no matches and at least two entries. It SHALL pair adjacent entries by ascending seed and advance slots by the cadence, skipping inclusive break intervals. Without a start date, times SHALL remain unset.

#### Scenario: Three players and a break

- **WHEN** seeds 1, 2 and 3 have weekly cadence and a break covers exactly the second scheduled date
- **THEN** the first match pairs 1 and 2 and the second pairs 3 with an empty side
- **AND** the second date moves ahead by one further week

### Requirement: Advance only a completed round

The result workflow SHALL wait for all matches in the highest round to complete before pairing winners in match position order. Fewer than two winners at that point SHALL finish the bracket.

#### Scenario: Four entrants

- **WHEN** one semi-final completes and then the other finishes
- **THEN** no final exists after the first result and a final pairs the two winners after the second
- **AND** completing that final finishes the bracket
