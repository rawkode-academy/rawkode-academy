# issues.tartan.rawkode.academy

Per-repository issues for Tartan, written in Rust and compiled to a WebAssembly component (`tartan:ext@0.2.0`). Each
repository's installation has its own SQLite database (`storage.scope: "repo"`) and its own issue numbers (`#1`, `#2`,
…). An issue may belong to a project of the repository, and has the typed properties the repository's configuration
defines.

## The module

Version `0.15.0` adds migration `0009_move_receipts.sql`, `reserve-move` and
the transfer receipt fields. Install it on both sides of a move. Keep the
previous release available for installations that have not yet upgraded.

Issues is one CUE module, `tartan.rawkode.academy/issues`: its settings schema (`cue/`) and its package
(`tartan.json`, `component.wasm`, `migrations/`). `#Extension` fixes the id and the version, and types the settings
with [`tartan.rawkode.academy/types`](../../cue/types):

```cue
package tartan

import (
	"tartan.rawkode.academy/types"
	"tartan.rawkode.academy/issues"
)

extensions: "issues.tartan.rawkode.academy": issues.#Extension & {settings: properties: {
	status: types.#Select & {options: ["todo", "doing", "done"], labels: todo: "To do", default: "todo"}
	notes:  types.#LongText
	budget: types.#Money & {currency: "GBP"}
}}
```

Each property records its name (`settings.properties.status.name == "status"`), so another extension's configuration,
such as Kanban's boards, can refer to the property itself.

## Values

| Kind          | Stored as                                   | Form                          |
| ------------- | ------------------------------------------- | ----------------------------- |
| `shorttext`   | one line, at most `maxLength` (≤ 200)       | text                          |
| `longtext`    | Markdown, at most `maxLength` (≤ 20000)     | text area; shown as Markdown  |
| `number`      | a number within `min` and `max`             | number                        |
| `date`        | `YYYY-MM-DD`, a real day                    | date                          |
| `boolean`     | true or false                               | checkbox                      |
| `select`      | one of `options`                            | dropdown, titles from labels  |
| `multiselect` | distinct `options`                          | multi-select                  |
| `person`      | a DID, such as `did:web:rawkode.dev`        | handle or DID; shown `@handle` |
| `url`         | an `http` or `https` URL (≤ 2048)           | URL                           |
| `money`       | whole minor units: `1250` is GBP 12.50      | decimal text, in its currency |

A value is checked when it is written; a default fills in when an issue is read. Changing the configuration never
rewrites stored values: a removed property or option stays on the issues that have it. A `person` value stored
before persons were DIDs (such as `admin`) stays and shows as plain text; the next edit of that property must set a DID.
Authors are the caller: a person's DID, or an agent with the DID it acts for, shown as `@handle (agent)`. `testdata/property-values.json`
holds the values each kind accepts and refuses; `cue/types/test.sh` checks the same vectors as CUE defaults, so the
module and the extension agree.

## Contributions and tools

| Name                         | Right | What it does                                                                                   |
| ---------------------------- | ----- | ---------------------------------------------------------------------------------------------- |
| `repo.tab` `issues-tab`      | read  | opens page `issues` (route ``): counts, a state filter, a `query` over `list`, a "New issue" button that opens page `new` in a dialog (key `c`) |
| `repo.page` `issue-page`     | read  | opens page `issue` (route `:number`), a `split`: the title (`heading` edited in place) and description (`markdownEditor`) bound to `update`, the activity as a `timeline` and a comment composer; beside them the properties (`propertyEditor`, layout `sidebar`, each saved as it changes) |
| `repo.page` `new-issue-page` | participate | opens page `new`: a `compose` node (title, description, property pickers, "Create more"); prop `dialog` leaves out the link back |
| action `create`              | participate | the composer's `_title`, `_body` and, for writers, `properties` (a plain form's one field per property also works); invalidates `issues` |
| action `comment`             | participate | the issue page's comment composer; invalidates `issue`                              |
| actions `update` `close` `reopen` | write | the tools of the same name; invalidate `issues` and `issue`                               |
| badge `open`                 | read  | the open count, beside the tab                                                                 |
| tool `list`                  | read  | `state` (`open` by default, `closed`, `all`), `limit` 1–100 (30), `before`; no bodies           |
| tool `get`                   | read  | one issue by `number`, with its body and its `comments`, oldest first                          |
| tool `properties`            | read  | the repository's properties, as configured                                                     |
| tool `create`                | participate | `title`, `body` (Markdown), `project`, `properties` (writers only); the caller authors    |
| tool `comment`               | participate | `number`, `body` (Markdown, not empty), `project`; the caller authors                    |
| tool `update`                | write | title, body, `properties` and `state` in one write; `expectedVersion`                          |
| tool `close`                 | write | closes an issue; `changed: false` when it already was closed                                   |
| tool `reopen`                | write | reopens an issue; `changed: false` when it already was open                                    |

Every write emits `x.issues.tartan.rawkode.academy.issue.created` or `.updated` with the issue's number, title, project, state,
stored `properties`, version and update time (not its body), so another extension keeps a copy by keeping the highest
version. A comment emits `x.issues.tartan.rawkode.academy.comment.created` with its id, the issue's number, its author and
time (not its text).

A forge's participants (`participants` in its deployment configuration) hold `participate`: they open issues and
comment, but `create` refuses their property values with `denied`, and they cannot edit, close or reopen.

Layout: `src/issue.rs` (argument checks, typed values, JSON shapes and UI documents; pure), `src/store.rs` (the `issues`
and `comments` tables), `src/lib.rs` (the hooks), `migrations/`, `cue/` (the module's CUE), `protocol.md`, `tartan.json`.

```sh
cargo test --manifest-path extensions/issues/Cargo.toml
scripts/build-extension.sh extensions/issues <out-dir>
```

License: MIT.

## Moving an issue

An internal move transfers the entire discussion in one transaction at the destination.
The 256-effect budget allows one issue and 255 comment events. The encoded snapshot must fit
in 384 KiB to leave room for escaping and metadata in the actor messages. The source checks
both limits before export and the target checks again before import. Larger issues stay
at the source. External imports retain their separate parsing and clipping policy.
