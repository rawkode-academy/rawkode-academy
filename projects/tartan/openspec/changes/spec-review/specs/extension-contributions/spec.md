## ADDED Requirements

### Requirement: Views of an entity
The slot catalogue SHALL have `entity.view:<kind>`, a view of an entity beside its page's own content, with the entity as context. A contribution MAY name path patterns, and the web SHALL then offer it only for an entity whose changed files match. The page SHALL open on the first view that matches, and on its own content when none does.

#### Scenario: Two extensions, neither knows the other
- **WHEN** one extension's page shows the entity `pull` and another contributes to `entity.view:pull`
- **THEN** the page offers both, without a change to the first extension

#### Scenario: View fails
- **WHEN** a view can't be rendered
- **THEN** the page shows the error in its place and its own content stays available

### Requirement: Review nodes
Documents SHALL be able to hold `specReview`, an OpenSpec change compared between two commits, and `reviewDraft`, the viewer's unsent review with its declared actions. Notes made in a view SHALL go to the `reviewDraft` on the same page. Without one, views SHALL offer no way to make notes. The web SHALL read files with the viewer's own permissions.

#### Scenario: Notes reach the verdict
- **WHEN** a viewer answers a decision in OpenSpec's view while Reviews shows a `reviewDraft`
- **THEN** the draft counts the answer, and nothing is sent to either extension yet
