## ADDED Requirements

### Requirement: Comments have a place
A comment SHALL be able to name a file, the headings above the text and the commit it was read at. On a later commit it SHALL show at the same headings. If they are gone, it SHALL stay in the conversation with the commit it was about.

#### Scenario: Text moves
- **WHEN** a requirement with a comment moves further down its file in a new commit
- **THEN** the comment is still at that requirement

#### Scenario: Requirement removed
- **WHEN** a new commit removes the requirement
- **THEN** the comment is in the conversation, marked as about the earlier commit

### Requirement: A review is sent as one
Comments and answers SHALL be kept in the viewer's browser until they send them, together, with an approval, a request for changes or neither. The pull request's author SHALL get one notice for it, and tools SHALL return the whole review.

#### Scenario: Sent back
- **WHEN** a reviewer sends four answers and one comment as a request for changes
- **THEN** one review holds all five, and an agent reads them with one call

#### Scenario: Page reloaded
- **WHEN** a reviewer reloads the page before sending
- **THEN** their answers and comments are still there

### Requirement: A new version shows what changed
After a decision, a viewer SHALL see what changed between the commit they last reviewed and the newest one, and SHALL be able to show everything.

#### Scenario: One answer worked in
- **WHEN** the author pushes a commit that changes two requirements after a request for changes
- **THEN** the reviewer's page opens on those two

### Requirement: Paths can require approval
Reviews on a repository SHALL take rules in its settings, each with path patterns and exceptions. A push or landing that changes a matching path on the default branch SHALL be refused unless the commit to land has an approval by somebody with the permission `reviews.approve`. The message SHALL name the paths and the pull request, if there is one. This SHALL apply to owners too. When the changed paths can't be listed in full, approval SHALL be required.

#### Scenario: Agent lands an unapproved spec
- **WHEN** an agent that may land pull requests lands one that adds a proposal nobody approved
- **THEN** it is refused, and `main` stays where it is

#### Scenario: Pushed to main
- **WHEN** an owner pushes an unapproved proposal straight to `main`
- **THEN** the push is refused with the reason

#### Scenario: Finished tasks
- **WHEN** a pull request changes code and ticks items in a change's `tasks.md`, which the rule excepts
- **THEN** it needs no approval

#### Scenario: Removing the rule
- **WHEN** a pull request deletes the file that holds the rule and is covered by it
- **THEN** it needs approval

### Requirement: Approval is for one commit
An approval SHALL count only for the commit that was reviewed. It SHALL also cover the commits that landing it by rebase or squash creates.

#### Scenario: Pushed after approval
- **WHEN** a commit is pushed to the branch after an approval
- **THEN** landing is refused until the new commit is approved

#### Scenario: Main moved
- **WHEN** `main` moves on after the approval and the pull request lands by rebase
- **THEN** it lands without another approval

### Requirement: Only a person in a browser approves
Reviews SHALL accept an approval under a rule only from a person who holds `reviews.approve` and is signed in with a browser. It SHALL refuse one from an agent, an access token or a command-line sign-in, also of an owner. A person SHALL be able to approve their own pull request or their agent's.

#### Scenario: Agent of the only owner
- **WHEN** an agent acting for the owner approves a spec
- **THEN** it is refused, and the review stays as it was

#### Scenario: Owner approves their agent's spec
- **WHEN** the owner approves, in their browser, a pull request that their agent opened under their account
- **THEN** the approval counts

#### Scenario: Command line
- **WHEN** a program uses the owner's `tt` sign-in to approve
- **THEN** it is refused

### Requirement: People who may approve are told
When a pull request that a rule covers is opened or gets a new commit, Reviews SHALL ask for a review of that commit, and the pull request SHALL say who may approve it. People with `reviews.approve` SHALL be notified.

#### Scenario: New proposal
- **WHEN** an agent opens a pull request with a proposal
- **THEN** the owner's inbox has a notice that links to it

### Requirement: Approving lands the change
Approving a pull request that a rule covers SHALL also land the approved commit, marking a draft ready first, if the person may land it and its checks have passed. Otherwise the approval SHALL stay and the page SHALL say why it hasn't landed.

#### Scenario: Checks passed
- **WHEN** the owner approves a draft whose checks have passed
- **THEN** it lands at the approved commit

#### Scenario: Check still running
- **WHEN** the owner approves while a required check runs
- **THEN** the approval is kept, and an agent that may land pull requests can land that commit once the check passes
