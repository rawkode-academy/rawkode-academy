## MODIFIED Requirements

### Requirement: Reviews follow observed branch heads

A review SHALL identify one observed branch and commit. Only one active request may
exist for a branch in a scope. A decision MUST come from a different account, except
that a person with `reviews.approve` MAY decide, signed in with a browser, on a pull
request that an approval rule covers, also when they or their agent requested the review.
For a nominated review only that participant may decide. For an unassigned
review only a writer may decide. Feedback SHALL require the expected version.

#### Scenario: A participant reviews work without administration rights

- **WHEN** a writer nominates another account and the participant signs in
- **THEN** the active request appears under Assigned to me and in their inbox
- **AND** the nominee can approve or request changes without receiving other write rights
- **AND** the requester receives the decision in their inbox

#### Scenario: An extension addresses a notification

- **WHEN** an authenticated action names recipients and a summary in an event
- **THEN** the host derives attribution, installation, repository and project
- **AND** the inbox omits the other recipients and private event data
- **AND** the actor receives no notification for their own action

#### Scenario: Token on the requester's account

- **WHEN** the requester's agent tries to approve or request changes
- **THEN** Reviews denies the decision and preserves the version

#### Scenario: Branch reset

- **WHEN** a branch moves or is deleted and later points at the same commit
- **THEN** the original review remains superseded

#### Scenario: Owner decides on their agent's request

- **WHEN** an agent requests review of a pull request that an approval rule covers, and its owner approves it in a browser
- **THEN** Reviews records the owner's approval
