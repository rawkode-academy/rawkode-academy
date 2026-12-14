# GitHub imports

## Purpose

An owner can bring new commits to an existing monorepo and direct issue imports to
the teams that own the work, preserving Tartan's history and local issue data.

## Requirements

### Requirement: A preview is read only

The forge SHALL compare the main tips at GitHub and Tartan without creating a
job, repository, branch or tag. Only owners with forge administration access can
compare or import. The comparison contains the canonical source, destination path,
destination identity and two full commit IDs.

#### Scenario: The two tips agree

- **WHEN** an owner compares two identical tips
- **THEN** the interface reports that main is up to date and offers another comparison
- **AND** attempting to confirm that comparison cannot start a job

#### Scenario: The inputs change

- **WHEN** an owner changes the source, credentials or destination
- **THEN** the form drops the comparison and any response to the original request

### Requirement: Refresh only advances the reviewed main branch

The forge SHALL fetch only GitHub main, using cached objects for negotiation when
the Tartan tip is available. It MUST verify the fetched tip and prove that the
previewed Tartan commit is an ancestor before sending an update. The destination
MUST still identify the same repository and the update MUST require its exact old tip.
The normal Git event path SHALL handle the new commit, including project discovery.

#### Scenario: The repository changes after comparison

- **WHEN** the target is recreated, either branch moves before transfer, or the source has divergent history
- **THEN** the operation stops without replacing main
- **AND** an unrelated branch or tag cannot be created or deleted by a refresh

#### Scenario: A concurrent update reaches the Git host first

- **WHEN** main is rewound or deleted between the ancestry check and the push
- **THEN** the lease prevents the previously reviewed update from restoring it

### Requirement: Issue imports preserve scope

An import MAY name a stable cuenv project for issues. The selected scope MUST have
Issues installed. The job MUST use that same scope for listing, importing, skipping
existing numbers and linking to the destination. Git transfers are repository-wide.

#### Scenario: Two teams import issue 7

- **WHEN** one project imports issue 7 twice and another imports it once
- **THEN** each project has one issue 7 and the repository's own Issues is unchanged
- **AND** an unknown project cannot silently fall back to the repository

### Requirement: Select issues for a project

The import form SHALL require a selection or an explicit choice to import all
issues. A selection contains 1 to 25 distinct positive issue numbers. Only
omitting `issue_numbers` from the API request asks for the full GitHub listing.

#### Scenario: A selected issue cannot be imported

- **WHEN** an owner selects a new issue and a pull request, missing issue or transferred issue
- **THEN** the import fails before writing the batch
- **AND** a retry with a corrected selection fetches only the requested, unoccupied numbers

#### Scenario: A destination changes

- **WHEN** the owner selects the entire backlog and switches to a different project
- **THEN** the form requires a new selection
