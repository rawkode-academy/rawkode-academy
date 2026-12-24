## ADDED Requirements

### Requirement: A pull request shows its specification
A pull request that adds or edits files of an OpenSpec change, in the repository or one of its projects, SHALL open on a specification view: why, what changes, open decisions, requirements by capability, design and tasks. The other views SHALL stay on the same page. A pull request with several changes SHALL let the reader choose one.

#### Scenario: Proposal in a project
- **WHEN** somebody opens a pull request that adds `projects/tartan/openspec/changes/private-issues`
- **THEN** the page opens on that change's specification, with the files one switch away

#### Scenario: Code only
- **WHEN** a pull request changes no file of an OpenSpec change
- **THEN** its page has no specification view

### Requirement: Requirements are compared with the base branch
The view SHALL mark each requirement as added, changed, removed or renamed. For a changed one it SHALL mark the words that differ from the requirement of the same name in the base branch's specs, and which scenarios are new, changed or gone. When there is no requirement of that name, it SHALL say so.

#### Scenario: Four words added
- **WHEN** a change modifies "Every write SHALL emit" to "Every write to a public issue SHALL emit"
- **THEN** only "to a public issue" is marked

#### Scenario: Nothing to compare with
- **WHEN** a change modifies a requirement that the base branch's specs don't have
- **THEN** the view shows the whole text and says that there is no current one

### Requirement: Edits to an existing change are shown
When the base branch already has the change, the view SHALL show the pull request's version and mark what it edits.

#### Scenario: Design edited later
- **WHEN** a pull request edits `design.md` of a change that is on `main`
- **THEN** the view shows the edited text and marks what differs from `main`

### Requirement: Nothing is left out
Text that doesn't follow OpenSpec's format SHALL be shown as Markdown with a note that it couldn't be compared.

#### Scenario: Unknown heading
- **WHEN** a delta has a heading that OpenSpec doesn't define
- **THEN** its text is still in the view

### Requirement: Open decisions can be answered
Each row of the table under `## Open decisions` in `design.md` with the columns Question, Suggested and Why SHALL be shown as a question that the viewer can answer with the suggestion or in their own words, if the page can take a review. Other text under that heading SHALL be shown as it is.

#### Scenario: Another answer
- **WHEN** a reviewer writes their own answer to one of four decisions and takes the suggestion for the rest
- **THEN** the review holds four answers, and its main button is Send back

#### Scenario: No Reviews
- **WHEN** Reviews isn't installed
- **THEN** the decisions are shown and can't be answered

### Requirement: Proposals and pull requests link to each other
The OpenSpec tab SHALL list changes from open pull requests, however many branches there are, each with a link to its pull request. The specification view SHALL link to the change in the tab.

#### Scenario: Many branches
- **WHEN** a repository has 93 branches and the last one by name has an open pull request with a proposal
- **THEN** the tab lists the proposal with a link to the pull request
