# Spec Delta

## Purpose

What an extension's manifest contributes to the forge's UI (pages, slot entries, actions and commands), the host's slot catalogue they are checked against, how the forge lists and authorizes them, and the `tartan-ui@2` documents extensions render.

## ADDED Requirements

### Requirement: The host defines the slot catalogue
The forge SHALL define `tartan-slots@1` with `repo.tab` and `repo.page` (pages with route parameters), `repo.overview.widget`, `repo.sidebar` and `settings.repo` (in place, settings needs `admin`), `entity.panel:<kind>` (matching entity), `file.renderer:<glob>` and `file.decorator` (ref and path), `change.panel` (ref and `change` entity) and `command`. The forge SHALL accept `org.dashboard.widget` and `org.nav` in manifests but SHALL NOT serve these reserved slots.

#### Scenario: Unknown slot
- **WHEN** a module's manifest contributes to `repo.tabs`
- **THEN** its package is not available and the sync names the slot

### Requirement: Contributions are checked at registration
A manifest's `contributes` MAY declare `pages`, `slots`, `actions` and `commands`. Registration SHALL reject unknown fields, invalid slot names or parameters, malformed routes, malformed page, slot or command IDs, duplicate IDs including actions, and unresolved references. Every page slot SHALL name a declared page and every page SHALL have a slot. Every `right` SHALL be `read`, `write` or `admin` and meet the slot's minimum.

#### Scenario: Invalid references or permissions
- **WHEN** an `invalidates` entry, `$ref` input or command action cannot resolve, an action lacks `write` or `admin`, or a command requires less than its action
- **THEN** the forge rejects registration

#### Scenario: Undeclared catalogue fields
- **WHEN** a contribution sets an unsupported field such as `when` or `role`
- **THEN** the forge rejects registration

#### Scenario: Page slot without its page
- **WHEN** a manifest's `repo.tab` names page `board` and `pages` has none
- **THEN** its package is not available

#### Scenario: Read action
- **WHEN** a manifest declares an action with `right: "read"`
- **THEN** its package is not available

#### Scenario: First-party manifests
- **WHEN** Issues, Kanban and the fixture are synced
- **THEN** their packages are available with their pages, slots and actions

### Requirement: The forge lists contributions per caller
`GET /-/api/orgs/<org>/repos/<repo>/contributions` SHALL return the catalogue name, caller's rights and enabled installations' pages, slot entries, actions and commands in installation order. It SHALL omit org slots and entries beyond the caller's rights. Each slot entry SHALL give its extension, ID, slot, kind, title (defaulting to its page's), icon, right, renderer, page and route when applicable, and the badge value when declared.

#### Scenario: Reader
- **WHEN** a reader lists the contributions of a repository with Issues and Kanban installed
- **THEN** the Issues and Kanban tabs and pages are listed and no action is

#### Scenario: Owner
- **WHEN** an owner lists them
- **THEN** Issues' `create`, `update`, `close` and `reopen` and Kanban's `move` are listed, and Issues' tab carries the open count as its badge

#### Scenario: A new extension needs no web change
- **WHEN** the fixture is installed
- **THEN** its tab, issue panel, settings section and `ping` command are listed from its manifest alone

### Requirement: Rendering a contribution
`POST …/extensions/<extension>/render/<contribution>` SHALL render a declared page or slot entry with `{props?, route?, ref?, path?, entity?}`. It SHALL reject malformed bodies with 400, unknown contributions with 404 and insufficient rights with 403. It SHALL pass the entry's renderer to `render` with a context containing the slot, contribution, caller's rights and only the slot's inputs.

#### Scenario: Page and file context
- **WHEN** a caller requests a page or a file slot
- **THEN** a page receives its route parameters and a file slot receives the ref and path
- **AND** a mismatched page route or `file.renderer` glob returns 404

#### Scenario: Entity context
- **WHEN** a caller requests an entity slot
- **THEN** the slot receives its entity, or the forge returns 400 for a missing or mismatched entity kind

#### Scenario: Page with a route
- **WHEN** an owner renders the fixture's tab with `{"route": "overview", "path": "x"}`
- **THEN** the render's context has slot `repo.tab`, contribution `home`, route `tab = overview`, rights `read, write, admin`, and no path

#### Scenario: Entity panel
- **WHEN** the fixture's `issue-panel` is rendered with `{"entity": {"kind": "issue", "id": "7"}}`
- **THEN** the render's entity is issue 7, and without an entity the call answers 400

#### Scenario: Admin contribution
- **WHEN** a caller without `admin` renders a `settings.repo` entry
- **THEN** the forge answers 403

### Requirement: Running an action
`POST …/extensions/<extension>/actions/<action>` SHALL run a declared action with the body `{payload?, contribution?, route?, ref?, path?, entity?}`. The forge SHALL answer 404 for an undeclared action, 403 to a caller without its right, and 400 when the payload does not fit its declared input (checked for `type`, `enum`, `const`, `required`, `properties`, `additionalProperties`, `items`, lengths and bounds). The context SHALL be built as for rendering when `contribution` is given.

#### Scenario: Undeclared action
- **WHEN** an owner posts `actions/nope` to the fixture
- **THEN** the forge answers 404

#### Scenario: Payload outside the input
- **WHEN** Kanban's `move` is posted without `column`
- **THEN** the forge answers 400 and no card moves

### Requirement: Documents are tartan-ui@2
`render` SHALL return a `tartan-ui@2` document matching `sdk/tartan-ui.schema.json` and `on-action` SHALL return `{v: 2, toast?, navigate?, render?, invalidate?}`. The forge SHALL reject a document as `internal` if it exceeds 500 nodes, 64 KiB or 16 levels of node nesting, contains an unknown node type or uses an `html`, `innerHTML` or `dangerouslySetInnerHTML` key.

#### Scenario: Invalid link or tone
- **WHEN** a link is neither an HTTP(S) URL nor a forge or relative path, or a tone falls outside `neutral`, `info`, `success`, `warning`, `danger` and `muted`
- **THEN** the forge rejects the document as `internal`

#### Scenario: Undeclared action or query
- **WHEN** `action`, `onMove`, `onChange` or `onSave` names an undeclared action, or `query` names anything other than the extension's own read tool
- **THEN** the forge rejects the document as `internal`

#### Scenario: Navigation or invalidation beyond the extension
- **WHEN** `navigate` is not a forge path or `invalidate` names something other than the extension's pages or slot entries
- **THEN** the forge rejects the result as `internal`

#### Scenario: Script link
- **WHEN** a render returns a link to `javascript:alert(1)`
- **THEN** the call fails as `internal` and nothing is shown

#### Scenario: Kanban board
- **WHEN** an owner renders Kanban's board page for board `open`
- **THEN** the document holds a `board` node whose `onMove` is the `move` action, and a reader's render of it has no `onMove`

#### Scenario: SDK output
- **WHEN** the SDK's builders produce every node
- **THEN** each document validates against `sdk/tartan-ui.schema.json`

### Requirement: Badges
An extension whose slot entries declare a `badge` key SHALL be asked for its badges with the read-only `badges` export when its contributions are listed; the forge SHALL keep only declared keys whose values are numbers, strings of at most 16 characters or null, and SHALL list a badge as null when the call fails.

#### Scenario: Open issues
- **WHEN** a repository has two open issues and its contributions are listed
- **THEN** Issues' tab has badge 2
