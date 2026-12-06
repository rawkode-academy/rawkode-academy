# Tasks

## 1. Catalogue and manifests
- [x] 1.1 Define the slot catalogue `tartan-slots@1` in `tartan-extensions` (`contributions.rs`) with each slot's parameter, scope, kind, context and least right
- [x] 1.2 Parse `contributes.pages`, `slots`, `actions` and `commands` in `Manifest::parse`, refusing unknown slots, bad parameters, duplicate or malformed ids, unresolved pages, renderers, invalidations, `$ref` inputs and command actions, malformed routes and invalid rights; test each refusal
- [x] 1.3 Remove `role`, `when`, `label` and `route` from the first-party manifests' slots and tools; test that the in-tree manifests parse

## 2. World and runtime
- [x] 2.1 Bump the WIT package to `tartan:ext@0.2.0`: `slot-context` with `slot`, `contribution`, `rights` and `route`; `render(renderer, …)`; `badges`
- [x] 2.2 Run `render` and `badges` as read calls that may reach other installations' read tools

## 3. Forge
- [x] 3.1 Resolve contributions and actions in the extension actor, enforce their rights, check action payloads against their declared input, and build the render context from what the slot provides; test the context fields
- [x] 3.2 Check `tartan-ui@2` documents and action results: limits, node set, links, tones, declared intents and read-tool queries; test each, and that the host's node list is the schema's
- [x] 3.3 Add `GET /-/api/orgs/{org}/repos/{repo}/contributions` with rights filtering and badges, and structured `render`/`actions` bodies; test the filtering

## 4. SDK and extensions
- [x] 4.1 Write `sdk/tartan-ui.schema.json`; move the SDK's builders to `tartan-ui@2` with the rich nodes and `result::invalidate`; validate every builder's output against the schema
- [x] 4.2 Issues: list page as `query` + `filterBar`, issue page with `propertyEditor` and `markdownEditor` bound to `update`, declared actions and an `open` badge
- [x] 4.3 Kanban: board page as a `board` node with `onMove: move`
- [x] 4.4 Fixture: a `repo.tab`, an `entity.panel:issue`, an admin `settings.repo` and a command, each showing its context; end-to-end test in `crates/tartan/tests/extensions.rs`

## 5. Docs and verification
- [x] 5.1 Update the Nimbus docs in docs/ (extensions, issues, kanban) and the READMEs
- [ ] 5.2 Follow-up: validate tool arguments and action payloads with a full JSON Schema validator instead of the structural check (design D6)
- [ ] 5.3 Follow-up: the web renders tabs, pages, panels and commands from the contributions endpoint and `tartan-ui@2`
- [ ] 5.4 Run scripts/e2e.sh
