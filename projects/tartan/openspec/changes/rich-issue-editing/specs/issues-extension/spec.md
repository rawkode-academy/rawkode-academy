## ADDED Requirements

### Requirement: Opening an issue from a composer

The issue list's New issue button SHALL open the page `new` in a dialog, and the key `c` SHALL do the same. The page SHALL be a `compose` node with a title, a Markdown description and, for those who may write, a picker per property starting at its default; `create` SHALL accept the composer's typed values under `properties` as well as a plain form's fields.

#### Scenario: Opened from the list

- **WHEN** a participant presses `c` on the issue list, types a title and presses Ctrl+Enter
- **THEN** the issue is created, the dialog closes and the new issue's page shows

#### Scenario: Properties for writers only

- **WHEN** a participant who may not write opens the composer
- **THEN** it has no property pickers

### Requirement: Editing an issue in place

The issue page SHALL be a `split` whose content is the title (a heading edited in place), the description (a `markdownEditor` document), the activity as a timeline (opened, comments, closed, oldest first) and, for participants, a comment composer, and whose aside is the properties as a sidebar `propertyEditor`; the title, description and properties SHALL be bound to `update` for those who may write and read-only for others.

#### Scenario: Renaming

- **WHEN** a writer edits the title in place and presses Enter
- **THEN** `update` runs with `{number, title}` and the issue is renamed

#### Scenario: Reader

- **WHEN** a reader opens an issue
- **THEN** the title, description and properties are read-only and there is no composer
