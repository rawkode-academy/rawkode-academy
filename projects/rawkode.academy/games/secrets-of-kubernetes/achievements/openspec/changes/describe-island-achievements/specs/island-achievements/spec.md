## Purpose

Show a player's achievement catalogue and record the awards earned in Secret of Kubernetes Island.

## ADDED Requirements

### Requirement: Evaluate the supplied game statistics

`checkAndUnlockAchievements` SHALL skip previously recorded IDs and test win, streak and collection thresholds inclusively. It SHALL accept a supplied breach time at or below 60 seconds and require explicit true flags for the two special wins.

#### Scenario: At the boundary

- **WHEN** a player without awards has one win, a streak below 7, a 60-second breach, no win flags and no collected phrases
- **THEN** the checker awards `first-blood` and `speed-demon`
- **AND** the same statistics in a later sequential check yield an empty list

### Requirement: Keep the catalogue independent of automatic awards

`getAllAchievements` SHALL include `rbac-who`. The criteria switch SHALL leave its `control_plane_cleared` condition unevaluated.

#### Scenario: A visible but untriggered award

- **WHEN** a player satisfies every supported threshold and both flags
- **THEN** the automatic result omits `rbac-who` while the catalogue still lists it

### Requirement: Preserve the first stored award

`unlockAchievement` SHALL return null for an unknown ID. For a known ID it SHALL return the definition and the time of the attempt even if the insert conflicts.

#### Scenario: Repeat a manual award

- **WHEN** the same known ID is unlocked twice at distinct times for the same player
- **THEN** the second response carries the later attempt time
- **AND** reading the awards returns one row with the earlier stored time
