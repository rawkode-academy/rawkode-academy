## Purpose

Help clients build a course, its ordered modules and a learning path from the Academy's federated catalogue.

## ADDED Requirements

### Requirement: Order the catalogue

`allCourses` and `allLearningPaths` SHALL order by descending publication date and then ascending ID. `courseById` and `learningPathById` SHALL resolve the corresponding individual record or null.

#### Scenario: Same publication instant

- **WHEN** two paths share a date and have IDs B and A
- **THEN** A precedes B and the path detail retains its original document

### Requirement: Select modules by the route key

`courseModules` and `Course.modules` SHALL include drafts ordered by sort order then slug. `courseModule` SHALL select the exact course and stored slug.

#### Scenario: Front matter differs

- **WHEN** a draft has file slug `intro` and frontmatter slug `start` and no other module is named `start`
- **THEN** the list includes the draft and lookup with `intro` works
- **AND** lookup with `start` yields null

### Requirement: Expose a usable cover

Course and module covers SHALL require the stored URL and both dimensions, with a missing alternative defaulting to the empty string.

#### Scenario: Metadata incomplete

- **WHEN** a URL is present without the image height
- **THEN** the cover field is null and the remaining course fields still resolve
