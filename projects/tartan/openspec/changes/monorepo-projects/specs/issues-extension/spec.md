## ADDED Requirements

### Requirement: Moving an issue to another installation
A person with write access to a repository SHALL be able to move an issue from one Issues installation of the repository (the repository's or a project's) to another. The forge SHALL import the issue into the target with its title, body, state, author, comments and the properties the target defines. The target SHALL give it the next free number. The forge SHALL then close the original, add a comment linking to the new issue, and record `issue.moved` with both places. A property the target does not define SHALL be dropped and named in the comment. When the import into the target fails, the original SHALL be left unchanged.

#### Scenario: Wrongly filed issue
- **WHEN** an owner moves issue 1544 from the repository to project rawkode-academy-website
- **THEN** the project has a new open issue with 1544's body and comments, and 1544 is closed with a link to it

#### Scenario: Target refuses
- **WHEN** the target project does not install Issues
- **THEN** the move answers 404 and issue 1544 is unchanged
