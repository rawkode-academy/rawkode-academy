## ADDED Requirements

### Requirement: Extensions list changed paths
An extension with the Git permission `read` SHALL be able to list the paths that a commit changes against another, compared with the newest commit both histories hold. A renamed file SHALL be listed under both names. The answer SHALL say when it is incomplete. Gates SHALL be able to ask it for the commits of the change they decide about.

#### Scenario: Branch that is behind
- **WHEN** a branch changes one file and its base has since changed ten others
- **THEN** only the one file is listed

#### Scenario: Gate on a push
- **WHEN** a gate asks about commits that a push brings
- **THEN** it gets their paths before any ref moves
