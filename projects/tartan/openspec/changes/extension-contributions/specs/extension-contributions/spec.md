# Spec Delta

## Purpose

What an extension's manifest contributes to the forge's UI (pages, slot entries, actions and commands), the host's slot catalogue they are checked against, how the forge lists and authorizes them, and the `tartan-ui@2` documents extensions render.

## ADDED Requirements

### Requirement: The host defines the slot catalogue
The forge SHALL define the slot catalogue `tartan-slots@1`: `repo.tab` and `repo.page` (open a page; route parameters), `repo.overview.widget`, `repo.sidebar` and `settings.repo` (render in place; `settings.repo` needs `admin`), `entity.panel:<kind>` (the entity, of that kind), `file.renderer:<glob>` and `file.decorator` (ref and path), `change.panel` (ref and a `change` entity), `command`, and the reserved org slots `org.dashboard.widget` and `org.nav`, which SHALL be accepted in manifests but not served.

#### Scenario: Unknown slot
- **WHEN** a module's manifest contributes to `repo.tabs`
- **THEN** its package is not available and the sync names the slot

### Requirement: Contributions are checked at registration
A manifest's `contributes` MAY declare `pages`, `slots`, `actions` and `commands`. Registering a package SHALL refuse it unless every slot is in the catalogue with a valid parameter; page, slot and command ids are unique and well formed, and action ids unique; every page slot names a declared page and every page is opened by a slot; routes are well formed; `invalidates`, `$ref` inputs and command actions resolve; every `right` is `read`, `write` or `admin`, at least the slot's least right, `write` or `admin` for actions, and at least its action's for a command; and no entry has a field the catalogue does not define (such as `when` or `role`).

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
`GET /-/api/orgs/<org>/repos/<repo>/contributions` SHALL return the catalogue name, the caller's rights, and the pages and slot entries, actions and commands of the repository's enabled installations, in installation order, leaving out every entry whose right the caller lacks and every org slot. Each slot entry SHALL name its extension, id, slot, kind, title (its page's when it names none), icon, right, the name to render, its page and route when it opens one, and its badge value when it declares a badge.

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
`POST …/extensions/<extension>/render/<contribution>` SHALL render a declared page or slot entry with the body `{props?, route?, ref?, path?, entity?}` and SHALL refuse other bodies with 400. The forge SHALL refuse an undeclared contribution with 404 and a caller without its right with 403. It SHALL call `render` with the entry's renderer and a context naming the catalogue slot and the contribution, the caller's rights, and only what the slot provides: a page's route parameters (404 when the route does not match), the ref and path of a file slot (404 when the path does not match a `file.renderer` glob), and the entity of an entity slot (400 when it is missing or of another kind).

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
`render` SHALL return a `tartan-ui@2` document as `sdk/tartan-ui.schema.json` defines it, and `on-action` an action result `{v: 2, toast?, navigate?, render?, invalidate?}`. The forge SHALL refuse, as `internal`, a document with more than 500 nodes, larger than 64 KiB or nesting nodes more than 16 deep; a node type the schema does not define, or an `html`, `innerHTML` or `dangerouslySetInnerHTML` key; a link that is not an http(s) URL, a forge path or a relative path; a tone other than `neutral`, `info`, `success`, `warning`, `danger` or `muted`; an `action`, `onMove`, `onChange` or `onSave` naming an undeclared action; a `query` naming a tool that is not one of the extension's read tools; a `navigate` that is not a forge path; and an `invalidate` naming anything but the extension's pages and slot entries.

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
