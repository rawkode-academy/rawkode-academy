# Spec Delta

## Purpose
A repository that is a cuenv module is made of projects. The forge discovers them from the committed CUE and makes each one a first-class part of the repository, with its own configuration, installations and pages.

## ADDED Requirements

### Requirement: Projects are the module's cuenv projects
When `refs/heads/main` moves, the forge SHALL discover projects at the new commit unless no `*.cue` file or file under `cue.mod/` changed, in which case it SHALL retain the graph. A project is a module directory whose `package cuenv` exports a concrete string `name` as required by `#Project`. Each project SHALL have that name and a repository-relative root path, `""` for the root itself.

#### Scenario: A base package without a project
- **WHEN** the root provides only a `#Base` with no project `name`
- **THEN** the forge excludes the root from the project list

#### Scenario: Monorepo projects
- **WHEN** `projects/rawkode.chat/env.cue` declares `package cuenv` with `name: "rawkode-chat"`, and the root `env.cue` is a `#Base` with no `name`
- **THEN** the repository has the project `rawkode-chat` rooted at `projects/rawkode.chat`, and the root is not a project

#### Scenario: Not a cuenv module
- **WHEN** a repository has no `package cuenv` file
- **THEN** it has no projects, and everything works as it did before projects existed

#### Scenario: Unchanged CUE
- **WHEN** a push to `main` changes only Markdown files
- **THEN** the project graph is not evaluated again

### Requirement: Discovery is bounded and failures are kept apart
Discovery SHALL read only `*.cue` files and `cue.mod/`, at most 4,000 files, 2,000 directories and 32 MiB. A directory whose instance fails to evaluate SHALL be reported with its error and left out, and every other project SHALL still be found. When discovery cannot run at all (the module does not load, a limit is passed, or the registry fails), the forge SHALL keep the previous project graph and record `projects.refused` with the problem and the commit.

#### Scenario: One broken project
- **WHEN** one of 76 project directories has a CUE error
- **THEN** the other 75 are projects, and the repository's log names the broken directory

#### Scenario: Registry unavailable
- **WHEN** the module's `github.com/cuenv/cuenv` dependency can't be fetched
- **THEN** `projects.refused` is recorded and the previous projects stay

### Requirement: Project names are unique and addressable
Project names SHALL be unique within a repository. When two directories declare the same `name`, neither SHALL be a project and the conflict SHALL be reported. A name SHALL match `[a-z0-9][a-z0-9._-]{0,99}`. A project whose name does not match SHALL be reported and left out.

#### Scenario: Duplicate name
- **WHEN** `a/env.cue` and `b/env.cue` both declare `name: "web"`
- **THEN** there is no project `web`, and the report names both directories

### Requirement: Changes to the graph are recorded
When the project graph changes, the forge SHALL record `projects.changed` with the commit and the projects added, removed and moved. A project that keeps its name but changes root path SHALL be moved, not removed and added: its installations and data stay with it. A removed project's installations SHALL be disabled with their data kept, as an uninstalled extension is, and SHALL be enabled again if the project comes back with the same name.

#### Scenario: Project moved
- **WHEN** a push moves `rawkode-chat` from `projects/rawkode.chat` to `apps/chat`
- **THEN** `projects.changed` lists it as moved, and its issues are still there

#### Scenario: Project removed and restored
- **WHEN** a push deletes `projects/rawkode.chat` and a later push restores it
- **THEN** while it is gone its installations answer 404, and once it is back its earlier issues are there

### Requirement: Projects are listed through the API
`GET /-/api/tree/<repo path>/-/projects` SHALL list the repository's projects with `name`, `root`, the commit they were found at, and the enabled installations of each. `GET …/projects/<name>` SHALL answer one project, or 404. Both SHALL need read access to the repository.

#### Scenario: Listing
- **WHEN** a reader lists the projects of rawkode-academy
- **THEN** each project has its name, root path and installations

### Requirement: The web is project focused when a repository has several projects
A repository with two or more projects SHALL present projects first. Its landing page SHALL be its overview with no project index. Each project SHALL have an overview at `/<repo path>/-/p/<name>` with its root README, code rooted there and a tab per contributed page. Extension pages SHALL use `/<repo path>/-/p/<name>/x/<extension>/…`. An unknown project SHALL show the not-found page.

#### Scenario: Navigate a project tree
- **WHEN** the repository or a project is open
- **THEN** the sidebar expands the repository's projects in folders by cuenv group, with ungrouped projects last
- **AND** expanding a project shows the tabs contributed to `repo.tab` by its installations

#### Scenario: Switch between project and repository work
- **WHEN** the repository has its own installations alongside project installations
- **THEN** the header shows the current project and a switcher with a Repository entry for the repository's installations

#### Scenario: Keep small repositories direct
- **WHEN** the repository has zero or one project
- **THEN** it keeps the repository layout with the single project's installations, if any, as repository tabs

#### Scenario: Monorepo landing
- **WHEN** a reader opens `/rawkode-academy/rawkode-academy`, which has 76 projects
- **THEN** the sidebar tree lists its projects under their cuenv groups, and the page is the repository overview

#### Scenario: Project issues
- **WHEN** a reader opens `/rawkode-academy/rawkode-academy/-/p/rawkode-chat/x/issues`
- **THEN** they see only the issues of rawkode-chat's own Issues installation

#### Scenario: One project
- **WHEN** a repository's only project is its root directory
- **THEN** the repository looks as it does today, and its tabs are that project's installations

#### Scenario: Repository-level issues
- **WHEN** a reader picks "Repository" in the switcher of rawkode-academy
- **THEN** they see the issues the import brought in, which belong to no project
