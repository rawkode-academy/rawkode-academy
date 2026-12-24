## ADDED Requirements

### Requirement: Issue keys preserve the installation's numeric sequence

Each Issues installation SHALL allocate integer numbers independently,
starting at 1 and then using the largest stored `number` plus one. If that
would exceed 2147483647, allocation SHALL fail with `conflict` and write
nothing. The key SHALL be `<PREFIX>-<number>` in unpadded decimal when the
installation has a prefix, otherwise `#<number>`. Callers SHALL NOT choose a
key or a number on ordinary creation.

#### Scenario: Interleaved creates

- **GIVEN** empty installations for project `api` with prefix `API`, project `web` with `WEB`, and the repository
- **WHEN** issues are created in `api`, `web`, the repository and `api` in that order
- **THEN** the keys are `API-1`, `WEB-1`, `#1` and `API-2`, with integer numbers 1, 1, 1 and 2

#### Scenario: Closing and simultaneous creates

- **GIVEN** the highest issue is `API-9` and it is closed
- **WHEN** two people open issues at the same time in that installation
- **THEN** the two new keys are `API-10` and `API-11` in commit order
- **AND** reopening `API-9` keeps its number and the next create gets `API-12`

#### Scenario: The next number would exceed the tool limit

- **GIVEN** an import has stored issue 2147483647
- **WHEN** a caller tries to create another issue in that installation
- **THEN** the call returns `conflict` without filling a gap, wrapping to 1 or emitting a creation event

#### Scenario: Filing an issue against a path

- **WHEN** repository Issues creates number 7 with `project: "services/api"`
- **THEN** its key is `#7` and the API project's own sequence is untouched

### Requirement: The current key is returned and shown consistently

Issues SHALL return a read-only string `key` beside integer `number` on the
issue objects from `list`, `get`, `create`, `update`, `close`, `reopen` and
`moved`, including through MCP. The issue list, detail page, action
confirmations, Kanban cards, Delivery queues and Reviews' issue links SHALL
use that spelling. Issue routes, entity IDs, cursors, mutation targets,
foreign keys and snapshot identities SHALL remain numeric within their scope.

#### Scenario: Enabling a prefix after issues exist

- **GIVEN** the project has open issue 9 and closed issue 10, with comments and a board
- **WHEN** `API` first applies and the views are read again
- **THEN** the list, detail and board show `API-9` and `API-10` wherever those issues appear
- **AND** the same numeric links open the same comments, issue versions and timestamps are unchanged, and no issue update events are emitted
- **AND** the next issue opens as `API-11`

#### Scenario: An existing client paginates and edits

- **GIVEN** `API-10` and `API-9` are the two newest open issues
- **WHEN** a client lists one issue at a time, then updates `{"number":9,"title":"Retry"}`
- **THEN** the first page returns 10 and `nextBefore: 10`, the next returns 9, and the updated issue has `number: 9` and `key: "API-9"`
- **AND** a replay of an earlier numeric snapshot cannot change the current prefix or create another card

### Requirement: A pasted key finds an issue in the selected installation

`get` SHALL accept exactly one of integer `number` or string `key`. Accept
`#N` or `PREFIX-N` with unpadded decimal N from 1 to 2147483647. Trim the
input and match current and past prefixes ignoring ASCII case. Malformed
or ambiguous input SHALL return `invalid`. A foreign or unknown prefix,
absent issue or path filter mismatch SHALL return `not_found`. All reads
SHALL respect the selected installation and existing permissions.

#### Scenario: A qualified reference cannot switch a tool's target

- **WHEN** a caller passes `other/wiki#WEB-1` to the selected project's `get` as a key or to `list` as a query
- **THEN** `get` returns `invalid` and `list` looks only for the literal text in local titles
- **AND** neither call reads `other/wiki` or selects the local number 1 by its digits

#### Scenario: Reusing a reference after a prefix edit

- **WHEN** `api` changes from `API` to `CORE` and then omits the setting
- **THEN** its issue 12 displays first as `CORE-12` and then as `#12`
- **AND** `API-12`, `CORE-12`, `#12` and integer 12 all still find that issue in `api`

#### Scenario: Invalid input

- **WHEN** a caller supplies `API-0`, `API-012`, `API-2147483648`, both `key` and `number`, or neither
- **THEN** `get` returns `invalid`

### Requirement: Search recognises keys without changing filters

`list.q` SHALL match the whole key as a number only for the selected
installation's active prefix or aliases. It SHALL preserve title matching,
bare number and `#N` searches, filters, ordering and pagination. Results
matching both title and number SHALL appear once.

#### Scenario: The key is absent from the title

- **GIVEN** issue 12 is titled `Retry uploads` and its prefix changed from `API` to `CORE`
- **WHEN** a reader searches for `CORE-12`, `api-12`, `#12` or `12` in that project
- **THEN** each search finds the same issue with current key `CORE-12`
- **AND** a search for `WEB-12` or `API-012` does not select it by number

#### Scenario: Case, titles and filters

- **GIVEN** closed `API-12` has title `Fix API-12` and open `API-14` has title `Follow up on API-12`
- **WHEN** a reader searches `api-12` with `state: "all"`
- **THEN** the results are 14 and 12, once each, and the open filter returns only 14
- **AND** `get({"key":"api-12"})` returns issue 12 alone

#### Scenario: A key from another project never falls back to its digits

- **GIVEN** both API and Web have an issue 12
- **WHEN** the caller asks Web for `API-12`
- **THEN** `get` returns `not_found` and search finds only literal title matches

### Requirement: Imports and moves use the destination's numbering rules

GitHub imports SHALL preserve supplied numbers and skip occupied numbers in
the target installation. A move SHALL allocate the destination's next number
and display its key in the source comment and move confirmation. The source
issue SHALL keep its number and a numeric link to the destination. Prefixes
SHALL NOT enter the transfer identity or retry marker.

#### Scenario: Import with gaps and retry

- **WHEN** an empty API project imports GitHub issues 7 and 42 twice
- **THEN** it has one `API-7` and one `API-42`, and its next ordinary issue is `API-43`

#### Scenario: Retry after a partial move

- **GIVEN** a move of `API-12` to Web imported `WEB-9` but failed before closing the original
- **WHEN** Web changes its prefix to `SITE` and the move is retried
- **THEN** `API-12` closes with one link labelled `SITE-9` and there is only one destination copy
- **AND** the response has `to.number: 9` and `to.key: "SITE-9"`, and `WEB-9` still finds it in Web

#### Scenario: The destination refuses the import

- **WHEN** Web cannot import `API-12`
- **THEN** the original stays unchanged and has no move comment
