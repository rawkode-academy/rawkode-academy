## ADDED Requirements

### Requirement: Moving an issue to another installation
A repository writer SHALL be able to move an issue between any two Issues installations in that repository, including project installations. The target SHALL assign its next free number and keep the title, body, state, author, comments and supported properties. Only after import succeeds SHALL the forge close the original, comment with a link to the target and the names of any dropped properties, and record `issue.moved` with both locations.

#### Scenario: Failed import leaves the source intact
- **WHEN** the target refuses the import
- **THEN** the source issue and its comments remain unchanged

#### Scenario: Wrongly filed issue
- **WHEN** an owner moves issue 1544 from the repository to project rawkode-academy-website
- **THEN** the project has a new open issue with 1544's body and comments, and 1544 is closed with a link to it

#### Scenario: Target refuses
- **WHEN** the target project does not install Issues
- **THEN** the move answers 404 and issue 1544 is unchanged
