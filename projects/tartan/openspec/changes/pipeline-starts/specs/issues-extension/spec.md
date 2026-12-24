## ADDED Requirements

### Requirement: One issue per failing schedule
When Cuenv Build beside it reports that a schedule failed, Issues SHALL open an issue that names the project, the pipeline, the outcome and the time and links to the run, unless one that it opened for that pipeline is still open. For a further failure it SHALL add a comment, at most one in 24 hours. An issue that a person closed SHALL stay closed.

#### Scenario: First failure
- **WHEN** the scheduled pipeline `youtube-sync-monitor` fails
- **THEN** one issue is open for it, and it has no output of the run

#### Scenario: Hourly failures
- **WHEN** it fails every hour for a day
- **THEN** there is still one issue, with at most one new comment

#### Scenario: Closed by a person
- **WHEN** a person closed the issue and the pipeline fails again
- **THEN** a new issue is opened and the closed one is unchanged

#### Scenario: Event delivered twice
- **WHEN** the same `schedule.failed` event arrives twice
- **THEN** one issue is open and it has no second comment for that run

### Requirement: A passing schedule closes its issue
When Cuenv Build reports that the pipeline passed, Issues SHALL comment on the open issue with a link to that run and close it.

#### Scenario: Passed again
- **WHEN** its next run passes
- **THEN** the issue has a comment with a link to that run and is closed

## MODIFIED Requirements

### Requirement: Authors are the caller's principal
Issues SHALL record each issue's author from the call's viewer: the person's DID, or the agent with the DID it acts for, and SHALL show the author by handle, an agent as `@handle (agent)`. An issue or comment that Issues writes for a report of Cuenv Build has no caller: its author SHALL be Cuenv Build, shown by that name and not as a person. People SHALL be able to edit, assign, label and close such an issue like any other.

#### Scenario: Created by a person
- **WHEN** a signed-in owner creates an issue
- **THEN** the issue's author is their DID and the page shows their handle

#### Scenario: Created by an agent
- **WHEN** an owner's token creates an issue
- **THEN** the author is the agent, on behalf of the owner's DID

#### Scenario: Opened for a failing schedule
- **WHEN** a person opens the page of an issue that Issues opened for a failing schedule
- **THEN** the page shows Cuenv Build as its author
