# Spec Delta

## Purpose
Importing a GitHub repository into the forge: its code, its configuration and its issues, filed into the repository's projects when it has them.

## ADDED Requirements

### Requirement: Issues are filed into projects by their title's scope
When an import brings issues into a repository that has projects, each issue SHALL go to the project its title names, if that project has Issues installed. The scope SHALL be the text in parentheses of a Conventional Commits prefix (`feat(rawkode.academy/website): …`), or else the text before a leading `: ` with no spaces in it (`rawkode.chat: …`). The scope SHALL match a project when it equals the project's name or its root path, or when the root path ends with `/<scope>`. When several projects match, the longest root path SHALL win. Issues with no scope, or whose scope matches no project with Issues installed, SHALL go to the repository's own Issues installation.

#### Scenario: Scoped title
- **WHEN** GitHub issue 1635 is titled `feat(rawkode.academy/website): capture in Basin …` and project `rawkode-academy-website` is rooted at `projects/rawkode.academy/website` with Issues installed
- **THEN** issue 1635 is imported into that project's Issues

#### Scenario: Plain prefix
- **WHEN** an issue is titled `rawkode.chat: set GIPHY_API_KEY …`
- **THEN** it goes to the project rooted at `projects/rawkode.chat`

#### Scenario: No scope
- **WHEN** an issue is titled `Growth plan: scale Rawkode Academy from 200 to 2,000 users`
- **THEN** it goes to the repository's Issues, because `Growth plan` holds a space

### Requirement: The import reports where issues went
The import job SHALL report, for each destination (each project, and the repository), how many issues went there, and SHALL list the numbers of issues that went to the repository because nothing matched.

#### Scenario: Report
- **WHEN** an import files 20 issues into projects and 6 into the repository
- **THEN** its report shows the count for each project and the 6 unmatched numbers
